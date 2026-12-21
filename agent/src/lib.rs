//! In-process JVMTI agent for FFBE (cocos2d-x 3.16, libgame.so arm64 under native bridge).
//! Reads the scene graph with fault-safe memory reads and serves a compact text view on
//! 127.0.0.1 (port = agent option, default 47123). Offsets come from the exported getters
//! of the shipped libgame.so.

mod data;
mod map;
mod touch;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const VERSION: &str = match option_env!("FFBE_AGENT_VER") { Some(v) => v, None => "dev" };
const DIRECTOR: u64 = 0x3efd320; // &Director::s_SharedDirector
const FRAMES_TABLE: &str = include_str!("../frames.txt");

// cocos2d::Node
const N_SIZE: u64 = 0x80;
const N_TF: u64 = 0xcc; // _transform: node-to-parent (Mat4), refreshed every drawn frame
const N_CHILD: u64 = 0x178; // Vector<Node*> begin,end
const N_PARENT: u64 = 0x190;
const N_VIS: u64 = 0x1f9;
const N_OPA: u64 = 0x218; // _displayedOpacity
const HDR: u64 = N_SIZE; // node bytes read in one go: N_SIZE ..= N_OPA
const HDR_LEN: usize = (N_OPA - N_SIZE + 1) as usize;
const LABEL_TXT: u64 = 0x328; // Label::_utf8Text
const SPR_TEX: u64 = 0x368; // Sprite::_texture
const SPR_RECT: u64 = 0x408; // Sprite::_rect
const SCRL_CLIP: u64 = 0x4a4; // ScrlLayer::getClipRect(): Rect in design points
const BTN_ON: u64 = 0x310; // SpriteButton::_isEnable
const BTN_BASE: u64 = 0x360; // SpriteButton base sprite
const BTN_TOUCH: u64 = 0x380; // SpriteButton's own TouchObject
const ID: [f32; 16] = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];

pub(crate) fn rd<T: Copy>(a: u64) -> Option<T> {
    if a < 0x10000 {
        return None;
    }
    let mut v = std::mem::MaybeUninit::<T>::uninit();
    let n = std::mem::size_of::<T>();
    let l = libc::iovec { iov_base: v.as_mut_ptr().cast(), iov_len: n };
    let r = libc::iovec { iov_base: a as *mut _, iov_len: n };
    static PID: OnceLock<libc::pid_t> = OnceLock::new();
    let pid = *PID.get_or_init(|| unsafe { libc::getpid() });
    let got = unsafe { libc::process_vm_readv(pid, &l, 1, &r, 1, 0) };
    (got == n as isize).then(|| unsafe { v.assume_init() })
}
pub(crate) fn p(a: u64) -> u64 {
    rd(a).unwrap_or(0)
}
fn cstr(a: u64, max: usize) -> String {
    let mut s = Vec::new();
    while s.len() < max {
        let Some(c) = rd::<[u8; 16]>(a + s.len() as u64) else { break };
        match c.iter().position(|&b| b == 0) {
            Some(i) => { s.extend_from_slice(&c[..i]); break; }
            None => s.extend_from_slice(&c),
        }
    }
    s.truncate(max);
    String::from_utf8_lossy(&s).into_owned()
}
/// libc++ std::string
fn sstr(a: u64) -> String {
    let b0: u8 = rd(a).unwrap_or(0);
    if b0 & 1 == 0 {
        return cstr(a + 1, (b0 >> 1) as usize);
    }
    let n = p(a + 8) as usize;
    if n > 4096 { String::new() } else { cstr(p(a + 16), n) }
}
/// Itanium RTTI mangled class name of an object or type_info, e.g. "11StringLabel".
fn rtti_name(o: u64) -> String {
    cstr(p(p(p(o) - 8) + 8), 64)
}
type ClassInfo = (std::sync::Arc<str>, bool);
/// (class name, derives from cocos2d::Label), cached per vtable (vtables are immutable).
static CLASSES: std::sync::Mutex<Option<HashMap<u64, ClassInfo>>> = std::sync::Mutex::new(None);
fn class_info(o: u64) -> ClassInfo {
    let vt = p(o);
    let mut c = CLASSES.lock().unwrap_or_else(|e| e.into_inner());
    let c = c.get_or_insert_with(HashMap::new);
    if let Some(v) = c.get(&vt) {
        return v.clone();
    }
    let mut ti = p(vt.wrapping_sub(8));
    let mut label = false;
    for _ in 0..12 {
        if cstr(p(ti + 8), 64) == "N7cocos2d5LabelE" {
            label = true;
            break;
        }
        if !rtti_name(ti).contains("__si_class") {
            break;
        }
        ti = p(ti + 16);
    }
    let v: ClassInfo = (rtti_name(o).into(), label);
    if vt != 0 {
        c.insert(vt, v.clone());
    }
    v
}
fn class(o: u64) -> std::sync::Arc<str> {
    class_info(o).0
}

type Frame = ([f32; 4], &'static str);
/// texture path -> atlas frames (x, y, w, h in texture pixels; name), from the atlases' plists.
fn frames() -> &'static HashMap<&'static str, Vec<Frame>> {
    static F: OnceLock<HashMap<&str, Vec<Frame>>> = OnceLock::new();
    F.get_or_init(|| {
        let (mut m, mut tex) = (HashMap::<&str, Vec<Frame>>::new(), "");
        for l in FRAMES_TABLE.lines() {
            if let Some(t) = l.strip_prefix('#') {
                tex = t;
                continue;
            }
            let v: Vec<&str> = l.splitn(5, ' ').collect();
            if let [x, y, w, h, n] = v[..] {
                let f = |s: &str| s.parse().unwrap_or(0.0);
                m.entry(tex).or_default().push(([f(x), f(y), f(w), f(h)], n));
            }
        }
        m
    })
}
/// Name of the smallest atlas frame containing the center of a sprite's texture rect.
fn frame(tex: &str, r: [f32; 4]) -> Option<&'static str> {
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    let fs = frames().get(tex)?;
    let hit = fs.iter().filter(|(f, _)| x >= f[0] && x < f[0] + f[2] && y >= f[1] && y < f[1] + f[3]);
    hit.min_by(|a, b| (a.0[2] * a.0[3]).total_cmp(&(b.0[2] * b.0[3]))).map(|f| f.1)
}
/// Frame name -> element kind and short label:
/// "middlebutton_label_close" -> close, "footer_btn_home_off" -> home, "mypage_icon_mission1" -> mission.
fn classify(n: &str) -> (Kind, String) {
    // Battle unit panels show the queued command as a small icon.
    if let Some(c) = n.strip_prefix("battle_com_mini_").filter(|c| !c.starts_with("baloon")) {
        return (Kind::Cap, format!("cmd={c}"));
    }
    let cut = ["label_", "btn_", "icon_", "tab_"].iter().filter_map(|m| n.rfind(m).map(|i| i + m.len())).max();
    if let Some(i) = cut {
        let c = n[i..].trim_end_matches("_off").trim_end_matches("_on").trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
        if !c.is_empty() && !c.starts_with("bg") && !matches!(c, "base" | "frame" | "glow" | "shadow" | "line" | "effect" | "on" | "off") {
            return (Kind::Cap, c.to_string());
        }
    }
    let pic = ["arrow", "check", "tab"].iter().any(|k| n.contains(k));
    // "battle_com_auto_btn" -> "auto", "party_load_icon1" -> "party_load".
    let noise = ["battle", "com", "btn", "icon", "common", "mypage", "header", "footer", "bar", "commonr", "quest", "event"];
    let t: Vec<&str> = n.split('_').filter(|t| !noise.contains(&t.trim_end_matches(|c: char| c.is_ascii_digit()).to_ascii_lowercase().as_str())).collect();
    let t = t.join("_");
    let t = t.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
    // "skipbutton" -> "skip"
    let t = ["button", "btn"].iter().find_map(|b| t.strip_suffix(b).filter(|x| !x.is_empty())).unwrap_or(t);
    (if pic { Kind::Pic } else { Kind::Img }, if t.is_empty() { n } else { t }.to_string())
}

fn mul(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut r = [0.0; 16];
    for c in 0..4 {
        for k in 0..4 {
            r[c * 4 + k] = (0..4).map(|i| a[i * 4 + k] * b[c * 4 + i]).sum();
        }
    }
    r
}

#[derive(Clone, Copy, PartialEq)]
enum Kind { Text, Cap, Img, Pic, Anon, Touch, Off, Talk, Cover, Glyph }
struct El { k: Kind, r: [f32; 4], s: String, node: u64 }

/// Texture names kept across snapshots: texture -> (its TextureCache node, the node's key
/// hash, file path), plus
/// textures known to be absent while the cache keeps the same size.
#[derive(Default)]
struct Textures { names: HashMap<u64, (u64, u64, String)>, absent: std::collections::HashSet<u64>, size: u64 }
static TEXTURES: std::sync::Mutex<Option<Textures>> = std::sync::Mutex::new(None);

struct Ctx { raw: bool, scale: f32, vp: [f32; 16], fw: f32, fh: f32, vpr: [f32; 4], texcache: u64, rescanned: bool, out: Vec<El>, owned: Vec<u64> }

impl Ctx {
    /// Screen rect (frame pixels, top-left origin) of a node's content box.
    fn rect(&self, m: &[f32; 16], w: f32, h: f32) -> [f32; 4] {
        let t = mul(&self.vp, m);
        let pt = |x: f32, y: f32| {
            let cw = t[3] * x + t[7] * y + t[15];
            let nx = (t[0] * x + t[4] * y + t[12]) / cw;
            let ny = (t[1] * x + t[5] * y + t[13]) / cw;
            (self.vpr[0] + (nx + 1.0) / 2.0 * self.vpr[2], self.fh - (self.vpr[1] + (ny + 1.0) / 2.0 * self.vpr[3]))
        };
        let (a, b) = (pt(0.0, 0.0), pt(w, h));
        [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
    }

    /// World transform of any node, through its parent chain.
    fn world(&self, n: u64) -> [f32; 16] {
        let mut chain = Vec::new();
        let mut c = n;
        while c != 0 && chain.len() < 64 {
            chain.push(c);
            c = p(c + N_PARENT);
        }
        chain.iter().rev().fold(ID, |m, &c| mul(&m, &rd(c + N_TF).unwrap_or(ID)))
    }

    /// Texture file of a sprite ("" if unknown).
    fn path(&mut self, n: u64) -> String {
        let t = p(n + SPR_TEX);
        if t == 0 {
            return String::new();
        }
        let mut guard = TEXTURES.lock().unwrap_or_else(|e| e.into_inner());
        let c = guard.get_or_insert_with(Textures::default);
        // An entry is valid while its TextureCache node still holds this texture under the
        // same key hash (addresses are reused once textures are freed); rescan once on a miss.
        let live = |c: &Textures| c.names.get(&t).is_some_and(|(node, hash, _)| p(node + 0x28) == t && p(node + 8) == *hash);
        let size = p(self.texcache + 0x160); // TextureCache::_textures element count
        let mut ok = live(c);
        if !ok && !self.rescanned && !(c.size == size && c.absent.contains(&t)) {
            self.rescanned = true;
            let mut nd = p(self.texcache + 0x158); // first node
            for _ in 0..20000 {
                if nd == 0 {
                    break;
                }
                let (tex, hash) = (p(nd + 0x28), p(nd + 8));
                if c.names.get(&tex).is_none_or(|e| (e.0, e.1) != (nd, hash)) {
                    c.names.insert(tex, (nd, hash, String::new()));
                }
                nd = p(nd);
            }
            ok = live(c);
            if c.size != size {
                (c.absent, c.size) = (Default::default(), size);
            }
            if !ok {
                c.absent.insert(t);
            }
        }
        if !ok {
            return String::new();
        }
        let e = c.names.get_mut(&t).expect("live entry");
        if e.2.is_empty() {
            e.2 = sstr(e.0 + 0x10);
        }
        e.2.clone()
    }

    fn translucent(&mut self, n: u64) -> bool {
        let path = self.path(n);
        let name = frame(&path, rd(n + SPR_RECT).unwrap_or([0.0; 4])).unwrap_or(&path);
        ["gradation", "gradient", "shadow", "glow", "light", "effect", "fade"].iter().any(|k| name.contains(k))
    }

    fn element(&mut self, n: u64, info: &ClassInfo, r: [f32; 4]) -> Option<(Kind, String, [f32; 4])> {
        let c = &info.0;
        if &**c == "11TouchObject" {
            return Some((Kind::Touch, String::new(), r));
        }
        if &**c == "12SpriteButton" {
            // The visible button is its base sprite (often drawn by a batch node elsewhere).
            self.owned.push(p(n + BTN_TOUCH));
            let base = p(n + BTN_BASE);
            let br = if base != 0 { let s: [f32; 2] = rd(base + N_SIZE).unwrap_or([0.0; 2]); self.rect(&self.world(base), s[0], s[1]) } else { r };
            let k = if rd::<u8>(n + BTN_ON) == Some(0) { Kind::Off } else { Kind::Touch };
            return Some((k, String::new(), br));
        }
        if c.contains("Sprite") && !c.contains("Batch") {
            let rc: [f32; 4] = rd(n + SPR_RECT).unwrap_or([0.0; 4]);
            let path = self.path(n);
            let path = path.as_str();
            if self.raw {
                return Some((Kind::Img, format!("{path}@{},{},{},{} {}", rc[0], rc[1], rc[2], rc[3], frame(path, rc).unwrap_or("")), r));
            }
            // The offline build's battle speed toggle uses an uncached 118x80 texture.
            if path.is_empty() && rc == [0.0, 0.0, 118.0, 80.0] {
                return Some((Kind::Pic, "speed".into(), r));
            }
            return match frame(path, rc) {
                Some(f) if path.starts_with("font/") => Some((Kind::Glyph, f.to_string(), r)),
                Some(f) if ["talk_window", "message_window", "cinema_window"].iter().any(|w| f.contains(w)) => Some((Kind::Talk, String::new(), r)),
                // Limit burst gauge: the bar is scaled to the fill ratio of its texture width
                // (the "full" overlay blinks, so the bar alone decides).
                Some(f) if f.ends_with("limit_bar_full") => None,
                Some(f) if f.ends_with("limit_bar") => {
                    let pct = (r[2] - r[0]) / (rc[2] * self.scale) * 100.0;
                    Some((Kind::Text, format!("LB{}%", pct.round().min(100.0)), r))
                }
                Some(f) => {
                    let (k, s) = classify(f);
                    Some((k, s, r))
                }
                // Standalone pictures: large ones (tutorial pages, banners) are listed, small ones
                // (unit/monster sprites) only name otherwise unlabeled buttons.
                None if !path.contains("image/ui/") && !path.starts_with("font/") => {
                    let stem = path.rsplit('/').next()?.split('.').next()?;
                    if stem.starts_with("map_icon") {
                        // World/area map stage: the icon is the button; its name label sits below.
                        return Some((Kind::Touch, String::new(), [r[0], r[1], r[2], r[3] + (r[3] - r[1]) * 0.6]));
                    }
                    if let Some(name) = data::sprite_name(stem) {
                        return Some((Kind::Anon, format!("[{name}]"), r));
                    }
                    let k = if area(&r) > 0.05 * self.fw * self.fh { Kind::Img } else { Kind::Anon };
                    // Map tiles and ambient effects are scenery.
                    let scenery = ["mapchip", "map_effect", "battle_bg"].iter().any(|p| stem.starts_with(p));
                    (!scenery && !matches!(stem, "" | "fill" | "cc_2x2_white_image")).then(|| (k, format!("[{stem}]"), r))
                }
                None => None,
            };
        }
        if info.1 {
            let t = sstr(n + LABEL_TXT).split_whitespace().collect::<Vec<_>>().join(" ");
            return (!t.is_empty()).then_some((Kind::Text, t, r));
        }
        None
    }

    /// Depth-first walk in draw order, with an explicit stack (deep scene graphs must not
    /// exhaust the agent thread's stack).
    fn walk(&mut self, root: u64) {
        const ALL: [f32; 4] = [f32::MIN, f32::MIN, f32::MAX, f32::MAX];
        let mut stack = vec![(root, ID, ALL, 0u32)];
        while let Some((n, parent, clip, depth)) = stack.pop() {
            if stack.len() > 100_000 {
                break;
            }
            // One read for the node fields used here (size .. displayed opacity).
            let Some(h) = rd::<[u8; HDR_LEN]>(n + HDR) else { continue };
            let f32at = |o: u64| f32::from_ne_bytes(h[(o - HDR) as usize..][..4].try_into().unwrap_or_default());
            let u64at = |o: u64| u64::from_ne_bytes(h[(o - HDR) as usize..][..8].try_into().unwrap_or_default());
            if depth > 48 || h[(N_VIS - HDR) as usize] != 1 || h[(N_OPA - HDR) as usize] < 8 {
                continue;
            }
            let tf: [f32; 16] = std::array::from_fn(|i| f32at(N_TF + 4 * i as u64));
            let m = mul(&parent, &tf);
            let r = self.rect(&m, f32at(N_SIZE), f32at(N_SIZE + 4));
            let info = class_info(n);
            // Scroll layers clip their content (list rows scrolled out of view stay "visible").
            let mut clip = clip;
            if &*info.0 == "9ScrlLayer" {
                if let Some([x, y, w, h]) = rd::<[f32; 4]>(n + SCRL_CLIP).filter(|c| c[2] > 1.0 && c[3] > 1.0 && c.iter().all(|v| v.is_finite())) {
                    let mut t = ID;
                    (t[12], t[13]) = (x, y);
                    let c = self.rect(&t, w, h);
                    clip = [clip[0].max(c[0]), clip[1].max(c[1]), clip[2].min(c[2]), clip[3].min(c[3])];
                }
            }
            let shown = contains(&clip, center(&r));
            // Big sprites (windows, dim layers, backgrounds) hide whatever was drawn before
            // them; translucent overlays (gradients, glows) do not.
            if shown && area(&r) > 0.12 * self.fw * self.fh && info.0.contains("Sprite") && !self.translucent(n) {
                self.out.push(El { k: Kind::Cover, r, s: String::new(), node: n });
            }
            if let Some((k, s, r)) = self.element(n, &info, r).filter(|_| shown) {
                self.out.push(El { k, r, s, node: n });
            }
            let (a, e) = (u64at(N_CHILD), u64at(N_CHILD + 8));
            if e < a || e - a > 8 * 4096 {
                continue;
            }
            // Pushed last-child first so that children pop in draw order.
            let kids = ((e - a) / 8) as usize;
            for i in (0..kids).rev() {
                stack.push((p(a + 8 * i as u64), m, clip, depth + 1));
            }
        }
    }
}

fn with_jni<T>(jni: &mut Option<touch::Jni>, f: impl FnOnce(&touch::Jni) -> Result<T, String>) -> Result<T, String> {
    if jni.is_none() {
        *jni = Some(touch::Jni::new()?);
    }
    let r = f(jni.as_ref().expect("jni"));
    if r.is_err() {
        *jni = None;
    }
    r
}

/// Walk `n` tiles in direction `d` (u/d/l/r) by holding a virtual-pad drag until the
/// player's tile has advanced that far, stops advancing (a wall), or the map is left.
fn walk(jni: &mut Option<touch::Jni>, d: char, n: i32) -> Result<(), String> {
    let (dx, dy) = match d {
        'u' => (0, -1),
        'd' => (0, 1),
        'l' => (-1, 0),
        'r' => (1, 0),
        _ => return Err(format!("bad direction {d}")),
    };
    let m = map::read(false).ok_or("no map")?;
    let gl = p(p(game_base().ok_or("no game")? + DIRECTOR) + 0x110);
    let [fw, fh]: [f32; 2] = rd(gl + 0x24).ok_or("no screen")?;
    let from = (fw / 2.0, fh / 2.0);
    let to = (from.0 + dx as f32 * 150.0, from.1 + dy as f32 * 150.0);
    let start = m.player;
    let target = (start.0 + dx * n, start.1 + dy * n);
    let (mut last, mut since) = (start, Instant::now());
    let t0 = Instant::now();
    with_jni(jni, |j| {
        j.drag_while(from, to, || {
            let Some(m) = map::read(false) else { return false };
            if m.player != last {
                (last, since) = (m.player, Instant::now());
            }
            // The tile updates on arrival and a held pad starts the next step at once, so
            // release on reaching the tile before the target: the last step completes.
            let done = (m.player.0 - target.0) * dx + (m.player.1 - target.1) * dy >= -1;
            !done && since.elapsed() < Duration::from_millis(700) && t0.elapsed() < Duration::from_secs(30)
        })
    })?;
    // Let the last step finish.
    let t1 = Instant::now();
    while map::read(false).is_some_and(|m| m.moving) && t1.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// Moves like "u3 r5 d2" (the screen that follows shows where the player ended up).
fn moves(jni: &mut Option<touch::Jni>, seq: &[&str]) -> String {
    for mv in seq {
        let mut c = mv.chars();
        let (Some(d), n) = (c.next(), c.as_str().parse::<i32>().unwrap_or(1).clamp(1, 100)) else { continue };
        if let Err(e) = walk(jni, d, n) {
            return if map::read(false).is_none() { String::new() } else { format!("!{e}\n") };
        }
    }
    String::new()
}

/// Walk to a map tile along the shortest path (as runs of moves); at a blocked target (an
/// NPC, an object) end next to it. Leaving the map (an exit) ends the walk.
fn go(jni: &mut Option<touch::Jni>, to: (i32, i32)) -> String {
    for _ in 0..8 {
        let Some(m) = map::read(true) else { return String::new() };
        let Some(path) = m.path(to) else { return format!("!no path from {},{} to {},{}\n", m.player.0, m.player.1, to.0, to.1) };
        if path.is_empty() {
            return String::new();
        }
        let runs = map::runs(m.player, &path);
        let r = moves(jni, &runs.iter().map(String::as_str).collect::<Vec<_>>());
        match map::read(false) {
            None => return String::new(),
            Some(n) if n.id != m.id => return String::new(), // through an exit
            Some(n) if n.player == m.player => return if r.starts_with('!') { r } else { format!("!stuck at {},{}\n", n.player.0, n.player.1) },
            Some(_) => {}
        }
    }
    String::new()
}

/// Load address of libgame.so (cached once found).
pub(crate) fn game_base() -> Option<u64> {
    static BASE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let b = BASE.load(std::sync::atomic::Ordering::Relaxed);
    if b != 0 {
        return Some(b);
    }
    let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
    let b = maps.lines().find(|l| l.contains("libgame.so")).and_then(|l| u64::from_str_radix(l.split('-').next()?, 16).ok())?;
    BASE.store(b, std::sync::atomic::Ordering::Relaxed);
    Some(b)
}

/// Walk the running scene: its class name and the walk state (raw elements).
fn scan(raw: bool) -> Result<(String, Ctx), &'static str> {
    let base = game_base().ok_or("nogame")?;
    let dir = p(base + DIRECTOR);
    let (gl, scene) = (p(dir + 0x110), p(dir + 0x160));
    if gl == 0 || scene == 0 {
        return Err("loading");
    }
    let f: [f32; 2] = rd(gl + 0x24).unwrap_or([0.0; 2]);
    let mut cx = Ctx { raw, scale: rd(gl + 0x60).unwrap_or(1.0), vp: [0.0; 16], fw: f[0], fh: f[1], vpr: rd(gl + 0x34).unwrap_or([0.0; 4]), texcache: p(dir + 0x118), rescanned: false, out: Vec::new(), owned: Vec::new() };
    let (mut a, e) = (p(scene + N_CHILD), p(scene + N_CHILD + 8));
    while a < e && a != 0 && e - a <= 8 * 4096 {
        let c = p(a);
        if class(c).contains("Camera") {
            cx.vp = mul(&rd(c + 0x300).unwrap_or([0.0; 16]), &rd(c + 0x340).unwrap_or([0.0; 16]));
            break;
        }
        a += 8;
    }
    cx.walk(scene);
    let owned = std::mem::take(&mut cx.owned);
    cx.out.retain(|e| !owned.contains(&e.node));
    Ok((class(scene).to_string(), cx))
}

/// One screen snapshot: scene name, then "id x y label" per item, top-to-bottom.
fn snapshot(raw: bool) -> String {
    let (scene, mut cx) = match scan(raw) {
        Ok(s) => s,
        Err(e) => return format!("!{e}\n"),
    };
    // Bitmap-font text is one sprite per glyph: join each parent's glyphs left to right.
    let mut out: Vec<El> = Vec::new();
    let mut run: Vec<El> = Vec::new();
    let flush = |run: &mut Vec<El>, out: &mut Vec<El>| {
        // One batch node may hold several lines of glyphs: order by line, then x.
        run.sort_by_key(|g| (((g.r[1] + g.r[3]) / 20.0) as i32, g.r[0] as i32));
        let start = out.len();
        for g in run.drain(..) {
            let fresh = out.len() > start;
            match out.last_mut() {
                Some(t) if fresh && g.r[0] - t.r[2] < g.r[2] - g.r[0] && (g.r[1] - t.r[1]).abs() < g.r[3] - g.r[1] => {
                    t.s += &g.s;
                    union(&mut t.r, &g.r);
                }
                _ => out.push(El { k: Kind::Text, ..g }),
            }
        }
    };
    for e in cx.out {
        if !run.is_empty() && (e.k != Kind::Glyph || p(run[0].node + N_PARENT) != p(e.node + N_PARENT)) {
            flush(&mut run, &mut out);
        }
        if e.k == Kind::Glyph { run.push(e) } else { out.push(e) }
    }
    flush(&mut run, &mut out);
    cx.out = out;
    if raw { return cx.out.iter().map(|e| format!("{} {:?} {:x} {}\n", e.k as u8, e.r.map(|v| v as i32), p(e.node + N_PARENT), e.s)).collect(); }
    format(&scene, cx.fw, cx.fh, cx.out)
}

fn center(r: &[f32; 4]) -> (f32, f32) {
    ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0)
}
fn area(r: &[f32; 4]) -> f32 {
    (r[2] - r[0]) * (r[3] - r[1])
}
fn contains(r: &[f32; 4], p: (f32, f32)) -> bool {
    p.0 >= r[0] && p.0 <= r[2] && p.1 >= r[1] && p.1 <= r[3]
}
fn union(a: &mut [f32; 4], b: &[f32; 4]) {
    *a = [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
}

/// Frames that only decorate (plates, frames, portraits' stands) never label anything.
fn decorative(name: &str) -> bool {
    name.split('_').any(|t| matches!(t, "plate" | "frame" | "bg" | "base" | "line" | "small" | "shadow" | "glow" | "charastand" | "nameplate" | "resistbg"))
}

/// State words in a panel's frame name ("quest_missionplate_clear" -> "+clear").
fn state(name: &str) -> String {
    let words = ["clear", "complete", "lock", "new", "select", "selected", "active", "disable", "empty", "get", "max"];
    name.split('_').filter(|t| words.contains(t)).map(|t| format!(" +{t}")).collect()
}

/// One output line: tap rect, the elements labeling it, disabled flag.
struct Item<'a> { r: [f32; 4], labels: Vec<&'a El>, off: bool, pics: bool, talk: bool, state: String }

impl Item<'_> {
    /// Labels in reading order, space separated.
    fn text(&self) -> String {
        let mut l = self.labels.clone();
        // Reading order; queued battle commands ("cmd=attack") go last so the name leads.
        l.sort_by_key(|e| (e.s.starts_with("cmd="), ((e.r[1] + e.r[3]) / 48.0) as i32, e.r[0] as i32));
        let mut s = String::new();
        for t in l.iter().map(|e| e.s.as_str()).chain(std::iter::once(self.state.trim())).filter(|t| !t.is_empty()) {
            if !s.is_empty() && !s.ends_with('/') {
                s.push(' ');
            }
            s += t;
        }
        s
    }
}

fn format(scene: &str, w: f32, h: f32, els: Vec<El>) -> String {
    // Drop what big opaque sprites hide, then what is off screen.
    let mut vis: Vec<&El> = Vec::new();
    for e in &els {
        if e.k == Kind::Cover {
            vis.retain(|v| !contains(&e.r, center(&v.r)));
        } else if contains(&[0.0, 0.0, w, h], center(&e.r)) {
            vis.push(e);
        }
    }
    let mut buttons: Vec<Item> = vis
        .iter()
        .filter(|e| matches!(e.k, Kind::Touch | Kind::Off | Kind::Talk) && area(&e.r) < 0.5 * w * h)
        .map(|e| Item { r: e.r, labels: Vec::new(), off: e.k == Kind::Off, pics: false, talk: e.k == Kind::Talk, state: String::new() })
        .collect();
    // Mid-size framed panels (list cells, skill slots) group the texts drawn on them too.
    let panels = buttons.len();
    buttons.extend(
        vis.iter()
            .filter(|e| matches!(e.k, Kind::Img | Kind::Pic) && !e.s.starts_with('[') && (0.01..0.12).contains(&(area(&e.r) / (w * h))))
            .map(|e| Item { r: e.r, labels: Vec::new(), off: false, pics: false, talk: false, state: state(&e.s) }),
    );
    let mut loose: Vec<&El> = Vec::new();
    // Texts and captions first so that plain images only name otherwise unlabeled buttons.
    let mut items: Vec<&&El> = vis.iter().filter(|e| matches!(e.k, Kind::Text | Kind::Cap | Kind::Img | Kind::Pic | Kind::Anon)).collect();
    items.sort_by_key(|e| match e.k { Kind::Img | Kind::Pic => 1, Kind::Anon => 2, _ => 0 });
    for e in items {
        let c = center(&e.r);
        // Images never name panels; texts go to an enclosing dialog window, else to the
        // smallest enclosing button or panel.
        let n = if matches!(e.k, Kind::Img | Kind::Pic | Kind::Anon) { panels } else { buttons.len() };
        let rank = |i: usize| (!buttons[i].talk, area(&buttons[i].r));
        let best = (0..n).filter(|&i| contains(&buttons[i].r, c)).min_by(|&a, &b| rank(a).partial_cmp(&rank(b)).unwrap_or(std::cmp::Ordering::Equal));
        match best {
            Some(i) => {
                let b = &mut buttons[i];
                let pic = matches!(e.k, Kind::Img | Kind::Pic | Kind::Anon);
                let dist = |x: &El| (center(&x.r).0 - center(&b.r).0).hypot(center(&x.r).1 - center(&b.r).1);
                if pic && b.pics && b.labels.len() == 1 && dist(e) < dist(b.labels[0]) {
                    b.labels[0] = e; // a button named by a picture takes the one nearest its center
                } else if !(pic && !b.labels.is_empty()) && (e.k == Kind::Text || !b.labels.iter().any(|l| l.s == e.s)) {
                    b.pics = pic;
                    b.labels.push(e);
                }
            }
            // Decorative frames never label anything.
            None if e.k != Kind::Anon && !(e.k == Kind::Img && decorative(&e.s)) => loose.push(e),
            None => {}
        }
    }
    // Unlabeled buttons: keep enabled ones not overlapping a labeled button, shown as "?".
    // Empty panels are just decoration.
    // A button named only by an image yields to a texted panel over it (skill cells).
    let named: Vec<(usize, [f32; 4])> = buttons.iter().enumerate().filter(|b| !b.1.labels.is_empty()).map(|(i, b)| (i, b.r)).collect();
    let texted: Vec<(usize, [f32; 4])> = buttons.iter().enumerate().filter(|b| !b.1.labels.is_empty() && !b.1.pics).map(|(i, b)| (i, b.r)).collect();
    let mut i = 0;
    buttons.retain(|b| {
        let over = |rs: &[(usize, [f32; 4])]| rs.iter().any(|(j, r)| *j != i && contains(r, center(&b.r)));
        let keep = if b.labels.is_empty() { i < panels && !b.off && !over(&named) } else { !b.pics || !over(&texted) };
        i += 1;
        keep
    });
    // One touch area holding several side-by-side captions is a tab bar: one item per tab.
    let mut split = Vec::new();
    buttons.retain(|b| {
        let mut l = b.labels.clone();
        l.sort_by(|a, b| a.r[0].total_cmp(&b.r[0]));
        let tabs = l.len() > 1 && l.iter().all(|e| e.k == Kind::Cap) && l.windows(2).all(|w| w[1].r[0] >= w[0].r[2] - 0.3 * (w[0].r[2] - w[0].r[0]));
        if tabs {
            split.extend(l.into_iter().map(|e| Item { r: e.r, labels: vec![e], off: b.off, pics: false, talk: false, state: String::new() }));
        }
        !tabs
    });
    buttons.extend(split);
    // Loose items on one visual row read as one line ("hp 24500"), unless all are captions
    // (tabs) or one is a picture. Plain images only survive as labels of a text row
    // ("energy 0").
    loose.sort_by(|a, b| (a.r[1] + a.r[3]).total_cmp(&(b.r[1] + b.r[3])));
    let mut rows: Vec<(Item, bool)> = Vec::new();
    for e in loose {
        let pic = e.s.starts_with('[');
        let text = e.k == Kind::Text;
        let near = rows.iter_mut().rev().take(8).find(|(row, has_text)| {
            let overlap = e.r[3].min(row.r[3]) - e.r[1].max(row.r[1]);
            let gap = (e.r[0] - row.r[2]).max(row.r[0] - e.r[2]);
            (text || *has_text) && !pic && !row.labels[0].s.starts_with('[') && overlap > 0.4 * (e.r[3] - e.r[1]).min(row.r[3] - row.r[1]) && gap < 180.0
        });
        match near {
            Some((row, has_text)) => {
                row.labels.push(e);
                union(&mut row.r, &e.r);
                *has_text |= text;
            }
            None => rows.push((Item { r: e.r, labels: vec![e], off: false, pics: false, talk: false, state: String::new() }, text)),
        }
    }
    let plain = |row: &Item| row.labels.iter().all(|e| e.k == Kind::Img && !e.s.starts_with('['));
    buttons.extend(rows.into_iter().filter(|r| r.1 || !plain(&r.0)).map(|r| r.0));
    let key = |r: &[f32; 4]| ((center(r).1 / 24.0) as i32, center(r).0 as i32);
    buttons.sort_by_key(|b| key(&b.r));
    let mut o = format!("{} {w} {h}\n", scene.trim_start_matches(|c: char| c.is_ascii_digit()));
    // Same text twice on a row at nearly the same spot is one item drawn twice.
    let (mut prev, mut i) = ((String::new(), -1, f32::MIN), 0);
    for b in &buttons {
        let t = if b.labels.is_empty() { "?".to_string() } else { b.text() };
        let (row, (x, y)) = (key(&b.r).0, center(&b.r));
        if t.trim().is_empty() || (prev.0 == t && prev.1 == row && (prev.2 - x).abs() < 40.0) {
            continue;
        }
        let mark = if b.off { "~" } else if b.talk { "»" } else { "" };
        let _ = writeln!(o, "{i} {} {} {mark}{t}", x as i32, y as i32);
        (prev, i) = ((t, row, x), i + 1);
    }
    o
}

static PANIC: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
static MARK: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// Wait (up to `react` ms) for the screen to differ from the marked one, then until it is
/// unchanged for `settle` ms (or `max` ms elapse), and return it.
fn stable(settle: u64, max: u64, react: u64) -> String {
    let t0 = Instant::now();
    let mark = std::mem::take(&mut *MARK.lock().unwrap_or_else(|e| e.into_inner()));
    // Poll at most half the time: sleep at least as long as a snapshot takes.
    let timed = || {
        let t = Instant::now();
        let s = snapshot(false);
        std::thread::sleep(t.elapsed().max(Duration::from_millis(60)));
        s
    };
    let mut last = snapshot(false);
    while last == mark && t0.elapsed() < Duration::from_millis(react) {
        last = timed();
    }
    // A new scene keeps showing the old layers while it loads: give it longer to settle.
    let scene = |s: &str| s.split(' ').next().unwrap_or("").to_string();
    let settle = if !mark.is_empty() && scene(&mark) != scene(&last) { settle.max(1500) } else { settle };
    let mut since = Instant::now();
    while since.elapsed() < Duration::from_millis(settle) && t0.elapsed() < Duration::from_millis(max) {
        let s = timed();
        if s != last {
            (last, since) = (s, Instant::now());
        }
    }
    last
}

/// On an exploration map, add where the player is and what is near (kept out of the
/// settle comparison, since NPCs wander).
fn with_map(mut s: String) -> String {
    if s.starts_with("MapScene") {
        if let Some(m) = map::read(false) {
            s += &format!("{}\n", m.summary());
        }
    }
    s
}

/// Gesture through the cocos view; the JNI handles are (re)made on first use or failure.
fn gesture(jni: &mut Option<touch::Jni>, from: (f32, f32), to: (f32, f32), ms: u64) -> String {
    for _ in 0..2 {
        if jni.is_none() {
            match touch::Jni::new() {
                Ok(j) => *jni = Some(j),
                Err(e) => return format!("!touch: {e}\n"),
            }
        }
        match jni.as_ref().map(|j| j.gesture(from, to, ms)) {
            Some(Ok(())) => return String::new(),
            _ => *jni = None,
        }
    }
    "!touch failed\n".into()
}

fn handle(cmd: &str, jni: &mut Option<touch::Jni>) -> String {
    let mut a = cmd.split_whitespace();
    let name = a.next().unwrap_or("d");
    // Durations are capped so that one request cannot stall the server for long.
    let n: Vec<f32> = a.clone().filter_map(|x| x.parse().ok()).collect();
    let dur = |v: f32| v.clamp(0.0, 30000.0) as u64;
    match (name, &n[..]) {
        ("v", _) => VERSION.into(),
        ("r", _) => snapshot(true),
        ("map", n) => map::read(true).map_or("!no map\n".into(), |m| m.ascii(n.first().map_or(10, |r| (*r as i32).clamp(2, 40)))),
        ("g", [x, y]) => go(jni, (*x as i32, *y as i32)),
        ("mv", _) => moves(jni, &cmd.split_whitespace().skip(1).collect::<Vec<_>>()),
        ("u", _) => data::unit(cmd[1..].trim()),
        // Tap / hold at a surface point, swipe between two.
        ("t", [x, y]) => gesture(jni, (*x, *y), (*x, *y), 60),
        ("t", [x, y, ms]) => gesture(jni, (*x, *y), (*x, *y), dur(*ms)),
        ("s", [x, y, ex, ey, ms]) => gesture(jni, (*x, *y), (*ex, *ey), dur(*ms)),
        // Copy a game data file out to shared storage (`ffbe pull`, to refresh offline tables).
        ("c", _) => match (a.next(), a.next()) {
            (Some(from), Some(to)) if from.starts_with("/data/data/") && to.starts_with("/sdcard/Download/") && !cmd.contains("..") => {
                format!("{:?}\n", std::fs::copy(from, to))
            }
            _ => "!bad copy\n".into(),
        },
        ("m", _) => {
            *MARK.lock().unwrap_or_else(|e| e.into_inner()) = snapshot(false);
            String::new()
        }
        ("d", n) => {
            let ms = |i: usize| n.get(i).map_or(0, |v| *v as u64);
            with_map(stable(ms(0), ms(1), ms(2)))
        }
        _ => format!("!bad command: {cmd}\n"),
    }
}

/// One request per connection: ';'-separated commands in, their replies out (on an error:
/// the error, then the current screen). "q" stops the server so that a newer agent can
/// take the port.
fn serve(port: u16) {
    let Ok(l) = TcpListener::bind(("127.0.0.1", port)) else { return };
    let mut jni = None;
    for s in l.incoming().flatten() {
        let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
        let mut line = String::new();
        if BufReader::new(std::io::Read::take(&s, 4096)).read_line(&mut line).is_err() {
            continue;
        }
        if line.trim() == "q" {
            // Leave as little behind as possible: a replaced agent stays mapped.
            drop(jni.take());
            data::clear();
            *TEXTURES.lock().unwrap_or_else(|e| e.into_inner()) = None;
            *CLASSES.lock().unwrap_or_else(|e| e.into_inner()) = None;
            let _ = (&s).write_all(b"bye\n");
            return;
        }
        let mut out = String::new();
        for cmd in line.split(';').map(str::trim).filter(|c| !c.is_empty()) {
            // A panic must never unwind into (or abort) the game process.
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle(cmd, &mut jni)));
            let r = r.unwrap_or_else(|_| format!("!agent error: {}\n", PANIC.lock().unwrap_or_else(|e| e.into_inner())));
            // After a failed step, skip the rest; a failed gesture or walk also reports the
            // screen.
            let failed = r.starts_with('!');
            out += &r;
            if failed {
                if ["t ", "s ", "mv ", "g "].iter().any(|c| cmd.starts_with(c)) {
                    out += &with_map(snapshot(false));
                }
                break;
            }
        }
        let _ = (&s).write_all(out.as_bytes());
    }
}

/// JVMTI entry point (`cmd activity attach-agent <pkg> <so>[=port]`).
/// # Safety
/// Called by ART with a NUL-terminated option string or null.
#[no_mangle]
pub unsafe extern "C" fn Agent_OnAttach(vm: *mut jni_sys::JavaVM, opt: *const std::ffi::c_char, _r: *mut u8) -> i32 {
    touch::init(vm);
    let port = (!opt.is_null()).then(|| unsafe { std::ffi::CStr::from_ptr(opt) }.to_str().ok()?.parse().ok()).flatten();
    std::panic::set_hook(Box::new(|i| *PANIC.lock().unwrap_or_else(|e| e.into_inner()) = i.to_string()));
    let _ = std::thread::Builder::new().name("ffbe-agent".into()).stack_size(8 << 20).spawn(move || serve(port.unwrap_or(47123)));
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_names_become_short_labels() {
        assert_eq!(classify("middlebutton_label_close").1, "close");
        assert_eq!(classify("footer_btn_home_off").1, "home");
        assert_eq!(classify("sq_label_quest2").1, "quest");
        assert_eq!(classify("battle_com_auto_btn").1, "auto");
        assert_eq!(classify("event_skipbutton").1, "skip");
        assert_eq!(classify("battle_com_mini_defense").1, "cmd=defense");
        assert!(!classify("battle_com_mini_baloon_jump").1.starts_with("cmd="));
        assert!(classify("footer_btn_bg").0 == Kind::Img);
    }

    #[test]
    fn panel_state_words() {
        assert_eq!(state("quest_missionplate_clear"), " +clear");
        assert_eq!(state("quest_missionplate"), "");
    }

    #[test]
    fn glyph_lines_and_buttons_format() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let out = format(
            "9TestScene",
            900.0,
            1600.0,
            vec![
                el(Kind::Touch, [0.0, 0.0, 200.0, 100.0], ""),
                el(Kind::Cap, [10.0, 10.0, 190.0, 90.0], "close"),
                el(Kind::Text, [300.0, 500.0, 360.0, 530.0], "hp"),
                el(Kind::Text, [400.0, 500.0, 480.0, 530.0], "24500"),
            ],
        );
        assert_eq!(out, "TestScene 900 1600\n0 100 50 close\n1 390 515 hp 24500\n");
    }

    #[test]
    fn tab_bars_split_and_panel_commands_go_last() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let out = format(
            "1S",
            900.0,
            1600.0,
            vec![
                el(Kind::Touch, [0.0, 0.0, 600.0, 100.0], ""),
                el(Kind::Cap, [0.0, 10.0, 200.0, 90.0], "quest"),
                el(Kind::Cap, [200.0, 10.0, 400.0, 90.0], "episode"),
                el(Kind::Touch, [0.0, 300.0, 400.0, 400.0], ""),
                el(Kind::Cap, [0.0, 300.0, 50.0, 330.0], "cmd=attack"),
                el(Kind::Text, [60.0, 320.0, 200.0, 350.0], "Rain"),
            ],
        );
        assert_eq!(out, "S 900 1600\n0 100 50 quest\n1 300 50 episode\n2 200 350 Rain cmd=attack\n");
    }

    #[test]
    fn cover_hides_earlier_items() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let out = format(
            "1S",
            900.0,
            1600.0,
            vec![el(Kind::Text, [10.0, 10.0, 90.0, 40.0], "behind"), el(Kind::Cover, [0.0, 0.0, 900.0, 1600.0], ""), el(Kind::Text, [10.0, 10.0, 90.0, 40.0], "front")],
        );
        assert_eq!(out, "S 900 1600\n0 50 25 front\n");
    }
}
