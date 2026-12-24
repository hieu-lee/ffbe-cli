//! ffbe: token-lean CLI for LLMs to play FFBE (Exvius Offline) in an Android emulator.
//! Every command prints the settled screen: scene line, then "id label" per item.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::{exit, Command};
use std::time::Duration;

const AGENT: &[u8] = include_bytes!(env!("FFBE_AGENT_SO"));
const AGENT_VER: &str = env!("FFBE_AGENT_VER");
const PORT: u16 = 47123;
/// After actions: wait up to 1.5s for the screen to react, then until the game takes input and
/// the screen is unchanged for 250ms (6s at most, longer while the game is busy).
const SETTLE: &str = "d 250 6000 1500";
const HELP: &str = "ffbe [-c] [cmd ...]   commands run in order; the settled screen is printed last
 s            screen (default)        t T          tap
 h T [ms]     hold (default 800)      sw T D [ms]  swipe from T, 300ms; D = u|d|l|r[N] (400) or T
 x T@F ..     tap several targets at exact game frames (60/s) from now, for chaining: x 3@0 4@22;
              in battle it waits until the attacks are over
 hits         when the last `x` hit and for how much; a gap that ends a chain starts a new line (last)
 k KEY        key (back|home|menu|enter|N)       w ms         wait
 num N|max    set the slider that chooses a number (how many to buy, how often to repeat)
 n            skip cutscenes / tap through dialog ('»' items) until none is left; plays a
              summon up to the list of its results; from that list, closes it; from the results
              of a quest, a lost battle, or a fight on a map, taps through all their pages (never
              answers a question);
              ends the show of an awakening
 start        launch the game; wake it when it sleeps, relaunch it when it hangs
 to [KIND] PLACE   go there from any menu, map, or town: a dungeon, town, quest, area, land,
              world, or vortex event by name or id; stops where its quests are listed (a quest: at
              its start page). KIND = dungeon town quest area land world. Also the game's pages:
              home, unit, item, shop, gacha, friend, craft, espers, equipment, expedition, arena;
              banner NAME|ID = the page of a summon banner;
              other commands may follow; quote a name that holds a command word (map)
 i [KIND] NAME|ID [/TEXT]   look up anything: the best match in full, then other matches
              as 'id kind name'; /TEXT = only lines with that text (/from, /chain, /drop;
              /ai = the rules a monster follows, /hp9000 = its version with that HP)
              KIND = unit gear materia card esper item key magic abi lb recipe quest shop
              banner event monster; takes the rest of the line, like own
 own [KIND] [NAME]   what the save owns, with counts (worn = in the active party; each party
              has its own gear)
 own trust TEXT   the trust rewards (TMR, STMR) of your units with TEXT in what they do (evade,
              provoke, stop, death, chain cap, a name), your progress, and your trust moogles
 st           effective stats and gear of the active party
 st UNIT      all totals of an owned unit (party slot 1-6, name part, or NAME#2 for the
              second match; 'NAME shift' = Brave Shift form)
 st UNIT +STAT   owned gear, materia, cards, espers that raise STAT (atk, evade, provoke,
              dragon, fire ..; a wrong STAT lists all), best first
 chain A / B x2 ..   best tap frames for `x` to chain 2-6 attacks (ability, LB, magic, or a
              unit's normal attack; x2 = cast twice), with hits and damage multipliers;
              `finish C +200` = C has to land on the top of the chain, its chaincap is 200;
              `C @566` = its first hit comes 566 frames after the tap (from `hits`), for a `~`
 map [R]      exploration map around you, radius R tiles (default 10; no screen, last)
 mv u3 r5 .. walk tiles on a map: up/down/left/right N (stops early at walls)
 go X,Y|NAME  walk to a map tile, or to the nearest thing named so (item shop, chest, harvest, goal, npc); a blocked target (NPC, object):
              stop next to it (else within 2 tiles) and tap it to talk/open; avoids
              exits/goals/spots that are not the target (use mv to cross one); goes on after a
              fight that ends without a command
 raw          debug node dump         pull DEV LOCAL  copy a game data file out
T = id from the last printed screen | x,y | label text (case-insensitive; exact, then
    prefix, then substring), looked up on the live screen after earlier steps settle;
    in a list type whole words: a part of a word is slow, it searches the whole list first
-c  show item centers (x y); the screen counts as 900 wide at any size
Output: scene, then 'id label' top-to-bottom; '~' disabled, '»' dialog, '?x,y' unlabeled
button, [name] picture/sprite, LBn% limit gauge, +word panel state, (on)/(off) a mark to tap.";

/// Shell single-quoted string.
fn sq(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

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

struct Dev { adb: String, serial: String, pkg: String, cache: PathBuf }

impl Dev {
    fn new() -> Dev {
        let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.into());
        let home = env("HOME", "/tmp");
        Dev {
            adb: env("FFBE_ADB", "/mnt/c/Program Files/BlueStacks_polar/HD-Adb.exe"),
            serial: env("FFBE_SERIAL", "127.0.0.1:6610"),
            pkg: env("FFBE_PKG", "com.exvius.offline.test"),
            cache: PathBuf::from(env("FFBE_CACHE", &format!("{home}/.cache/ffbe"))),
        }
    }
    fn adb(&self, args: &[&str]) -> String {
        let run = || Command::new(&self.adb).arg("-s").arg(&self.serial).args(args).current_dir("/").output().unwrap_or_else(|e| die(&format!("adb: {e}")));
        let mut o = run();
        // WSL sometimes fails to start a Windows program: nothing has run yet.
        for _ in 0..2 {
            if o.status.success() || !String::from_utf8_lossy(&o.stderr).contains("UtilAcceptVsock") {
                break;
            }
            o = run();
        }
        if !o.status.success() {
            let err = String::from_utf8_lossy(&o.stderr);
            die(&format!("adb {}: {}", args[0], err.trim()));
        }
        String::from_utf8_lossy(&o.stdout).replace('\r', "")
    }
    /// Run a device shell script; only adb-level failures are errors.
    fn sh(&self, script: &str) -> String {
        self.adb(&["exec-out", &format!("{script}; true")])
    }
    /// Shell snippet sending one request to the agent, with a timeout covering its gestures
    /// (`t x y ms`, `s x y ex ey ms`) and settle wait.
    fn nc(cmd: &str) -> String {
        let gesture_ms = |c: &str| {
            let v: Vec<&str> = c.split(' ').collect();
            match (v[0], v.len()) {
                ("t", 4) | ("s", 6) => v.last()?.parse::<f32>().ok(),
                ("x", _) => Some(v.iter().skip(3).step_by(3).filter_map(|f| f.parse().ok()).fold(0.0, f32::max) * 50.0 + 20000.0), // may stand still for a cut-in
                ("g", _) => Some(300000.0), // a walk across a big map, on a slow device
                ("to", _) => Some(120000.0), // many screens
                ("num" | "pan", _) => Some(60000.0), // a pan drags across up to 40 screens
                ("mv", n) => Some(30000.0 * (n - 1) as f32),
                _ => None,
            }
        };
        let ms: f32 = cmd.split(';').filter_map(gesture_ms).sum();
        format!("echo {} | timeout {} nc 127.0.0.1 {PORT}", sq(cmd), 30 + (ms / 1000.0) as u32)
    }
    fn agent(&self, cmd: &str) -> String {
        self.sh(&format!("{} 2>/dev/null", Dev::nc(cmd)))
    }
    fn file(&self, name: &str) -> PathBuf {
        self.cache.join(name)
    }
    /// A local path as the adb binary sees it (Windows adb under WSL needs `wslpath -w`).
    fn host_path(&self, p: &str) -> String {
        if !self.adb.ends_with(".exe") {
            return p.into();
        }
        let w = Command::new("wslpath").arg("-w").arg(p).output();
        w.ok().filter(|o| o.status.success()).map_or(p.into(), |o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    }
    fn running(&self) -> bool {
        !self.sh(&format!("pidof {}", self.pkg)).trim().is_empty()
    }
    /// Whether Android shows its "not responding" dialog for an app.
    fn hung(&self) -> bool {
        self.sh("dumpsys window | grep mCurrentFocus").contains("Not Responding")
    }
    /// Whether the game has not drawn for `ms`, or is gone and does not answer.
    fn frozen(&self, ms: u64) -> bool {
        self.agent("u").trim().parse::<u64>().map_or(true, |t| t > ms)
    }
    fn wait_ms(ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    /// Make sure the current agent is loaded in the game; idempotent. Returns the live
    /// screen when the check could fetch it in the same round trip.
    fn ensure_agent(&self) -> Option<String> {
        if let Some(screen) = self.agent("v;d").strip_prefix(AGENT_VER) {
            return Some(screen.to_string());
        }
        if !self.running() {
            self.start();
        } else if !self.attach() {
            die(HANGS);
        }
        None
    }

    /// Push the embedded agent and attach it, replacing an older one. A game that hangs does not
    /// take it.
    fn attach(&self) -> bool {
        if AGENT.is_empty() {
            die("a debug build has no agent: use cargo build --release");
        }
        let old = self.agent("v");
        if !old.trim().is_empty() {
            self.agent("q");
        }
        let _ = std::fs::create_dir_all(&self.cache);
        let local = self.file("agent.so");
        std::fs::write(&local, AGENT).unwrap_or_else(|e| die(&format!("write agent: {e}")));
        let src = self.host_path(&local.display().to_string());
        let remote = format!("/data/local/tmp/ffbe-{AGENT_VER}.so");
        self.adb(&["push", &src, &remote]);
        self.sh(&format!("chmod 755 {remote}"));
        for i in 0..30 {
            // Again after a while: a game that was just launched may not have been ready.
            if i % 10 == 0 {
                self.sh(&format!("cmd activity attach-agent {} {remote}", self.pkg));
            }
            if self.agent("v").trim() == AGENT_VER {
                // Only now: the new agent needs the old file to unload it.
                self.sh(&format!("for f in /data/local/tmp/ffbe-*.so; do [ $f = {remote} ] || rm -f $f; done"));
                return true;
            }
            Dev::wait_ms(200);
        }
        false
    }

    /// Bring the game to the front and turn the screen off and on: a fresh pause and resume for
    /// a game that Android paused and did not resume. Whether it draws then.
    fn wake(&self) -> bool {
        let p = &self.pkg;
        self.sh(&format!("dumpsys activity activities | grep topResumedActivity | grep -q {p}/ || monkey -p {p} -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1"));
        self.sh("input keyevent SLEEP; sleep 1.5; input keyevent WAKEUP; sleep 1; wm dismiss-keyguard"); // a key for the game itself would hang it here
        (0..20).any(|_| {
            Dev::wait_ms(500);
            !self.frozen(500)
        })
    }

    /// Wake a running game or launch it through its data checker. The game measures its
    /// surface once, so configure fullscreen on the emulator before launch.
    fn start(&self) {
        let p = &self.pkg;
        if self.running() && !self.hung() && (self.agent("v").trim() == AGENT_VER || self.attach()) && (!self.frozen(SLEEPS) || self.wake()) && !self.agent("d").starts_with('!') {
            return;
        }
        self.sh(&format!("am force-stop {p}; am start --windowingMode 1 -n $(cmd package resolve-activity --brief {p} | tail -1)"));
        if !self.attach() {
            die("agent did not start (is the game debuggable?)");
        }
        // A start can miss its resume signal, before or after the first picture.
        let (mut fine, mut failed) = (0, 0);
        for i in 1..90 {
            if self.frozen(SLEEPS) || i % 30 == 0 {
                failed += i32::from(!self.wake());
                if failed > 2 {
                    die(HANGS);
                }
            }
            fine = if self.agent("d").starts_with('!') || self.frozen(1000) { 0 } else { fine + 1 };
            if fine > 4 {
                return;
            }
            Dev::wait_ms(500);
        }
        die(HANGS);
    }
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

/// Label lookup, case-insensitive: exact match, then prefix, then substring (plain labels
/// before [pictures]), and of equal ones a ~disabled or covered item last. `sure` takes whole
/// words only: not "Curada" for "Cura", which may be further up or down.
fn find_label(items: &Items, t: &str, sure: bool) -> Option<(f32, f32)> {
    let t = t.to_lowercase();
    items.iter().filter_map(|i| Some(((rank(&i.3, &t, sure)?, i.3.starts_with('~')), i))).min_by_key(|x| x.0).map(|(_, i)| (i.1, i.2))
}

/// How well a label fits the text `t` (lowercase): the lower, the better.
fn rank(l: &str, t: &str, sure: bool) -> Option<u8> {
    let word = |c: Option<char>| c.is_some_and(char::is_alphabetic);
    let l = l.trim_start_matches(['~', '»']);
    let l = l.strip_prefix("(on) ").or(l.strip_prefix("(off) ")).unwrap_or(l).to_lowercase();
    let whole = |i: usize| !word(l[..i].chars().next_back()) && !word(l[i + t.len()..].chars().next());
    let at = l.match_indices(t).map(|m| m.0).find(|i| whole(*i)).or_else(|| l.find(t).filter(|_| !sure))?;
    Some(match at {
        _ if l == t => 0,
        0 if whole(0) => 1,
        0 => 2,
        _ if l.starts_with('[') => 4,
        _ => 3,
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

/// Whether a page of the results of a quest, a lost battle, or a fight on a map is open.
fn results(screen: &str) -> bool {
    ["Result", "WaveResult", "MissionResult", "RaidResult", "BattleGameOver"].iter().any(|s| screen.starts_with(s)) || fight_over(screen)
}

/// Whether the result of a fight on a map shows; the map comes back after a tap.
fn fight_over(screen: &str) -> bool {
    screen.starts_with("EncountBattle") && parse_screen(screen).iter().any(|i| i.3 == "battle_result")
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
    if !results(screen) || at(&["yes", "no", "ok", "cancel"]).is_some() {
        return None;
    }
    at(&["next", "close"]).or_else(|| frame(screen).map(|(w, h)| (0.5 * w, 0.8 * h)))
}

/// A map move token: a direction letter and a tile count ("u3", "r12").
fn is_move(m: &str) -> bool {
    m.len() > 1 && m.starts_with(['u', 'd', 'l', 'r']) && m[1..].chars().all(|c| c.is_ascii_digit())
}

/// The words of a name, up to the next command; a quoted name may hold any word.
fn name<'a>(cmd: &str, a: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>) -> String {
    const COMMANDS: [&str; 19] = ["s", "num", "t", "h", "sw", "x", "hits", "k", "w", "n", "start", "i", "own", "st", "chain", "map", "mv", "go", "raw"];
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

/// A queued step: an agent command (gestures) or a device shell command (keys, waits).
enum Step { Agent(String), Shell(String) }

/// Device script for queued steps: mark the screen, run the steps (consecutive agent
/// commands share one connection), then wait for the screen to react and settle. An agent
/// error ("!...") from an earlier batch stops the script and becomes the reply.
fn script(queue: Vec<Step>) -> String {
    // `to` waits by itself, and first: with a mark it would wait for a change nobody caused.
    let travel = matches!(queue.first(), Some(Step::Agent(c)) if c.starts_with("to "));
    let mut steps: Vec<Step> = if travel { Vec::new() } else { vec![Step::Agent("m".into())] };
    steps.extend(queue);
    steps.push(Step::Agent(SETTLE.into()));
    let (mut out, mut batch) = (String::new(), Vec::new());
    for st in steps {
        match st {
            Step::Agent(c) => batch.push(c),
            Step::Shell(c) => {
                if !batch.is_empty() {
                    out += &format!("r=$({}); case \"$r\" in '!'*) echo \"$r\"; exit;; esac;", Dev::nc(&batch.join(";")));
                    batch.clear();
                }
                out += &c;
            }
        }
    }
    out + &Dev::nc(&batch.join(";"))
}

/// One invocation: queued input steps plus the latest known screen.
struct Session {
    dev: Dev,
    /// Last printed screen: what ids refer to.
    printed: Items,
    /// Latest agent reply, and whether it reflects the game right now.
    screen: String,
    live: bool,
    queue: Vec<Step>,
    coords: bool,
    /// Whether steps ran this invocation.
    ran: bool,
}

impl Session {
    /// Remember this screen, also for error output.
    fn keep(&mut self, screen: &str) {
        if frame(screen).is_some() {
            (self.screen, self.live) = (screen.to_string(), true);
            *LIVE.lock().unwrap_or_else(|e| e.into_inner()) = Some((self.screen.clone(), self.coords, self.dev.file("screen")));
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
        let mut out = self.dev.sh(&script(std::mem::take(&mut self.queue)));
        if out.starts_with("!no way out") {
            out = self.dev.sh(&script(vec![Step::Shell("input keyevent 4;".into()), to()]));
        }
        self.ran = true;
        self.accept(out);
    }
    /// Run queued steps in one round trip, then wait for the screen to react and settle.
    fn flush(&mut self) {
        if self.queue.is_empty() {
            return;
        }
        let out = self.dev.sh(&script(std::mem::take(&mut self.queue)));
        self.ran = true;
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
            return self.printed.iter().find(|i| i.0 == id).map(|i| (i.1, i.2)).unwrap_or_else(|| die(&format!("no id {id} on last screen")));
        }
        self.refresh();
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
    /// `target` to tap or hold: a list row of which only the name shows is scrolled in first, because
    /// its button is cut off. Not with steps still to run: then the screen is another one.
    fn button(&mut self, t: &str) -> (f32, f32) {
        let p = self.target(t);
        let here = parse_screen(&self.screen).into_iter().find(|i| (i.1, i.2) == p && self.queue.is_empty());
        let Some((.., label)) = here else { return p };
        let Some(q) = cut_off(&self.dev.agent("a"), &label, p) else { return p };
        self.scroll(&format!("pan {} {}", q.0, q.1));
        self.printed.clear(); // ids of later steps would tap what was there before
        only(&parse_screen(&self.screen), &label).unwrap_or_else(|| die(&format!("'{label}' was cut off, the list has moved to it: choose again")))
    }
    /// Scroll to an item that the game has drawn outside the screen (a stage on a map, a list
    /// row) and return its point once it is on screen.
    fn scroll_to(&mut self, t: &str, sure: bool) -> Option<(f32, f32)> {
        let mut last = None;
        loop {
            let at = find_label(&parse_screen(&self.dev.agent("a").replace(" @", " ")), t, sure)?;
            if last == Some(at) {
                return None; // the end of the map or list, or not scrollable
            }
            last = Some(at);
            self.scroll(&format!("pan {} {}", at.0, at.1));
            if let Some(p) = find_label(&parse_screen(&self.screen), t, sure) {
                return Some(p);
            }
        }
    }
    fn lists(&self) -> bool {
        self.dev.agent("a").lines().next().unwrap_or("").contains(" list ")
    }
    /// Page through a list that draws only the rows near the screen, down and then up; then
    /// down again for a part of a word, if one was seen.
    fn page_to(&mut self, t: &str) -> Option<(f32, f32)> {
        if !self.lists() {
            return None;
        }
        let mut seen = false;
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
                // Timers tick, so only the words count.
                let words = |s: &str| s.replace(|c: char| c.is_ascii_digit(), "");
                let before = words(&self.screen);
                self.scroll(page);
                if words(&self.screen) == before {
                    break;
                }
            }
        }
        None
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
    fn push(&mut self, st: Step) {
        self.queue.push(st);
        self.live = false;
    }
    fn print(&self, coords: bool) {
        if parse_screen(&self.screen).is_empty() && self.dev.hung() {
            die(HANGS);
        }
        print!("{}", render(&self.screen, coords));
        let _ = std::fs::write(self.dev.file("screen"), &self.screen);
    }
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let coords = args.first().is_some_and(|a| a == "-c");
    if coords {
        args.remove(0);
    }
    if args.first().is_some_and(|a| matches!(a.as_str(), "-h" | "--help" | "help")) {
        println!("{HELP}");
        return;
    }
    let dev = Dev::new();
    if args.first().is_some_and(|a| a == "start") {
        args.remove(0);
        dev.start();
    }
    let fresh = dev.ensure_agent();
    let last = std::fs::read_to_string(dev.file("screen")).unwrap_or_default();
    let mut s = Session { dev, printed: parse_screen(&last), screen: last, live: false, queue: Vec::new(), coords, ran: false };
    if let Some(live) = fresh {
        s.accept(live);
    }
    let mut a = args.iter().map(String::as_str).peekable();
    while let Some(cmd) = a.next() {
        match cmd {
            "s" => {}
            "start" => {
                s.flush();
                s.dev.start();
                s.dev.ensure_agent();
                (s.live, s.ran) = (false, true);
                s.refresh();
            }
            "pull" => {
                let (from, to) = (need(cmd, a.next()), need(cmd, a.next()));
                s.settle_pending();
                let to = std::path::absolute(to).unwrap_or_else(|e| die(&format!("pull: {e}")));
                let to = to.to_str().unwrap_or_else(|| die("pull: bad local path"));
                let tmp = "/sdcard/Download/ffbe-pull.tmp";
                let r = s.dev.agent(&format!("c {from} {tmp}"));
                if !r.starts_with("Ok") {
                    die(&format!("pull: {}", r.trim()));
                }
                let _ = std::fs::write(to, b""); // wslpath needs an existing file
                let local = s.dev.host_path(to);
                s.dev.adb(&["pull", tmp, &local]);
                s.dev.sh(&format!("rm -f {tmp}"));
                println!("{}", r.trim());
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
            }
            "raw" => {
                s.settle_pending();
                print!("{}", s.dev.agent("r"));
                return;
            }
            "i" | "own" | "st" | "chain" => {
                // ';' separates agent commands.
                let q = a.by_ref().collect::<Vec<_>>().join(" ").replace(';', " ");
                if q.trim().is_empty() && matches!(cmd, "i" | "chain") {
                    die(&format!("{cmd}: missing name"));
                }
                s.settle_pending();
                let r = s.dev.agent(&format!("{cmd} {q}"));
                if r.is_empty() {
                    die("no reply from agent");
                }
                print!("{r}");
                exit(i32::from(r.starts_with('!')));
            }
            "n" => {
                s.refresh();
                // Skip a cutscene when offered, else tap the dialog; a short gap between lines
                // gets one more settle before giving up. A summon plays on at each tap, up to the
                // whole list of its results.
                let mut waited = false;
                let (results, mut same) = (results(&s.screen), 0);
                for step in 0..90 {
                    let items = parse_screen(&s.screen);
                    let at = |what: &str| items.iter().find(|i| i.3 == what).map(|i| (i.1, i.2));
                    let shows = |scene: &str| s.screen.starts_with(scene);
                    let aside = frame(&s.screen).map(|(w, h)| (0.5 * w, 0.9 * h)); // a tap on a unit shows its details
                    let play = match at("Next") {
                        _ if ["GachaEffect", "GachaVisionCardEffect", "UnitGet", "UnitExClassUp", "Sublimation"].into_iter().any(shows) => aside,
                        None if shows("GachaResult") => aside,
                        next if shows("GachaResult") && step == 0 => next,
                        _ if shows("VisionCardDetail") && step > 0 => at("[tuto_close_btn]"),
                        _ => None,
                    };
                    if let Some((x, y)) = play {
                        waited = false;
                        let out = s.dev.agent(&format!("t {x} {y};d 300 700")); // it never settles
                        s.ran = true;
                        s.accept(out);
                        continue;
                    }
                    if results {
                        let Some((x, y)) = past_results(&s.screen).filter(|_| same < 4) else { break };
                        let before = s.screen.clone();
                        s.push(Step::Agent(format!("t {x} {y}")));
                        s.flush();
                        same = if s.screen == before { same + 1 } else { 0 };
                        continue;
                    }
                    let next = items.iter().find(|i| i.3 == "skip").or_else(|| items.iter().find(|i| i.3.starts_with('»')));
                    let Some(i) = next.cloned() else {
                        if waited {
                            break;
                        }
                        waited = true;
                        let out = s.dev.agent("d 500 3000");
                        s.accept(out);
                        continue;
                    };
                    waited = false;
                    let before = s.screen.clone();
                    s.push(Step::Agent(format!("t {} {}", i.1, i.2)));
                    s.flush();
                    if s.screen == before {
                        break; // the dialog does not advance (it waits for a choice)
                    }
                }
            }
            "w" => {
                let t = need("w", a.next()).parse::<f32>().ok().filter(|t| (0.0..=600000.0).contains(t));
                let t = t.unwrap_or_else(|| die("w: milliseconds (0-600000) expected"));
                s.push(Step::Shell(format!("sleep {};", t / 1000.0)));
            }
            "k" => {
                let code = match need("k", a.next()) {
                    "back" => "4",
                    "home" => "3",
                    "menu" => "82",
                    "enter" => "66",
                    x if x.parse::<u32>().is_ok() => x,
                    x => die(&format!("k: unknown key '{x}'")),
                };
                s.push(Step::Shell(format!("input keyevent {code};")));
            }
            "t" => {
                let (x, y) = s.button(need(cmd, a.next()));
                s.push(Step::Agent(format!("t {x} {y}")));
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
                let ms = opt_ms(&mut a, 300.0);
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
    fn a_name_takes_words_up_to_the_next_command() {
        let words = |s: &str| {
            let mut a = s.split('|').peekable();
            (name("to", &mut a), a.count())
        };
        assert_eq!(words("earth|shrine|t|Next"), ("earth shrine".into(), 2));
        assert_eq!(words("the|road|to|terra"), ("the road to terra".into(), 0));
        assert_eq!(words("quest Route S;x|s"), ("quest Route S x".into(), 1));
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
        let skills = parse_screen("S 1 1\n0 1 1 Curada Restore HP\n1 2 2 Cura Restore HP\n");
        assert_eq!(find_label(&skills, "cura", false), Some((2.0, 2.0)));
        assert_eq!((find_label(&skills, "cur", true), find_label(&skills, "cur", false)), (None, Some((1.0, 1.0))));
        let names = parse_screen("S 1 1\n0 1 1 Boost accuracy\n1 2 2 Embracer of Freedom Sabin lv 1\n2 3 3 ~Curada\n3 4 4 ~Rain LB25%\n");
        assert_eq!((find_label(&names, "cura", true), find_label(&names, "sabin", true)), (None, Some((2.0, 2.0))));
        assert_eq!(find_label(&names, "rain lb", true), Some((4.0, 4.0)));
        let options = parse_screen("S 1 1\n0 1 1 Auto Battle Settings\n1 2 2 (off) Auto\n2 3 3 (on) Repeat\n");
        assert_eq!(["auto", "repeat"].map(|t| find_label(&options, t, true)), [Some((2.0, 2.0)), Some((3.0, 3.0))], "the mark is no part of the name");
    }

    #[test]
    fn a_covered_item_yields_to_one_of_the_same_name() {
        let popup = parse_screen("S 1 1\n0 1 1 ~return\n1 2 2 Rules\n2 3 3 return\n3 4 4 ~Cura\n4 5 5 Cura II\n");
        assert_eq!(find_label(&popup, "return", true), Some((3.0, 3.0)));
        assert_eq!(find_label(&popup, "cura", true), Some((4.0, 4.0)), "the exact name still wins");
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
    fn queued_steps_batch_agent_commands_around_shell_steps() {
        assert_eq!(script(vec![]), Dev::nc("m;d 250 6000 1500"));
        assert_eq!(script(vec![Step::Agent("to earth shrine".into())]), Dev::nc("to earth shrine;d 250 6000 1500"));
        let s = script(vec![Step::Agent("t 1 2".into()), Step::Shell("input keyevent 4;".into()), Step::Agent("t 3 4".into())]);
        let first = format!("r=$({}); case \"$r\" in '!'*) echo \"$r\"; exit;; esac;", Dev::nc("m;t 1 2"));
        assert_eq!(s, format!("{first}input keyevent 4;{}", Dev::nc("t 3 4;d 250 6000 1500")));
    }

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
    fn agent_timeouts_cover_long_steps() {
        assert!(Dev::nc("t 1 2").contains("timeout 30 "));
        assert!(Dev::nc("t 1 2 5000;s 1 2 3 4 2000").contains("timeout 37 "));
        assert!(Dev::nc("mv u3 r5").contains("timeout 90 "));
        assert!(Dev::nc("x 1 2 400 3 4 0").contains("timeout 70 "));
        assert!(Dev::nc("num 300").contains("timeout 90 "));
        assert!(Dev::nc("m;pan 450 9000;d 200 3000 400").contains("timeout 90 "));
        assert!(Dev::nc("g 3 4").contains("timeout 330 "));
    }

    #[test]
    fn move_tokens_need_a_direction_and_count() {
        assert!(is_move("u3") && is_move("r12"));
        assert!(!is_move("u") && !is_move("up") && !is_move("x3") && !is_move("Lasswell"));
    }

    #[test]
    fn shell_quoting_survives_apostrophes() {
        assert_eq!(sq("Y'shtola"), r"'Y'\''shtola'");
    }

}
