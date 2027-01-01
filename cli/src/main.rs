//! ffbe: token-lean CLI for LLMs to play FFBE (Exvius Offline) in an Android emulator
//! or its Windows port.
//! Every command prints the settled screen: scene line, then "id label" per item.

mod craft;
mod esper;
#[cfg(test)]
mod fake;
mod grow;
mod mon;
mod pc;
mod phone;
mod play;
mod ranking;
mod sim;
mod team;
mod tour;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{exit, Command, Output, Stdio};
use std::time::Duration;

const AGENT_VER: &str = env!("FFBE_AGENT_VER");
/// After actions: wait up to 1.5s for the screen to react, then until the game takes input and
/// the screen is unchanged for 250ms, less in a fight (6s at most, longer while the game is busy).
const SETTLE: &str = "d 250 6000 1500";
const HELP: &str = include_str!("../help.txt");

/// Latest live screen fetched this run, for error output: (agent reply, -c, cache file).
static LIVE: std::sync::Mutex<Option<(String, bool, PathBuf)>> = std::sync::Mutex::new(None);

/// Without a new picture for so many ms the game does not load, it sleeps or hangs. To wake one
/// that loads could hang it.
const SLEEPS: u64 = 8000;
const HANGS: &str = "the game does not respond (ffbe start relaunches it)";

/// Print "!message" and exit 1. When a live screen was fetched this run (steps may already
/// have changed the game), it follows the error and replaces the cache, so ids stay current.
fn die(m: &str) -> ! {
    println!("!{m}");
    if let Some((screen, coords, cache)) = LIVE.lock().ok().and_then(|l| l.clone()) {
        print!("{}", render(&screen, coords));
        let _ = std::fs::write(cache, screen);
    }
    exit(1)
}

/// Optional trailing milliseconds argument.
fn opt_ms<'a>(a: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>, default: f32) -> f32 {
    a.next_if(|x| x.parse::<f32>().is_ok()).map_or(default, |x| x.parse().unwrap_or(default))
}

fn need<'a>(name: &str, x: Option<&'a str>) -> &'a str {
    x.unwrap_or_else(|| die(&format!("{name}: missing argument")))
}

/// Where the files of the game in this folder are kept ("" = no folder was named): what one game
/// shows must not give the ids of another one.
fn cache_of(game: &str) -> PathBuf {
    PathBuf::from(var("HOME", "/tmp")).join(".cache/ffbe").join(game.trim_end_matches('/').replace('/', "_"))
}

/// A file that this program keeps between runs.
fn cached(name: &str) -> PathBuf {
    #[cfg(not(test))]
    let dir = std::env::var_os("FFBE_CACHE").map_or_else(|| cache_of(&var("FFBE_PC", "")), PathBuf::from);
    // Tests run beside each other: each has its own files, and never those of the player.
    #[cfg(test)]
    let dir = std::env::current_exe().unwrap().with_file_name("ffbe-test-cache").join(std::thread::current().name().unwrap_or("test").replace("::", "."));
    let _ = std::fs::create_dir_all(&dir);
    dir.join(name)
}

fn var(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.into())
}

fn wait_ms(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// A path in the other form: "-w" as Windows writes it, "-u" as WSL does.
fn wslpath(form: &str, p: &str) -> String {
    let w = Command::new("wslpath").args([form, p]).output();
    w.ok().filter(|o| o.status.success()).map_or(p.into(), |o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// Run a program, with this line as its input, if any, which then stays open: the agent for the PC breaks off
/// a request when it ends with this program. WSL gives up on a Windows program that
/// does not start within 10 seconds, as on a busy PC; nothing has run then, so it is tried again.
fn run(c: &mut Command, input: &str) -> std::io::Result<Output> {
    for left in (0..6).rev() {
        let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        // An error here is one of the program, which tells it itself.
        let mut open = child.stdin.take().filter(|_| !input.is_empty());
        let _ = open.as_mut().map_or(Ok(()), |i| i.write_all(format!("{input}\n").as_bytes()));
        let o = child.wait_with_output()?;
        if left == 0 || o.status.success() || !String::from_utf8_lossy(&o.stderr).contains("UtilAcceptVsock") {
            return Ok(o);
        }
    }
    unreachable!()
}

/// Seconds that the agent may take for a request, with its gestures (`t x y ms`, `s x y ex ey ms`)
/// and settle wait (up to 26 s, see `stable` of the agent).
fn limit(cmd: &str) -> u32 {
    let step_ms = |c: &str| {
        let v: Vec<&str> = c.split(' ').collect();
        match (v[0], v.len()) {
            ("t", 4) | ("s", 6) => v.last()?.parse::<f32>().ok(),
            ("x", _) => Some(v.iter().skip(3).step_by(3).filter_map(|f| f.parse().ok()).fold(0.0, f32::max) * 50.0 + 20000.0), // may stand still for a cut-in
            ("opt", _) => Some(90000.0),
            ("g" | "visit" | "talk" | "hear", _) => Some(300000.0), // a walk across a big map, on a slow device
            ("to", _) => Some(120000.0), // many screens
            ("num" | "pan", _) => Some(60000.0), // a pan drags across up to 40 screens
            ("change" | "mine", _) => v.get(1)?.parse().ok(),
            ("m", _) => Some(20000.0), // a film may have to end first
            ("again", 4) => v[3].parse::<f32>().ok().map(|n| 3000.0 * n), // a ring turns so often
            ("mv", n) => Some(30000.0 * (n - 1) as f32),
            _ => None,
        }
    };
    let ms: f32 = cmd.split(';').filter_map(step_ms).sum();
    40 + (ms / 1000.0) as u32
}

/// Where the game runs.
trait Host {
    /// Send a request to the agent; "" when there is none.
    fn agent(&self, cmd: &str) -> String;
    /// Run steps in one round trip. An error of the agent ("!...") ends them and is the reply.
    fn steps(&self, steps: Vec<Step>) -> String;
    /// Start the agent of this version, and the game unless it runs. Never ends a running game.
    fn connect(&self);
    /// Launch the game; wake it when it sleeps, relaunch it when it hangs.
    fn start(&self);
    /// Bring a game back that sleeps. Whether it draws then.
    fn wake(&self) -> bool;
    /// Whether the system says that the game does not respond.
    fn hung(&self) -> bool;
    /// Answer what needs only the tables of the game (`i`, `chain` ..). It never starts the game.
    fn lookup(&self, request: &str) -> String;
    /// Another game whose tables tell what this one keeps on its server.
    fn other(&self) -> Option<Box<dyn Host>> {
        None
    }
    /// Copy a data file of the game out, given by its path on a phone. Its size or the error.
    fn pull(&self, from: &str, to: &str) -> Result<String, String>;

    /// Whether the game has not drawn for `ms`, or is gone and does not answer.
    fn frozen(&self, ms: u64) -> bool {
        self.agent("u").trim().parse::<u64>().map_or(true, |t| t > ms)
    }
    /// Whether the agent is there and the game draws a screen.
    fn fine(&self, ms: u64) -> bool {
        !self.agent("d").starts_with('!') && !self.frozen(ms)
    }
    /// Make sure the current agent is loaded in the game; idempotent. Returns the live
    /// screen when the check could fetch it in the same round trip. `alone` runs before
    /// the agent is started or replaced, which ends what another call does.
    fn ensure_agent(&self, alone: &dyn Fn()) -> Option<String> {
        for held in [false, true] {
            if let Some(screen) = self.agent("v;d").strip_prefix(AGENT_VER) {
                return Some(screen.to_string());
            }
            // The call that held the game may have started it meanwhile.
            if !held {
                alone();
            }
        }
        self.connect();
        None
    }
    /// Wait until a game that was just launched stands on its first page.
    fn launched(&self) {
        // A start can miss its resume signal, before or after the first picture.
        let (mut fine, mut failed) = (0, 0);
        for i in 1..90 {
            if self.frozen(SLEEPS) || i % 30 == 0 {
                failed += i32::from(!self.wake());
                if failed > 2 {
                    break;
                }
            }
            fine = if self.fine(1000) { fine + 1 } else { 0 };
            if fine > 4 {
                return;
            }
            wait_ms(500);
        }
        die(HANGS);
    }
}

/// Where the Windows version of Exvius Offline is expected.
fn exvius() -> String {
    format!("/mnt/c/Users/{}/Exvius", var("USER", ""))
}

/// The Windows port when it is there, else the emulator.
fn host() -> Box<dyn Host> {
    let dir = PathBuf::from(var("FFBE_PC", &exvius()));
    pc::Pc::find(&dir).map_or_else(|| Box::new(phone::Phone::new()) as Box<dyn Host>, |pc| Box::new(pc))
}

/// Screen items: (id, x, y, label).
type Items = Vec<(usize, f32, f32, String)>;

fn parse_screen(s: &str) -> Items {
    s.lines()
        .skip(1)
        .filter_map(|l| {
            let mut it = l.splitn(4, ' ');
            Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next().unwrap_or("").to_string()))
        })
        .collect()
}

/// Agent screen header "Scene w h" -> (w, h).
fn frame(s: &str) -> Option<(f32, f32)> {
    let mut it = s.lines().next()?.split(' ').skip(1).map(|v| v.parse().ok());
    Some((it.next()??, it.next()??))
}

/// Label lookup, case-insensitive: exact match, then the name before a number, then
/// prefix, then the start of a later word (plain labels before [pictures]), and of equal ones a ~disabled or
/// covered item last, and what is only to be read on a page of the web ("·") after all. A word may be cut short but not begun late:
/// "Leo" is not "Cleome". Of a piece
/// that a unit wears, a free copy is taken if one shows. `sure` takes whole words only: not
/// "Curada" for "Cura", which may be further up or down.
fn find_label(items: &Items, t: &str, sure: bool) -> Option<(f32, f32)> {
    let t = t.to_lowercase();
    let best = items.iter().filter_map(|i| Some(((i.3.starts_with('·'), rank(&i.3, &t, sure)?, i.3.starts_with('~')), i))).min_by_key(|x| x.0)?.1;
    let free = best.3.split_once(WORN).filter(|_| !t.contains(WORN)).and_then(|(worn, _)| items.iter().find(|i| same_piece(&i.3, worn)));
    Some(free.unwrap_or(best)).map(|i| (i.1, i.2))
}

/// Before the name of the unit that wears a piece, at the end of its label.
const WORN: &str = " (worn by ";

/// Is this the label of a free copy of a worn piece? Only a free one shows its type ("accessory"),
/// and how many there are ("X2") may differ.
fn same_piece(free: &str, worn: &str) -> bool {
    let count = |w: &&str| w.strip_prefix('X').is_some_and(|n| n.parse::<u32>().is_ok());
    let words = |l| str::split_whitespace(l).filter(move |w| !count(w));
    let (mut worn, mut types) = (words(worn).peekable(), 0);
    for w in words(free) {
        if worn.next_if_eq(&w).is_none() {
            types += if w.chars().all(|c| c.is_ascii_lowercase()) { 1 } else { 2 };
        }
    }
    worn.next().is_none() && types < 2
}

/// How well a label fits the text `t` (lowercase): the lower, the better.
fn rank(l: &str, t: &str, sure: bool) -> Option<u8> {
    let word = |c: Option<char>| c.is_some_and(char::is_alphabetic);
    let l = l.trim_start_matches(['~', '»', '·']);
    let l = l.strip_prefix("(on) ").or(l.strip_prefix("(off) ")).unwrap_or(l);
    // Who wears a piece is no part of its name.
    let l = if t.contains(WORN) { l } else { l.split_once(WORN).map_or(l, |s| s.0) }.to_lowercase();
    let whole = |i: usize| !word(l[..i].chars().next_back()) && !word(l[i + t.len()..].chars().next());
    let at = l.match_indices(t).map(|m| m.0).find(|i| whole(*i)).or_else(|| l.match_indices(t).map(|m| m.0).find(|i| !sure && !word(l[..*i].chars().next_back())))?;
    Some(match at {
        _ if l == t => 0,
        // The whole name before a number: "Soldier 90/90" for "Soldier", not "Soldier A 90/90".
        0 if l[t.len()..].strip_prefix(' ').is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit())) => 1,
        0 if whole(0) => 2,
        0 => 3,
        _ if l.starts_with('[') => 5,
        _ => 4,
    })
}

/// The button of the list row labeled `t` at `p`, if only the name shows and the button is cut off
/// at the edge of the list: `all` is the view of the whole list, where the row is tapped on that
/// button. A row that is a button itself is tapped on its visible part, above or below its middle.
fn cut_off(all: &str, t: &str, p: (f32, f32)) -> Option<(f32, f32)> {
    let mut list = all.lines().next()?.split_once(" list ")?.1.split(' ').map_while(|v| v.parse::<f32>().ok());
    let (y0, y1) = (list.next()?, list.next()?);
    let t = t.to_lowercase();
    let far = |q: &(f32, f32)| (q.0 - p.0).hypot(q.1 - p.1);
    let q = parse_screen(all).iter().filter(|i| rank(&i.3, &t, false).is_some()).map(|i| (i.1, i.2)).min_by(|a, b| far(a).total_cmp(&far(b)))?;
    ((y0..=y1).contains(&p.1) && !(y0..=y1).contains(&q.1) && (q.0 - p.0).abs() > 1.0).then_some(q)
}

/// The point of the item that this label, which may say more now, fits best; None if there are two.
/// A counter over the edge of the list ("91 1000") may have been a part of the label there, so the
/// words will do.
fn only(items: &Items, label: &str) -> Option<(f32, f32)> {
    let label = label.to_lowercase();
    let mut same: Vec<_> = items.iter().filter_map(|i| Some((rank(&i.3, &label, true)?, i))).collect();
    if same.is_empty() {
        let has = |i: &str, w: &str| i.to_lowercase().split_whitespace().any(|x| x == w);
        let words: Vec<&str> = label.split_whitespace().filter(|w| w.contains(char::is_alphabetic)).collect();
        same.extend(items.iter().filter(|i| words.iter().all(|w| has(&i.3, w))).map(|i| (0, i)));
    }
    same.sort_by_key(|i| i.0);
    same.first().filter(|a| same.get(1).is_none_or(|b| a.0 < b.0)).map(|(_, i)| (i.1, i.2))
}

/// The stones for an esper, of which only the middle one can be tapped, between two arrows.
#[derive(Debug, PartialEq)]
struct Ring { middle: (f32, f32), name: String, left: Vec<String>, arrows: [(f32, f32); 2] }

/// What to do with the ring to find a stone.
#[derive(Debug, PartialEq)]
enum Turn { There, Around, Arrow(usize) }

/// `seen`: the stone that was in the middle first, and whether another one was since then.
fn turn(r: &Ring, t: &str, seen: &mut Option<(String, bool)>) -> Turn {
    let is = |n: &str| n.eq_ignore_ascii_case(t);
    let (first, moved) = seen.get_or_insert_with(|| (r.name.clone(), false));
    let start = *first == r.name;
    if is(&r.name) {
        Turn::There
    } else if start && *moved {
        Turn::Around
    } else {
        *moved |= !start;
        // The arrow on the left brings the next stone from the right.
        Turn::Arrow(usize::from(r.left.iter().any(|n| is(n))))
    }
}

/// Print a line at once: what comes after it may end the program.
fn say(line: String) {
    println!("{line}");
    #[cfg(test)]
    fake::SAID.with_borrow_mut(|s| s.push(line));
}

/// Name of a stone without its number: "Red Magicite X0 EXP x1.5".
fn stone(label: &str) -> &str {
    label.split(" X").next().unwrap_or(label)
}

/// Whether an item raises an esper.
fn is_stone(item: &str) -> bool {
    ["esper ore", "magicite shard", "cite"].iter().any(|w| item.to_lowercase().ends_with(w))
}

/// How the page begins that a skill like Libra opens.
const LIBRA: &str = "BattleLibra";

/// How the screen with the ring of stones begins.
const STONES: &str = "BeastMixScene ";
/// Which stone comes after which, as it was seen: "Red Megacite\tRed Magicite".
const NEXT: &str = "stones";

/// The arrow that brings a stone from here to there on the shorter way, and how often to tap it.
fn arrows(next: &str, from: &str, to: &str) -> Option<(usize, u32)> {
    let far = |after: &dyn Fn(&str) -> Option<String>| {
        let mut at = from.to_string();
        (1..100).find(|_| after(&at).is_some_and(|n| { at = n; at.eq_ignore_ascii_case(to) }))
    };
    let pairs: Vec<(&str, &str)> = next.lines().filter_map(|l| l.split_once('\t')).collect();
    let on = far(&|s| pairs.iter().find(|p| p.0 == s).map(|p| p.1.into()));
    let back = far(&|s| pairs.iter().find(|p| p.1 == s).map(|p| p.0.into()));
    [on.map(|n| (0, n)), back.map(|n| (1, n))].into_iter().flatten().min_by_key(|way| way.1)
}

fn ring(screen: &str) -> Option<Ring> {
    let items = parse_screen(screen);
    let arrow = |n: &str| items.iter().find(|i| i.3 == n).map(|i| (i.1, i.2)).filter(|_| screen.starts_with(STONES));
    let arrows = [arrow("arrow_large_l")?, arrow("arrow_large_r")?];
    let half = (arrows[0].0 + arrows[1].0) / 2.0;
    // The middle one may be listed by its name, which stands lower.
    let row: Vec<_> = items.iter().filter(|i| i.1 > arrows[0].0 && i.1 < arrows[1].0 && (-40.0..90.0).contains(&(i.2 - arrows[0].1))).collect();
    let middle = row.iter().find(|i| (i.1 - half).abs() < 40.0)?;
    Some(Ring { middle: (middle.1, arrows[0].1), name: stone(&middle.3).into(), left: row.iter().filter(|i| i.1 < middle.1).map(|i| stone(&i.3).into()).collect(), arrows })
}

/// Whether a page of the results of a quest, a lost battle, or a fight on a map is open.
fn results(screen: &str) -> bool {
    ["Result", "WaveResult", "MissionResult", "RaidResult", "BattleGameOver"].iter().any(|s| screen.starts_with(s)) || fight_over(screen)
}

fn arena_results(screen: &str) -> bool {
    ["RbResultScene ", "RbResultPointScene ", "RbResultRankingScene "].iter().any(|s| screen.starts_with(s))
}

/// What the agent tells of a duel under its screen: "duel: your turn, 47 s left, the first one: only 3 units play, 1 did".
fn duel(screen: &str) -> Option<&str> {
    screen.lines().find_map(|l| l.strip_prefix("duel: "))
}

/// Whether the field of a battle is open.
fn field(screen: &str) -> bool {
    screen.split(' ').next().is_some_and(|s| s.ends_with("BattleScene"))
}

/// Whether the menu of a unit in a fight is open: its skills or items.
fn unit_menu(screen: &str) -> bool {
    screen.starts_with("BattleAbilityMenu") || screen.starts_with("BattleItemMenu")
}

/// The reply to `a`: everything that is drawn, also beyond the edge of a list, and where a list begins that can have more
/// rows than that.
fn drawn(reply: &str) -> (Items, Option<f32>) {
    let top = reply.lines().next().and_then(|l| l.split_once(" list ")?.1.split(' ').next()?.parse().ok());
    (parse_screen(&reply.replace(" @", " ")), top)
}

/// A row of the menu of a unit without what tells that it cannot be used now.
fn row_of(label: &str) -> String {
    let label = [" (LB gauge low)", " (MP low)", " (can't evoke)"].iter().fold(label.trim_start_matches('~').to_string(), |l, why| l.replace(why, ""));
    // Nor that it was taken already, by a skill that casts several: "+pick1".
    if label.contains("+pick") { label.split(' ').filter(|w| !w.starts_with("+pick")).collect::<Vec<_>>().join(" ") } else { label }
}

/// The whole lists of skills that were read in the fight that is on.
const LISTS: &str = "lists";

/// Where the choices begin in the menu of a unit: over them stand the enemy, the unit and its MP.
fn choices(items: &Items) -> Option<usize> {
    items.iter().position(|i| i.3.starts_with("mp ")).map(|i| i + 1)
}

/// Whether the result of a fight on a map shows; the map comes back after a tap.
fn fight_over(screen: &str) -> bool {
    screen.starts_with("EncountBattle") && parse_screen(screen).iter().any(|i| i.3 == "battle_result")
}

/// The button that closes a page that only tells something, like a recipe that was won or a page of help: no
/// question.
fn only_tells(items: &Items) -> Option<(f32, f32)> {
    let at = |what: &str| items.iter().find(|i| i.3 == what).map(|i| (i.1, i.2));
    at("[tuto_close_btn]").or(at("ok")).filter(|_| !["no", "cancel", "return", "yes"].iter().any(|b| at(b).is_some()))
}

/// Whether the first visit of a town begins with a scene: somebody talks, or walks about before that.
fn opening(screen: &str) -> bool {
    let items = parse_screen(screen);
    screen.starts_with("MapScene") && (talks(&items) || !items.iter().any(|i| i.3 == "townmenu"))
}

/// Whether somebody talks, or a scene runs that can be skipped.
fn talks(items: &Items) -> bool {
    items.iter().any(|i| i.3 == "skip" || i.3.starts_with('»'))
}

/// Whether the map is there to walk on: no talk or question covers it.
fn on_map(screen: &str) -> bool {
    screen.starts_with("MapScene") && !parse_screen(screen).iter().any(|i| i.3.starts_with('»'))
}

/// Where to tap to go on from such a page: many have no button. None at a question, like the one
/// to go on for lapis, and after the last page.
fn past_results(screen: &str) -> Option<(f32, f32)> {
    let items = parse_screen(screen);
    let at = |what: &[&str]| items.iter().find(|i| what.contains(&i.3.to_lowercase().as_str())).map(|i| (i.1, i.2));
    if at(&["yes", "no", "cancel"]).is_some() {
        return None;
    }
    let ok = at(&["ok"]);
    if screen.starts_with("RbResultRankingScene ") {
        return ok;
    }
    if arena_results(screen) {
        return ok.or_else(|| frame(screen).map(|(w, h)| (0.5 * w, 0.5 * h)));
    }
    if !results(screen) || ok.is_some() {
        return None;
    }
    at(&["next", "close"]).or_else(|| frame(screen).map(|(w, h)| (0.5 * w, 0.8 * h)))
}

/// A map move token: a direction letter and a tile count ("u3", "r12").
fn is_move(m: &str) -> bool {
    m.len() > 1 && m.starts_with(['u', 'd', 'l', 'r']) && m[1..].chars().all(|c| c.is_ascii_digit())
}

/// All commands but those of `MORE`.
const COMMANDS: [&str; 33] = ["hear", "raid", "colo", "auto", "gear", "sim", "esper", "awaken", "level", "s", "play", "turn", "tour", "mon", "num", "t", "h", "sw", "x", "hits", "k", "w", "n", "start", "i", "own", "st", "opt", "chain", "map", "mv", "go", "raw"];
/// Those that names hold too ("Edgar lv party 40", "10/10 arena", "view ranking"), `pull` and `type`.
const MORE: [&str; 10] = ["to", "party", "arena", "ranking", "pull", "type", "bag", "quest", "craft", "trophies"];

/// The words of a name, up to the next command; a quoted name may hold any word.
fn name<'a>(cmd: &str, a: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>) -> String {
    let mut words = vec![need(cmd, a.next())];
    while let Some(w) = a.next_if(|w| !COMMANDS.contains(w)) {
        words.push(w);
    }
    words.join(" ").replace(';', " ") // ';' separates agent commands
}

/// Timed tap "T@F" -> target and game frame.
fn timed(s: &str) -> Option<(&str, u32)> {
    let (t, f) = s.rsplit_once('@')?;
    Some((t, f.parse().ok().filter(|_| !t.is_empty())?))
}

/// Swipe direction "u", "d300", ... -> end point; anything else is a target.
fn direction(x: f32, y: f32, d: &str) -> Option<(f32, f32)> {
    let mut c = d.chars();
    let dir = c.next()?;
    let rest = c.as_str();
    let n = if rest.is_empty() { 400.0 } else { rest.parse().ok()? };
    match dir {
        'u' => Some((x, y - n)),
        'd' => Some((x, y + n)),
        'l' => Some((x - n, y)),
        'r' => Some((x + n, y)),
        _ => None,
    }
}

/// Agent screen -> what the LLM reads: scene name, then "id label" ("id x y label" with
/// coords; unlabeled buttons always show their point).
fn render(screen: &str, coords: bool) -> String {
    let mut lines = screen.lines();
    let mut o = format!("{}\n", lines.next().unwrap_or("").split(' ').next().unwrap_or("").trim_end_matches("Scene"));
    for l in lines {
        if !l.starts_with(|c: char| c.is_ascii_digit()) {
            let _ = writeln!(o, "{l}"); // info lines (e.g. exploration "map ...")
            continue;
        }
        let mut it = l.splitn(4, ' ');
        let (id, x, y, s) = (it.next().unwrap_or(""), it.next().unwrap_or(""), it.next().unwrap_or(""), it.next().unwrap_or(""));
        let _ = match (coords, s) {
            (true, _) => writeln!(o, "{id} {x} {y} {s}"),
            (_, "?") => writeln!(o, "{id} ?{x},{y}"),
            _ => writeln!(o, "{id} {s}"),
        };
    }
    o
}

/// A queued step: an agent command (gestures), a key by its Android code, or a wait in ms.
#[derive(Debug, PartialEq)]
enum Step { Agent(String), Key(u32), Wait(f32) }

/// All steps of a queue: mark the screen, run them, then wait for it to react and settle.
fn settled(queue: Vec<Step>) -> Vec<Step> {
    // `to` waits by itself, and first: with a mark it would wait for a change nobody caused.
    let travel = matches!(queue.first(), Some(Step::Agent(c)) if c.starts_with("to "));
    let mut steps: Vec<Step> = if travel { Vec::new() } else { vec![Step::Agent("m".into())] };
    steps.extend(queue);
    steps.push(Step::Agent(SETTLE.into()));
    steps
}

/// One invocation: queued input steps plus the latest known screen.
struct Session {
    dev: Box<dyn Host>,
    /// Last printed screen: what ids refer to.
    printed: Items,
    /// Whether that was a page of the web.
    page: bool,
    /// Latest agent reply, and whether it reflects the game right now.
    screen: String,
    live: bool,
    queue: Vec<Step>,
    coords: bool,
    /// Whether steps ran this invocation.
    ran: bool,
    /// Since when `play` only waits.
    waiting: Option<std::time::Instant>,
    /// The unit on the field that was swiped last: its menu may be open.
    opened: Option<(f32, f32)>,
    /// What the solver answered in this turn of `play`, by the question.
    solved: std::cell::RefCell<HashMap<String, String>>,
}

impl Session {
    /// Remember this screen, also for error output.
    fn keep(&mut self, screen: &str) {
        if frame(screen).is_some() {
            (self.screen, self.live) = (screen.to_string(), true);
            // A unit can learn a skill between two fights.
            if !screen.split(' ').next().is_some_and(|scene| scene.contains("Battle")) {
                let _ = std::fs::remove_file(cached(LISTS));
            }
            if screen.starts_with("UnitDetailScene ") {
                sim::note_unit(screen);
            }
            grow::note(screen);
            *LIVE.lock().unwrap_or_else(|e| e.into_inner()) = Some((self.screen.clone(), self.coords, cached("screen")));
        }
    }
    /// Take an agent reply: a screen, or "!error" optionally followed by the screen.
    fn accept(&mut self, out: String) {
        let (err, screen) = match out.strip_prefix('!') {
            Some(e) => e.split_once('\n').unwrap_or((e, "")),
            None => ("", out.as_str()),
        };
        self.keep(screen);
        if err == "frozen" {
            hold(); // also when the call only looks
            if !self.dev.wake() {
                die(HANGS);
            }
            // Taps that waited may have changed the screen.
            let now = self.dev.agent(SETTLE);
            self.keep(&now);
            die(if self.ran {
                "the game slept and is awake again: see below which steps were done, then go on"
            } else {
                "the game slept and is awake again; nothing was done: run the command again"
            });
        }
        if !err.is_empty() || !self.live {
            die(if err.is_empty() { "no reply from agent" } else { err });
        }
    }
    /// Go to a place. A window without a button that leads out closes with Android's Back.
    fn travel(&mut self, place: &str) {
        let to = || Step::Agent(format!("to {place}"));
        self.push(to());
        let mut out = self.dev.steps(settled(std::mem::take(&mut self.queue)));
        if out.starts_with("!no way out") {
            out = self.dev.steps(settled(vec![Step::Key(4), to()]));
        }
        self.ran = true;
        self.accept(out);
    }
    /// After a start of the game: through its title, a download that it needs, and the loading to Home.
    /// An error when a question stands before that: what follows `start` must not answer it.
    fn enter(&mut self) -> Result<(), &'static str> {
        const ASKED: Result<(), &str> = Err("start: this needs a decision");
        self.refresh();
        // The same question again, when the command is repeated.
        if self.screen.starts_with("ConfirmScene ") && ffbe_agent::asks(&self.screen) {
            return ASKED;
        }
        if !["Title", "Startup", "PostStartup", "Login", "Download", "DlcConfirm"].iter().any(|s| self.screen.starts_with(s)) {
            return Ok(());
        }
        // The download may take longer than one journey may.
        for _ in 0..5 {
            self.push(Step::Agent("to start".into()));
            let out = self.dev.steps(settled(std::mem::take(&mut self.queue)));
            self.ran = true;
            let late = out.strip_prefix("!the way took too long\n");
            self.accept(late.unwrap_or(&out).into());
            if late.is_none() {
                return if ffbe_agent::asks(&self.screen) { ASKED } else { Ok(()) };
            }
        }
        Err("start: the download is not over yet: start goes on with it")
    }
    /// Tap what has this label.
    fn press(&mut self, label: &str) {
        let at = self.button(label);
        self.tap(at);
    }
    fn look_again(&mut self) {
        let out = self.dev.agent("d 300 1500");
        self.accept(out);
    }
    /// What the screen shows, as soon as it does: a page can open late.
    fn until<T>(&mut self, shows: impl Fn(&str) -> Option<T>) -> Option<T> {
        for _ in 0..8 {
            if let Some(it) = shows(&self.screen) {
                return Some(it);
            }
            self.look_again();
        }
        shows(&self.screen)
    }
    /// Run queued steps in one round trip, then wait for the screen to react and settle.
    fn flush(&mut self) {
        if self.queue.is_empty() {
            return;
        }
        let out = self.dev.steps(settled(std::mem::take(&mut self.queue)));
        self.ran = true;
        self.waiting = None;
        self.accept(out);
    }
    /// Before a command that prints something else: run pending steps and show the screen
    /// if anything ran.
    fn settle_pending(&mut self) {
        self.flush();
        if self.ran {
            self.print(self.coords);
        }
    }
    /// Wait until the screen is another one than that which was printed last, or than that after the steps of this call, at most `ms`.
    fn changed(&mut self, ms: f32) {
        self.flush();
        // Some commands forget the last printed screen: then that of now counts.
        let printed = std::fs::read_to_string(cached("screen")).ok().filter(|s| !self.ran && frame(s).is_some());
        let before = printed.unwrap_or_else(|| self.screen.clone());
        self.wait_for(&format!("change {ms} {}", ffbe_agent::packed(&before, true)));
        if ffbe_agent::unchanged(&self.screen, &before) {
            say(format!("nothing has changed in {} s", ms / 1000.0));
        }
    }
    /// The screen that comes after something that the agent waits for.
    fn wait_for(&mut self, request: &str) {
        let out = self.dev.agent(request);
        if out.is_empty() {
            die("no reply from agent"); // the game has ended, for example
        }
        self.accept(out);
    }
    fn refresh(&mut self) {
        self.flush();
        if !self.live {
            let out = self.dev.agent("d");
            self.accept(out);
        }
    }
    /// Screen point for "x,y", an id of the last printed screen, or label text on the live
    /// screen (after earlier steps have run and settled).
    fn target(&mut self, t: &str) -> (f32, f32) {
        if let Some((x, y)) = t.split_once(',').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))) {
            return (x, y);
        }
        if let Ok(id) = t.parse::<usize>() {
            if self.page != ffbe_agent::on(&self.screen) {
                die("a page of the web has opened or closed since that screen was printed, so the number is that of another thing now");
            }
            return self.printed.iter().find(|i| i.0 == id).map(|i| (i.1, i.2)).unwrap_or_else(|| die(&format!("no id {id} on last screen (on a page of the web numbers count for one step: then use names)")));
        }
        self.refresh();
        // The menu of the last unit may still be closing: this is for the field below it.
        let listed = |mut items: Items| {
            items.drain(..choices(&items).unwrap_or(0));
            find_label(&items, t, false).is_some()
        };
        if unit_menu(&self.screen) && self.ran && !listed(parse_screen(&self.screen)) && !listed(self.all_rows()) {
            self.leave_menu();
        }
        if let Some(p) = self.turn_to(t) {
            return p;
        }
        // Not there yet? Let the screen settle and retry a few times, and wait longer while it
        // is still loading (it shows only pictures or nothing). A list goes on out of sight.
        let mut tries = 0;
        for _ in 0..20 {
            let items = parse_screen(&self.screen);
            if let Some(p) = find_label(&items, t, true).or_else(|| self.scroll_to(t, true)) {
                return p;
            }
            if find_label(&items, t, false).is_some() {
                break;
            }
            tries += i32::from(items.iter().any(|i| !i.3.starts_with('[')));
            if tries > 3 || tries > 0 && self.lists() {
                break;
            }
            let out = self.dev.agent("d 500 3000");
            self.accept(out);
        }
        let found = self.page_to(t).or_else(|| find_label(&parse_screen(&self.screen), t, false)).or_else(|| self.scroll_to(t, false));
        found.unwrap_or_else(|| die(&format!("no item matching '{t}'")))
    }
    /// `t`: tap this. A thing of a web page is pressed by its label: it can be out of sight, and the page can change at any moment.
    fn tap_on(&mut self, word: &str) {
        let id = word.parse::<usize>().ok();
        let (x, y) = self.button(word);
        let point = word.split_once(',').is_some_and(|(x, y)| x.parse::<f32>().is_ok() && y.parse::<f32>().is_ok());
        let items = if id.is_some() { self.printed.clone() } else { parse_screen(&self.screen) };
        // A bar can have the same middle as the button in it: the one whose label fits best is meant.
        let fits = |i: &&(usize, f32, f32, String)| id.map_or_else(|| rank(&i.3, &word.to_lowercase(), false).map(|r| (i.3.starts_with('·'), r)), |id| (i.0 == id).then_some((false, 0)));
        let item = items.iter().filter(|i| (i.1, i.2) == (x, y)).filter_map(|i| Some((fits(&i)?, i))).min_by_key(|i| i.0).map(|i| i.1);
        match item.filter(|_| ffbe_agent::on(&self.screen) && !point) {
            Some((.., label)) => {
                self.push(Step::Agent(format!("press {x} {y} {}", ffbe_agent::packed(label, true))));
                self.flush();
                say(format!("tapped {label}"));
                self.printed.clear(); // the page has moved: the numbers of later steps would be those of other things
            }
            None => self.push(Step::Agent(format!("t {x} {y}"))),
        }
    }
    /// The field of a web page for `type`, before a text of the same words.
    fn field_of(&mut self, word: &str) -> (f32, f32) {
        if word.parse::<usize>().is_ok() {
            return self.target(word);
        }
        self.refresh();
        let fields: Items = parse_screen(&self.screen).into_iter().filter(|i| i.3.ends_with("(field)") || i.3.contains(" (choice: ")).collect();
        find_label(&fields, word, false).unwrap_or_else(|| self.target(word))
    }
    /// `target` to tap or hold: a list row of which only the name shows is scrolled in first, because
    /// its button is cut off. Not with steps still to run: then the screen is another one.
    fn button(&mut self, t: &str) -> (f32, f32) {
        let p = self.target(t);
        let here = parse_screen(&self.screen).into_iter().find(|i| (i.1, i.2) == p && self.queue.is_empty());
        // No list on the field of a battle, nor on a page of the web.
        let Some((.., label)) = here.filter(|_| !field(&self.screen) && !ffbe_agent::on(&self.screen)) else { return p };
        let Some(q) = cut_off(&self.dev.agent("a"), &label, p) else { return p };
        self.scroll(&format!("pan {} {}", q.0, q.1));
        self.printed.clear(); // ids of later steps would tap what was there before
        only(&parse_screen(&self.screen), &label).unwrap_or_else(|| die(&format!("'{label}' was cut off, the list has moved to it: choose again")))
    }
    /// Wait until the menu of a unit has closed after a choice in it.
    fn leave_menu(&mut self) {
        for _ in 0..10 {
            if !unit_menu(&self.screen) {
                return;
            }
            let out = self.dev.agent("d 60 300");
            self.accept(out);
        }
    }
    /// Everything on the page, also what a list has beyond its edge.
    fn all_rows(&self) -> Items {
        drawn(&self.dev.agent("a")).0
    }
    /// Turn the stones for an esper until the one of this whole name can be tapped.
    fn turn_to(&mut self, t: &str) -> Option<(f32, f32)> {
        let t = stone(t);
        // Not for another button of the page.
        if !self.screen.starts_with(STONES) || !is_stone(t) {
            return None;
        }
        let (mut seen, mut last) = (None, None::<(String, usize)>);
        let mut next = std::fs::read_to_string(cached(NEXT)).unwrap_or_default();
        let mut way = ring(&self.screen).and_then(|r| arrows(&next, &r.name, t));
        let mut jumped = false;
        for _ in 0..80 {
            let Some(r) = ring(&self.screen) else {
                // Without arrows it is turning.
                let out = self.dev.agent("d 300 1500");
                self.accept(out);
                continue;
            };
            if let Some((from, arrow)) = last.take().filter(|l| l.0 != r.name) {
                let (one, other) = if arrow == 0 { (from, r.name.clone()) } else { (r.name.clone(), from) };
                next = next.lines().filter(|l| !l.starts_with(&format!("{one}\t"))).map(|l| format!("{l}\n")).collect::<String>() + &format!("{one}\t{other}\n");
                let _ = std::fs::write(cached(NEXT), &next);
            }
            // The whole known way at once; where that does not lead there, stone by stone.
            let (arrow, times) = match (turn(&r, t, &mut seen), way.take()) {
                (Turn::There, _) => return Some(r.middle),
                (Turn::Around, _) => break,
                (_, Some(way)) => {
                    jumped = true;
                    way
                }
                (Turn::Arrow(i), None) => {
                    if std::mem::take(&mut jumped) {
                        next.clear();
                        seen = None; // the full turn begins here
                    }
                    last = Some((r.name.clone(), i));
                    (i, 1)
                }
            };
            let (x, y) = r.arrows[arrow];
            let out = self.dev.agent(&format!("again {x} {y} {times};d 60 1500"));
            (self.ran, self.live) = (true, false);
            self.accept(out);
        }
        None
    }
    /// Scroll to an item that the game has drawn outside the screen (a stage on a map, a list
    /// row) and return its point once it is on screen.
    fn scroll_to(&mut self, t: &str, sure: bool) -> Option<(f32, f32)> {
        self.pan_to(|items| find_label(items, t, sure))
    }
    /// The same for what `find` takes.
    fn pan_to(&mut self, find: impl Fn(&Items) -> Option<(f32, f32)>) -> Option<(f32, f32)> {
        // A page of the web tells all that it has: nothing is to be scrolled, least of all the game below it.
        if ffbe_agent::on(&self.screen) {
            let now = self.dev.agent("d");
            self.accept(now);
            return find(&parse_screen(&self.screen));
        }
        let mut last = None;
        loop {
            let at = find(&self.all_rows())?;
            if last == Some(at) {
                return None; // the end of the map or list, or not scrollable
            }
            last = Some(at);
            self.scroll(&format!("pan {} {}", at.0, at.1));
            if let Some(p) = find(&parse_screen(&self.screen)) {
                return Some(p);
            }
        }
    }
    fn lists(&self) -> bool {
        drawn(&self.dev.agent("a")).1.is_some()
    }
    /// Page through a list that draws only the rows near the screen, down and then up; then
    /// down again for a part of a word, if one was seen.
    fn page_to(&mut self, t: &str) -> Option<(f32, f32)> {
        // A page of the web is whole already, and a list below it is none of its.
        if ffbe_agent::on(&self.screen) || !self.lists() || self.lacks(t) {
            return None;
        }
        // These are buttons, and no rows of a list.
        if ["close", "back", "ok", "return", "cancel", "yes", "no"].contains(&&*t.to_lowercase()) {
            return None;
        }
        let (mut seen, mut labels) = (false, Vec::new());
        for (sure, page) in [(true, "page 1"), (true, "page -1"), (false, "page 1")] {
            if !sure && !seen {
                break;
            }
            // Ends when a page brings nothing new; a full box of units has over a hundred pages.
            for _ in 0..400 {
                let items = parse_screen(&self.screen);
                if let Some(p) = find_label(&items, t, sure) {
                    return Some(p);
                }
                seen |= find_label(&items, t, false).is_some();
                labels.extend(items.into_iter().map(|i| i.3));
                // Timers tick, so only the words count.
                let words = |s: &str| s.replace(|c: char| c.is_ascii_digit(), "");
                let before = words(&self.screen);
                self.scroll(page);
                if words(&self.screen) == before {
                    break;
                }
            }
        }
        if !seen {
            self.know(&labels);
        }
        None
    }
    /// Whose list of skills is open: the unit's place on the field, when it was opened in this call, and its name.
    fn whose(&self) -> Option<String> {
        let ((x, y), items) = (self.opened?, parse_screen(&self.screen));
        let head = &items[..choices(&items).filter(|_| self.screen.starts_with("BattleAbilityMenu"))? - 1];
        Some(format!("#{x},{y} {}", head.iter().rfind(|i| !i.3.starts_with("res "))?.3))
    }
    /// Keep the whole list of skills that is open for the rest of this fight, as to page through it takes seconds.
    fn know(&self, labels: &[String]) {
        if let Some(whose) = self.whose() {
            let rows = labels.iter().map(|l| format!("{}\n", row_of(l))).collect::<String>();
            // The newest one stands first, and counts.
            let _ = std::fs::write(cached(LISTS), format!("{whose}\n{rows}{}", std::fs::read_to_string(cached(LISTS)).unwrap_or_default()));
        }
    }
    /// Whether the open list of skills is known and has nothing like this. It is another one when it shows a row that the
    /// known one lacks: after a Brave Shift, or when a skill lets several others be chosen.
    fn lacks(&self, t: &str) -> bool {
        let known = std::fs::read_to_string(cached(LISTS)).unwrap_or_default();
        let Some(whose) = self.whose() else { return false };
        let rows: Vec<&str> = known.lines().skip_while(|l| *l != whose).skip(1).take_while(|l| !l.starts_with('#')).collect();
        let items = parse_screen(&self.screen);
        let shown = &items[choices(&items).unwrap_or(0)..];
        shown.iter().all(|i| rows.contains(&&*row_of(&i.3))) && find_label(&rows.iter().map(|l| (0, 0.0, 0.0, l.to_string())).collect(), t, false).is_none()
    }
    fn scroll(&mut self, how: &str) {
        let out = self.dev.agent(&format!("m;{how};d 200 3000 400"));
        self.accept(out);
        // Portraits load as they come into view; until then their units have no name. Buttons
        // may have none for good.
        let mut same = 0;
        for _ in 0..10 {
            if same > 2 || parse_screen(&self.screen).iter().filter(|i| i.3 == "?").count() < 3 {
                break;
            }
            let before = self.screen.clone();
            let out = self.dev.agent("d 300 1500");
            self.accept(out);
            same += i32::from(self.screen == before);
        }
    }
    /// `n`: skip or read on through talk, films, results and summons.
    fn go_on(&mut self) {
        self.refresh();
        if self.screen.starts_with("RbResultRankingScene ") && past_results(&self.screen).is_none() {
            let out = self.dev.agent("d 250 6000 1500");
            self.accept(out);
        }
        // Skip a cutscene when offered, else tap the dialog; a short gap between lines
        // gets one more settle before giving up. A summon plays on at each tap, up to the
        // whole list of its results.
        let (mut waited, mut silent) = (false, 0);
        // A page of results that has not changed for so long does not go on.
        const STUCK: Duration = Duration::from_secs(4);
        let (results, mut same, mut since) = (results(&self.screen) || arena_results(&self.screen), 0, std::time::Instant::now());
        for step in 0..200 {
            let items = parse_screen(&self.screen);
            let at = |what: &str| items.iter().find(|i| i.3 == what).map(|i| (i.1, i.2));
            let shows = |scene: &str| self.screen.starts_with(scene);
            let aside = frame(&self.screen).map(|(w, h)| (0.5 * w, 0.9 * h)); // a tap on a unit shows its details
            let play = match at("Next") {
                _ if ["GachaEffect", "GachaVisionCardEffect", "UnitGet", "UnitExClassUp", "Sublimation"].into_iter().any(shows) => aside,
                None if shows("GachaResult") => aside,
                next if shows("GachaResult") && step == 0 => next,
                _ if shows("VisionCardDetail") && step > 0 => at("[tuto_close_btn]"),
                _ if shows("PictureTuto") => at("[tuto_close_btn]"),
                _ => None,
            };
            if let Some((x, y)) = play {
                waited = false;
                // The film of a summon is long and skips a piece at each tap. One tap at a time: the next
                // one could open the page of the unit that has come.
                let settle = if shows("GachaEffect") { "d 60 120" } else { "d 300 700" };
                let out = self.dev.agent(&format!("t {x} {y};{settle}")); // it never settles
                self.ran = true;
                self.accept(out);
                continue;
            }
            // What a skill like Libra shows about an enemy.
            if shows(LIBRA) {
                self.close_libra();
                if self.screen.starts_with(LIBRA) {
                    break;
                }
                continue;
            }
            if results {
                let Some((x, y)) = past_results(&self.screen).filter(|_| same < 4 || since.elapsed() < STUCK) else { break };
                let before = self.screen.clone();
                // A page gets its tap as soon as it takes one: that ends the count of its numbers, and the next one leads on.
                // The last page settles below.
                let page = before.split(' ').next().unwrap_or("");
                let tap = if arena_results(&before) { format!("t {x} {y};{SETTLE}") } else { format!("past {page} {x} {y};d 60 500 300") };
                let out = self.dev.agent(&format!("m;{tap}"));
                (self.ran, self.live) = (true, false);
                self.waiting = None;
                self.accept(out);
                same = if self.screen == before { same + 1 } else { 0 };
                if same == 0 {
                    since = std::time::Instant::now();
                }
                continue;
            }
            if !talks(&items) {
                if waited {
                    break;
                }
                // The agent takes 4 s or more for a scene that runs without words, which goes on, or for
                // a slow load.
                let start = std::time::Instant::now();
                let out = self.dev.agent("scene;d 100 2000");
                self.accept(out);
                silent += 1;
                waited = start.elapsed() < Duration::from_millis(4000) || silent > 5;
                continue;
            }
            (waited, silent) = (false, 0);
            // The agent taps each line and the skip button in the frame in which it shows.
            if self.read_on("talk;d 100 2000").error.is_some() {
                break; // it waits for a choice
            }
        }
        if results {
            let out = self.dev.agent(SETTLE);
            self.live = false;
            self.accept(out);
        }
    }
    /// Close the page that a skill like Libra opens over a battle.
    fn close_libra(&mut self) {
        let close = |s: &Session| parse_screen(&s.screen).iter().find(|i| i.3 == "libra_close").map(|i| (i.1, i.2)).filter(|_| s.screen.starts_with(LIBRA));
        for _ in 0..5 {
            let Some((x, y)) = close(self) else { return };
            self.push(Step::Agent(format!("t {x} {y}")));
            self.flush();
        }
    }
    fn push(&mut self, st: Step) {
        self.queue.push(st);
        self.live = false;
    }
    fn print(&self, coords: bool) {
        if parse_screen(&self.screen).is_empty() && self.dev.hung() {
            die(HANGS);
        }
        print!("{}", render(&self.screen, coords));
        let _ = std::fs::write(cached("screen"), &self.screen);
    }
}

/// What a call of the CLI needs of the game.
#[derive(Debug, PartialEq)]
enum Use {
    /// Its tables: that never waits, and works without the game (only `ranking live` needs it).
    Data,
    /// A look at it, which goes beside anything else.
    Look,
    /// It is touched: by one call at a time.
    Act,
}

/// A word that belongs to `tour`; "40,23" after `skip` is a tile.
fn of_tour(word: &str) -> bool {
    ["plan", "keys", "boss", "story", "skip"].contains(&word) || word.split_once(',').is_some_and(|(x, y)| [x, y].iter().all(|n| n.parse::<u16>().is_ok()))
}

fn use_of(args: &[String]) -> Use {
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["i" | "own" | "st" | "opt" | "chain" | "sim" | "mon" | "ranking", ..] => Use::Data,
        [] | ["s"] | ["hits" | "map" | "raw" | "bag" | "trophies" | "quest", ..] | ["craft", "list", ..] | ["w", "change" | "turn"] => Use::Look,
        ["w", "change" | "turn", ms] if ms.parse::<f32>().is_ok() => Use::Look,
        ["tour", ref words @ ..] if words.contains(&"plan") && words.iter().all(|w| of_tour(w)) => Use::Look,
        _ => Use::Act,
    }
}

/// The live screen, after the game and its agent are started where the call needs them: a lookup does not.
fn connected(dev: &dyn Host, needs: Use, hold: &dyn Fn()) -> Option<String> {
    if needs == Use::Data { None } else { dev.ensure_agent(hold) }
}

const OFFLINE: &str = "from Exvius Offline, FFBE ReVision may differ:\n";

/// Answer a lookup. FFBE ReVision keeps what monsters have and do on its server: the tables of Exvius Offline
/// tell it, where they have the same monster.
fn look_up(dev: &dyn Host, cmd: &str, q: &str) -> String {
    let request = format!("{cmd} {q}");
    let other = dev.other().filter(|_| cmd == "i");
    if let Some(other) = other.as_ref().filter(|_| ["foe ", "foes "].iter().any(|w| q.starts_with(w))) {
        let r = other.lookup(&request);
        // Poison comes first of what works.
        return if r.lines().all(|l| l.starts_with('!')) { r } else { format!("{OFFLINE}{}", r.replace("works: poison", "works: poison (a tenth of its HP each turn)")) };
    }
    let own = dev.lookup(&request);
    let Some(other) = other else { return own };
    // Its id and name, when the answer is one: "109001000 monster Hornet".
    fn monster(r: &str) -> Option<(&str, &str)> {
        r.lines().next()?.split_once(" monster ").filter(|r| !r.0.contains(' '))
    }
    // With a filter that only the server knows, the name alone tells which monster it is.
    let mut name = q;
    while let Some((rest, _)) = name.rsplit_once(" /").filter(|q| about_monsters(q.1)) {
        name = rest;
    }
    let plain = (name != q).then(|| dev.lookup(&format!("i {name}")));
    let Some(wanted) = monster(plain.as_ref().unwrap_or(&own)) else { return own };
    let r = other.lookup(&request);
    // For a name that it does not have it tells of one that is only like it.
    if monster(&r).is_some_and(|m| m.0 == wanted.0 || m.1 == wanted.1) {
        // Its skills can poison, too.
        let stats = |l: &&str| l.strip_prefix('L').is_some_and(|l| l.starts_with(|c: char| c.is_ascii_digit()));
        let works = r.lines().any(|l| stats(&l)) && !r.lines().filter(stats).any(|l| l.contains("poison+100%"));
        let poison = if works { "poison works: it takes a tenth of its HP each turn in FFBE ReVision\n" } else { "" };
        format!("{OFFLINE}{r}{poison}")
    } else {
        own
    }
}

/// Does this filter of `i` ask for what a monster does, drops, or has: "ai", "drop", "hp130"?
fn about_monsters(filter: &str) -> bool {
    let filter = filter.trim().to_lowercase();
    filter == "ai" || filter.starts_with("drop") || filter.strip_prefix("hp").is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit()))
}

/// Wait until no other call touches the game; the file is locked as long as it is open. The error tells which
/// call holds it.
fn alone(what: &str, patience: Duration) -> Result<std::fs::File, String> {
    let path = cached("acts");
    let mut file = std::fs::File::options().create(true).read(true).write(true).truncate(false).open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let start = std::time::Instant::now();
    while file.try_lock().is_err() {
        if start.elapsed() > patience {
            let since = file.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map_or(0, |t| t.as_secs());
            return Err(format!("nothing was done: `ffbe {}` has held the game for {since} s", std::fs::read_to_string(&path).unwrap_or_default().trim()));
        }
        wait_ms(20);
    }
    let _ = file.set_len(0).and_then(|()| file.write_all(what.as_bytes()));
    Ok(file)
}

/// Hold the game until this run ends.
fn hold() {
    static HELD: std::sync::OnceLock<std::fs::File> = std::sync::OnceLock::new();
    HELD.get_or_init(|| alone(&std::env::args().skip(1).collect::<Vec<_>>().join(" "), Duration::from_secs(20)).unwrap_or_else(|e| die(&e)));
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let coords = args.first().is_some_and(|a| a == "-c");
    if coords {
        args.remove(0);
    }
    // Also `play -h`: some commands take all that follows as a name.
    if args.first().is_some_and(|a| a == "help") || args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{HELP}");
        return;
    }
    // Before another call that is waited for changes it: ids are those that the caller saw.
    let last = std::fs::read_to_string(cached("screen")).unwrap_or_default();
    let needs = use_of(&args);
    if needs == Use::Act {
        hold();
    }
    let dev = host();
    let start = args.first().is_some_and(|a| a == "start");
    if start {
        dev.start();
    }
    let fresh = connected(&*dev, needs, &hold);
    let mut s = Session { dev, printed: parse_screen(&last), page: ffbe_agent::on(&last), screen: last, live: false, queue: Vec::new(), coords, ran: false, waiting: None, opened: None, solved: Default::default() };
    if let Some(live) = fresh {
        s.accept(live);
    }
    if start {
        s.enter().unwrap_or_else(|e| die(e));
    }
    let mut a = args.iter().skip(usize::from(start)).map(String::as_str).peekable();
    while let Some(cmd) = a.next() {
        match cmd {
            "s" => {}
            "start" => {
                s.flush();
                s.dev.start();
                s.dev.ensure_agent(&hold);
                (s.live, s.ran) = (false, true);
                s.enter().unwrap_or_else(|e| die(e));
            }
            "pull" => {
                let (from, to) = (need(cmd, a.next()), need(cmd, a.next()));
                s.settle_pending();
                let to = std::path::absolute(to).unwrap_or_else(|e| die(&format!("pull: {e}")));
                let to = to.to_str().unwrap_or_else(|| die("pull: bad local path"));
                println!("{}", s.dev.pull(from, to).unwrap_or_else(|e| die(&format!("pull: {}", e.trim()))).trim());
                return;
            }
            "mon" => {
                s.settle_pending();
                // Without this agent the game is not asked: `mon` starts nothing.
                let ask = |q: &str| if q == "d" && s.live { s.screen.clone() } else { s.dev.agent(&format!("v;{q}")).strip_prefix(AGENT_VER).map_or(String::new(), |d| d.trim_start().into()) };
                match mon::mon(&a.by_ref().collect::<Vec<_>>(), &ask) {
                    Ok(report) => println!("{report}"),
                    Err(e) => die(&e),
                }
                return;
            }
            "ranking" => {
                s.settle_pending();
                let ask = |q: &str| s.dev.lookup(q);
                let (copy, not_live) = match a.next() {
                    None => (ask("ranking"), None),
                    Some("live") => ranking::live(&ask, &|| std::thread::sleep(Duration::from_millis(400))),
                    Some(word) => die(&format!("ranking or ranking live, not '{word}'")),
                };
                let not_live = not_live.map_or(String::new(), |why| format!("not live: {why}"));
                match ranking::ranking(&copy, mon::here().1) {
                    Ok(report) => println!("{}", [report, not_live].join("\n").trim_end()),
                    Err(e) => die([e, not_live].join("\n").trim_end()),
                }
                return;
            }
            word @ ("bag" | "trophies" | "quest") => {
                s.settle_pending();
                let r = s.dev.agent(&format!("{word} {}", a.by_ref().collect::<Vec<_>>().join(" ").replace(';', " ")));
                if r.is_empty() {
                    die("no reply from agent");
                }
                print!("{r}");
                exit(i32::from(r.starts_with('!')));
            }
            "craft" if a.peek() == Some(&"list") => {
                s.settle_pending();
                s.craft(&a.by_ref().collect::<Vec<_>>()).unwrap_or_else(|e| die(&e));
                return;
            }
            "hits" => {
                s.settle_pending();
                print!("{}", s.dev.agent("hits"));
                return;
            }
            "map" => {
                s.settle_pending();
                let r = opt_ms(&mut a, 10.0);
                let out = s.dev.agent(&format!("map {r}"));
                print!("{out}");
                exit(i32::from(out.starts_with('!')));
            }
            "num" => {
                let n = need("num", a.next());
                if n != "max" && !n.parse::<u32>().is_ok_and(|n| (1..100_000).contains(&n)) {
                    die("num: a number or max expected");
                }
                s.refresh(); // the page with the slider may still open
                s.push(Step::Agent(format!("num {n}")));
            }
            "mv" => {
                let mut seq = Vec::new();
                while let Some(m) = a.next_if(|m| is_move(m)) {
                    seq.push(m);
                }
                if seq.is_empty() {
                    die("mv: moves like u3 r5 d2 expected");
                }
                s.push(Step::Agent(format!("mv {}", seq.join(" "))));
            }
            "go" => {
                let tile = |t: &str| t.split_once(',').and_then(|(x, y)| Some((x.parse::<i32>().ok()?, y.parse::<i32>().ok()?)));
                let to = match a.peek().and_then(|t| tile(t)) {
                    Some((x, y)) => {
                        a.next();
                        format!("{x} {y}")
                    }
                    None => name(cmd, &mut a),
                };
                s.push(Step::Agent(format!("g {to}")));
                s.flush();
                // A fight on the way can end without a command (some units attack as it starts):
                // take the walk up again from its result.
                for _ in 0..20 {
                    let Some((x, y)) = past_results(&s.screen).filter(|_| fight_over(&s.screen)) else { break };
                    s.push(Step::Agent(format!("t {x} {y}")));
                    s.flush();
                    if on_map(&s.screen) {
                        s.push(Step::Agent("g".into()));
                        s.flush();
                    }
                }
            }
            "to" => {
                let place = name(cmd, &mut a);
                s.travel(&place);
                if opening(&s.screen) {
                    s.go_on();
                }
            }
            "raw" => {
                s.settle_pending();
                print!("{}", s.dev.agent("r"));
                return;
            }
            "i" | "own" | "st" | "opt" | "chain" => {
                // ';' separates agent commands.
                let q = a.by_ref().collect::<Vec<_>>().join(" ").replace(';', " ");
                if q.trim().is_empty() && matches!(cmd, "i" | "chain") {
                    die(&format!("{cmd}: missing name"));
                }
                s.settle_pending();
                let r = look_up(&*s.dev, cmd, &q);
                if r.is_empty() {
                    die("no reply from agent");
                }
                print!("{r}");
                exit(i32::from(r.starts_with('!')));
            }
            "sim" => {
                let q = a.by_ref().collect::<Vec<_>>().join(" ").replace(';', " ");
                s.settle_pending();
                s.sim(q.trim()).unwrap_or_else(|e| die(&e)).iter().for_each(|l| println!("{l}"));
                return;
            }
            "esper" | "awaken" | "level" | "gear" | "party" | "auto" | "raid" | "colo" | "arena" | "craft" => {
                s.flush();
                let words: Vec<&str> = a.by_ref().collect();
                match cmd { "esper" => s.esper(&words), "awaken" => s.awaken(&words), "craft" => s.craft(&words), "gear" => s.gear(&words), "party" => s.party(&words), "auto" => s.auto(&words), "raid" => s.raid(&words), "colo" => s.colo(&words), "arena" => s.arena(&words), _ => s.level(&words) }.unwrap_or_else(|e| die(&e));
                // The game is on another page than the last one that was printed: its ids are no longer good.
                let _ = std::fs::remove_file(cached("screen"));
                return;
            }
            "n" => s.go_on(),
            "hear" => s.hear(),
            "play" => {
                let mut words: Vec<&str> = a.by_ref().collect();
                let mut flag = |w: &str| words.iter().position(|x| *x == w).map(|i| words.remove(i)).is_some();
                let (all, anyway, plan, steal) = (flag("all"), flag("anyway"), flag("plan"), flag("steal"));
                let party = play::party_word(&mut words);
                s.play(&play::Order { name: words.join(" ").replace(';', " "), all, anyway, plan, steal, party });
            }
            "turn" => {
                let words: Vec<&str> = std::iter::from_fn(|| a.next_if(|w| play::turn::is_part(w))).collect();
                // "1=Auto Crossbow" without quotes would do half of the turn.
                if let Some(w) = a.peek().filter(|w| !COMMANDS.contains(w) && !MORE.contains(w)) {
                    die(&format!("turn: '{w}' is no PLACE=SKILL: a skill with a space in its name needs quotes, '1=Auto Crossbow'. Nobody has acted"));
                }
                s.planned_turn(&words);
            }
            "tour" => {
                let words: Vec<&str> = std::iter::from_fn(|| a.next_if(|w| of_tour(w))).collect();
                s.tour(&words.iter().filter(|w| !["plan", "skip"].contains(w)).map(|w| format!(" {w}")).collect::<String>(), words.contains(&"plan"));
                if words.contains(&"plan") && a.peek().is_none() {
                    return;
                }
            }
            "w" if a.next_if_eq(&"change").is_some() => {
                let ms = opt_ms(&mut a, 60_000.0).min(600_000.0);
                s.changed(ms);
            }
            "w" if a.next_if_eq(&"turn").is_some() => {
                let ms = opt_ms(&mut a, 120_000.0).min(600_000.0);
                s.flush();
                s.wait_for(&format!("mine {ms}"));
            }
            "w" => {
                let t = need("w", a.next()).parse::<f32>().ok().filter(|t| (0.0..=600000.0).contains(t));
                let t = t.unwrap_or_else(|| die("w: milliseconds (0-600000) expected"));
                s.push(Step::Wait(t));
            }
            "k" => {
                let code = match need("k", a.next()) {
                    "back" => 4,
                    "home" => 3,
                    "menu" => 82,
                    "enter" => 66,
                    x => x.parse().unwrap_or_else(|_| die(&format!("k: unknown key '{x}'"))),
                };
                s.push(Step::Key(code));
            }
            "t" => {
                s.tap_on(need(cmd, a.next()));
            }
            "type" => {
                let (x, y) = s.field_of(need(cmd, a.next()));
                let text = need(cmd, a.next()).replace([';', '\n', '\r'], " ");
                s.push(Step::Agent(format!("type {x} {y} {text}")));
                s.flush();
                s.printed.clear(); // as after a press
            }
            "x" => {
                let mut taps = String::new();
                while let Some((t, f)) = a.peek().and_then(|m| timed(m)) {
                    a.next();
                    let (x, y) = s.target(t);
                    let _ = write!(taps, " {x} {y} {f}");
                }
                if taps.is_empty() {
                    die("x: T@FRAME expected, for example x 3@0 4@22");
                }
                s.push(Step::Agent(format!("x{taps}")));
                s.flush();
                s.close_libra();
            }
            "h" => {
                let (x, y) = s.button(need(cmd, a.next()));
                let ms = opt_ms(&mut a, 800.0);
                s.push(Step::Agent(format!("t {x} {y} {ms}")));
            }
            "sw" => {
                let (x, y) = s.target(need(cmd, a.next()));
                let d = need(cmd, a.next());
                let (ex, ey) = direction(x, y, d).unwrap_or_else(|| s.target(d));
                s.opened = Some((x, y));
                let ms = opt_ms(&mut a, if field(&s.screen) { 200.0 } else { 300.0 });
                s.push(Step::Agent(format!("s {x} {y} {ex} {ey} {ms}")));
            }
            x => die(&format!("unknown command '{x}' (ffbe -h)")),
        }
    }
    s.refresh();
    s.print(coords);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screens_parse_into_frame_and_items() {
        let s = "Home 900 1600\n0 98 1510 home\n1 852 56 ?\n";
        assert_eq!(frame(s), Some((900.0, 1600.0)));
        assert_eq!(parse_screen(s), vec![(0, 98.0, 1510.0, "home".to_string()), (1, 852.0, 56.0, "?".to_string())]);
        assert_eq!(frame("nc: connect: Connection refused\n"), None);
    }

    #[test]
    fn a_ring_of_stones_that_is_known_is_turned_at_once() {
        const NAMES: [&str; 6] = ["Red Megacite", "Blue Megacite", "Green Megacite", "Red Magicite", "Blue Magicite", "Green Magicite"];
        // How many requests turn the ring from its first stone to this one.
        let turns = |to: &str| {
            let page = |at: usize| format!("{STONES}900 1600\n0 32 1410 arrow_large_l\n1 143 1410 {} X1\n2 450 1477 {} X1\n3 756 1410 {} X1\n4 867 1410 arrow_large_r\n", NAMES[(at + 5) % 6], NAMES[at % 6], NAMES[(at + 1) % 6]);
            let at = std::cell::Cell::new(0);
            let (mut s, asked) = fake::game(&page(0), move |cmd| {
                let words: Vec<&str> = cmd.split(&[' ', ';']).collect();
                let n: usize = words[3].parse().unwrap();
                at.set(at.get() + if words[1] == "32" { n } else { 5 * n });
                page(at.get())
            });
            assert_eq!(s.turn_to(to), Some((450.0, 1410.0)));
            assert!(ring(&s.screen).unwrap().name == to);
            let asked = asked.borrow().len();
            asked
        };
        let _ = std::fs::remove_file(cached(NEXT));
        assert_eq!(["Blue Magicite", "Blue Magicite", "Green Magicite", "Red Magicite"].map(turns), [4, 1, 1, 1]);
        std::fs::write(cached(NEXT), "Red Megacite\tRed Magicite\n").unwrap();
        assert_eq!(turns("Red Magicite"), 3, "a wrong note is dropped");
        assert_eq!(["Red Magicite", "Red Magicite"].map(turns), [3, 1]);
        std::fs::write(cached(NEXT), "Red Magicite\tRed Megacite\n").unwrap();
        assert_eq!(turns("Red Magicite"), 5, "it comes by its first stone again");
    }

    #[test]
    fn the_help_tells_of_each_command() {
        let told = |c: &&str| HELP.lines().any(|l| l.strip_prefix(' ').and_then(|l| l.split(' ').next()) == Some(*c));
        let untold: Vec<&str> = COMMANDS.into_iter().chain(MORE).filter(|c| !told(c)).collect();
        assert!(untold.is_empty(), "{untold:?}");
    }

    #[test]
    fn a_town_opens_with_a_scene() {
        let map = |label: &str| format!("MapScene 900 1600\n0 450 800 npc 9,9\n1 90 90 {label}\n");
        assert_eq!(["townmenu", "skip", "»Who goes there?", "minimap"].map(|l| opening(&map(l))), [false, true, true, true]);
        assert!(opening("MapScene 900 1600\n0 90 90 townmenu\n1 90 190 skip\n") && !opening("AreaScene 900 1600\n0 90 90 return\n"));
    }

    #[test]
    fn a_name_takes_words_up_to_the_next_command() {
        let words = |s: &str| {
            let mut a = s.split('|').peekable();
            (name("to", &mut a), a.count())
        };
        assert_eq!(words("earth|shrine|t|Next"), ("earth shrine".into(), 2));
        assert_eq!(words("the|road|to|terra"), ("the road to terra".into(), 0));
        assert_eq!(words("Edgar|lv|party|40"), ("Edgar lv party 40".into(), 0));
        assert_eq!(words("home|mon"), ("home".into(), 1));
        assert_eq!(words("quest Route S;x|s"), ("quest Route S x".into(), 1));
    }

    #[test]
    fn the_stones_of_an_esper_stand_between_two_arrows() {
        let s = "BeastMixScene 900 1600\n0 90 270 return\n1 32 1410 arrow_large_l\n2 143 1410 Orange Esper Ore X0\n3 258 1410 Violet Esper Ore X0\n4 450 1477 White Magicite X3 EXP x1.5\n5 756 1410 Red Magicite X0 EXP x1.5\n6 867 1410 arrow_large_r\n";
        let left = vec!["Orange Esper Ore".to_string(), "Violet Esper Ore".to_string()];
        assert_eq!(ring(s), Some(Ring { middle: (450.0, 1410.0), name: "White Magicite".into(), left, arrows: [(32.0, 1410.0), (867.0, 1410.0)] }));
        let next = "A\tB\nB\tC\nC\tD\nD\tE\nE\tA\n";
        assert_eq!([("A", "c"), ("A", "D"), ("B", "A"), ("A", "X"), ("X", "A")].map(|(from, to)| arrows(next, from, to)), [Some((0, 2)), Some((1, 2)), Some((1, 1)), None, None]);
        assert_eq!(arrows("A\tB\nB\tC\n", "C", "A"), Some((1, 2)), "a part of the ring is enough");
        assert_eq!(ring(&s.replace("BeastMixScene", "BeastMixScrlScene")), None, "the page of the number has arrows of its own");
        assert_eq!(stone("Violet Esper Ore X0 CP x1.5"), "Violet Esper Ore");
        assert_eq!(ring(&s.replace("6 867 1410 arrow_large_r\n", "")), None);
    }

    #[test]
    fn the_ring_turns_to_a_stone_or_once_around() {
        let names = ["Magicite Shard", "Magicite", "Red Magicite", "Blue Magicite", "Green Magicite", "White Magicite"];
        // The taps that do nothing; how many it takes to an end, and which end.
        let find = |t: &str, from: usize, dead: &[usize]| {
            let (mut at, mut seen) = (from, None);
            for taps in 0..20 {
                let name = |i: usize| names[i % names.len()].to_string();
                let r = Ring { middle: (0.0, 0.0), name: name(at), left: vec![name(at + 4), name(at + 5)], arrows: [(0.0, 0.0); 2] };
                match turn(&r, t, &mut seen) {
                    Turn::Arrow(_) if dead.contains(&taps) => {}
                    Turn::Arrow(0) => at = (at + 1) % names.len(),
                    Turn::Arrow(_) => at = (at + 5) % names.len(),
                    end => return Some((taps, end)),
                }
            }
            None
        };
        assert_eq!(find("magicite", 1, &[]), Some((0, Turn::There)));
        assert_eq!(find("Blue Magicite", 0, &[]), Some((3, Turn::There)));
        assert_eq!(find("White Magicite", 0, &[]), Some((1, Turn::There)), "on the left it is nearer");
        assert_eq!(find("Blue Magicite", 0, &[0, 2]), Some((5, Turn::There)), "taps that did nothing");
        assert_eq!(find("Pink Magicite", 0, &[]), Some((6, Turn::Around)));
    }

    #[test]
    fn labels_match_exact_then_prefix_then_substring() {
        let items = parse_screen("S 1 1\n0 1 1 [big Lasswell]\n1 2 2 Lasswell LB13% 365/400 cmd=attack\n2 3 3 rain\n3 4 4 Rain LB25%\n");
        assert_eq!(find_label(&items, "Rain", false), Some((3.0, 3.0)));
        assert_eq!(find_label(&items, "lasswell", false), Some((2.0, 2.0)));
        assert_eq!(find_label(&items, "lb25", false), Some((4.0, 4.0)));
        assert_eq!(find_label(&items, "big", false), Some((1.0, 1.0)));
        let pics = parse_screen("S 1 1\n0 1 1 [big Ochu]\n1 2 2 Defeat Ochu\n");
        assert_eq!(find_label(&pics, "ochu", false), Some((2.0, 2.0)), "plain labels before pictures");
        assert_eq!(find_label(&items, "nope", false), None);
        let gear = parse_screen("S 1 1\n0 1 1 Celestite Rod MAG +190 (worn by Hero Maria)\n1 2 2 Celestite Rod+ rod MAG +200\n2 3 3 Celestite Rod rod MAG +190\n3 4 4 Pendant DEF +5 (worn by Rain)\n4 5 5 Pendant+ accessory DEF +8\n5 6 6 Pendant (FFI) DEF +5\n");
        assert_eq!(find_label(&gear, "celestite rod", true), Some((3.0, 3.0)), "the copy that nobody wears");
        assert_eq!(find_label(&gear, "Celestite Rod MAG +190 (worn by Hero Maria)", true), Some((1.0, 1.0)), "unless the worn one is meant");
        assert_eq!(find_label(&gear, "pendant", true), Some((4.0, 4.0)), "another piece is no copy");
        let materia = parse_screen("S 1 1\n0 1 1 United As One Boost ATK X1 and MAG (worn by Rain)\n1 2 2 United As One Boost ATK X2 and MAG\n");
        assert_eq!(find_label(&materia, "united as one", true), Some((2.0, 2.0)), "however many are free");
        assert_eq!(find_label(&gear, "hero", true), None, "the wearer is no part of the name");
        assert_eq!(only(&gear, "Pendant DEF +5 (worn by Rain)"), Some((4.0, 4.0)));
        let skills = parse_screen("S 1 1\n0 1 1 Curada Restore HP\n1 2 2 Cura Restore HP\n");
        assert_eq!(find_label(&skills, "cura", false), Some((2.0, 2.0)));
        assert_eq!((find_label(&skills, "cur", true), find_label(&skills, "cur", false)), (None, Some((1.0, 1.0))));
        let names = parse_screen("S 1 1\n0 1 1 Boost accuracy\n1 2 2 Embracer of Freedom Sabin lv 1\n2 3 3 ~Curada\n3 4 4 ~Rain LB25%\n");
        assert_eq!((find_label(&names, "cura", true), find_label(&names, "sabin", true)), (None, Some((2.0, 2.0))));
        assert_eq!(find_label(&names, "rain lb", true), Some((4.0, 4.0)));
        assert_eq!(find_label(&parse_screen("S 1 1\n0 1 1 Akstar & Cleome lv 7\n"), "leo", false), None);
        let options = parse_screen("S 1 1\n0 1 1 Auto Battle Settings\n1 2 2 (off) Auto\n2 3 3 (on) Repeat\n");
        assert_eq!(["auto", "repeat"].map(|t| find_label(&options, t, true)), [Some((2.0, 2.0)), Some((3.0, 3.0))], "the mark is no part of the name");
    }

    #[test]
    fn a_button_of_a_page_goes_before_a_text_of_it() {
        let items = parse_screen("Page/duel/lobby 900 1600\n0 9 10 ·Ban\n1 9 20 ·Ban a unit\n2 9 30 Ban\n3 9 40 ~Cecil\n4 9 50 ·Cecil\n5 9 60 ·Your turn\n6 9 70 ·Kefka Lv. 80\n7 9 80 Pick Kefka Lv. 80\n");
        assert_eq!(["Ban", "Cecil", "your turn", "Kefka"].map(|t| find_label(&items, t, true)), [Some((9.0, 30.0)), Some((9.0, 40.0)), Some((9.0, 60.0)), Some((9.0, 80.0))]);
    }

    #[test]
    fn a_thing_of_a_page_is_pressed_by_its_label() {
        const PAGE: &str = "Page/duel 900 1600\n0 9 10 ·Search\n1 9 40 Search for a unit (field)\n2 9 90 Pick Edgar Lv. 60; Cyan, too\n3 9 2090 Order = Level (choice: Level | Name)\n4 9 300 Chests Quests Shop\n5 9 300 Quests\n";
        let tap = |word: &str| {
            let (mut s, asked) = fake::game(PAGE, |_| PAGE.into());
            (s.printed, s.page) = (parse_screen(PAGE), true);
            s.tap_on(word);
            s.flush();
            let asked = asked.borrow();
            (asked.iter().find(|a| a.contains("press") || a.contains("t 9")).unwrap().split(';').nth(1).unwrap().to_string(), fake::SAID.take())
        };
        let edgar = ("press 9 90 Pick Edgar Lv. 60\u{2} Cyan, too".to_string(), vec!["tapped Pick Edgar Lv. 60; Cyan, too".to_string()]);
        assert_eq!([tap("2"), tap("pick edgar"), tap("Cyan, too")], [edgar.clone(), edgar.clone(), edgar]);
        assert_eq!(tap("9,90"), ("t 9 90".into(), vec![]));
        assert_eq!([tap("quests").0, tap("4").0], ["press 9 300 Quests", "press 9 300 Chests Quests Shop"], "a button in the middle of its bar");
        let (mut s, asked) = fake::game("NewsScene 900 1600 list 300 1500\n0 9 9 News\n(a page of the web lies over a part of this)\n", |_| panic!("no list is paged"));
        assert!(s.page_to("nothing").is_none() && asked.borrow().is_empty());
        // What comes late is waited for, without a drag in the game below.
        let looks = std::cell::Cell::new(0);
        let (mut s, asked) = fake::game("Page/duel 900 1600\n0 9 10 ·Search\n", move |_| {
            looks.set(looks.get() + 1);
            if looks.get() < 3 { "Page/duel 900 1600\n0 9 10 ·Search\n".into() } else { PAGE.into() }
        });
        s.tap_on("Pick Edgar");
        assert!(asked.borrow().iter().any(|a| a.contains("press 9 90 Pick Edgar")) && !asked.borrow().iter().any(|a| a.contains("pan")), "{asked:?}");
        let field = |word: &str| {
            let mut s = fake::game(PAGE, |_| PAGE.into()).0;
            (s.printed, s.page) = (parse_screen(PAGE), true);
            s.field_of(word)
        };
        assert_eq!([field("Search"), field("order"), field("9,40"), field("1")], [(9.0, 40.0), (9.0, 2090.0), (9.0, 40.0), (9.0, 40.0)]);
    }

    #[test]
    fn a_change_is_waited_for_unless_it_has_come_already() {
        let (pick, same, ban) = ("Page/duel 900 1600\n0 9 9 ·Pick; 0:30\n", "Page/duel 900 1600\n0 9 9 ·Pick; 0:28\n", "Page/duel 900 1600\n0 9 9 ·Ban 0:30\n");
        // What was printed counts, not what shows by now; and what the steps of this call have brought.
        let wait = |ran: bool, later: &'static str| {
            std::fs::write(cached("screen"), pick).unwrap();
            let (mut s, asked) = fake::game(ban, move |_| later.into());
            s.ran = ran;
            s.changed(9000.0);
            let asked = asked.borrow().join(" / ");
            (ffbe_agent::packed(asked.strip_prefix("change 9000 ").unwrap(), false), s.screen, fake::SAID.take())
        };
        assert_eq!(wait(false, ban), (pick.into(), ban.into(), vec![]));
        assert_eq!(wait(false, same), (pick.into(), same.into(), vec!["nothing has changed in 9 s".into()]));
        assert_eq!(wait(true, pick), (ban.into(), pick.into(), vec![]));
        std::fs::remove_file(cached("screen")).unwrap();
        let (mut s, asked) = fake::game(ban, move |_| pick.into());
        s.changed(9000.0);
        assert!(asked.borrow()[0].ends_with(&ffbe_agent::packed(ban, true)), "nothing was printed: the screen of now counts");
        let args = |words: &[&str]| use_of(&words.iter().map(|w| w.to_string()).collect::<Vec<_>>());
        for looks in [&["w", "change", "900"][..], &["w", "change"], &["w", "turn", "900"], &["w", "turn"]] {
            assert_eq!(args(looks), Use::Look, "{looks:?}");
        }
        assert_eq!([args(&["w", "change", "900", "t", "Ban"]), args(&["w", "900"])], [Use::Act, Use::Act]);
    }

    #[test]
    fn a_covered_item_yields_to_one_of_the_same_name() {
        let popup = parse_screen("S 1 1\n0 1 1 ~return\n1 2 2 Rules\n2 3 3 return\n3 4 4 ~Cura\n4 5 5 Cura II\n");
        assert_eq!(find_label(&popup, "return", true), Some((3.0, 3.0)));
        assert_eq!(find_label(&popup, "cura", true), Some((4.0, 4.0)), "the exact name still wins");
        let foes = parse_screen("WaveBattleScene 900 1600\n0 1 1 Soldier A 90/90\n1 2 2 Soldier 90/90 +target\n");
        assert_eq!(["soldier", "soldier a"].map(|t| find_label(&foes, t, true)), [Some((2.0, 2.0)), Some((1.0, 1.0))], "the foe of that name before its lettered twin");
    }

    #[test]
    fn results_are_tapped_through_up_to_a_question() {
        let at = |s: &str| past_results(s);
        assert_eq!(at("ResultSummaryScene 900 1600\n0 450 90 Results\n1 450 1500 Next\n"), Some((450.0, 1500.0)));
        assert_eq!(at("ResultUnitExpScene 900 1600\n0 450 90 Results\n"), Some((450.0, 1280.0)));
        assert_eq!(at("BattleGameOverScene 900 1600\n0 450 778 battle_result\n"), Some((450.0, 1280.0)));
        assert_eq!(at("MissionResultDamageLogScene 900 1600\n0 450 1400 Close\n"), Some((450.0, 1400.0)));
        assert_eq!(at("RaidResultPointScene 900 1600\n0 700 1400 (New Companion) Repeat\n1 450 1500 Next\n"), Some((450.0, 1500.0)), "never again by itself");
        assert_eq!(at("BattleGameOverScene 900 1600\n0 450 300 Continue?\n1 250 900 no\n2 650 900 yes\n"), None);
        assert_eq!(at("GateMissionScene 900 1600\n0 90 270 return\n"), None);
        assert_eq!(at("EncountBattleScene 900 1600\n0 450 200 battle_result\n1 450 500 Potion x 1\n"), Some((450.0, 1280.0)));
        assert_eq!(at("EncountBattleScene 900 1600\n0 700 1540 menu\n"), None, "the fight goes on");
    }

    #[test]
    fn a_page_of_results_is_not_waited_for_while_its_numbers_count() {
        let count = std::cell::Cell::new(0);
        let (mut s, asked) = fake::game("ResultSummaryScene 900 1600\n0 450 90 gil 0\n1 450 1500 Next\n", move |_| {
            count.set(count.get() + 1);
            match count.get() {
                // The server takes its time: the page stays for more looks than a stuck one had.
                n @ 1..=8 => format!("ResultSummaryScene 900 1600\n0 450 90 gil {}\n1 450 1500 Next\n", n.min(2)),
                9 => "ResultUnitExpScene 900 1600\n0 450 90 Results\n".into(),
                10 => "ResultFriendRequestPopupScene 900 1600\n0 450 700 Send a request?\n1 250 900 no\n2 650 900 yes\n".into(),
                _ => "ResultFriendRequestPopupScene 900 1600\n0 250 900 no\n1 650 900 yes\n".into(),
            }
        });
        s.go_on();
        let summary = "m;past ResultSummaryScene 450 1500;d 60 500 300";
        assert_eq!(asked.borrow()[..9], [summary; 9]);
        assert_eq!(asked.borrow()[9..], ["m;past ResultUnitExpScene 450 1280;d 60 500 300", SETTLE], "the question stays open");
    }

    #[test]
    fn arena_results_advance_the_animating_score_and_leave_the_rankings_with_ok() {
        let animation = "RbResultScene 900 1600\n0 450 305 [rankingbattlebg_animation]\n";
        let points = "RbResultPointScene 900 1600\n0 450 605 rb_rankingpt_total 3760 rb_pt\n";
        let rankings = "RbResultRankingScene 900 1600\n0 450 605 No. 970 Player\n";
        assert_eq!(past_results(animation), Some((450.0, 800.0)));
        assert_eq!(past_results(&format!("{points}1 450 1400 ~ok\n")), Some((450.0, 800.0)));
        assert_eq!(past_results(&format!("{points}1 450 1400 ok\n")), Some((450.0, 1400.0)));
        assert_eq!(past_results(&format!("{rankings}1 450 1400 ~ok\n")), None);
        assert_eq!(past_results(&format!("{rankings}1 450 1400 ok\n")), Some((450.0, 1400.0)));
        assert_eq!(past_results("RbRankingScene 900 1600\n0 450 1400 rb_start\n"), None);
    }

    #[test]
    fn a_walk_goes_on_when_nothing_covers_the_map() {
        assert!(on_map("MapScene 900 1600\n0 90 270 minimap\n"));
        assert!(!on_map("MapScene 900 1600\n0 450 1200 »Do you wish to proceed?\n1 300 1400 Yes\n"));
        assert!(!on_map("MapMenuScene 900 1600\n0 90 270 return\n") && !on_map("EncountBattleScene 900 1600\n"));
    }

    #[test]
    fn timed_taps_split_at_the_last_at_sign() {
        assert_eq!(timed("Rain LB@367"), Some(("Rain LB", 367)));
        assert_eq!(timed("@5"), None);
        assert_eq!(timed("Rain@"), None);
    }

    #[test]
    fn swipe_directions_only_take_numbers() {
        assert_eq!(direction(100.0, 100.0, "u"), Some((100.0, -300.0)));
        assert_eq!(direction(100.0, 100.0, "r250"), Some((350.0, 100.0)));
        assert_eq!(direction(100.0, 100.0, "return"), None);
        assert_eq!(direction(100.0, 100.0, ""), None);
    }

    #[test]
    fn a_row_is_scrolled_in_when_its_button_is_cut_off() {
        let all = "ShopScene 900 1600 list 546 1352\n0 779 160 Refresh Stock\n1 786 1203 Master's Crown left 2\n2 786 1383 Garland's Cloak left 1 MAG +60\n3 786 2103 Garland's Mask\n";
        assert_eq!(cut_off(all, "garland's cloak", (437.0, 1309.0)), Some((786.0, 1383.0)), "only its name shows");
        assert_eq!(cut_off(all, "Garland", (437.0, 1309.0)), Some((786.0, 1383.0)), "the nearest of the name");
        assert_eq!(cut_off(all, "Master's Crown", (786.0, 1203.0)), None, "in full view");
        assert_eq!(cut_off(all, "Refresh Stock", (779.0, 160.0)), None, "outside of the list");
        assert_eq!(cut_off(all, "Garland's Cloak", (786.0, 1330.0)), None, "its button shows in part");
        assert_eq!(cut_off(&all.replace(" list 546 1352", ""), "Garland's Cloak", (437.0, 1309.0)), None, "no list");
        let row = |y, s: &str| (0, 786.0, y, s.to_string());
        let mut items = vec![row(700.0, "Garland's Mask left 1"), row(900.0, "Garland's Cloak left 1 MAG +60")];
        assert_eq!(only(&items, "Garland's Cloak left 1"), Some((786.0, 900.0)));
        assert_eq!(only(&items, "91 1000 Garland's Cloak left 1"), Some((786.0, 900.0)), "a counter lay over it");
        assert_eq!((only(&items, "91 1000 left 1"), only(&items, "91 1000")), (None, None));
        items.push(row(540.0, "Recipe for Garland's Cloak left 1"));
        assert_eq!(only(&items, "Garland's Cloak left 1"), Some((786.0, 900.0)), "a part of another name");
        items.push(row(1080.0, "Garland's Cloak left 1 MAG +60"));
        assert_eq!(only(&items, "Garland's Cloak left 1"), None, "which of the two?");
    }

    #[test]
    fn rendered_screen_drops_coords_except_for_unlabeled() {
        let s = "WaveBattleScene 900 1552\n0 98 1510 auto\n1 580 1332 ?\n";
        assert_eq!(render(s, false), "WaveBattle\n0 auto\n1 ?580,1332\n");
        assert_eq!(render(s, true), "WaveBattle\n0 98 1510 auto\n1 580 1332 ?\n");
    }

    #[test]
    fn queued_steps_are_marked_and_settled_except_for_a_journey() {
        let agent = |c: &str| Step::Agent(c.into());
        assert_eq!(settled(vec![Step::Key(4)]), [agent("m"), Step::Key(4), agent("d 250 6000 1500")]);
        assert_eq!(settled(vec![agent("to earth shrine")]), [agent("to earth shrine"), agent("d 250 6000 1500")]);
    }

    #[test]
    fn a_start_goes_on_to_home() {
        let (title, home) = ("TitleScene 900 1600\n0 450 90 Ver. 1.2.0\n", "HomeScene 900 1600\n0 98 1510 home\n");
        let to_home = format!("to start;{SETTLE}");
        let late = "!the way took too long\nDownloadScene 900 1600\n0 450 900 12%\n";
        assert!(fake::script(title, &[late; 5]).0.enter().is_err(), "it is not at Home");
        let (mut s, asked) = fake::script(title, &[late, home]);
        assert_eq!(s.enter(), Ok(()));
        assert_eq!((&asked.borrow()[..], s.screen.as_str()), (&[to_home.clone(), to_home][..], home));
        let question = "ConfirmScene 900 1600\n0 450 700 Resume the quest?\n1 250 900 no\n2 650 900 yes\n";
        let (mut s, asked) = fake::script(title, &[question]);
        assert!(s.enter().is_err() && s.enter().is_err(), "the rest of the line must not answer it, also the second time");
        assert_eq!((asked.borrow().len(), s.screen.as_str()), (1, question));
        let (mut s, asked) = fake::script("WaveBattleScene 900 1600\n0 450 90 turn 2\n", &[]);
        assert_eq!(s.enter(), Ok(()));
        assert!(asked.borrow().is_empty(), "a game that is on stays where it is");
    }

    #[test]
    fn a_scene_of_20_lines_takes_three_requests() {
        // Each line is printed letter by letter: a tap shows it whole, the next one goes on. The agent does
        // that by itself at `talk`.
        let read = std::cell::Cell::new(false);
        let (mut s, asked) = fake::game("", move |cmd| {
            read.set(read.get() || cmd.starts_with("talk"));
            format!("MapScene 900 1600\n0 98 1510 menu\n{}", if read.get() { "" } else { "1 450 1200 »Line 1\n" })
        });
        s.go_on();
        assert!(!s.screen.contains('»'));
        assert_eq!(*asked.borrow(), ["d", "talk;d 100 2000", "scene;d 100 2000"], "it took 42 with a request for each tap");
    }

    #[test]
    fn the_next_unit_is_looked_for_when_the_menu_has_closed() {
        let menu = "BattleAbilityMenuScene 900 1600\n0 450 90 Rain\n1 450 300 mp 18\n2 450 500 Fira Fire damage to all enemies mp 9 black 3\n3 450 1500 list_return\n";
        let battle = "WaveBattleScene 900 1600\n0 200 1200 Rain LB5% 9/9 18 cmd=magic\n1 600 1200 Lasswell LB5% 9/9 20 cmd=attack\n";
        let (mut s, asked) = fake::script("", &[menu, menu, battle]);
        s.push(Step::Agent("t 450 500".into()));
        assert_eq!(s.target("Lasswell"), (600.0, 1200.0));
        assert_eq!(asked.borrow()[1..], ["a", "d 60 300"]);
        // The unit itself, whose name stands over its menu.
        let (mut s, asked) = fake::script("", &[menu, menu, battle]);
        s.push(Step::Agent("t 450 500".into()));
        assert_eq!((s.target("Rain"), asked.borrow().len()), ((200.0, 1200.0), 3));
        // A skill further down the list is no reason to wait.
        let below = menu.replace("Fira Fire", "Cure Heal");
        let whole: &'static str = format!("{below}4 450 2500 @Fira Fire damage to all enemies mp 9 black 3\n").leak();
        let (mut s, asked) = fake::script("", &[below.clone().leak(), whole, whole, menu]);
        s.push(Step::Agent("s 200 1200 450 1200 200".into()));
        assert_eq!((s.target("Fira"), asked.borrow().len()), ((450.0, 500.0), 4));
        // One more choice of the same skill: its menu stays.
        let (mut s, asked) = fake::script("", &[menu]);
        s.push(Step::Agent("t 450 500".into()));
        assert_eq!((s.target("Fira"), asked.borrow().len()), ((450.0, 500.0), 1));
        // On the field nothing is cut off, so the list is not asked for.
        let (mut s, asked) = fake::script(battle, &[]);
        assert_eq!((s.button("Rain"), asked.borrow().len()), ((200.0, 1200.0), 0));
    }

    #[test]
    fn an_agent_that_another_call_has_just_started_is_not_started_again() {
        let held = std::cell::Cell::new(false);
        let (s, asked) = fake::script("", &["", concat!(env!("FFBE_AGENT_VER"), "MapScene 900 1600\n")]);
        assert_eq!(s.dev.ensure_agent(&|| held.set(true)).as_deref(), Some("MapScene 900 1600\n"));
        assert_eq!((held.get(), asked.borrow().len()), (true, 2));
    }

    #[test]
    fn a_lookup_does_not_connect_and_asks_the_other_game_about_monsters() {
        assert_eq!(["ai", "AI", "drop", "hp130", "hp", "fire", "new", "banner"].map(about_monsters), [true, true, true, true, false, false, false, false]);
        let (s, asked) = fake::script("", &["1 unit Rain\n"]);
        assert_eq!(connected(&*s.dev, Use::Data, &|| panic!("it waits")), None);
        assert_eq!(look_up(&*s.dev, "i", "rain"), "1 unit Rain\n");
        assert_eq!(*asked.borrow(), ["lookup: i rain"], "it is the only request");
        // For a query, with what ReVision tells of the name, and what Exvius Offline tells.
        let both = |q: &str, own: &'static str, other: &'static str| {
            let own = move |r: &str| if r.contains(" /") { "!on its server\n".into() } else { own.to_string() };
            look_up(&*fake::beside(own, fake::game("", |_| other.into()).0.dev), "i", q)
        };
        let (hornet, full) = ("7 monster Hornet\n", "7 monster Hornet\nhp120\n");
        let told = "from Exvius Offline, FFBE ReVision may differ:\n7 monster Hornet\nhp120\n";
        assert_eq!(["monster hornet", "7", "7 monster", "hornet /ai", "hornet /drop"].map(|q| both(q, hornet, full)), [told; 5]);
        assert_eq!(["hornet /hp120 /ai", "hornet /ai /hp120"].map(|q| both(q, hornet, full)), [told; 2]);
        // A version by its id is only in the tables of Exvius Offline.
        assert_eq!(both("foe 7", "!on its server\n", "7 Hornet: L9\nworks: poison blind\n"), format!("{OFFLINE}7 Hornet: L9\nworks: poison (a tenth of its HP each turn) blind\n"));
        assert_eq!(both("foes 1", "!on its server\n", "!no stage '1'\n"), "!no stage '1'\n");
        assert_eq!(both("foe 1,7", "!on its server\n", "!no monster '1'\n7 Hornet: L9\n"), format!("{OFFLINE}!no monster '1'\n7 Hornet: L9\n"));
        for other in ["!no match\n", "", "8 monster Horn\n"] {
            assert_eq!(["hornet", "hornet /ai"].map(|q| both(q, hornet, other)), [hornet, "!on its server\n"], "Exvius Offline does not have it");
        }
        assert_eq!(["hornet /new", "hornet /ai"].map(|q| both(q, if q.ends_with("new") { hornet } else { "!no match\n" }, full)), ["!on its server\n"; 2]);
        assert_eq!(both("rain", "1 unit Rain\n", "1 unit Rain\nof Exvius\n"), "1 unit Rain\n");
        let works = "poison works: it takes a tenth of its HP each turn in FFBE ReVision\n";
        let ends = |stats: &'static str| both("hornet", hornet, stats).ends_with(works);
        assert_eq!(["7 monster Hornet\nL9 hp120 res poison+30%\nLeaf Venom: inflict poison+100%\n", "7 monster Hornet\nL9 hp120 res fire+50% poison+100%\n", full].map(ends), [true, false, false], "only when it is known");
    }

    #[test]
    fn a_skill_that_a_unit_does_not_have_is_looked_for_once_in_a_fight() {
        const PAGES: [&str; 2] = ["1 450 400 Auto Crossbow Damage all enemies mp 3\n", "1 450 400 Chainsaw Damage all enemies mp 12\n"];
        let page = std::cell::Cell::new(0);
        let shifted = std::rc::Rc::new(std::cell::Cell::new(false));
        let other = shifted.clone();
        let (mut s, asked) = fake::game("BattleAbilityMenuScene 900 1600\n", move |cmd| {
            page.set(if cmd.contains("page 1") { 1 } else if cmd.contains("page -1") { 0 } else { page.get() });
            let head = if cmd == "a" { "BattleAbilityMenuScene 900 1600 list 300 1500" } else { "BattleAbilityMenuScene 900 1600" };
            format!("{head}\n0 60 90 Golem 900/900\n0 600 90 Edgar\n0 60 130 res Fire 50%\n0 450 200 mp 30\n{}", if other.get() { "1 450 400 Kick Damage one enemy mp 3\n" } else { PAGES[page.get()] })
        });
        let tries = |s: &mut Session, at: (f32, f32), skill: &str| {
            s.opened = Some(at);
            s.refresh();
            asked.borrow_mut().clear();
            let found = s.page_to(skill).is_some();
            (found, asked.borrow().iter().any(|a| a.contains("page")))
        };
        s.keep("MapScene 900 1600\n"); // a test before may have left its lists
        s.live = false;
        assert_eq!(tries(&mut s, (670.0, 1071.0), "Drill"), (false, true));
        assert_eq!(tries(&mut s, (670.0, 1071.0), "Drill"), (false, false), "at once");
        assert_eq!(tries(&mut s, (670.0, 1071.0), "chainsaw"), (true, true), "it has this one");
        assert_eq!(tries(&mut s, (225.0, 1394.0), "Drill"), (false, true), "another Edgar can have it");
        shifted.set(true);
        s.live = false;
        assert_eq!(tries(&mut s, (670.0, 1071.0), "Drill"), (false, true), "another list after a Brave Shift");
        s.keep("MapScene 900 1600\n");
        s.live = false;
        assert_eq!(tries(&mut s, (670.0, 1071.0), "Drill"), (false, true), "after the fight it may have learned it");
    }

    #[test]
    fn calls_that_touch_the_game_go_one_after_the_other() {
        let of = |s: &str| use_of(&s.split_whitespace().map(String::from).collect::<Vec<_>>());
        assert_eq!(["mon", "mon done dailies", "ranking live", "to home mon"].map(of), [Use::Data, Use::Data, Use::Data, Use::Act]);
        assert_eq!(["i rain", "chain a / b", "", "s", "hits", "bag trust cyan", "tour plan", "tour keys plan", "tour plan boss story skip 40,23"].map(of), [Use::Data, Use::Data, Use::Look, Use::Look, Use::Look, Use::Look, Use::Look, Use::Look, Use::Look]);
        assert_eq!(["tour skip 40,23", "t 4", "s t 4", "tour boss", "tour plan t 4", "play", "n"].map(of), [Use::Act, Use::Act, Use::Act, Use::Act, Use::Act, Use::Act, Use::Act]);
        let _game = fake::script("", &[]); // its own folder for files
        let first = alone("play all", Duration::ZERO).unwrap();
        let error = alone("t 4", Duration::from_millis(50)).unwrap_err();
        assert!(error.starts_with("nothing was done: `ffbe play all` has held the game for 0 s"), "{error}");
        drop(first);
        // A program that another test starts just now can have the file for a moment.
        assert!(alone("t 4", Duration::from_secs(2)).is_ok());
    }

    #[test]
    fn a_question_is_left_open_and_a_page_about_an_enemy_is_closed() {
        let (mut s, asked) = fake::script("MapScene 900 1600\n0 450 1200 »Go on?\n", &["!asks\n> Go on?\nMapScene 900 1600\n0 450 1200 »Go on?\n1 300 1400 Yes\n2 600 1400 No\n"]);
        s.go_on();
        assert_eq!((asked.borrow().len(), parse_screen(&s.screen).len()), (1, 3));
        let battle = "WaveBattleScene 900 1600\n0 700 1540 menu\n";
        let (mut s, asked) = fake::script(LIBRA_PAGE, &[battle, battle]);
        s.go_on();
        assert!(asked.borrow()[0].contains("t 450 1400") && s.screen == battle);
    }

    pub const LIBRA_PAGE: &str = "BattleLibraScene 900 1600\n0 450 200 Searcher\n1 450 250 Machina\n2 450 300 lv 9\n3 450 350 hp 2030/2030\n4 450 400 45/45\n5 450 600 unit_resist_label Fire 0%\n6 450 1400 libra_close\n";

    #[test]
    fn optional_milliseconds_only_consume_numbers() {
        let v = ["1200", "t"];
        let mut it = v.iter().copied().peekable();
        assert_eq!(opt_ms(&mut it, 800.0), 1200.0);
        assert_eq!(opt_ms(&mut it, 800.0), 800.0);
        assert_eq!(it.next(), Some("t"));
    }

    #[test]
    fn info_lines_pass_through_and_are_not_targets() {
        let s = "MapScene 900 1552\n0 112 70 skip\nmap 29x24 at 14,11: exit 13,13\n";
        assert_eq!(render(s, false), "Map\n0 skip\nmap 29x24 at 14,11: exit 13,13\n");
        assert_eq!(parse_screen(s).len(), 1);
    }

    #[test]
    fn each_folder_of_the_game_has_its_own_cache() {
        let [none, game, same, copy] = ["", "/mnt/c/Games/Exvius", "/mnt/c/Games/Exvius/", "/mnt/c/Games/Exvius-test"].map(cache_of);
        assert!(none.ends_with(".cache/ffbe") && game.ends_with(".cache/ffbe/_mnt_c_Games_Exvius"));
        assert!(game == same && game != copy);
    }

    #[test]
    fn agent_timeouts_cover_long_steps() {
        let limits = ["t 1 2", "t 1 2 5000;s 1 2 3 4 2000", "mv u3 r5", "x 1 2 400 3 4 0", "num 300", "m;pan 450 9000;d 200 3000 400", "g 3 4", "opt stone ...", "again 1 2 20", "mine 120000"].map(limit);
        assert_eq!(limits, [40, 47, 100, 80, 100, 120, 340, 130, 100, 160]);
    }

    #[test]
    fn move_tokens_need_a_direction_and_count() {
        assert!(is_move("u3") && is_move("r12"));
        assert!(!is_move("u") && !is_move("up") && !is_move("x3") && !is_move("Lasswell"));
    }
}
