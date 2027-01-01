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
    /// What was said before the first step: it belongs to what was done before.
    before: Vec<String>,
    /// What is left to take, in the order of the plan, and what stays and why. None: something else
    /// than the map is open.
    pub plan: Option<(Vec<Stop>, Vec<Left>)>,
    /// The thing was reached and said nothing.
    there: bool,
    /// What `tour` was told to leave out and is still there.
    still: Vec<String>,
    pub screen: String,
}

impl Reply {
    /// Whether the place still has this thing.
    fn has(&self, id: &str) -> bool {
        self.still.iter().any(|s| s == id) || self.plan.iter().any(|(stops, left)| stops.iter().any(|s| s.id == id) || left.iter().any(|l| l.id == id))
    }
}

pub fn read(reply: &str) -> Reply {
    let mut r = Reply::default();
    let mut lines = reply.lines();
    while let Some(line) = lines.next() {
        if let Some(e) = line.strip_prefix('!') {
            r.error = Some(e.into());
        } else if let Some(said) = line.strip_prefix(">> ") {
            r.before.push(said.into());
        } else if let Some(said) = line.strip_prefix("> ") {
            r.said.push(said.into());
        } else if let Some(stop) = line.strip_prefix("stop ").and_then(stop) {
            r.plan.get_or_insert_default().0.push(stop);
        } else if let Some(left) = line.strip_prefix("left ").and_then(|l| l.split_once(' ')) {
            r.plan.get_or_insert_default().1.push(Left { id: left.0.into(), why: left.1.into() });
        } else if let Some(id) = line.strip_prefix("still ") {
            r.plan.get_or_insert_default();
            r.still.push(id.into());
        } else if line == "there" {
            r.there = true;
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
    let all: Vec<String> = said.iter().filter(|l| ["obtain", "got: ", "reward: ", "quest: "].iter().any(|w| l.to_lowercase().contains(w))).map(|l| short(l)).collect();
    (!all.is_empty()).then(|| all.join(" / "))
}

/// What a page with "ok" says about the thing that it shows. A page of help gives nothing.
fn got(page: &Items) -> Option<String> {
    let words: Vec<&str> = page.iter().map(|i| i.3.as_str()).filter(|l| *l != "ok" && !l.starts_with(['?', '[', '~'])).take(4).collect();
    (!words.is_empty() && !page.iter().any(|i| i.3 == "[tuto_close_btn]")).then(|| format!("got: {}", words.join(", ")))
}

/// `tour plan` as it is printed.
fn shown((stops, left): &(Vec<Stop>, Vec<Left>)) -> Vec<String> {
    let mut all: Vec<String> = stops.iter().enumerate().map(|(n, s)| format!("{} {}{} ({} s)", n + 1, doors(&s.way), s.what, s.seconds)).collect();
    all.extend(left.iter().map(|l| format!("left: {}", l.why)));
    if all.is_empty() { vec!["nothing left".into()] } else { all }
}

/// The doors of a way as they are read: "door 62,48, door 35,40, ".
fn doors(way: &str) -> String {
    let one = |leg: &str| {
        let at = leg.split_once('>')?.0;
        Some(at.strip_suffix('?').map_or(format!("door {at}, "), |at| format!("talk at {at}, ")))
    };
    way.split(' ').filter_map(one).collect()
}

/// How often each thing was tried. One that is still there after a try comes again at the end, once.
#[derive(Default)]
pub struct Tries { of: HashMap<String, u32>, vain: HashMap<String, u32>, again: bool }

impl Tries {
    pub fn count(&mut self, id: &str) {
        *self.of.entry(id.into()).or_insert(0) += 1;
    }
    /// Something came between.
    pub fn undo(&mut self, id: &str) {
        self.of.entry(id.into()).and_modify(|n| *n -= 1);
    }
    /// Whether a walk that came to nothing is no try: something can break it off, like a fight that begins. Three
    /// times for each thing.
    fn vain(&mut self, id: &str) -> bool {
        let n = self.vain.entry(id.into()).or_insert(0);
        *n += 1;
        *n <= 3
    }
    /// How many of the things that were tried do not stay. A talk that opened a way ("o.."), a boss, a scene of the
    /// story ("m..") and the goal are none.
    fn taken(&self, left: &[Left]) -> usize {
        self.of.keys().filter(|id| !id.starts_with(['o', 'b', 'm', 'g']) && !left.iter().any(|l| l.id == **id)).count()
    }
    /// The words of `tour` that leave out what was tried.
    pub fn skip(&self) -> String {
        let mut ids: Vec<&String> = self.of.iter().filter(|(_, n)| **n > u32::from(self.again)).map(|t| t.0).collect();
        ids.sort();
        ids.iter().map(|id| format!(" {id}")).collect()
    }
}

/// The line about a thing after the walk to it, from what was said. `off`: the walk was broken off, then only what
/// somebody gave counts.
fn line(said: &[String], off: bool) -> Option<String> {
    gives(said).or(said.first().filter(|_| !off).map(|l| short(l)))
}

const STILL: &str = "still there after several tries";
/// The words for the agent that ask for what comes after all the rest, in this order: after the bosses comes the goal.
const LAST: [&str; 2] = [" story", " boss"];

/// Whether a map of places is open.
pub fn places(screen: &str) -> bool {
    ["AreaScene ", "LandScene ", "WorldScene "].iter().any(|s| screen.starts_with(s))
}

impl Session {
    /// `flags`: words for the `tour` of the agent, each after a space.
    pub fn tour(&mut self, flags: &str, only_plan: bool) {
        if only_plan {
            self.settle_pending();
            let r = read(&self.dev.agent(&format!("tour{flags}")));
            let Some(mut plan) = r.plan else { die(&format!("tour: {}", r.error.unwrap_or("no reply from agent".into()))) };
            plan.0.iter_mut().for_each(|s| s.what = self.named(&s.id, &s.what));
            plan.1.iter_mut().for_each(|l| l.why = self.named(&l.id, &l.why));
            shown(&plan).into_iter().for_each(say);
            return;
        }
        self.flush();
        let (start, mut tries, mut others) = (Instant::now(), Tries::default(), 0);
        // Where the walk goes, and the thing before when it said nothing: whether its try was taken back, and
        // whether it was reached.
        let (mut now, mut silent): (Option<Stop>, Option<(Stop, bool, bool)>) = (None, None);
        // What was tried, by its id, and what stays when the player leaves by the goal.
        let (mut names, mut stays): (HashMap<String, String>, Vec<Left>) = (HashMap::new(), Vec::new());
        // The bosses and then the goal, or the story, come after a round without them.
        let mut later: Vec<&str> = LAST.into_iter().filter(|w| flags.contains(w)).collect();
        let mut flags = later.iter().fold(flags.to_string(), |f, w| f.replace(w, ""));
        // What is open now may be a talk. A question in it was not raised by `tour`: it stays open.
        let mut reply = read(&self.dev.agent(&format!("visit ask ask;tour{flags}")));
        self.ran = true;
        let last = loop {
            let stop = now.take();
            let mut fought = false;
            // A page of the last thing opened before the first step.
            let late = stop.is_some() && reply.error.as_ref().is_some_and(|e| e.ends_with("nothing was done"));
            // The goal has asked whether to leave, or it leads away at once.
            let asks = |said: &[String]| said.last().is_some_and(|l| l.to_lowercase().replace("<br>", " ").contains("return to the map"));
            let over = asks(&reply.said) || results(&reply.screen) && !fight_over(&reply.screen);
            if over && stop.as_ref().is_some_and(|s| s.id.starts_with('g')) {
                gives(&reply.before).iter().for_each(|g| say(format!("  also {g}")));
                gives(&reply.said).into_iter().for_each(say);
                self.accept(reply.screen);
                self.leave();
                say(format!("tour: {} taken, {} s, the exploration is over", tries.taken(&stays), start.elapsed().as_secs()));
                return;
            }
            let story = tries.of.keys().any(|id| id.starts_with('m'));
            let spoke = !reply.said.is_empty();
            let mut elsewhere = story && places(&reply.screen);
            if elsewhere {
                self.accept(reply.screen.clone());
            } else if reply.plan.is_some() {
                others = 0;
            } else {
                fought = self.clear(&mut reply, &mut others, !tries.of.is_empty(), story);
                elsewhere = story && places(&self.screen);
            }
            if late {
                let said = std::mem::take(&mut reply.said);
                reply.before.extend(said);
            }
            gives(&reply.before).iter().for_each(|g| say(format!("  also {g}")));
            if let Some(stop) = stop {
                // A fight on the way is no try, nor is a page that opened before it. But when a boss has asked, or a
                // scene of the story spoke, the fight was with it.
                let asked = stop.id.starts_with('b') && reply.said.iter().any(|l| l.ends_with('?')) || stop.id.starts_with('m') && fought && spoke;
                let off = fought && !asked || late;
                if off {
                    tries.undo(&stop.id);
                }
                match line(&reply.said, off || asked) {
                    Some(line) => say(format!("{}: {line}", stop.what)),
                    None => silent = Some((stop, off, reply.there || asked)),
                }
            } else {
                gives(&reply.said).into_iter().for_each(say); // after a fight or a page
            }
            // Only a plan tells whether a thing that said nothing is still there.
            if let Some((thing, off, there)) = silent.take_if(|_| reply.plan.is_some()) {
                if !reply.has(&thing.id) {
                    say(format!("{}: {}", thing.what, match &thing.id[..1] { "b" => "beaten", "m" => "seen", _ => "taken" }));
                } else if !off && !there && tries.vain(&thing.id) {
                    tries.undo(&thing.id);
                    reply.plan = None; // it was made without this thing
                } else if !off {
                    say(format!("{}: nothing happened", thing.what));
                }
            }
            if elsewhere {
                say(format!("tour: {} taken, {} s, the story goes on elsewhere", tries.taken(&stays), start.elapsed().as_secs()));
                stays.iter().for_each(|l| say(format!("left: {}", self.named(&l.id, &l.why))));
                return;
            }
            let next = match reply.plan.take() {
                None => "visit no no;".to_string(),
                Some((stops, left)) => match stops.into_iter().next() {
                    // Nothing can be taken behind the goal: what is still there gets its second try before it.
                    Some(stop) if stop.id.starts_with('g') && !tries.again && !reply.still.is_empty() => {
                        tries.again = true;
                        String::new()
                    }
                    Some(stop) => {
                        tries.count(&stop.id);
                        let there = match &stop.id[..1] {
                            "g" => "ask",
                            _ if stop.yes => "yes",
                            _ => "no",
                        };
                        let go = format!("visit no {there} {};", stop.way);
                        // A walk that a fight broke off begins again without these lines.
                        let new = names.insert(stop.id.clone(), stop.what.clone()).is_none();
                        if new && stop.id.starts_with(['b', 'm', 'g']) {
                            say(format!("next: {}", self.named(&stop.id, &stop.what)));
                        }
                        if stop.id.starts_with(['g', 'm']) {
                            let still = reply.still.iter().filter_map(|id| Some(Left { id: id.clone(), why: format!("{}: {STILL}", names.get(id)?) }));
                            stays = left.into_iter().chain(still).collect();
                            stays.iter().filter(|_| new && stop.id.starts_with('g')).for_each(|l| say(format!("left: {}", l.why)));
                        }
                        now = Some(stop);
                        go
                    }
                    None if (tries.again || tries.of.is_empty()) && !later.is_empty() => {
                        flags += later.remove(0);
                        String::new()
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
        left.extend(still.into_iter().map(|s| Left { why: format!("{}: {STILL}", s.what), id: s.id }));
        let taken = tries.taken(&left);
        say(format!("tour: {taken} taken, {} s{}", start.elapsed().as_secs(), if left.is_empty() { ", nothing left" } else { "" }));
        left.iter().for_each(|l| say(format!("left: {}", self.named(&l.id, &l.why))));
        self.live = false;
    }

    /// The line about a boss with its name and HP: "boss at 3,4" becomes "boss Cerberus 45,000 HP at 3,4". FFBE ReVision
    /// keeps them on its server, but those of Exvius Offline are most often the same.
    fn named(&self, id: &str, line: &str) -> String {
        let Some(fight) = id.strip_prefix('b') else { return line.into() };
        let (request, other) = (format!("i fight {fight}"), self.dev.other());
        let of = if other.is_some() { " in Exvius Offline," } else { "" };
        let r = other.map_or_else(|| self.dev.lookup(&request), |o| o.lookup(&request));
        match r.lines().next().filter(|l| l.ends_with(" HP")) {
            Some(who) => line.replacen("boss", &format!("boss {who}{of}"), 1),
            None => line.into(),
        }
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

    /// `hear`: read the open talk to its end, or up to a question, and print its lines.
    pub fn hear(&mut self) {
        self.flush();
        let reply = self.read_on("hear;d 100 2000");
        reply.said.iter().for_each(|l| say(format!("» {}", l.replace("<br>", " "))));
    }

    /// Something else than the map is open: fight, or close a page. Before `tour` has `begun` only one that just
    /// tells something (a report, a page with nothing but an "ok", help). What a page says is added to the reply.
    /// `times`: how often that was so without a plan between; `story`: a scene of the story has begun. Whether it was a fight.
    fn clear(&mut self, reply: &mut Reply, times: &mut u32, begun: bool, story: bool) -> bool {
        self.live = false;
        self.keep(&reply.screen);
        match reply.error.as_deref() {
            Some("asks") => die("tour: this needs a decision"),
            Some(e) if !e.starts_with("no map to walk on") => self.accept(format!("!{e}\n{}", reply.screen)),
            _ => self.wait(), // it may still open
        }
        if story && places(&self.screen) {
            return false; // it led out of the place
        }
        // A page that tells what the last thing gave can still be open.
        let items = parse_screen(&self.screen);
        let tells = self.screen.starts_with("QuestReport") || only_tells(&items).is_some();
        // A battle that is on already may belong to another quest than the one of a map.
        if !begun && !tells && !self.screen.starts_with("MapScene ") && !self.screen.starts_with("EncountBattle") {
            die("tour: no map to walk on is open");
        }
        *times += 1;
        if *times > 30 {
            die("tour: the map does not come back");
        }
        if results(&self.screen) || self.fights() {
            self.fight();
            if !self.screen.starts_with("MapScene ") && !(story && places(&self.screen)) {
                die("tour: the fight did not lead back to the map");
            }
            return true;
        }
        // A story of its own can have pauses between its words.
        if self.screen.starts_with("QuestReport") || talks(&items) {
            reply.said.extend(self.read_on("talk;d 100 2000").said);
        } else if let Some(p) = only_tells(&items) {
            reply.said.extend(got(&items));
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
    use crate::fake::{script, SAID};

    /// The lines that `tour` has printed in this test, but the last ones, with the time.
    fn said() -> Vec<String> {
        SAID.take().into_iter().take_while(|l| !l.starts_with("tour: ")).collect()
    }

    #[test]
    fn each_thing_takes_one_request_and_the_plan_comes_with_it() {
        let (mut s, asked) = script("", &[
            "stop c1 no 5 61,41 | chest at 61,41\nstop s2 yes 9 62,48>74:16,31 15,35 | quest \"Hammer Time\" begun at 15,35 in 39x53\nleft c9 locked chest at 1,1: 0 keys\n",
            "> Potion x1 obtained.\nstop s2 yes 4 62,48>74:16,31 15,35 | quest \"Hammer Time\" begun at 15,35 in 39x53\n",
            "> Oh dear, my hammer.\nleft e2 quest \"Hammer Time\" at 15,35: not found yet what it asks for\n",
            "left e2 quest \"Hammer Time\" at 15,35: not found yet what it asks for\n",
            "left e2 quest \"Hammer Time\" at 15,35: not found yet what it asks for\n",
        ]);
        s.tour("", false);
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
        s.tour(" keys", false);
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
        ["c1", "c2", "c3", "o1:1,1"].iter().for_each(|id| tries.count(id));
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
        s.tour("", false);
        let asked = asked.borrow();
        assert!(asked[3].contains("past EncountBattleScene 450 1280"), "the result is tapped on: {asked:?}");
        assert_eq!(said(), ["chest at 61,41: Potion obtained."], "only after the fight");
        assert_eq!(asked[5..], ["visit no no;tour", "visit no no 61,41;tour c1", "tour", "tour"], "no try was used up");
    }

    #[test]
    fn the_story_comes_last_and_can_lead_elsewhere() {
        const AREA: &str = "AreaScene 900 1600\n0 90 90 return\n1 450 400 Windy Heights (East)\n";
        const SCENE: &str = "stop m10051002 yes 9 0,36>2:3,3 28,45 | the next scene of the story at 28,45 in 49x77\nleft c9 locked chest at 1,1: 0 keys\n";
        let next = "next: the next scene of the story at 28,45 in 49x77";
        let (mut s, asked) = script("", &[
            "left c9 locked chest at 1,1: 0 keys\nleft m10051002 the next scene of the story at 28,45 in 49x77: tour story goes there\n",
            SCENE,
            "> reward: Potion\n!no map to walk on is open\nAreaScene 900 1600\n0 90 90 return\n",
        ]);
        s.tour(" story", false);
        let all = SAID.take();
        assert_eq!(all[..2], [next, "the next scene of the story at 28,45 in 49x77: reward: Potion"]);
        assert!(all[2].starts_with("tour: 0 taken, ") && all[2].ends_with(", the story goes on elsewhere") && all[3..] == ["left: locked chest at 1,1: 0 keys"], "{all:?}");
        assert_eq!(asked.borrow()[..3], ["visit ask ask;tour", "tour story", "visit no yes 0,36>2:3,3 28,45;tour story m10051002"]);
        // A fight of the story ends on the map of places.
        const WON: &str = "ResultSummaryScene 900 1600\n0 450 90 Results\n1 450 1400 Next\n";
        let after = std::cell::Cell::new(0);
        let (mut s, _) = crate::fake::game("", move |cmd| match (cmd, after.get()) {
            (c, _) if c.starts_with("visit ask") => "nothing\n".into(),
            ("tour story", _) => SCENE.into(),
            (c, 0) if c.starts_with("visit no yes") => format!("!no map to walk on is open\n{WON}"),
            (c, n) => {
                after.set(n + u32::from(c.contains(" 450 1400"))); // on from the results
                match (c.contains("tour"), after.get()) {
                    (true, _) => format!("!no map to walk on is open\n{AREA}"),
                    (false, 0) => WON.into(),
                    _ => AREA.into(),
                }
            }
        });
        s.tour(" story", false);
        let all = SAID.take();
        assert!(all[0] == next && all[1].ends_with(", the story goes on elsewhere"), "{all:?}");
        // The map of places can open late.
        let (mut s, asked) = script("", &["nothing\n", SCENE, "> Hello.\n!no map to walk on is open\nMapScene 900 1600\n", AREA]);
        s.tour(" story", false);
        let all = SAID.take();
        assert!(all[1].ends_with(": Hello.") && all[2].ends_with(", the story goes on elsewhere"), "{all:?}");
        assert_eq!(asked.borrow().len(), 4, "nothing is tapped: {asked:?}");
        // Or it is only a talk.
        let (mut s, _) = script("", &["nothing\n", SCENE, "> Hello.\nnothing\n", "nothing\n", "nothing\n"]);
        s.tour(" story", false);
        assert_eq!(said(), [next, "the next scene of the story at 28,45 in 49x77: Hello."]);
        // Its own fight is a try: one that stays is not fought without end.
        let (fight, map) = ("EncountBattleScene 900 1600\n0 450 200 battle_result\n", "MapScene 900 1600\n0 98 1510 menu\nmap 9x9 at 1,1\n");
        let (met, visits) = (std::cell::Cell::new(false), std::rc::Rc::new(std::cell::Cell::new(0)));
        let counted = visits.clone();
        let (mut s, _) = crate::fake::game("", move |cmd| {
            if cmd.starts_with("visit no yes") {
                visits.set(visits.get() + 1);
                met.set(true);
                return format!("> Halt!\n!no map to walk on is open\n{fight}");
            }
            if cmd.starts_with("visit ask") {
                return "nothing\n".into();
            }
            match (met.replace(false), cmd.contains("tour")) {
                (true, _) => fight.into(),
                // Left out once it was tried.
                (_, true) => if cmd.contains(" m10051002") { "still m10051002\n".into() } else { SCENE.into() },
                _ => map.into(),
            }
        });
        s.tour(" story", false);
        let nothing = "the next scene of the story at 28,45 in 49x77: nothing happened".to_string();
        assert_eq!((said(), counted.get()), (vec![next.to_string(), nothing.clone(), nothing], 2), "and once more at the end");
        // The bosses, and with them the goal, come after it, in whatever order the words stand.
        let (mut s, asked) = script("", &["nothing\n"; 4]);
        s.tour(" boss story", false);
        assert_eq!(asked.borrow()[..3], ["visit ask ask;tour", "tour story", "tour story boss"]);
    }

    #[test]
    fn the_boss_comes_after_the_rest_and_then_the_goal() {
        let (fight, map) = ("EncountBattleScene 900 1600\n0 450 200 battle_result\n", "MapScene 900 1600\n0 98 1510 menu\nmap 9x9 at 1,1\n");
        let boss = "stop b1110804 yes 3 6,4 | boss at 6,4\nleft c2 locked chest at 1,1: 0 keys\n";
        let goal = "stop g1:8,8 no 5 8,8 | goal at 8,8\nleft c2 locked chest at 1,1: 0 keys\n";
        let asks = "MapScene 900 1600\n0 450 1200 »Abandon exploration and return to the map?\n1 300 1400 Yes\n2 600 1400 No\n";
        let (mut s, asked) = script("", &[
            "stop c1 no 5 6,1 | chest at 6,1\nleft b1110804 boss at 6,4: tour boss fights it\n",
            "> Potion obtained.\nleft b1110804 boss at 6,4: tour boss fights it\n",
            "left b1110804 boss at 6,4: tour boss fights it\n",
            boss,
            "Cerberus 45,000 HP\n",
            format!("> You sense enemies ahead. Press onward?\n!no map to walk on is open\n{fight}").leak(),
            fight,
            map,
            map,
            goal,
            format!("!asks\n> Abandon exploration and return to the map?\n{asks}").leak(),
            "DungeonScene 900 1600\n0 450 500 ★3/3 Earth Shrine - Exit energy 5 battles 3 difficulty 10\n1 90 270 return\n",
        ]);
        s.tour(" boss", false);
        assert_eq!(SAID.take().iter().map(|l| l.split(" taken, ").next().unwrap().to_string()).collect::<Vec<_>>(), [
            "chest at 6,1: Potion obtained.",
            "next: boss Cerberus 45,000 HP at 6,4",
            "boss at 6,4: beaten",
            "next: goal at 8,8",
            "left: locked chest at 1,1: 0 keys",
            "tour: 1",
        ]);
        let asked = asked.borrow();
        assert_eq!(asked[..6], ["visit ask ask;tour", "visit no no 6,1;tour c1", "tour", "tour boss", "lookup: i fight 1110804", "visit no yes 6,4;tour boss"]);
        assert_eq!(asked[9..11], ["visit no no;tour boss", "visit no ask 8,8;tour boss"]);
        assert!(asked[11].contains("t 300 1400"), "yes, back to the map: {asked:?}");
    }

    #[test]
    fn what_stays_is_told_before_the_goal() {
        let (one, two) = ("stop c1 no 5 6,1 | chest at 6,1\n", "stop g1:8,8 no 5 8,8 | goal at 8,8\n");
        let still: &str = format!("still c1\n{two}").leak();
        let end = "DungeonScene 900 1600\n0 450 500 ★3/3 Earth Shrine - Exit energy 5 battles 3 difficulty 10\n1 90 270 return\n";
        let page = "EquipItemDetailScene 900 1600\n0 450 90 Murasame\n1 450 1400 ok\n";
        let (mut s, asked) = script("", &[
            "nothing\n", // a round without the boss was made before
            one,
            format!("there\n{still}").leak(),
            one,
            format!("there\n{still}").leak(),
            format!("!no map to walk on is open\n{page}").leak(), // on the way to the goal
            page,
            "MapScene 900 1600\nmap 9x9 at 1,1\n",
            still,
            format!(">> got: Elixir\n> The end.\n!no map to walk on is open\n{end}").replace("DungeonScene", "MissionResultScene").leak(),
            end,
        ]);
        s.tour(" boss", false);
        let said = SAID.take();
        assert_eq!(said[said.len() - 4..].iter().map(|l| l.split(" taken, ").next().unwrap()).collect::<Vec<_>>(), ["left: chest at 6,1: still there after several tries", "goal at 8,8: got: Murasame", "  also got: Elixir", "tour: 0"]);
        assert_eq!(said.iter().filter(|l| l.starts_with("next:")).count(), 1, "once, though the walk began twice");
        let asked = asked.borrow();
        assert_eq!(asked[2..6], ["visit no no 6,1;tour boss c1", "tour boss", "visit no no 6,1;tour boss c1", "visit no ask 8,8;tour boss c1"], "its second try comes before the goal");
        assert!(asked.iter().all(|a| !a.contains("keys")), "{asked:?}");
    }

    #[test]
    fn a_walk_to_the_boss_that_fails_is_told() {
        let boss = "stop b7 yes 3 6,4 | boss at 6,4\n";
        let (mut s, _) = script("", &["nothing\n", boss, "!no match\n", "> stuck at 5,4\nstill b7\n", boss, "> stuck at 5,4\nstill b7\n", "nothing\n"]);
        s.tour(" boss", false);
        assert_eq!(said()[..2], ["next: boss at 6,4", "boss at 6,4: stuck at 5,4"]);
    }

    #[test]
    fn a_boss_that_nobody_knows_has_no_name() {
        let (s, _) = script("", &["!no match\n"]);
        assert_eq!(s.named("b7", "boss at 6,4: tour boss fights it"), "boss at 6,4: tour boss fights it");
        assert_eq!(s.named("c7", "chest at 6,4"), "chest at 6,4");
        // FFBE ReVision keeps its battles on its server.
        let mut s = s;
        s.dev = crate::fake::beside(|_| panic!("it does not know"), crate::fake::game("", |_| "Cerberus 45,000 HP\n".into()).0.dev);
        assert_eq!(s.named("b7", "boss at 6,4: tour boss fights it"), "boss Cerberus 45,000 HP in Exvius Offline, at 6,4: tour boss fights it");
    }

    #[test]
    fn a_page_that_only_tells_something_is_closed() {
        let map = "MapScene 900 1600\n0 98 1510 menu\nmap 9x9 at 1,1\n";
        for (page, closes) in [
            ("StoryScene 900 1600\n0 450 1200 »Farewell.\n", "talk;d 100 2000"),
            ("PictureTutoScene 900 1600\n0 450 1400 [tuto_close_btn]\n", "m;t 450 1400;d 250 6000 1500"),
            ("EquipItemDetailScene 900 1600\n0 450 90 Murasame\n1 450 1400 ok\n", "m;t 450 1400;d 250 6000 1500"),
            ("QuestReportDetailScene 900 1600\n0 450 90 In Search of Kupo Nuts\n1 450 1400 close\n", "talk;d 100 2000"),
            ("QuestReportResultScene 900 1600\n0 450 90 Hammer Time\n1 450 1400 ok\n", "talk;d 100 2000"),
            ("RecipeGetScene 900 1600\n0 450 90 Deshell\n1 450 1400 ok\n", "m;t 450 1400;d 250 6000 1500"),
        ] {
            let error: &str = format!("!no map to walk on is open\n{page}").leak();
            let (mut s, asked) = script("", &["stop e1 yes 5 6,4 | quest \"Hammer Time\" done at 6,4\n", error, page, map, "nothing\n", "nothing\n", "nothing\n"]);
            s.tour("", false);
            assert_eq!(asked.borrow()[2..5], ["d 300 5000", closes, "visit no no;tour e1"]);
        }
    }

    #[test]
    fn a_page_that_is_open_already_is_closed_first() {
        let page = "EquipItemDetailScene 900 1600\n0 450 90 Murasame\n1 450 1400 ok\n";
        let map = "MapScene 900 1600\n0 98 1510 menu\nmap 9x9 at 1,1\n";
        let error: &str = format!("!no map to walk on is open: nothing was done\n{page}").leak();
        let (mut s, asked) = script("", &[error, page, map, "nothing\n", "nothing\n"]);
        s.tour("", false);
        assert_eq!(asked.borrow()[2..4], ["m;t 450 1400;d 250 6000 1500", "visit no no;tour"]);
    }

    #[test]
    fn a_walk_that_comes_to_nothing_is_no_try() {
        let (one, two) = ("stop c1 no 5 61,41 | chest at 61,41\n", "stop c2 no 5 3,3 | chest at 3,3\n");
        let off: &str = format!("still c1\n{two}").leak();
        let (mut s, asked) = script("", &[one, off, one, "> Potion obtained.\nstop c2 no 5 3,3 | chest at 3,3\n", "nothing\n", "nothing\n", "nothing\n"]);
        s.tour("", false);
        assert_eq!(asked.borrow()[1..], ["visit no no 61,41;tour c1", "visit no no;tour", "visit no no 61,41;tour c1", "visit no no 3,3;tour c1 c2", "tour", "tour"]);
        assert_eq!(said(), ["chest at 61,41: Potion obtained.", "chest at 3,3: taken"]);
        // Taken just before the fight.
        let fight = "EncountBattleScene 900 1600\n0 450 200 battle_result\n";
        let error: &str = format!("!no map to walk on is open\n{fight}").leak();
        let (mut s, asked) = script("", &[one, error, fight, "MapScene 900 1600\nmap 9x9 at 1,1\n", "MapScene 900 1600\nmap 9x9 at 1,1\n", "nothing\n", "nothing\n", "nothing\n"]);
        s.tour("", false);
        assert_eq!(asked.borrow()[5..], ["visit no no;tour", "tour", "tour"]);
        assert_eq!(said(), ["chest at 61,41: taken"], "known after the fight");
        // The plan comes one reply later.
        let (page, map) = ("MapScene 900 1600\n0 98 1510 menu\nmap 9x9 at 1,1\n", "stop c1 no 5 61,41 | chest at 61,41\n");
        let error: &str = format!("!no map to walk on is open\n{page}").leak();
        let (mut s, asked) = script("", &[one, error, page, map, "nothing\n", "nothing\n", "nothing\n", "nothing\n"]);
        s.tour("", false);
        assert_eq!(asked.borrow()[1..6], ["visit no no 61,41;tour c1", "d 300 5000", "visit no no;tour c1", "visit no no;tour", "tour"]);
        assert_eq!(said(), [""; 0]);
        // One that never opens: three walks more, and one at the end.
        let (walk, plan, still) = ("visit no no 61,41;tour c1", "visit no no;tour", "still c1\n");
        let (mut s, asked) = script("", &[one, still, one, still, one, still, one, still, one, still, one]);
        s.tour("", false);
        assert_eq!(asked.borrow()[1..], [walk, plan, walk, plan, walk, plan, walk, "tour", walk, "tour"]);
        assert_eq!(said(), ["chest at 61,41: nothing happened"; 2]);
        // One that was reached each time: a second try at the end is enough.
        let there = "there\nstill c1\n";
        let (mut s, asked) = script("", &[one, there, one, there, one]);
        s.tour(" 3,3", false);
        assert_eq!(asked.borrow()[1..], ["visit no no 61,41;tour 3,3 c1", "tour 3,3", "visit no no 61,41;tour 3,3 c1", "tour 3,3"]);
        assert_eq!(said(), ["chest at 61,41: nothing happened"; 2]);
    }

    #[test]
    fn a_page_that_opens_before_the_first_step_is_no_try() {
        let chest = "stop c1 no 5 61,41 | chest at 61,41\n";
        let page = "EquipItemDetailScene 900 1600\n0 450 90 Murasame\n1 450 1400 ok\n";
        let map = "MapScene 900 1600\n0 98 1510 menu\nmap 9x9 at 1,1\n";
        let error: &str = format!("!no map to walk on is open: nothing was done\n{page}").leak();
        let (mut s, asked) = script("", &[chest, error, page, map, chest, "> Potion obtained.\nnothing\n", "nothing\n", "nothing\n"]);
        s.tour("", false);
        assert_eq!(asked.borrow()[4..], ["visit no no;tour", "visit no no 61,41;tour c1", "tour", "tour"]);
    }

    #[test]
    fn a_talk_is_printed_up_to_its_question() {
        let question = "MapScene 900 1600\n0 450 1200 »Will you help me?\n1 300 1400 Yes\n2 600 1400 No\n";
        let (mut s, asked) = script("", &[format!("!asks\n> Oh dear,<br>my hammer.\n> Will you help me?\n{question}").leak()]);
        s.hear();
        assert_eq!((said(), s.screen.as_str()), (vec!["» Oh dear, my hammer.".to_string(), "» Will you help me?".into()], question));
        assert_eq!(*asked.borrow(), ["hear;d 100 2000"], "nothing is tapped here");
    }

    #[test]
    fn a_reply_is_read_with_the_screen_behind_an_error() {
        let r = read("> one\n!asks\nMapScene 900 1600\n0 1 2 Yes\n");
        assert_eq!((r.error.as_deref(), &r.said[..], r.plan, r.screen.as_str()), (Some("asks"), &["one".to_string()][..], None, "MapScene 900 1600\n0 1 2 Yes\n"));
        let r = read(">> got: Potion x3\n> one\nnothing\n");
        assert_eq!((r.before, r.said), (vec!["got: Potion x3".to_string()], vec!["one".to_string()]));
        let r = read("still c1\nstill c2\n");
        assert_eq!(r.plan, Some((Vec::new(), Vec::new())));
        let r = read("still c1\nstop c2 no 5 3,3 | chest at 3,3\nleft c3 chest at 1,1: no way there now\n");
        assert_eq!(["c1", "c2", "c3", "c4"].map(|id| r.has(id)), [true, true, true, false]);
        assert_eq!(read("nothing\n").plan, Some((Vec::new(), Vec::new())));
    }

    #[test]
    fn the_line_of_a_thing_says_what_it_gave() {
        let said = |l: &[&str]| gives(&l.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(said(&["It appears to be locked.", "Deshell obtained."]).as_deref(), Some("Deshell obtained."));
        let hammer = ["Oh dear,<br>my hammer. ".to_string()];
        assert_eq!([line(&hammer, false).as_deref(), line(&hammer, true).as_deref(), line(&[], false).as_deref()], [Some("Oh dear, my hammer."), None, None]);
        assert_eq!(said(&["Hm.", "got: Potion x3"]).as_deref(), Some("got: Potion x3"));
        let page = |s: &str| got(&parse_screen(s));
        assert_eq!(page("EquipItemDetailScene 900 1600\n0 450 90 Murasame\n1 450 300 [equip_1]\n2 450 500 ATK 61\n3 450 1400 ok\n").as_deref(), Some("got: Murasame, ATK 61"));
        assert_eq!(["0 450 200 Tap a door.\n1 450 1400 [tuto_close_btn]", "0 450 1400 ok"].map(|p| page(&format!("PictureTutoScene 900 1600\n{p}\n"))), [None, None]);
        assert_eq!(doors("62,48>74:1,1 35,40>81:2,2 1,2"), "door 62,48, door 35,40, ");
        assert_eq!(doors("62,48?>74:1,1 1,2"), "talk at 62,48, ");
    }
}
