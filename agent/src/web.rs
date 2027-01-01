//! Pages of the web that lie over the game: in FFBE ReVision the lobby of the duels, the events, the tower, and the news. The PC
//! version shows them in a browser inside of its window, of which the scene below knows nothing. It hands a question to that browser
//! and the answer back (`ask_page` in its `src/web.cpp`): `page.js` reads what the page shows, and input goes there as from a mouse.
//! Nothing here asks a server.

use crate::data::{field, quoted, unit_name};
use crate::{contains, host, zoom};
use std::sync::Mutex;

const READ: &str = include_str!("page.js");

type Point = (f32, f32);
/// In points of the screen, as of the items of the game.
type Rect = [f32; 4];

/// A thing on the page: see `page.js` for its kind.
#[derive(Clone, Debug, PartialEq)]
struct Item { kind: char, at: Rect, label: String, /** as the page has it, without the names of units */ own: String, /** its number among those of this label on the whole page */ nth: usize }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page { at: Rect, path: String, ready: bool, items: Vec<Item> }

/// Where the last page lay.
static PLACE: Mutex<Option<Rect>> = Mutex::new(None);

fn place() -> std::sync::MutexGuard<'static, Option<Rect>> {
    PLACE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether a page is open, or on its way.
pub fn open() -> bool {
    let open = host::page_state() > 1;
    if !open {
        *place() = None;
    }
    open
}

/// Whether nothing of the game is to be seen beside the page, so that what the game does there does not matter.
pub fn covers() -> bool {
    if !open() {
        return false;
    }
    let known = *place();
    known.or_else(|| evaluate("1").ok().map(|r| r.0)).is_some_and(|at| whole(&at))
}

fn whole(at: &Rect) -> bool {
    let [w, h] = crate::frame_size().unwrap_or([at[2], at[3]]);
    at[0] < 0.03 * w && at[1] < 0.03 * h && at[2] > 0.97 * w && at[3] > 0.97 * h
}

fn ask(command: &str, what: &str) -> Result<(Rect, String), String> {
    let (at, reply) = host::ask_page(&format!("{command} {what}"))?;
    let [x, y, w, h] = at.map(|v| v * zoom());
    let at = [x, y, x + w, y + h];
    *place() = Some(at);
    Ok((at, reply))
}

/// What this script gives, a string or a number, and where the page is.
fn evaluate(script: &str) -> Result<(Rect, String), String> {
    let (at, reply) = ask("Runtime.evaluate", &format!("{{\"expression\":{},\"returnByValue\":true,\"includeCommandLineAPI\":true}}", quoted(script)))?;
    if reply.contains("\"exceptionDetails\"") {
        return Err(field(&reply, "description").unwrap_or_default());
    }
    Ok((at, field(&reply, "value").unwrap_or_default()))
}

/// The page that is open, also what is out of sight of one that covers the whole game. Without items while it loads.
pub fn read() -> Option<Result<Page, String>> {
    if !open() {
        return None;
    }
    if host::page_state() == 2 {
        let at = (*place()).or_else(|| crate::frame_size().map(|[w, h]| [0.0, 0.0, w, h])).unwrap_or([0.0, 0.0, 900.0, 1600.0]);
        return Some(Ok(Page { at, ..Page::default() }));
    }
    Some(evaluate(&format!("{READ}()")).and_then(|(at, told)| parse(at, &told).ok_or_else(|| "it tells nothing".into())))
}

fn parse(at: Rect, told: &str) -> Option<Page> {
    let mut lines = told.split('\u{2}');
    let head: Vec<&str> = lines.next()?.split('\u{1}').collect();
    let [path, ready, w, h] = head[..] else { return None };
    let (w, h) = (w.parse::<f32>().ok().filter(|w| *w > 0.0)?, h.parse::<f32>().ok().filter(|h| *h > 0.0)?);
    let scale = ((at[2] - at[0]) / w, (at[3] - at[1]) / h);
    let item = |l: &str| {
        let words: Vec<&str> = l.splitn(6, '\u{1}').collect();
        let [kind, x, y, w, h, label] = words[..] else { return None };
        let n = |v: &str| v.parse::<f32>().ok();
        let (x, y) = (at[0] + n(x)? * scale.0, at[1] + n(y)? * scale.1);
        Some(Item { kind: kind.chars().next()?, at: [x, y, x + n(w)? * scale.0, y + n(h)? * scale.1], label: named(label), own: label.into(), nth: 0 })
    };
    let mut items: Vec<Item> = if ready == "1" { lines.map(item).collect::<Option<_>>()? } else { Vec::new() };
    let mut count = std::collections::HashMap::new();
    for i in &mut items {
        let n = count.entry(i.own.clone()).or_insert(0);
        (i.nth, *n) = (*n, *n + 1);
    }
    // Beside a page that covers a part of the game stands the game.
    if !whole(&at) {
        items.retain(|i| contains(&at, crate::center(&i.at)));
    }
    Some(Page { at, path: path.into(), ready: ready == "1", items })
}

/// A picture of a unit has its name for a label: "[unit_icon_100000207]" -> "[Lasswell]".
fn named(label: &str) -> String {
    let word = |w: &str| {
        let id = w.strip_prefix('[')?.split(']').next()?.rsplit('_').next().filter(|id| id.len() >= 9 && id.bytes().all(|c| c.is_ascii_digit()))?;
        Some(format!("[{}]", unit_name(id)?))
    };
    label.split(' ').map(|w| word(w).unwrap_or_else(|| w.into())).collect::<Vec<_>>().join(" ")
}

/// Under a page that loads, and under one that cannot be read, which then can still be left by a key or a tap at a point.
const LOADS: &str = "(the page loads)";
const UNREAD: &str = "(the page over the game cannot be read: ";

/// Whether this screen does not show yet what its page has.
pub fn loads(screen: &str) -> bool {
    screen.contains(LOADS)
}

pub fn unread(why: &str) -> String {
    let [w, h] = crate::frame_size().unwrap_or([900.0, 1600.0]);
    format!("Page {w} {h}\n{UNREAD}{})\n", why.replace('\n', " "))
}

/// Whether this screen tells what is there: nothing that loads, no error, and something.
pub fn told(screen: &str) -> bool {
    !screen.starts_with('!') && !loads(screen) && screen.lines().count() > 1 && !screen.contains(UNREAD)
}

/// The last line of a screen with a page over a part of it.
const PART: &str = "(a page of the web lies over a part of this)";

/// Whether this screen is or has a page of the web.
pub fn on(screen: &str) -> bool {
    screen.starts_with("Page") || screen.ends_with(&format!("{PART}\n"))
}

impl Page {
    pub fn whole(&self) -> bool {
        whole(&self.at)
    }

    /// The item with this label, but for a clock in it; of several the one that is nearest to this point.
    fn find(&self, at: Point, label: &str) -> Option<usize> {
        let nearest = |same: &dyn Fn(&str) -> bool| self.items.iter().enumerate().filter(|i| same(&i.1.label)).min_by(|a, b| far(a.1, at).total_cmp(&far(b.1, at))).map(|i| i.0);
        nearest(&|l| l == label).or_else(|| nearest(&|l| ticks(l, label) && label.parse::<u32>().is_err()))
    }

    /// The screen that this page is, in the form of `snapshot`. "·" marks what is only to be read, "~" what is off.
    pub fn screen(&self) -> String {
        format!("Page{} {} {}\n", self.path, (self.at[2] - self.at[0]).round(), (self.at[3] - self.at[1]).round()) + &self.rows(0)
    }

    fn rows(&self, first: usize) -> String {
        let row = |(n, i): (usize, &Item)| {
            let (x, y) = crate::center(&i.at);
            format!("{} {} {} {}{}\n", first + n, x as i32, y as i32, match i.kind { 'o' => "~", 't' => "·", _ => "" }, i.label)
        };
        let loads = if self.ready { String::new() } else { format!("{LOADS}\n") };
        self.items.iter().enumerate().map(row).collect::<String>() + &loads
    }

    /// The screen of the game with this page over a part of it.
    pub fn over(&self, game: &str) -> String {
        let row = |l: &str| {
            let mut words = l.split(' ');
            Some((words.next()?.parse::<usize>().ok()?, (words.next()?.parse::<f32>().ok()?, words.next()?.parse::<f32>().ok()?)))
        };
        let rows: Vec<&str> = game.lines().filter(|l| row(l).is_none_or(|r| !contains(&self.at, r.1))).collect();
        let next = rows.iter().filter_map(|l| row(l)).map(|r| r.0 + 1).max().unwrap_or(0);
        rows.iter().map(|l| format!("{l}\n")).collect::<String>() + &self.rows(next) + PART + "\n"
    }

    /// For `raw`: kind and rectangle of each thing.
    pub fn raw(&self) -> String {
        self.items.iter().map(|i| format!("page {} {:?} {}\n", i.kind, i.at.map(|v| v as i32), i.label)).collect()
    }
}

/// Whether two labels are the same but for a clock: "Pick a unit 0:27" and "Pick a unit 0:26", "27s", "27 sec".
/// Any other number counts: "Bans left: 1".
pub fn ticks(now: &str, before: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    let words = |label: &str| {
        let bare = |w: &str| w.trim_matches(|c: char| !c.is_ascii_alphanumeric()).to_lowercase();
        let (own, all): (Vec<&str>, Vec<String>) = label.split(' ').map(|w| (w, bare(w))).unzip();
        let unit = |n: usize| all.get(n + 1).is_some_and(|w| ["s", "sec", "secs", "second", "seconds"].contains(&w.as_str()));
        let time = |(n, w): (usize, &String)| w.contains(':') && w.split(':').all(digits) || w.strip_suffix('s').is_some_and(digits) || digits(w) && unit(n);
        all.iter().enumerate().map(|w| if time(w) { String::new() } else { own[w.0].to_string() }).collect::<Vec<_>>()
    };
    // A number of its own is a clock only when it goes down step by step.
    let left = |label: &str| label.trim_start_matches('·').parse::<u32>().ok();
    words(now) == words(before) || left(now).zip(left(before)).is_some_and(|(now, before)| now < before && before - now <= 3)
}

fn mouse(kind: &str, (x, y): Point, more: &str) -> Result<(), String> {
    ask("Input.dispatchMouseEvent", &format!("{{\"type\":\"mouse{kind}\",\"x\":{x:.1},\"y\":{y:.1}{more}}}")).map(|_| ())
}

/// Where the page is, and how many of its points are one of the screen.
struct Lens { at: Rect, scale: Point }

impl Lens {
    fn new() -> Result<Lens, String> {
        let (at, size) = evaluate("innerWidth + ' ' + innerHeight")?;
        let (w, h) = size.split_once(' ').and_then(|(w, h)| Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))).ok_or("the page over the game tells no size")?;
        Ok(Lens { at, scale: (w / (at[2] - at[0]), h / (at[3] - at[1])) })
    }
    fn of_page(&self, p: Point) -> Point {
        ((p.0 - self.at[0]) * self.scale.0, (p.1 - self.at[1]) * self.scale.1)
    }
}

/// Tap the page, hold, or scroll it by a swipe; None when there is no page at this point.
pub fn gesture(from: Point, to: Point, ms: u64) -> Option<Result<(), String>> {
    if !open() {
        return None;
    }
    let act = || {
        host::show_window();
        let lens = Lens::new()?;
        if !contains(&lens.at, from) {
            return if whole(&lens.at) { Err("this is out of sight on the page: sw scrolls it, t finds a button by its name".into()) } else { Ok(None) };
        }
        let (at, end) = (lens.of_page(from), lens.of_page(to));
        if from != to {
            return mouse("Wheel", at, &format!(",\"deltaX\":{:.0},\"deltaY\":{:.0}", at.0 - end.0, at.1 - end.1)).map(Some);
        }
        let left = ",\"button\":\"left\",\"clickCount\":1";
        mouse("Moved", at, "")?;
        mouse("Pressed", at, left)?;
        std::thread::sleep(std::time::Duration::from_millis(ms.saturating_sub(60)));
        mouse("Released", at, left).map(Some)
    };
    act().transpose()
}

/// Do this with an item of the page that is open: press it, or write `text` into it, or take the choice of this name.
fn act(page: &Page, n: usize, text: Option<&str>) -> Result<(), String> {
    host::show_window(); // minimised the browser takes no keys, and the game does not follow the links of a page
    let item = &page.items[n];
    let text_too = text.map_or(String::new(), |t| format!(", {}", quoted(t)));
    match &*evaluate(&format!("{READ}({}, {}{text_too})", quoted(&item.own), item.nth))?.1 {
        "done" => Ok(()),
        "write" => ask("Input.insertText", &format!("{{\"text\":{}}}", quoted(text.unwrap_or("")))).map(|_| ()),
        why => Err(format!("'{}': {why}", item.label)),
    }
}

/// How far the middle of an item is from a point.
fn far(item: &Item, (x, y): Point) -> f32 {
    let c = crate::center(&item.at);
    (c.0 - x).abs() + (c.1 - y).abs()
}

/// Press what has this label, wherever it is by now; of several the one that was seen at this point. None when it is a thing of the game
/// beside the page. Never by the point alone: in a draft another unit can stand there by now.
pub fn press(at: Point, label: &str) -> Option<Result<(), String>> {
    let label = label.trim_start_matches(['~', '·']);
    let gone = || Some(Err(format!("'{label}': it is there no more")));
    let page = match read() {
        None => return gone(),
        Some(Err(e)) => return Some(Err(e)),
        Some(Ok(page)) => page,
    };
    // Beside the page stands the game, which can have a button of this name too.
    if !page.whole() && !contains(&page.at, at) {
        return None;
    }
    match page.find(at, label) {
        Some(n) => Some(act(&page, n, None)),
        None => gone(),
    }
}

/// Write into the field at this point, in place of what stands there, or take the choice of this name.
pub fn write(at: Point, text: &str) -> Result<(), String> {
    let page = read().ok_or("only a field of a page over the game can be written to, and none is open")??;
    let (n, _) = page.items.iter().enumerate().filter(|i| i.1.kind == 'f' && far(i.1, at) < 24.0).min_by(|a, b| far(a.1, at).total_cmp(&far(b.1, at))).ok_or("there is no field at this point")?;
    act(&page, n, Some(text))
}

/// Press Enter in the field that was written to.
#[cfg(windows)]
pub fn enter() -> Result<(), String> {
    host::show_window();
    let key = |kind: &str, text: &str| ask("Input.dispatchKeyEvent", &format!("{{\"type\":\"{kind}\",\"key\":\"Enter\",\"code\":\"Enter\",\"windowsVirtualKeyCode\":13{text}}}")).map(|_| ());
    key("keyDown", ",\"text\":\"\\r\"").and_then(|()| key("keyUp", ""))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(head: &str, items: &[&str]) -> String {
        [head].iter().chain(items).map(|l| l.replace('|', "\u{1}")).collect::<Vec<_>>().join("\u{2}")
    }

    #[test]
    fn a_page_is_a_screen_with_its_buttons_fields_and_texts() {
        let text = told("/duel/lobby|1|450|800", &["b|10|10|80|30|Close", "t|100|10|200|30|Live duel", "o|20|400|100|40|Ranked duel", "f|0|500|450|40|Search for a unit (field)"]);
        let page = parse([0.0, 0.0, 900.0, 1600.0], &text).unwrap();
        assert!(page.whole());
        assert_eq!(page.screen(), "Page/duel/lobby 900 1600\n0 100 50 Close\n1 400 50 ·Live duel\n2 140 840 ~Ranked duel\n3 450 1040 Search for a unit (field)\n");
        assert_eq!(page.raw().lines().next(), Some("page b [20, 20, 180, 80] Close"));
        // While it loads nothing of it counts; and what is no answer is none.
        let loads = parse([0.0, 0.0, 900.0, 1600.0], &told("/duel/lobby|0|450|800", &["b|10|10|80|30|Close"])).unwrap();
        assert_eq!(loads.screen(), "Page/duel/lobby 900 1600\n(the page loads)\n");
        assert_eq!([loads.screen(), page.screen(), unread("no answer"), "HomeScene 9 9\n".into()].map(|s| (super::loads(&s), super::told(&s))), [(true, false), (false, true), (false, false), (false, false)]);
        assert_eq!([parse([0.0; 4], ""), parse([0.0, 0.0, 9.0, 9.0], &told("/|1|0|0", &[]))], [None, None]);
    }

    #[test]
    fn a_page_over_a_part_takes_the_place_of_what_it_covers() {
        let page = parse([50.0, 200.0, 850.0, 1400.0], &told("/news|1|400|600", &["b|0|0|100|20|Maintenance", "b|0|900|100|20|Older news", "b|0|-90|100|20|Details", "b|0|90|100|20|Details"])).unwrap();
        let game = "NewsScene 900 1600\n0 450 100 News\n1 450 700 [banner]\n2 450 1500 back\nmap: none\n";
        assert_eq!(page.over(game), "NewsScene 900 1600\n0 450 100 News\n2 450 1500 back\nmap: none\n3 150 220 Maintenance\n4 150 400 Details\n(a page of the web lies over a part of this)\n");
        assert!(on(&page.over(game)) && !on(game) && !super::loads(&page.over(game)));
        let late = Page { ready: false, items: Vec::new(), ..page.clone() }.over(game);
        assert!(on(&late) && super::loads(&late) && !super::told(&late));
        assert_eq!(page.items[1].nth, 1, "the first one of this name is out of sight");
    }

    #[test]
    fn a_thing_is_found_by_its_label_wherever_it_is_by_now() {
        let page = |items: &[&str]| parse([0.0, 0.0, 900.0, 1600.0], &told("/duel|1|450|800", items)).unwrap();
        let draft = page(&["b|300|100|90|40|Pick Kefka", "b|300|150|90|40|Pick Edgar", "b|300|500|90|40|Pick Edgar", "b|10|10|90|40|Ban (26s)", "b|300|700|20|20|2", "b|10|700|20|20|3"]);
        let at = |y: f32| (690.0, y);
        assert_eq!([draft.find(at(240.0), "Pick Edgar"), draft.find(at(1040.0), "Pick Edgar"), draft.find(at(240.0), "Ban (27s)")], [Some(1), Some(2), Some(3)]);
        assert_eq!([draft.find(at(1420.0), "3"), draft.find(at(1420.0), "4")], [Some(5), None], "a number is no clock here");
        assert_eq!(draft.find(at(240.0), "Pick Terra"), None, "not what stands at its place now");
    }

    #[test]
    fn a_clock_is_no_change() {
        let same = [("Time left: 0:09", "Time left: 0:10"), ("waiting 1:00", "waiting 0:59"), ("Ban (27s)", "Ban (28s)"), ("Ends in 12:34:55", "Ends in 12:34:56"), ("·27", "·28"), ("9 seconds left", "10 seconds left"), ("Cecil", "Cecil")];
        assert!(same.iter().all(|(now, before)| ticks(now, before)));
        let other = [("You have 2 units", "You have 1 units"), ("Bans left: 1", "Bans left: 2"), ("11 waiting", "12 waiting"), ("·7", "·6"), ("·60", "·83"), ("Pick Terra 0:09", "Pick Cecil 0:10"), ("1000 pts", "1083 pts"), ("Your turn 0:30", "0:31"), ("Pick Edgar", "~Pick Edgar"), ("+5 MAG", "-5 MAG")];
        assert!(!other.iter().any(|(now, before)| ticks(now, before)));
        let screen = |clock: &str, more: &str| format!("Page/duel 900 1600\n0 9 9 ·{clock}\n{more}");
        assert!(crate::still(&screen("0:09", ""), &screen("0:10", "")) && !crate::still(&screen("0:09", "1 9 90 Ban\n"), &screen("0:10", "")));
        assert!(crate::still(&screen("10 s", "1 90 93 Ban\n"), &screen("9 s", "1 90 90 Ban\n")), "a button that floats");
        assert!(!crate::still("BattleScene 900 1600\n0 9 9 Golem 90/99\n", "BattleScene 900 1600\n0 9 9 Golem 91/99\n"), "HP in a fight are no clock");
    }
}
