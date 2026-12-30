//! `tour`: everything of the open town or exploration on the shortest way. The agent plans it from the
//! scripts of the place and walks to one thing after the other (`tour` and `visit` there).

use super::*;
use std::time::Instant;

/// A thing to take: `way` are the doors to go through and its tile, `yes` says yes to its own question.
#[derive(Clone, Debug, PartialEq)]
pub struct Stop { pub id: String, pub yes: bool, seconds: u32, pub way: String, what: String }

/// Something that stays: its id, and what it is and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Left { id: String, why: String }

/// A reply of the agent to `visit` and `tour`.
#[derive(Debug, Default, PartialEq)]
pub struct Reply {
    pub error: Option<String>,
    said: Vec<String>,
    /// What is left to take, in the order of the plan, and what stays and why. None: something else
    /// than the map is open.
    pub plan: Option<(Vec<Stop>, Vec<Left>)>,
    pub screen: String,
}

pub fn read(reply: &str) -> Reply {
    let mut r = Reply::default();
    let mut lines = reply.lines();
    while let Some(line) = lines.next() {
        if let Some(e) = line.strip_prefix('!') {
            r.error = Some(e.into());
        } else if let Some(said) = line.strip_prefix("> ") {
            r.said.push(said.into());
        } else if let Some(stop) = line.strip_prefix("stop ").and_then(stop) {
            r.plan.get_or_insert_default().0.push(stop);
        } else if let Some(left) = line.strip_prefix("left ").and_then(|l| l.split_once(' ')) {
            r.plan.get_or_insert_default().1.push(Left { id: left.0.into(), why: left.1.into() });
        } else if line == "nothing" {
            r.plan.get_or_insert_default();
        } else {
            r.screen = std::iter::once(line).chain(lines.by_ref()).map(|l| format!("{l}\n")).collect();
        }
    }
    r
}

fn stop(line: &str) -> Option<Stop> {
    let (way, what) = line.split_once(" | ")?;
    let mut w = way.splitn(4, ' ');
    Some(Stop { id: w.next()?.into(), yes: w.next()? == "yes", seconds: w.next()?.parse().ok()?, way: w.next()?.into(), what: what.into() })
}

fn short(line: &str) -> String {
    line.replace("<br>", " ").split_whitespace().collect::<Vec<_>>().join(" ").chars().take(160).collect()
}

/// What a thing gave, of all that was said.
fn gives(said: &[String]) -> Option<String> {
    let all: Vec<String> = said.iter().filter(|l| ["obtain", "reward: ", "quest: "].iter().any(|w| l.to_lowercase().contains(w))).map(|l| short(l)).collect();
    (!all.is_empty()).then(|| all.join(" / "))
}

/// The same, or else the first line.
fn gained(said: &[String]) -> String {
    gives(said).unwrap_or_else(|| said.first().map_or("nothing happened".into(), |l| short(l)))
}

/// `tour plan` as it is printed.
fn shown((stops, left): &(Vec<Stop>, Vec<Left>)) -> Vec<String> {
    let mut all: Vec<String> = stops.iter().enumerate().map(|(n, s)| format!("{} {}{} ({} s)", n + 1, doors(&s.way), s.what, s.seconds)).collect();
    all.extend(left.iter().map(|l| format!("left: {}", l.why)));
    if all.is_empty() { vec!["nothing left".into()] } else { all }
}

/// The doors of a way as they are read: "door 62,48, door 35,40, ".
fn doors(way: &str) -> String {
    way.split(' ').filter_map(|leg| Some(format!("door {}, ", leg.split_once('>')?.0))).collect()
}

/// How often each thing was tried. One that is still there after a try comes again at the end, once.
#[derive(Default)]
pub struct Tries { of: HashMap<String, u32>, again: bool }

impl Tries {
    pub fn count(&mut self, id: &str) {
        *self.of.entry(id.into()).or_insert(0) += 1;
    }
    /// Something came between.
    pub fn undo(&mut self, id: &str) {
        self.of.entry(id.into()).and_modify(|n| *n -= 1);
    }
    /// How many of the things that were tried do not stay.
    fn taken(&self, left: &[Left]) -> usize {
        self.of.keys().filter(|id| !left.iter().any(|l| l.id == **id)).count()
    }
    /// The words of `tour` that leave out what was tried.
    pub fn skip(&self) -> String {
        let mut ids: Vec<&String> = self.of.iter().filter(|(_, n)| **n > u32::from(self.again)).map(|t| t.0).collect();
        ids.sort();
        ids.iter().map(|id| format!(" {id}")).collect()
    }
}

impl Session {
    pub fn tour(&mut self, keys: bool, only_plan: bool) {
        let flags = if keys { " keys" } else { "" };
        if only_plan {
            self.settle_pending();
            let r = read(&self.dev.agent(&format!("tour{flags}")));
            let Some(plan) = r.plan else { die(&format!("tour: {}", r.error.unwrap_or("no reply from agent".into()))) };
            shown(&plan).iter().for_each(|l| println!("{l}"));
            return;
        }
        self.flush();
        let (start, mut tries, mut others) = (Instant::now(), Tries::default(), 0);
        let mut now: Option<Stop> = None;
        // What is open now may be a talk. A question in it was not raised by `tour`: it stays open.
        let mut reply = read(&self.dev.agent(&format!("visit ask ask;tour{flags}")));
        self.ran = true;
        let last = loop {
            let stop = now.take();
            let mut fought = false;
            if reply.plan.is_some() {
                others = 0;
            } else {
                fought = self.clear(&mut reply, &mut others, !tries.of.is_empty());
            }
            match stop {
                // A fight on the way is no try. A page is one: the thing may open it each time.
                Some(stop) if fought => {
                    tries.undo(&stop.id);
                    gives(&reply.said).iter().for_each(|g| println!("{}: {g}", stop.what));
                }
                Some(stop) => println!("{}: {}", stop.what, gained(&reply.said)),
                None => gives(&reply.said).iter().for_each(|g| println!("{g}")), // after a fight
            }
            let next = match reply.plan.take() {
                None => "visit no no;".to_string(),
                Some((stops, left)) => match stops.into_iter().next() {
                    Some(stop) => {
                        tries.count(&stop.id);
                        let go = format!("visit no {} {};", if stop.yes { "yes" } else { "no" }, stop.way);
                        now = Some(stop);
                        go
                    }
                    None if tries.again || tries.of.is_empty() => break left,
                    None => {
                        tries.again = true;
                        String::new()
                    }
                },
            };
            // The plan from there comes with the same reply.
            reply = read(&self.dev.agent(&format!("{next}tour{flags}{}", tries.skip())));
        };
        // Now with what was tried: it may still be there, or its way may be shut.
        let (still, mut left) = read(&self.dev.agent(&format!("tour{flags}"))).plan.unwrap_or((Vec::new(), last));
        left.extend(still.into_iter().map(|s| Left { why: format!("{}: still there after two tries", s.what), id: s.id }));
        let taken = tries.taken(&left);
        println!("tour: {taken} taken, {} s{}", start.elapsed().as_secs(), if left.is_empty() { ", nothing left" } else { "" });
        left.iter().for_each(|l| println!("left: {}", l.why));
        self.live = false;
    }

    /// Walk to a thing and read what it says; false when a question that `play` has to answer or a fight
    /// came first: then the thing may still be there.
    pub fn visit(&mut self, stop: &Stop) -> bool {
        let reply = self.read_on(&format!("visit ask {} {};{SETTLE}", if stop.yes { "yes" } else { "ask" }, stop.way));
        reply.error.is_none() && !self.fights()
    }

    /// A request that reads a talk, and the screen after it.
    pub fn read_on(&mut self, request: &str) -> Reply {
        let reply = read(&self.dev.agent(request));
        self.ran = true;
        self.waiting = None;
        self.live = false;
        // A question, or a page that opened just now: the screen tells how to go on.
        let error = reply.error.as_ref().filter(|e| *e != "asks" && !e.starts_with("no map to walk on")).map_or(String::new(), |e| format!("!{e}\n"));
        self.accept(error + &reply.screen);
        reply
    }

    /// Something else than the map is open: fight, or when `tour` has `begun`, close a page that a tap opened;
    /// what a report says is added to the reply.
    /// `times`: how often that was so without a plan between. Whether it was a fight.
    fn clear(&mut self, reply: &mut Reply, times: &mut u32, begun: bool) -> bool {
        self.live = false;
        self.keep(&reply.screen);
        match reply.error.as_deref() {
            Some("asks") => die("tour: this needs a decision"),
            Some(e) if !e.starts_with("no map to walk on") => self.accept(format!("!{e}\n{}", reply.screen)),
            _ => self.wait(), // it may still open
        }
        // A battle that is on already may belong to another quest than the one of a map.
        if !begun && !self.screen.starts_with("MapScene ") && !self.screen.starts_with("EncountBattle") {
            die("tour: no map to walk on is open");
        }
        *times += 1;
        if *times > 30 {
            die("tour: the map does not come back");
        }
        let items = parse_screen(&self.screen);
        if results(&self.screen) || self.fights() {
            self.fight();
            if !self.screen.starts_with("MapScene ") {
                die("tour: the fight did not lead back to the map");
            }
            return true;
        }
        // A story of its own can have pauses between its words.
        if self.screen.starts_with("QuestReport") || talks(&items) {
            reply.said.extend(self.read_on("talk;d 100 2000").said);
        } else if let Some(p) = only_tells(&items) {
            self.tap(p);
        } else if let Some(p) = find_label(&items, "return", true).filter(|_| !self.screen.starts_with("MapScene ")) {
            self.tap(p);
        } else if !self.screen.starts_with("MapScene ") {
            die("tour: a page that I do not know");
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::script;

    #[test]
    fn each_thing_takes_one_request_and_the_plan_comes_with_it() {
        let (mut s, asked) = script("", &[
            "stop c1 no 5 61,41 | chest at 61,41\nstop s2 yes 9 62,48>74:16,31 15,35 | quest \"Hammer Time\" begun at 15,35 in 39x53\nleft c9 locked chest at 1,1: 0 keys\n",
            "> Potion x1 obtained.\nstop s2 yes 4 62,48>74:16,31 15,35 | quest \"Hammer Time\" begun at 15,35 in 39x53\n",
            "> Oh dear, my hammer.\nleft e2 quest \"Hammer Time\" at 15,35: not found yet what it asks for\n",
            "left e2 quest \"Hammer Time\" at 15,35: not found yet what it asks for\n",
            "left e2 quest \"Hammer Time\" at 15,35: not found yet what it asks for\n",
        ]);
        s.tour(false, false);
        assert_eq!(*asked.borrow(), ["visit ask ask;tour", "visit no no 61,41;tour c1", "visit no yes 62,48>74:16,31 15,35;tour c1 s2", "tour", "tour"]);
    }

    #[test]
    fn what_opens_a_page_or_stays_comes_again_once() {
        let chest = "stop c1 no 5 61,41 | chest at 61,41\n";
        let (mut s, asked) = script("", &[
            chest,
            "!no map to walk on is open\nShopScene 900 1600\n0 90 270 return\n",
            "ShopScene 900 1600\n0 90 270 return\n",
            "MapScene 900 1600\n0 98 1510 menu\nmap 9x9 at 1,1\n",
            "nothing\n",
            chest,
            "nothing\n",
            chest,
        ]);
        s.tour(true, false);
        let asked = asked.borrow();
        assert_eq!(asked[1..4], ["visit no no 61,41;tour keys c1", "d 300 5000", "m;t 90 270;d 250 6000 1500"]);
        assert_eq!(asked[4..], ["visit no no;tour keys c1", "tour keys", "visit no no 61,41;tour keys c1", "tour keys"]);
    }

    #[test]
    fn the_plan_is_numbered_and_names_its_doors() {
        let plan = |reply| shown(&read(reply).plan.unwrap());
        assert_eq!(plan("stop c1 no 5 6,4 | chest at 6,4\nstop c2 no 9 6,2>7:1,1 3,3 | chest at 3,3 in 9x9\nleft c3 locked chest at 1,1: 0 keys\n"), ["1 chest at 6,4 (5 s)", "2 door 6,2, chest at 3,3 in 9x9 (9 s)", "left: locked chest at 1,1: 0 keys"]);
        assert_eq!(plan("nothing\n"), ["nothing left"]);
    }

    #[test]
    fn what_stays_is_not_counted_as_taken() {
        let mut tries = Tries::default();
        ["c1", "c2", "c3"].iter().for_each(|id| tries.count(id));
        let left = read("left c2 chest at 1,1: no way there now\nleft c9 locked chest at 2,2: 0 keys\n").plan.unwrap().1;
        assert_eq!(tries.taken(&left), 2);
        assert_eq!(left[0].why, "chest at 1,1: no way there now");
    }

    #[test]
    fn a_fight_on_the_way_is_fought_and_the_walk_goes_on() {
        let result = "EncountBattleScene 900 1600\n0 450 200 battle_result\n";
        let map = "MapScene 900 1600\n0 98 1510 menu\nmap 9x9 at 1,1\n";
        let (mut s, asked) = script("", &[
            "stop c1 no 5 61,41 | chest at 61,41\n",
            "> A noise!\n!no map to walk on is open\nEncountBattleScene 900 1600\n0 450 200 battle_result\n",
            result,
            map,
            map,
            "stop c1 no 2 61,41 | chest at 61,41\n",
            "> Potion obtained.\nnothing\n",
            "nothing\n",
            "nothing\n",
        ]);
        s.tour(false, false);
        let asked = asked.borrow();
        assert!(asked[3].contains("t 450 1280"), "the result is tapped on: {asked:?}");
        assert_eq!(asked[5..], ["visit no no;tour", "visit no no 61,41;tour c1", "tour", "tour"], "no try was used up");
    }

    #[test]
    fn a_page_that_only_tells_something_is_closed() {
        let map = "MapScene 900 1600\n0 98 1510 menu\nmap 9x9 at 1,1\n";
        for (page, closes) in [
            ("StoryScene 900 1600\n0 450 1200 »Farewell.\n", "talk;d 100 2000"),
            ("PictureTutoScene 900 1600\n0 450 1400 [tuto_close_btn]\n", "m;t 450 1400;d 250 6000 1500"),
            ("QuestReportResultScene 900 1600\n0 450 90 Hammer Time\n1 450 1400 ok\n", "talk;d 100 2000"),
            ("RecipeGetScene 900 1600\n0 450 90 Deshell\n1 450 1400 ok\n", "m;t 450 1400;d 250 6000 1500"),
        ] {
            let error: &str = format!("!no map to walk on is open\n{page}").leak();
            let (mut s, asked) = script("", &["stop e1 yes 5 6,4 | quest \"Hammer Time\" done at 6,4\n", error, page, map, "nothing\n", "nothing\n", "nothing\n"]);
            s.tour(false, false);
            assert_eq!(asked.borrow()[2..5], ["d 300 5000", closes, "visit no no;tour e1"]);
        }
    }

    #[test]
    fn a_reply_is_read_with_the_screen_behind_an_error() {
        let r = read("> one\n!asks\nMapScene 900 1600\n0 1 2 Yes\n");
        assert_eq!((r.error.as_deref(), &r.said[..], r.plan, r.screen.as_str()), (Some("asks"), &["one".to_string()][..], None, "MapScene 900 1600\n0 1 2 Yes\n"));
        assert_eq!(read("nothing\n").plan, Some((Vec::new(), Vec::new())));
    }

    #[test]
    fn the_line_of_a_thing_says_what_it_gave() {
        let said = |l: &[&str]| gained(&l.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(said(&["It appears to be locked.", "Deshell obtained."]), "Deshell obtained.");
        assert_eq!(said(&["Oh dear,<br>my hammer. "]), "Oh dear, my hammer.");
        assert_eq!(said(&[]), "nothing happened");
        assert_eq!(doors("62,48>74:1,1 35,40>81:2,2 1,2"), "door 62,48, door 35,40, ");
    }
}
