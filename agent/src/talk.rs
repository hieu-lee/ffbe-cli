//! Talks are read inside the agent: each line, answer and skip button gets its tap as soon as it shows,
//! without a round trip for each. `visit` walks to a thing of `tour` and reads what it says.

use crate::{accepts_input, dialog, frames_drawn, frozen, gesture, go, host, map, on_map, snapshot, stay, tile_points, Span, View};
use std::time::{Duration, Instant};

/// What to do at a question that is asked on the way.
#[derive(Clone, Copy, PartialEq)]
enum Answer {
    /// Yes, but never to one about lapis or about leaving the place.
    Yes,
    No,
    /// Leave it open.
    Ask,
    /// Leave it open, also that whether to skip the scene: somebody wants to read all of it.
    Hear,
}

#[derive(Debug, PartialEq)]
enum Next { Tap(f32, f32), Wait, Over, Asks }

/// How a talk ended: nothing is left to tap, or it waits for a decision.
#[derive(Clone, Copy, PartialEq)]
enum End { Over, Asks }

/// When something was seen: in milliseconds, and in frames that the game drew. A busy PC draws few.
type Moment = (u64, u32);

/// Whether so much time has passed for the player and for the game.
fn passed(since: Moment, now: Moment, ms: u64, frames: u32) -> bool {
    now.0 >= since.0 + ms && now.1.wrapping_sub(since.1) >= frames
}

/// A talk that is being read. Times are in milliseconds.
struct Talk {
    answer: Answer,
    /// How long to wait for the first word.
    grace: u64,
    said: Vec<String>,
    /// What was tapped last, when, and how often in vain.
    tapped: (String, Moment, u32),
    /// The words on the screen that have to stand still first, and since when they do.
    asked: (String, Moment),
    /// Since when nothing shows, and since when the scene on the map is silent.
    quiet: Option<u64>,
}

/// A scene on a map that says nothing for so long is over, or it never ends.
const SILENT: u64 = 8000;

impl Talk {
    fn new(answer: Answer, grace: u64) -> Talk {
        Talk { answer, grace, said: Vec::new(), tapped: (String::new(), (0, 0), 0), asked: (String::new(), (0, 0)), quiet: None }
    }

    /// Text shows letter by letter: a longer form of the last one takes its place.
    fn note(&mut self, text: &str) {
        match self.said.last_mut() {
            Some(last) if text.starts_with(last.as_str()) => *last = text.into(),
            Some(last) if last.starts_with(text) => {}
            _ => self.said.push(text.into()),
        }
    }

    /// Whether these words have been on the screen for a moment: more of them may still come.
    fn stands(&mut self, words: &str, now: Moment) -> bool {
        if self.asked.0 != words {
            self.asked = (words.into(), now);
        }
        passed(self.asked.1, now, 150, 9)
    }

    /// Tap something new at once; the same thing again only when the game had time to take the last tap, and
    /// not for ever.
    fn tap(&mut self, what: String, at: (f32, f32), now: Moment, again: u64) -> Next {
        self.quiet = None;
        let same = self.tapped.0 == what;
        if same && !passed(self.tapped.1, now, again, 12) {
            return Next::Wait;
        }
        let vain = if same { self.tapped.2 + 1 } else { 0 };
        if vain > 8 {
            return Next::Asks;
        }
        self.tapped = (what, now, vain);
        Next::Tap(at.0, at.1)
    }

    /// `screen`: a snapshot; `busy`: the game takes no input; `scripted`: a scene of the map runs.
    fn next(&mut self, screen: &str, busy: bool, scripted: bool, now: Moment) -> Next {
        if busy {
            self.quiet = None;
            return Next::Wait;
        }
        let row = |l: &str| {
            let mut v = l.splitn(4, ' ').skip(1);
            Some(((v.next()?.parse::<f32>().ok()?, v.next()?.parse::<f32>().ok()?), v.next()?.to_string()))
        };
        let rows: Vec<((f32, f32), String)> = screen.lines().skip(1).filter_map(row).collect();
        let at = |names: &[&str]| rows.iter().find(|r| names.contains(&r.1.to_lowercase().as_str())).map(|r| r.0);
        let lines: Vec<&str> = rows.iter().filter_map(|r| r.1.strip_prefix('»')).collect();
        let text = lines.join(" ");
        if !text.is_empty() {
            self.note(&text);
        }
        let (yes, no) = (at(&["yes", "continue", "ok", "open"]), at(&["no", "leave", "cancel", "don't open"]));
        if let (Some(yes), Some(no)) = (yes, no) {
            let all = if text.is_empty() { rows.iter().map(|r| r.1.as_str()).collect::<Vec<_>>().join(" ") } else { text };
            // Its answer depends on its words.
            if !self.stands(&all, now) {
                return Next::Wait;
            }
            let asked = all.to_lowercase().replace("<br>", " ");
            let has = |words: &[&str]| words.iter().any(|w| asked.contains(w));
            let agree = match self.answer {
                Answer::Hear => return Next::Asks,
                _ if has(&["skip this", "skip the"]) && !has(&["lapis"]) => true,
                Answer::Ask => return Next::Asks,
                _ if has(&["continue exploring"]) => true,
                Answer::Yes => !has(&["lapis", "area map", "return to the map"]),
                Answer::No => false,
            };
            return self.tap(format!("? {all}"), if agree { yes } else { no }, now, 500);
        }
        if screen.starts_with("QuestReport") {
            let words: Vec<&str> = rows.iter().map(|r| r.1.as_str()).filter(|l| !l.starts_with(['?', '[', '~']) && !["ok", "close", "townmenu", "minimap", "menu"].contains(l)).collect();
            self.note(&format!("{}: {}", if screen.starts_with("QuestReportResult") { "reward" } else { "quest" }, words.join(", ")));
            return at(&["ok", "close"]).map_or(Next::Wait, |p| self.tap(format!("report {}", words.join(" ")), p, now, 500));
        }
        let map = screen.starts_with("MapScene ");
        // A page over the map that only tells something, like a recipe that was won.
        if let Some(p) = at(&["ok"]).filter(|_| (map || ![Answer::Ask, Answer::Hear].contains(&self.answer)) && at(&["return"]).is_none()) {
            if !map {
                let words: Vec<&str> = rows.iter().map(|r| r.1.as_str()).filter(|l| *l != "ok" && !l.starts_with(['?', '[', '~', '»'])).take(4).collect();
                if !words.is_empty() {
                    self.note(&format!("got: {}", words.join(", ")));
                }
            }
            return self.tap("ok".into(), p, now, 500);
        }
        let hears = self.answer == Answer::Hear;
        let skip = at(&["skip"]);
        if let Some(p) = skip.filter(|_| !hears) {
            return self.tap("skip".into(), p, now, 500);
        }
        if let Some(r) = rows.iter().find(|r| r.1.starts_with('»')) {
            // A tap could end a line of which the rest has not been seen.
            if hears && !self.stands(&text, now) {
                self.quiet = None;
                return Next::Wait;
            }
            // The words that stay are those of a talk that closes: a tap would hit the map behind it.
            return self.tap(format!("» {text}"), r.0, now, 400);
        }
        let since = now.0 - *self.quiet.get_or_insert(now.0);
        let limit = match () {
            _ if map && scripted || skip.is_some() => SILENT,
            _ if map && self.said.is_empty() || hears => self.grace,
            _ => 250,
        };
        if since >= limit { Next::Over } else { Next::Wait }
    }
}

/// Read what is said until nothing is left to tap; `grace`: how long to wait for the first word.
fn read(finger: &mut Option<host::Finger>, answer: Answer, grace: u64) -> (Vec<String>, End) {
    let (mut talk, start) = (Talk::new(answer, grace), Instant::now());
    // Longer than any scene of the story.
    while start.elapsed() < Duration::from_secs(240) {
        stay();
        if frozen() {
            break;
        }
        let busy = !accepts_input();
        let screen = if busy { String::new() } else { snapshot(View::Screen) };
        match talk.next(&screen, busy, map::scripted(), (start.elapsed().as_millis() as u64, frames_drawn())) {
            Next::Over => return (talk.said, End::Over),
            Next::Asks => break,
            Next::Wait => std::thread::sleep(Duration::from_millis(16)),
            Next::Tap(x, y) => {
                gesture(finger, (x, y), (x, y), 40);
                // The game takes it in the next frame; before that the old page would get another one.
                let t = Span::new();
                while !t.over(Duration::from_millis(30), 2) {
                    std::thread::sleep(Duration::from_millis(8));
                }
            }
        }
    }
    (talk.said, End::Asks)
}

/// `talk`: read what is open, up to a question. The reply is that of `visit`.
pub fn talk(finger: &mut Option<host::Finger>) -> String {
    let (said, end) = read(finger, Answer::Ask, 0);
    reply(&said, end)
}

/// `hear`: the same, but every line is read whole, and no scene is skipped.
pub fn hear(finger: &mut Option<host::Finger>) -> String {
    let (said, end) = read(finger, Answer::Hear, 1000);
    reply(&said, end)
}

fn reply(said: &[String], end: End) -> String {
    if frozen() {
        return "!frozen\n".into();
    }
    let said: String = said.iter().map(|l| format!("> {}\n", l.replace(['\n', '\r'], " "))).collect();
    if end == End::Asks { format!("!asks\n{said}") } else { said }
}

type Tile = (i32, i32);

/// "62,48>74:16,31": a door and the room and tile behind it, or "12,8": a tile. "62,48?>74:16,31" is somebody
/// who brings the player there after a talk.
#[derive(Debug, PartialEq)]
struct Leg { tile: Tile, door: Option<(i32, Tile)>, talk: bool }

fn leg(s: &str) -> Option<Leg> {
    let tile = |s: &str| s.split_once(',').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
    let Some((from, to)) = s.split_once('>') else { return Some(Leg { tile: tile(s)?, door: None, talk: false }) };
    let (room, to) = to.split_once(':')?;
    let person = from.strip_suffix('?');
    Some(Leg { tile: tile(person.unwrap_or(from))?, door: Some((room.parse().ok()?, tile(to)?)), talk: person.is_some() })
}

/// Whether a line is what a page said, not a talk.
fn of_page(line: &str) -> bool {
    ["got: ", "reward: ", "quest: "].iter().any(|w| line.starts_with(w))
}

fn near(a: Tile, b: Tile) -> bool {
    (a.0 - b.0).abs() + (a.1 - b.1).abs() <= 2
}

/// `visit yes|no|ask yes|no|ask WAY`: go through the doors of a way to its end, and read what comes: the
/// first word is the answer to questions on the way, the second one to those of the thing at its end. Gives
/// the lines that were said, each after "> "; "!asks" before them when a question is left open. A page can open
/// late: what is said before the first step, or by a page on the way, comes after ">> ", as it belongs to the
/// thing before. "there": the thing was reached and said nothing.
pub fn visit(finger: &mut Option<host::Finger>, words: &str) -> String {
    let mut words = words.split_whitespace();
    let mut answer = || match words.next() {
        Some("yes") => Answer::Yes,
        Some("no") => Answer::No,
        _ => Answer::Ask,
    };
    let (passing, there) = (answer(), answer());
    let Some(way) = words.map(leg).collect::<Option<Vec<_>>>() else { return "!bad way\n".into() };
    let (mut said, mut before, mut first) = (Vec::new(), Vec::new(), true);
    let mut end = End::Over;
    let mut arrived = None;
    let room = || map::read(false).map(|m| m.id.1);
    let here_is = |tile: Tile| map::read(false).is_some_and(|m| m.player == tile);
    'way: for Leg { tile, door, talk } in way {
        let Some(from) = room() else { break };
        // A scene on the way, or a story behind a door, breaks off a walk.
        for _ in 0..4 {
            let (lines, e) = read(finger, passing, 0);
            let (late, on_the_way) = lines.into_iter().partition::<Vec<_>, _>(|l| first || of_page(l));
            before.extend(late);
            said.extend(on_the_way);
            first = false;
            end = e;
            if end == End::Asks || !on_map() {
                break 'way;
            }
            // A door can talk before it opens. Another scene can bring the player elsewhere, where this tile
            // is another one.
            let here = room();
            if here != Some(from) {
                if door.map(|d| d.0) == here {
                    continue 'way;
                }
                break 'way;
            }
            let calm = passing != Answer::Ask;
            // What starts with a step onto it does not start under the feet: a boss that got a no.
            if door.is_none() && here_is(tile) {
                if let Some(aside) = map::read(true).and_then(|mut m| {
                    m.calm();
                    m.aside()
                }) {
                    go(finger, aside, calm);
                }
            }
            let failed = go(finger, tile, calm);
            if failed.starts_with('!') {
                said.push(failed.lines().next().unwrap_or_default()[1..].into());
                break 'way;
            }
            // Not to a scene that broke off the walk.
            let there_now = || map::read(false).is_some_and(|m| near(m.player, tile)) || map::read(true).is_some_and(|m| m.in_field(tile));
            let talked = talk && there_now();
            if talked {
                let (mut lines, mut e) = read(finger, Answer::Yes, 1000);
                if lines.is_empty() && e == End::Over && room() == Some(from) && tap_here(finger, tile) {
                    (lines, e) = read(finger, Answer::Yes, 1000);
                }
                said.extend(lines);
                end = e;
                if end == End::Asks {
                    break 'way;
                }
            }
            let through = match door {
                Some(to) => through(finger, tile, from, to),
                None => there_now(),
            };
            if through {
                arrived = door.is_none().then_some(tile);
                continue 'way;
            }
            if talked {
                break; // the same talk again would not help
            }
        }
        break; // the next one is behind it
    }
    if end == End::Over && on_map() {
        // A chest or a person takes a moment to begin.
        let (mut lines, mut e) = if arrived.is_some() { read(finger, there, 1000) } else { read(finger, passing, 0) };
        // One that does not block is reached on its own tile, and may want a tap.
        if let Some(tile) = arrived.filter(|_| lines.is_empty() && e == End::Over) {
            if tap_here(finger, tile) {
                (lines, e) = read(finger, there, 1000);
            }
        }
        said.extend(lines);
        end = e;
    }
    let before: String = before.iter().map(|l| format!(">> {}\n", l.replace(['\n', '\r'], " "))).collect();
    match reply(&said, end) {
        r if r.starts_with('!') => r.replacen('\n', &format!("\n{before}"), 1),
        r if r.is_empty() && arrived.is_some() => before + "there\n",
        r => before + &r,
    }
}

/// Tap the tile on which the player stands; false when they are elsewhere or it does not show.
fn tap_here(finger: &mut Option<host::Finger>, tile: Tile) -> bool {
    let here = map::read(false).filter(|m| m.player == tile && on_map());
    let Some(p) = here.and_then(|m| tile_points(&m, &[tile])[0]) else { return false };
    gesture(finger, p, p, 60);
    true
}

/// Whether the player is through a door that leads from room `from` to a tile of `room`. It takes a moment to open
/// and to load what is behind it, and some want a tap from the player who stands on them.
fn through(finger: &mut Option<host::Finger>, tile: Tile, from: i32, (room, to): (i32, Tile)) -> bool {
    let mut tapped = false;
    let (start, mut still) = (Instant::now(), Span::new());
    while start.elapsed() < Duration::from_secs(12) {
        stay();
        let (busy, here) = (!accepts_input(), map::read(false));
        let Some(here) = here.filter(|_| !busy) else {
            still = Span::new();
            std::thread::sleep(Duration::from_millis(30));
            continue;
        };
        if here.id.1 == room && (room != from || here.player != tile && near(here.player, to)) {
            return true;
        }
        if !on_map() || dialog(&snapshot(View::Screen)) {
            return false;
        }
        if here.scripted {
            still = Span::new();
        }
        if still.over(Duration::from_millis(600), 10) {
            if tapped || !tap_here(finger, tile) {
                return false;
            }
            (tapped, still) = (true, Span::new());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads screens that follow each other, each shown for some looks of 30 ms or until a tap; gives the
    /// taps (screen, x) and what was said.
    fn run(answer: Answer, screens: &[(&str, u32)]) -> (Vec<(usize, f32)>, Vec<String>, Next) {
        let (mut talk, mut taps, mut now) = (Talk::new(answer, 600), Vec::new(), 0);
        let (mut at, mut looks) = (0, 0);
        loop {
            now += 30;
            let screen = format!("MapScene 900 1600\n0 98 1510 menu\n{}", screens[at].0);
            match talk.next(&screen, false, false, (now, now as u32 / 16)) {
                Next::Tap(x, _) => {
                    taps.push((at, x));
                    (at, looks) = ((at + 1).min(screens.len() - 1), 0);
                }
                Next::Wait => {
                    looks += 1;
                    if looks == screens[at].1 && at + 1 < screens.len() {
                        (at, looks) = (at + 1, 0);
                    }
                }
                end => return (taps, talk.said, end),
            }
        }
    }

    #[test]
    fn each_line_gets_its_tap_at_the_first_look() {
        let (taps, said, end) = run(Answer::No, &[("", 3), ("1 450 9 »He", 9), ("1 450 9 »Hello boy.", 9), ("1 450 9 »Go!", 9), ("", 0)]);
        assert_eq!((taps, end), (vec![(1, 450.0), (2, 450.0), (3, 450.0)], Next::Over));
        assert_eq!(said, ["Hello boy.", "Go!"]);
    }

    #[test]
    fn a_line_that_stays_is_not_tapped_again_at_once() {
        let line = "1 450 9 »Go!";
        let (taps, ..) = run(Answer::No, &[(line, 9), (line, 12), ("", 0)]);
        assert_eq!(taps, [(0, 450.0)], "it was closing");
        let (taps, ..) = run(Answer::No, &[(line, 9), (line, 99), ("", 0)]);
        assert_eq!(taps.len(), 2, "the first tap was lost");
        let mut slow = Talk::new(Answer::No, 0);
        let screen = format!("MapScene 900 1600\n{line}");
        assert_eq!([(0, 0), (900, 4), (3000, 12)].map(|t| slow.next(&screen, false, false, t)), [Next::Tap(450.0, 9.0), Next::Wait, Next::Tap(450.0, 9.0)], "a busy PC");
    }

    #[test]
    fn questions_are_answered_as_asked_but_never_yes_to_lapis() {
        let ask = |answer, text: &str| {
            let s = format!("1 450 9 »{text}\n2 200 9 Yes\n3 700 9 No");
            let (taps, _, end) = run(answer, &[(&s, 9), ("", 0)]);
            (taps.first().map(|t| t.1), end)
        };
        assert_eq!(ask(Answer::Yes, "Will you help him?"), (Some(200.0), Next::Over));
        assert_eq!(ask(Answer::Yes, "Pay 100 Lapis?"), (Some(700.0), Next::Over));
        assert_eq!(ask(Answer::Yes, "Return to area map?"), (Some(700.0), Next::Over));
        assert_eq!(ask(Answer::No, "Will you help him?"), (Some(700.0), Next::Over));
        let chest = "1 450 9 »Use one magic key?\n2 200 9 Open\n3 700 9 Don't open";
        assert_eq!([Answer::Yes, Answer::No].map(|a| run(a, &[(chest, 9), ("", 0)]).0), [[(0, 200.0)], [(0, 700.0)]]);
        assert_eq!(ask(Answer::Ask, "Will you help him?"), (None, Next::Asks));
        assert_eq!(ask(Answer::Ask, "Skip this scene?"), (Some(200.0), Next::Over));
        assert_eq!(ask(Answer::Ask, "Use 10 Lapis to skip the wait?"), (None, Next::Asks));
        assert_eq!(ask(Answer::Yes, "Use 10 Lapis to skip the wait?"), (Some(700.0), Next::Over));
        assert_eq!(ask(Answer::Yes, "Return to the area<br>map?"), (Some(700.0), Next::Over));
        let (yes, no) = ("2 200 9 Yes\n3 700 9 No", "1 450 9 »Use 100");
        let typed = [format!("{no}\n{yes}"), format!("{no} La\n{yes}"), format!("{no} Lapis?\n{yes}")];
        let (taps, ..) = run(Answer::Yes, &[(&typed[0], 2), (&typed[1], 2), (&typed[2], 20), ("", 0)]);
        assert_eq!(taps, [(2, 700.0)], "its words come one after the other");
        let mut slow = Talk::new(Answer::Yes, 0);
        let screen = format!("MapScene 900 1600\n{}", typed[0]);
        assert_eq!([(0, 0), (900, 4), (1200, 9)].map(|t| slow.next(&screen, false, false, t)), [Next::Wait, Next::Wait, Next::Tap(200.0, 9.0)], "a busy PC draws few frames");
        let page = "1 450 9 Use the item?\n2 200 9 OK\n3 700 9 Cancel";
        assert_eq!(run(Answer::Ask, &[(page, 9), ("", 0)]).2, Next::Asks, "OK beside Cancel is an answer");
    }

    #[test]
    fn a_talk_is_heard_line_by_line_and_nothing_is_answered() {
        let skip = "1 800 90 skip";
        let typed = ["He", "Hello boy.", "Go!"].map(|l| format!("{skip}\n2 450 9 »{l}"));
        let (taps, said, end) = run(Answer::Hear, &[(&typed[0], 2), (&typed[1], 99), (skip, 60), (&typed[2], 99), ("", 0)]);
        assert_eq!((taps, end), (vec![(1, 450.0), (3, 450.0)], Next::Over), "not before the whole line is there, and no skip");
        assert_eq!(said, ["Hello boy.", "Go!"]);
        for question in ["Skip this scene?", "Will you help him?"] {
            let (taps, said, end) = run(Answer::Hear, &[(&format!("1 450 9 »{question}\n2 200 9 Yes\n3 700 9 No"), 9), ("", 0)]);
            assert_eq!((taps, said, end), (vec![], vec![question.to_string()], Next::Asks));
        }
    }

    #[test]
    fn a_report_is_closed_and_told() {
        let mut talk = Talk::new(Answer::Yes, 0);
        let page = "QuestReportResultScene 900 1600\n0 450 90 Hammer Time\n1 450 500 Mythril Dagger\n2 450 1400 ";
        assert_eq!(talk.next(&format!("{page}~ok\n"), false, false, (1, 1)), Next::Wait);
        assert_eq!(talk.next(&format!("{page}ok\n"), false, false, (2, 1)), Next::Tap(450.0, 1400.0));
        assert_eq!(talk.said, ["reward: Hammer Time, Mythril Dagger"]);
        assert!(of_page(&talk.said[0]));
    }

    #[test]
    fn what_a_chest_gives_is_told_from_its_page() {
        let mut talk = Talk::new(Answer::No, 0);
        let page = "EquipItemDetailScene 900 1600\n0 450 90 Murasame\n1 450 300 [equip_1]\n2 450 500 ATK 61\n3 450 1400 ok\n";
        assert_eq!(talk.next(page, false, false, (1, 1)), Next::Tap(450.0, 1400.0));
        assert_eq!(talk.said, ["got: Murasame, ATK 61"]);
        assert!(talk.said.iter().all(|l| of_page(l)) && !of_page("I got: nothing"));
    }

    #[test]
    fn a_silent_scene_is_waited_for_and_an_endless_one_is_given_up() {
        let map = "MapScene 900 1600\n0 98 1510 menu\n";
        let mut talk = Talk::new(Answer::No, 0);
        assert_eq!([1, SILENT, SILENT + 1].map(|t| talk.next(map, false, true, (t, 1))), [Next::Wait, Next::Wait, Next::Over]);
        assert_eq!(Talk::new(Answer::No, 0).next(map, false, false, (1, 1)), Next::Over);
        assert_eq!(Talk::new(Answer::No, 0).next("", true, false, (1, 1)), Next::Wait, "the game takes no input");
    }

    #[test]
    fn a_way_is_doors_and_a_tile() {
        let door = |talk| Some(Leg { tile: (62, 48), door: Some((74, (16, 31))), talk });
        assert_eq!([leg("62,48>74:16,31"), leg("62,48?>74:16,31"), leg("12"), leg("1,2>74")], [door(false), door(true), None, None]);
        assert_eq!(leg("12,8"), Some(Leg { tile: (12, 8), door: None, talk: false }));
    }
}
