//! Agent for FFBE (cocos2d-x 3.16, libgame.so arm64): inside the Android app (`phone`), or beside
//! the Windows port of the game (`pc`). Reads the scene graph with fault-safe memory reads and
//! serves a compact text view on 127.0.0.1:47123 (Windows: see `port_of`). Offsets come from the exported getters of the
//! shipped libgame.so.

mod bag;
mod chain;
mod craft;
mod data;
mod duel;
mod errands;
mod esper;
mod files;
mod foes;
mod fx;
mod map;
mod monster;
mod opens;
mod ranking;
#[cfg(windows)]
pub mod pc;
#[cfg(not(windows))]
mod phone;
mod route;
mod stats;
mod summon;
#[cfg(any(windows, test))]
mod tables;
mod talk;
mod touch;
mod tour;
mod trophy;
mod web;
pub use web::on;

#[cfg(windows)]
use pc as host;
#[cfg(not(windows))]
use phone as host;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// For the CLI, which answers lookups itself where it can reach the tables.
pub use {data::{info_of, top}, files::{keep_copies, ENCRYPTED}};

const VERSION: &str = match option_env!("FFBE_AGENT_VER") { Some(v) => v, None => "dev" };
const DIRECTOR: u64 = 0x3efd320; // &Director::s_SharedDirector
const LAYERS: u64 = 0x3a50700; // GameLayer::shared() instance
const BATTLE_STATE: u64 = 0x39f0868; // BattleState::shared() instance
const USER_STATE: u64 = 0x3a26b80; // UserState::shared() instance
const BATTLE_SPEED: u64 = 0x4710000; // 1-3, set by the speed button
#[cfg(not(windows))]
const PORT: u16 = 47123;
const FRAMES_TABLE: &str = include_str!("../frames.txt");

// cocos2d::Node
const N_SCALE: u64 = 0x44; // x, y
const N_POS: u64 = 0x50;
const N_ANCHOR: u64 = 0x70; // in points
const N_SIZE: u64 = 0x80;
const N_TF: u64 = 0xcc; // _transform: node-to-parent (Mat4), refreshed every drawn frame
const N_CHILD: u64 = 0x178; // Vector<Node*> begin,end
const N_PARENT: u64 = 0x190;
const N_VIS: u64 = 0x1f9;
const N_FREE: u64 = 0x1fa; // _ignoreAnchorPointForPosition
const N_OPA: u64 = 0x218; // _displayedOpacity
const N_COLOR: u64 = 0x21a; // _displayedColor: r, g, b
const HDR: u64 = N_SCALE; // node bytes read in one go: N_SCALE ..= N_COLOR
const HDR_LEN: usize = (N_COLOR - HDR + 3) as usize;
const LABEL_TXT: u64 = 0x328; // Label::_utf8Text
const SPR_TEX: u64 = 0x368; // Sprite::_texture
const SPR_RECT: u64 = 0x408; // Sprite::_rect
const SCRL_CLIP: u64 = 0x4a4; // ScrlLayer::getClipRect(): Rect in design points
const BTN_ON: u64 = 0x310; // SpriteButton::_isEnable
const BTN_BASE: u64 = 0x360; // SpriteButton base sprite
const BTN_TOUCH: u64 = 0x380; // SpriteButton's own TouchObject
const ID: [f32; 16] = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];

pub(crate) fn rd<T: Copy>(a: u64) -> Option<T> {
    let mut v = std::mem::MaybeUninit::<T>::uninit();
    (a >= 0x10000 && host::read(a, v.as_mut_ptr().cast(), std::mem::size_of::<T>())).then(|| unsafe { v.assume_init() })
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
/// Itanium RTTI mangled name of the class with this vtable, e.g. "11StringLabel".
fn rtti_name(vtable: u64) -> String {
    cstr(p(p(vtable.wrapping_sub(8)) + 8), 64)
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
        if !rtti_name(p(ti)).contains("__si_class") {
            break;
        }
        ti = p(ti + 16);
    }
    // Not from the object again: the game may have put another one in its place by now.
    let v: ClassInfo = (rtti_name(vt).into(), label);
    if vt != 0 {
        c.insert(vt, v.clone());
    }
    v
}
fn class(o: u64) -> std::sync::Arc<str> {
    class_info(o).0
}

/// Frames that only decorate: gradients, borders, gauge bars, lit tabs, stat-up arrows,
/// title pictures, the icons of buffs over a battle and empty party slots. (Large mission stars repeat the plate's "+clear".)
fn decor(n: &str) -> bool {
    const STARTS: [&str; 7] = ["commonR_AreaTitle", "battle_unit_", "battle_bg_", "battle_icon_buff_", "battle_icon_debuff_", "common_tabNavi", "common_ability_gd"];
    const ENDS: [&str; 25] = [
        "gradation", "line_basic", "status_bonus", "DecoFrame", "frame_bottom", "_separate", "exp_gauge", "status_up_mini", "_bg_black", "tab_bg", "effect_tab_on", "spotLight", "unit_icon_on", "statusbg", "missionstar", "missionstar_frame",
        "missionstar_silver", "backing_text", "unit_exp", "unit_limit_exp", "unit_magic_lv", "num_slider_bg", "drop_bonus", "TitleSub_Plate", "orbBackground",
    ];
    STARTS.iter().any(|d| n.starts_with(d)) || ENDS.iter().any(|d| n.ends_with(d))
}

/// Pictures that are only scenery: map tiles, ambient effects, sparkling stars, the Home backdrop, and the clouds over the maps of
/// the world and a land. Those drift by without end, so a page with them would never stand still.
fn scenery(stem: &str) -> bool {
    ["mapchip", "map_effect", "battle_bg", "loginbonus_st", "land_animation", "area_animation"].iter().any(|p| stem.starts_with(p))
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
/// The atlas of a texture that the game draws but lists no more, as after the first download of
/// FFBE ReVision: the only one with exactly this frame.
fn atlas(r: [f32; 4]) -> Option<&'static str> {
    let mut with = frames().iter().filter(|(_, fs)| fs.iter().any(|f| f.0 == r)).map(|(tex, _)| *tex);
    with.next().filter(|_| with.next().is_none())
}
/// Name of the smallest atlas frame containing the center of a sprite's texture rect.
fn frame(tex: &str, r: [f32; 4]) -> Option<&'static str> {
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    let fs = frames().get(tex)?;
    let hit = fs.iter().filter(|(f, _)| x >= f[0] && x < f[0] + f[2] && y >= f[1] && y < f[1] + f[3]);
    hit.min_by(|a, b| (a.0[2] * a.0[3]).total_cmp(&(b.0[2] * b.0[3]))).map(|f| f.1)
}
/// A choice of a page that sorts, filters, or equips: "sort_label_handr_s2" -> "handr +selected",
/// "sort_btn_att1_1" -> "fire".
fn choice(n: &str) -> Option<String> {
    // As the buttons show them, not in the order of the game's ids.
    const AILMENTS: [&str; 13] = ["poison", "blind", "sleep", "silence", "paralysis", "confusion", "disease", "petrify", "green skull", "death", "charm", "stop", "berserk"];
    let chosen = |state: &str| if state.ends_with('2') { " +selected" } else { "" };
    // The tabs of the materia list.
    if let Some((tab, state)) = n.strip_prefix("unit_btn9_text_").and_then(|t| t.rsplit_once('_')) {
        let tab = match tab {
            "buttlesupport" => "battle support",
            "statussupport" => "status support",
            _ => tab,
        };
        return Some(format!("{tab}{}", chosen(state)));
    }
    let label = n.strip_prefix("sort_label_");
    let (name, state) = label.or(n.strip_prefix("sort_btn_"))?.rsplit_once('_')?;
    let nth = |kind: &str, of: &[&str]| Some(of.get(name.strip_prefix(kind)?.parse::<usize>().ok()?.checked_sub(1)?)?.to_string());
    let name = match name {
        "mini" | "and1" => return None,
        "attack" | "attack2" => "atk".into(),
        "defense" | "defense2" => "def".into(),
        "magic" | "magic2" => "mag".into(),
        "mind" | "mind2" => "spr".into(),
        "att9" => "no element".into(),
        "no" => "number".into(),
        _ => nth("att", &data::ELEM).or_else(|| nth("badst", &AILMENTS)).unwrap_or(name.into()),
    };
    Some(name + chosen(state))
}
/// The pictures that the PC version adds to its wide picture, which only decorate.
const WIDE: &str = "assets/wide/";
/// Marks the touch area of a list row that is partly scrolled out of view: its name may be there.
const CUT: &str = "cut";
/// Ends the name of the black copy that the game draws over a skill that cannot be chosen now.
const DIM: &str = "_dim";
/// The button in the Chamber of the Fallen that turns its list to the Scorn trials and back.
const SCORN: &str = "Attack/Scorn trials";
/// Frame name -> element kind and short label:
/// "middlebutton_label_close" -> close, "footer_btn_home_off" -> home, "mypage_icon_mission1" -> mission.
fn classify(n: &str) -> (Kind, String) {
    // Battle unit panels show the queued command as a small icon.
    if let Some(c) = n.strip_prefix("battle_com_mini_").filter(|c| !c.starts_with("baloon")) {
        return (Kind::Cap, format!("cmd={c}"));
    }
    // Mission stars of a quest: earned or not.
    if n.contains("missionstar") && n.contains("mini") {
        return (Kind::Cap, if n.contains("frame") { "☆" } else { "★" }.into());
    }
    // "checkbox_off", "common_radiobutton_on", "checkbox_on_yell"
    if let Some(mark) = n.strip_prefix("checkbox_").or(n.strip_prefix("common_radiobutton_")) {
        return (Kind::Cap, if mark.starts_with("on") { "(on)" } else { "(off)" }.into());
    }
    const WORDS: [(&str, &str); 28] = [("summon_label_lv_big", "lv"), ("minimum_arrow_r", ">"), ("middlebutton_label_cancellation", "cancel"), ("minibutton_label_cancellation", "cancel"), ("minibutton_label_preemption", "include all"), ("moogleking_icon1", "exchange"), ("mypage_expedition3", "expedition (locked)"), ("mypage_colosseum3", "arena (locked)"), ("lack_limit", "(LB gauge low)"), ("lack_mp", "(MP low)"), ("lack_summon", "(can't evoke)"), ("unit_charastand_common_small", "empty slot"), ("summon_nothing", "no esper"), ("quest_new", "NEW"), ("middlebutton_label_on", "ON"), ("middlebutton_label_off", "OFF"), ("minibutton_label_on", "ON"), ("minibutton_label_off", "OFF"), ("home_VC_default", "vision card"), ("mypage_icon_pq1", "panel quests"), ("mypage_icon_emblempass1", "adventurer rewards"), ("rule_icon1", "how to play"), ("unit_magic_-", "-"), ("quest_stamina", "energy"), ("quest_wave", "battles"), ("quest_level", "difficulty"), ("text_mp", "mp"), ("unit_lvup_info", "next")];
    // The equipment types a unit can use read as one row of words.
    if let Some(t) = n.strip_prefix("equip_category_") {
        return (Kind::Text, t.into());
    }
    // Written over a skill that cannot be used now, for whatever kind of skill.
    if n.starts_with("unavailable_") || n == "mb_unavailable" {
        return (Kind::Cap, "(unavailable)".into());
    }
    if n.starts_with("advent_icon") {
        return (Kind::Cap, if n.ends_with("lock") { "Scorn trials (locked)" } else { SCORN }.into());
    }
    if n == "quest_rankbonus" {
        return (Kind::Thing, "till rank".into());
    }
    if n == "unit_icon_off" {
        return (Kind::Img, n.into());
    }
    if let Some((_, c)) = WORDS.iter().find(|a| a.0 == n) {
        return (Kind::Cap, c.to_string());
    }
    if let Some(c) = choice(n) {
        return (Kind::Cap, c);
    }
    let n = &n.replace('-', "_"); // "commonR_btnDiamondL_back-off"
    // The footer shows on most screens; under a window it is disabled and then says nothing.
    if let Some(tab) = n.strip_prefix("footer_btn_").and_then(|t| t.strip_suffix("_off").or(t.strip_suffix("_on"))) {
        return (Kind::Pic, tab.into());
    }
    // A stat of a unit: "unit_status_label_attack", "fellow_status_label_attack".
    if let Some(stat) = n.split_once("_status_label_").and_then(|(_, s)| [("attack", "atk"), ("defense", "def"), ("magic", "mag"), ("mind", "spr")].iter().find(|x| x.0 == s)) {
        return (Kind::Cap, stat.1.into());
    }
    let cut = ["label_", "btn_", "icon_", "tab_", "equip_category_"].iter().filter_map(|m| n.rfind(m).map(|i| i + m.len())).max();
    if let Some(i) = cut {
        let c = n[i..].trim_end_matches("_off").trim_end_matches("_on").trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
        if !c.is_empty() && !c.starts_with("bg") && !matches!(c, "base" | "frame" | "glow" | "shadow" | "line" | "effect" | "on" | "off") {
            // "spd_tab_event2", but "gacha_tab_pay_1" and "unit_tab_UOC_units_1": the open tab.
            let first = n.starts_with("gacha") || n.contains("_UOC_");
            // And those of the recipes: "cre_label_armor_2".
            let open = (n.contains("_tab_") || n.starts_with("cre_label_")) && n.ends_with(if first { '1' } else { '2' });
            let open = if open { " +selected" } else { "" };
            return (Kind::Cap, format!("{c}{open}"));
        }
    }
    let pic = ["arrow", "check", "tab"].iter().any(|k| n.contains(k));
    // "battle_com_auto_btn" -> "auto", "party_load_icon1" -> "party_load".
    let noise = ["battle", "com", "icon", "common", "mypage", "header", "footer", "bar", "commonr", "quest", "event", "txt", "off"];
    let t: Vec<&str> = n.split('_').filter(|t| !t.starts_with("btn") && !noise.contains(&t.trim_end_matches(|c: char| c.is_ascii_digit()).to_ascii_lowercase().as_str())).collect();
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
enum Kind { Text, Cap, Img, Pic, Anon, Touch, Off, Talk, Stage, Cover, Bar, Foe, Thing, Glyph }
struct El { k: Kind, r: [f32; 4], s: String, node: u64 }

/// Texture -> (its TextureCache node, the node's key hash, file path once it was asked for).
type Textures = HashMap<u64, (u64, u64, String)>;
static TEXTURES: std::sync::Mutex<Option<Textures>> = std::sync::Mutex::new(None);

/// List the textures anew for a snapshot: one that is freed leaves its node in memory as it was,
/// and its address goes to the next texture, which may be a text. Known file paths are kept.
fn list_textures(cache: u64) {
    let mut known = TEXTURES.lock().unwrap_or_else(|e| e.into_inner());
    let old = known.take().unwrap_or_default();
    let mut new = Textures::new();
    // Again when the game changed the list meanwhile.
    for _ in 0..3 {
        new.clear();
        let (mut node, mut seen) = (p(cache + 0x158), 0);
        while let Some([next, hash, _, _, _, texture]) = rd::<[u64; 6]>(node).filter(|_| seen < 20_000) {
            let path = old.get(&texture).filter(|e| (e.0, e.1) == (node, hash)).map(|e| e.2.clone());
            new.insert(texture, (node, hash, path.unwrap_or_default()));
            (node, seen) = (next, seen + 1);
        }
        if seen == p(cache + 0x160) {
            break;
        }
    }
    *known = Some(new);
}

/// What a snapshot lists: the screen, all of it in raw form, or also what is scrolled out of
/// it (map stages marked "@").
#[derive(Clone, Copy, PartialEq)]
enum View { Screen, Raw, All }
struct Ctx { view: View, scale: f32, vp: [f32; 16], fw: f32, fh: f32, vpr: [f32; 4], out: Vec<El>, owned: Vec<u64>, list: bool, idle: Vec<u64>, scroll: Option<([f32; 4], u64)>, player: Option<((f32, f32), usize)> }

impl Ctx {
    /// Screen rect (points, top-left origin) of a node's content box.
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
    fn path(&self, n: u64) -> String {
        let t = p(n + SPR_TEX);
        if t == 0 {
            return String::new();
        }
        let mut known = TEXTURES.lock().unwrap_or_else(|e| e.into_inner());
        let Some(e) = known.as_mut().and_then(|k| k.get_mut(&t)) else {
            return rd(n + SPR_RECT).and_then(atlas).unwrap_or_default().into();
        };
        if e.2.is_empty() {
            e.2 = sstr(e.0 + 0x10);
        }
        e.2.clone()
    }

    /// Atlas frame of a sprite, else its texture file.
    fn name(&self, n: u64) -> String {
        let path = self.path(n);
        frame(&path, rd(n + SPR_RECT).unwrap_or([0.0; 4])).map_or(path.clone(), str::to_string)
    }

    /// Whether a big sprite lets what is behind it show: overlays, foes and units; and the
    /// battle background, which has nothing behind it.
    fn translucent(&self, n: u64) -> bool {
        let name = self.name(n);
        // The frame of a window with only its corners painted lies over what the window holds.
        ["monster_anime_", "unit_anime_", "battle_bg_", "gradation", "gradient", "shadow", "glow", "light", "effect", "fade", "frame_cornerdot", "bg_cornerDot", WIDE].iter().any(|k| name.contains(k))
    }

    fn element(&mut self, n: u64, info: &ClassInfo, r: [f32; 4], dimmed: bool) -> Option<(Kind, String, [f32; 4])> {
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
            if self.view == View::Raw {
                return Some((Kind::Img, format!("{path}@{},{},{},{} {}", rc[0], rc[1], rc[2], rc[3], frame(path, rc).unwrap_or("")), r));
            }
            // The bar of the phone: clock, battery.
            if path.starts_with(WIDE) || path.contains("/systembar/") || path.starts_with("font/sys_num") {
                return None;
            }
            self.list |= path.contains("window/scroll_b") || path.contains("window/scroll2_b");
            // The offline build's battle speed toggle uses an uncached 118x80 texture.
            if path.is_empty() && rc == [0.0, 0.0, 118.0, 80.0] {
                return Some((Kind::Pic, "speed".into(), r));
            }
            // The base of the shift button in the list of a unit's skills, without a touch area, in the
            // two colors of the kinds of shift. (A third one, y 391, is the grey one.)
            if path == "spritestudio/battle/battle_animation_ext3.png" && [651.0, 781.0].iter().any(|y| rc == [1.0, *y, 500.0, 128.0]) {
                return Some((Kind::Cap, "brave shift".into(), [r[0].max(0.0), r[1], r[2], r[3]]));
            }
            return match frame(path, rc) {
                Some(_) if path.starts_with("font/itemrarity") => None,
                Some(f) if path.starts_with("font/") => Some((Kind::Glyph, f.to_string(), r)),
                // The one of the wide picture goes on below the screen.
                Some(f) if ["talk_window", "message_window", "cinema_window"].iter().any(|w| f.contains(w)) => Some((Kind::Talk, String::new(), overlap(&r, &[0.0, 0.0, self.fw, self.fh]))),
                // Limit burst gauge: the bar is scaled to the fill ratio of its texture width
                // (the "full" overlay blinks, so the bar alone decides).
                Some(f) if f.ends_with("limit_bar_full") => None,
                Some(f) if f.ends_with("limit_bar") => {
                    let pct = (r[2] - r[0]) / (rc[2] * self.scale) * 100.0;
                    Some((Kind::Text, format!("LB{}%", pct.round().min(100.0)), r))
                }
                Some("battle_unit_mp_gauge") => Some((Kind::Cap, "mp".into(), r)),
                Some("battle_summon_bar") => {
                    let orbs = (r[2] - r[0]) / (rc[2] * self.scale) * 10.0;
                    Some((Kind::Text, format!("evoke gauge {}/10", orbs.round().min(10.0)), r))
                }
                Some("header_bar_roundedcorners" | "header_bar_bkgradation" | "header_bar_hamburgerbtn") => Some((Kind::Bar, String::new(), r)),
                // The gray face of a button that does nothing now; it has no touch area.
                Some("commonR_btnM_bg-gray-off" | "commonR_btnS_bg-gray-off") => Some((Kind::Off, String::new(), r)),
                // Faces of buttons that some units do not have: no item of their own.
                Some("unit_bs_button1" | "unit_bs_button2") => Some((Kind::Img, "brave shift".into(), r)),
                Some(f) if f.contains("raritymax_info") => Some((Kind::Img, "max rarity".into(), r)),
                // Just under the unit that it is about.
                Some("unit_chara_label_party") => Some((Kind::Cap, "party".into(), [r[0], r[1] - 0.6 * (r[3] - r[1]), r[2], r[3] - 0.6 * (r[3] - r[1])])),
                Some(f) if decor(f) => None,
                Some(f) if f.starts_with("homeBanner_") => route::old_tile(f, dimmed).map(|t| (Kind::Cap, t, r)),
                Some(f) => {
                    let (k, s) = classify(f);
                    Some((k, s, r))
                }
                // Standalone pictures: large ones (tutorial pages, banners) are listed, small ones
                // (unit/monster sprites) only name otherwise unlabeled buttons.
                None if !path.contains("image/ui/") && !path.starts_with("font/") => {
                    let stem = path.rsplit('/').next()?.split('.').next()?;
                    if stem == "map_character1" {
                        self.player = Some((center(&r), self.out.len())); // the party leader on an exploration map
                    }
                    if stem.starts_with("map_icon") {
                        // World/area map stage: the icon is the button; its name label (wider) sits below.
                        let (side, below) = ((r[2] - r[0]) * 0.5, (r[3] - r[1]) * 0.6);
                        return Some((Kind::Stage, String::new(), [r[0] - side, r[1], r[2] + side, r[3] + below]));
                    }
                    if let Some(id) = stem.strip_prefix("unit_anime_") {
                        return Some((Kind::Anon, format!("[{}]", data::unit_name(id).as_deref().unwrap_or(stem)), r));
                    }
                    if let Some(id) = stem.strip_prefix("monster_anime_") {
                        // At any size (battle() replaces it). A sprite is shared by monsters whose
                        // ids add two digits.
                        let name = id.parse::<i32>().ok().and_then(|id| (0..5).find_map(|n| data::monster_name(id.checked_mul(100)? + n)));
                        return Some((Kind::Anon, format!("[{}]", name.as_deref().unwrap_or(stem)), r));
                    }
                    // "unit_type_support", next to "type".
                    if let Some(role) = stem.strip_prefix("unit_type_") {
                        return Some((Kind::Cap, role.into(), r));
                    }
                    // Unit portraits read as the unit's name.
                    if let Some(name) = stem.strip_prefix("unit_ills_").and_then(data::unit_name) {
                        return Some((Kind::Cap, name, r));
                    }
                    if let Some(tile) = route::old_tile(stem, dimmed) {
                        return Some((Kind::Cap, tile, r));
                    }
                    // A hand that shows what to do moves about: only the words are listed, with what is below.
                    if stem == "tutorial_animation" && rc == [2.0, 2.0, 272.0, 136.0] {
                        return Some((Kind::Cap, "(swipe right)".into(), r));
                    }
                    if path.starts_with("image/icon/") {
                        let (k, s) = classify(stem); // "icon_lapis"
                        return Some((k, s, r));
                    }
                    // "december-world", "espers-orb-left": a tile of Home in the season's look.
                    // Its parts float up and down, which must not count as a changing screen.
                    if path.contains("/sd/home/") {
                        let r = if r[1] > 0.5 * self.fh { [r[0], 0.6 * self.fh, r[2], 0.76 * self.fh] } else { r };
                        return route::tile(stem).map(|t| (Kind::Cap, t.into(), r));
                    }
                    if let Some(name) = data::picture_name(stem) {
                        return Some((Kind::Thing, name, r));
                    }
                    // "gacha_btns_gold_free_1_1": what a summon takes, next to its price and count.
                    if stem.starts_with("gacha_btn") {
                        let kind = ["free", "ticket"].into_iter().find(|k| stem.contains(k)).unwrap_or("summon");
                        return Some((Kind::Cap, kind.into(), r));
                    }
                    if stem == "bundle_animation" && rc[0] == 67.0 {
                        return Some((Kind::Cap, "bundles".into(), r));
                    }
                    // Animation parts only name a button that has nothing else.
                    let k = if area(&r) > 0.05 * page(self.fw, self.fh) && !path.starts_with("spritestudio/") { Kind::Img } else { Kind::Anon };
                    (!scenery(stem) && !matches!(stem, "" | "fill" | "cc_2x2_white_image")).then(|| (k, format!("[{stem}]"), r))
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
            // One read for the node fields used here (scale .. displayed opacity).
            let Some(h) = rd::<[u8; HDR_LEN]>(n + HDR) else { continue };
            let f32at = |o: u64| f32::from_ne_bytes(h[(o - HDR) as usize..][..4].try_into().unwrap_or_default());
            let u64at = |o: u64| u64::from_ne_bytes(h[(o - HDR) as usize..][..8].try_into().unwrap_or_default());
            if depth < 3 && self.idle.contains(&n) {
                continue;
            }
            if depth > 48 || h[(N_VIS - HDR) as usize] != 1 || h[(N_OPA - HDR) as usize] < 8 {
                continue;
            }
            let mut tf: [f32; 16] = std::array::from_fn(|i| f32at(N_TF + 4 * i as u64));
            // Scale and place as drawing would make them now.
            let at = |i: usize| {
                let o = 4 * i as u64;
                let (scale, anchor) = (f32at(N_SCALE + o), f32at(N_ANCHOR + o));
                let free = if h[(N_FREE - HDR) as usize] != 0 { anchor } else { 0.0 };
                (scale, f32at(N_POS + o) + free - anchor * scale)
            };
            if tf == ID {
                // Maybe not drawn yet, like the numbers of the header, which are made anew all
                // the time.
                ((tf[0], tf[12]), (tf[5], tf[13])) = (at(0), at(1));
            }
            let m = mul(&parent, &tf);
            let r = self.rect(&m, f32at(N_SIZE), f32at(N_SIZE + 4));
            let info = class_info(n);
            // Scroll layers clip their content (list rows scrolled out of view stay "visible").
            let mut clip = clip;
            if &*info.0 == "9ScrlLayer" {
                if let Some([x, y, w, h]) = rd::<[f32; 4]>(n + SCRL_CLIP).filter(|c| c[2] > 1.0 && c[3] > 1.0 && c.iter().all(|v| v.is_finite())) {
                    let mut t = ID;
                    (t[12], t[13]) = (x, y);
                    let whole = w * self.scale > self.fw - 2.0 && h * self.scale > self.fh - 2.0;
                    if is_wide(self.fw, self.fh) && !whole {
                        // The wide picture moves and shrinks some windows only while it draws them:
                        // their clip areas have to follow.
                        for (i, scale, place) in [(0, tf[0], tf[12]), (1, tf[5], tf[13])] {
                            let (now, before) = at(i);
                            let k = if now == 0.0 { 1.0 } else { scale / now };
                            (t[5 * i], t[12 + i]) = (k, place + (t[12 + i] - before) * k);
                        }
                    }
                    let c = self.rect(&t, w, h);
                    let c = [clip[0].max(c[0]), clip[1].max(c[1]), clip[2].min(c[2]), clip[3].min(c[3])];
                    let seen = overlap(&c, &[0.0, 0.0, self.fw, self.fh]);
                    // Most of them fill the screen and hold no list, some hold one long line.
                    let lists = 0.1 * page(self.fw, self.fh)..0.9 * self.fw * self.fh;
                    if lists.contains(&area(&seen)) && self.scroll.is_none_or(|s| area(&s.0) < area(&seen)) {
                        self.scroll = Some((seen, n));
                    }
                    if self.view != View::All {
                        clip = c;
                    }
                }
            }
            let shown = contains(&clip, center(&r));
            // Big sprites (windows, dim layers, backgrounds) hide whatever was drawn before
            // them; translucent overlays (gradients, glows) do not.
            if shown && area(&r) > 0.12 * page(self.fw, self.fh) && info.0.contains("Sprite") && !info.0.contains("Button") && !self.translucent(n) {
                // The base of a window has its frame as separate sprites around it. Wide pages have
                // buttons closer to it.
                let border = if is_wide(self.fw, self.fh) { 24.0 } else { 40.0 };
                let edge = if self.name(n).trim_end_matches(".png").ends_with("_base") { border * self.scale } else { 0.0 };
                let r = [r[0] - edge, r[1] - edge, r[2] + edge, r[3] + edge];
                self.out.push(El { k: Kind::Cover, r: overlap(&r, &clip), s: String::new(), node: n });
            }
            let color = &h[(N_COLOR - HDR) as usize..][..3];
            let dimmed = color.iter().all(|c| *c < 200);
            if let Some((k, mut s, mut r)) = self.element(n, &info, r, dimmed) {
                if dimmed {
                    if self.view == View::Raw && k == Kind::Img {
                        let _ = write!(s, " color {color:?}");
                    } else if s.starts_with("button_") {
                        s.push_str(DIM);
                    }
                }
                // A list row partly scrolled out of view is tapped on its visible part, if
                // that is big enough to show what the row is; the cell of a skill has its name
                // at the top.
                if matches!(k, Kind::Touch | Kind::Off) || s.starts_with("button_") {
                    let v = overlap(&r, &clip);
                    let part = if s.starts_with("button_") { 0.2 } else { 0.4 };
                    if v[2] - v[0] > 0.4 * (r[2] - r[0]) && v[3] - v[1] > part * (r[3] - r[1]) {
                        if s.is_empty() && area(&v) < 0.9 * area(&r) {
                            s = CUT.into();
                        }
                        r = v;
                    }
                }
                // A digit beside the screen may belong to a number that is partly on it.
                let cut = if k == Kind::Glyph && clip[0] <= 0.0 && clip[2] >= self.fw { [f32::MIN, clip[1], f32::MAX, clip[3]] } else { clip };
                if k == Kind::Text {
                    r = running(r, &clip);
                }
                // The nodes of an esper's board are counted from its frame, wherever that is, and one out
                // of the screen may still have its name or cost on it.
                let board = s == "summon_frame" || s.starts_with("sumboard_gridbg");
                if (contains(&cut, center(&r)) || board) && !collapsed(&r, &s) {
                    self.out.push(El { k, r, s, node: n });
                }
            }
            let (a, e) = (u64at(N_CHILD), u64at(N_CHILD + 8));
            // A list of units has some eight parts for each of them, all side by side.
            if e < a || e - a > 8 * 40_000 {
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

/// What the threads of the agent share.
#[derive(Default)]
struct Server {
    /// Whether a client closes its own half of the connection while it waits for the reply.
    halves: bool,
    /// The agent ends: a newer one takes its place.
    ends: std::sync::atomic::AtomicBool,
}

thread_local! {
    /// The connection of the request that this thread answers.
    static CLIENT: std::cell::RefCell<Option<(std::net::TcpStream, std::sync::Arc<Server>)>> = const { std::cell::RefCell::new(None) };
}

/// Whether the client of the request went away, for example because the CLI was stopped, or the agent ends.
fn gone() -> bool {
    CLIENT.with_borrow(|c| c.as_ref().is_some_and(|(s, server)| {
        if server.ends.load(std::sync::atomic::Ordering::Relaxed) {
            return true;
        }
        let _ = s.set_nonblocking(true);
        let seen = s.peek(&mut [0]);
        let _ = s.set_nonblocking(false);
        match seen {
            Ok(n) => n == 0 && !server.halves,
            Err(e) => e.kind() != std::io::ErrorKind::WouldBlock,
        }
    }))
}

/// What breaks off a request whose client is gone.
struct Gone;

/// Go on only while somebody waits for the reply. Never with the finger down: nothing would lift it.
fn stay() {
    if gone() {
        std::panic::resume_unwind(Box::new(Gone));
    }
}

fn with_finger<T>(finger: &mut Option<host::Finger>, f: impl FnOnce(&host::Finger) -> Result<T, String>) -> Result<T, String> {
    stay();
    if finger.is_none() {
        *finger = Some(host::Finger::new()?);
    }
    let r = f(finger.as_ref().expect("finger"));
    if r.is_err() {
        *finger = None;
    }
    r
}

/// Walk by one drag of the virtual pad, held from start to end. `way` tells which tile comes after
/// a tile. The game reads the stick when a step ends, so while one is under way the stick already
/// points from its end to the tile after that. The pad is let go when `way` returns None, a scene
/// starts, the map is left, the player is carried off on it (a ride, a door to another part of it),
/// or stands still (a wall).
fn steer(finger: &mut Option<host::Finger>, mut way: impl FnMut((i32, i32)) -> Option<(i32, i32)>) -> Result<(), String> {
    let start = map::read(false).ok_or("no map")?;
    let [fw, fh] = frame_size().ok_or("no screen")?;
    let mid = (fw / 2.0, fh / 2.0);
    let (mut last, mut since, mut tile) = ((start.player, start.next), Span::new(), start.player);
    with_finger(finger, |j| {
        j.stick(mid, || {
            let m = map::read(false).filter(|m| m.id == start.id && !m.scripted && !gone())?;
            if (m.player, m.next) != last {
                (last, since) = ((m.player, m.next), Span::new());
            }
            let at = m.next.unwrap_or(m.player);
            if (at.0 - tile.0).abs().max((at.1 - tile.1).abs()) > 4 {
                return None;
            }
            tile = at;
            let to = way(at).filter(|_| !since.over(Duration::from_millis(700), 20))?;
            Some((mid.0 + (to.0 - at.0) as f32 * 150.0, mid.1 + (to.1 - at.1) as f32 * 150.0))
        })
    })?;
    // Let the last step finish.
    let end = Span::new();
    while map::read(false).is_some_and(|m| m.next.is_some()) && !end.over(Duration::from_secs(1), 15) {
        std::thread::sleep(Duration::from_millis(16));
    }
    Ok(())
}

/// Walk `n` tiles in direction `d` (u/d/l/r), less when a wall or a scene stops the player.
fn walk(finger: &mut Option<host::Finger>, d: char, n: i32) -> Result<(), String> {
    let (dx, dy) = match d {
        'u' => (0, -1),
        'd' => (0, 1),
        'l' => (-1, 0),
        'r' => (1, 0),
        _ => return Err(format!("bad direction {d}")),
    };
    let (start, t0) = (map::read(false).ok_or("no map")?.player, Instant::now());
    steer(finger, |at| {
        let done = (at.0 - start.0) * dx + (at.1 - start.1) * dy;
        (done < n && t0.elapsed() < Duration::from_secs(30)).then_some((at.0 + dx, at.1 + dy))
    })
}

/// Drag the biggest list (else the map under the middle of the screen) until point `to`, which
/// may lie far outside, is well inside of it; false when it is there already.
fn pan(finger: &mut Option<host::Finger>, to: (f32, f32)) -> bool {
    let Some(at @ [x0, y0, x1, y1]) = scrolled() else { return false };
    let away = |v: f32, lo: f32, hi: f32, edge: f32| if (lo + edge * (hi - lo)..=hi - edge * (hi - lo)).contains(&v) { 0.0 } else { (lo + hi) / 2.0 - v };
    drag(finger, at, (away(to.0, x0, x1, 0.15), away(to.1, y0, y1, 0.1)))
}

/// Where the biggest list shows its rows, else the part of the screen clear of header and footer.
/// None on the field of a battle: nothing scrolls there, and a drag over a unit is a command for it.
fn scrolled() -> Option<[f32; 4]> {
    if class(scene()).ends_with("BattleScene") {
        return None;
    }
    let [w, h] = frame_size()?;
    let (_, cx) = scan(View::Screen).ok()?;
    let Some((mut list, node)) = cx.scroll else { return Some([0.0, 0.25 * h, w, 0.85 * h]) };
    if is_wide(w, h) && cx.list {
        // The area of a wide list can go on beside it, where a drag would not reach its rows.
        let rows: Vec<[f32; 4]> = cx.out.iter().filter(|e| matches!(e.k, Kind::Touch | Kind::Off | Kind::Img) && layer(e.node) == node).map(|e| overlap(&e.r, &list)).collect();
        if let Some(all) = rows.into_iter().filter(|r| r[0] < r[2] && r[1] < r[3]).reduce(|mut a, b| { union(&mut a, &b); a }) {
            (list[0], list[2]) = (all[0], all[2]);
        }
    }
    Some(list)
}

/// Move the list or map shown in `at` by (dx, dy), in drags that stay inside of it. A hold at
/// the end of each keeps it from gliding on.
fn drag(finger: &mut Option<host::Finger>, at: [f32; 4], (mut dx, mut dy): (f32, f32)) -> bool {
    if (dx, dy) == (0.0, 0.0) {
        return false;
    }
    let (mid, w, h) = (center(&at), at[2] - at[0], at[3] - at[1]);
    with_finger(finger, |j| {
        // Lists are at most some 40 screens long.
        for _ in 0..60 {
            let (x, y) = (dx.clamp(-0.6 * w, 0.6 * w), dy.clamp(-0.8 * h, 0.8 * h));
            let t0 = Span::new();
            j.drag_while((mid.0 - x / 2.0, mid.1 - y / 2.0), (mid.0 + x / 2.0, mid.1 + y / 2.0), || !t0.over(Duration::from_millis(250), 3))?;
            (dx, dy) = (dx - x, dy - y);
            // A drag of a few points would be a tap; `pan` aims at the middle.
            if dx.abs() < 0.1 * w && dy.abs() < 0.1 * h {
                break;
            }
        }
        Ok(())
    })
    .is_ok()
}

/// Moves like "u3 r5 d2" (the screen that follows shows where the player ended up).
fn moves(finger: &mut Option<host::Finger>, seq: &[&str]) -> String {
    for mv in seq {
        let mut c = mv.chars();
        let (Some(d), n) = (c.next(), c.as_str().parse::<i32>().unwrap_or(1).clamp(1, 100)) else { continue };
        if let Err(e) = walk(finger, d, n) {
            return if map::read(false).is_none() { String::new() } else { format!("!{e}\n") };
        }
    }
    String::new()
}

/// Where the last walk leads until it ends by itself: after a fight, `g` alone takes it up again.
static WALK: std::sync::Mutex<Option<(i32, i32)>> = std::sync::Mutex::new(None);

/// Walk to a map tile along the quickest path; at a blocked target (an NPC, an object) end next to
/// it and tap it, or bump into it when the tap has no effect. Leaving the map (an exit) ends the walk.
fn go(finger: &mut Option<host::Finger>, to: (i32, i32), calm: bool) -> String {
    // The CLI waits a bit longer than this.
    const LONGEST: Duration = Duration::from_secs(300);
    let t0 = Instant::now();
    let keep = |to| *WALK.lock().unwrap_or_else(|e| e.into_inner()) = to;
    keep(Some(to));
    // How many tries began on a tile, and the tiles taken for walls since.
    let (mut begun, mut walls) = (HashMap::new(), Vec::new());
    loop {
        let Some(mut m) = map::read(true) else { return String::new() };
        let at = m.player;
        walls.iter().for_each(|w| m.block(*w));
        if calm {
            m.calm();
        }
        let Some(path) = m.path(to) else {
            return if walls.is_empty() { format!("!no path from {},{} to {},{}\n", at.0, at.1, to.0, to.1) } else { format!("!stuck at {},{}\n", at.0, at.1) };
        };
        if path.is_empty() {
            keep(None);
            let (dx, dy) = (to.0 - at.0, to.1 - at.1);
            let bump = (dx.abs() + dy.abs() == 1).then(|| ["l1", "r1", "u1", "d1"][if dy == 0 { usize::from(dx > 0) } else { 2 + usize::from(dy > 0) }]);
            // A tap opens a chest only from its front, a bump from any side.
            if let Some(d) = bump.filter(|_| m.chest(to)) {
                return moves(finger, &[d]);
            }
            // Next to an NPC or object: tap it to talk / open it, unless walking up to it did.
            if at != to && !dialog(&snapshot(View::Screen)) {
                let point = tile_points(&m, &[to])[0];
                if let Some(p) = point {
                    let r = gesture(finger, p, p, 60);
                    if r.starts_with('!') {
                        return r;
                    }
                }
                // The window of a talk that just begins covers the tile before its text shows.
                let answers = (0..20).any(|_| {
                    std::thread::sleep(Duration::from_millis(50));
                    map::read(false).is_none_or(|n| n.scripted) || !on_map() || dialog(&snapshot(View::Screen))
                });
                // Some people do not notice a tap, only a bump.
                return match bump {
                    Some(d) if !answers => moves(finger, &[d]),
                    None if !answers && point.is_none() => format!("!next to {},{} but it is not on screen to tap\n", to.0, to.1),
                    _ => String::new(),
                };
            }
            return String::new();
        }
        // The first step after a scene can come to nothing. After two tries from here there is a wall
        // that the map does not show, or something that carries the player back (an escalator).
        let tries = begun.entry(at).or_insert(0);
        if *tries == 2 {
            *tries = 1; // the new way from here gets a try too
            walls.push(path[0]);
            continue;
        }
        *tries += 1;
        if t0.elapsed() > LONGEST {
            return format!("!still on the way at {},{}: go on with the same go\n", at.0, at.1);
        }
        let mut route = map::Route::new(at, path);
        // The tile itself can carry the player on: a ride, or a door to the same map.
        let mut arrived = false;
        let r = steer(finger, |at| {
            arrived |= at == to || at == route.end() && m.same_door(at, to);
            if at == route.end() || t0.elapsed() > LONGEST {
                return None;
            }
            route.after(at).or_else(|| {
                // Off the way: a new one from there.
                m.player = at;
                route = map::Route::new(at, m.path(to)?);
                route.after(at)
            })
        });
        // A door takes a moment to open and to load what is behind it. Walking up to a chest or a
        // person can open it or start the talk.
        let (t1, start, mut met) = (Span::new(), (m.id, at), false);
        let next_to = |n: &map::Map| (n.player.0 - to.0).abs() + (n.player.1 - to.1).abs() == 1;
        let now = loop {
            let now = map::read(false);
            let (stands, scripted) = now.as_ref().map_or((false, false), |n| ((n.id, n.player) == start, n.scripted));
            let beside = route.end() != to && now.as_ref().is_some_and(next_to);
            met |= beside && scripted;
            let done = if beside && !met {
                !stands && t1.over(Duration::from_millis(200), 6)
            } else if scripted {
                // Without words, like a door that opens, it goes by.
                dialog(&snapshot(View::Screen))
            } else {
                !stands && (now.is_some() || !on_map())
            };
            if done && accepts_input() || t1.0.elapsed() > Duration::from_secs(if stands && !scripted { 2 } else { 6 }) {
                break now;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        match now {
            None => return String::new(),
            Some(_) if !on_map() => return String::new(), // a fight, or a page that opens by itself
            // A talk also ends the walk, and so does an exit. Bumping into a chest or door opens it.
            Some(n) if n.scripted || dialog(&snapshot(View::Screen)) || n.id != m.id || arrived || met && !n.chest(to) || n.player == at && next_to(&n) => {
                keep(None);
                return String::new();
            }
            Some(_) => {
                if let Err(e) = r {
                    return format!("!{e}\n");
                }
            }
        }
    }
}

/// A battle stat stored XOR-ciphered as three words (see BattleUnit::getHp).
fn cipher(a: u64) -> i64 {
    let [k, x, y]: [u64; 3] = rd(a).unwrap_or_default();
    (y.wrapping_sub(x) ^ k) as i64
}

/// Tap points at exact game frames from now (x, y, frame), for chaining. In battle they follow
/// the game's own frame counter, so neither slow rendering nor a limit burst's cut-in (which
/// stops the counter) shifts them.
fn timed_taps(finger: &mut Option<host::Finger>, taps: &[(f32, f32, u32)]) -> Result<(), String> {
    const STALL: Duration = Duration::from_secs(20);
    // The counter runs on the battle screen only; elsewhere the clock counts.
    let field = class(scene()).ends_with("BattleScene");
    let unit = party(0x318).into_iter().find(|u| field && cipher(u + 0x6c0) > 0).unwrap_or(0);
    let counter = || rd::<u32>(unit + 0xf30);
    let points: Vec<(f32, f32)> = taps.iter().map(|t| (t.0, t.1)).collect();
    let (mut start, turn) = (None, turn_count());
    let mut watch = Watch::new();
    let r = with_finger(finger, |j| {
        j.taps(&points, |i| {
            // Frame 0 is when the touch setup is done and the first tap is due.
            let (t0, c0) = *start.get_or_insert_with(|| (Instant::now(), counter()));
            let frame = || match (c0, counter()) {
                (Some(a), Some(b)) => b.wrapping_sub(a),
                _ => (t0.elapsed().as_millis() * 60 / 1000) as u32,
            };
            let (mut last, mut moved) = (frame(), Instant::now());
            while last < taps[i].2 {
                if gone() {
                    return Ok(false);
                }
                if moved.elapsed() > STALL {
                    return Err(format!("the battle stood still before frame {}", taps[i].2));
                }
                std::thread::sleep(Duration::from_millis(2));
                let now = frame();
                watch.look(now);
                // The wave is over: the next one, or its result, is not what these taps are for.
                if unit != 0 && watch.left() <= 0 {
                    return Ok(false);
                }
                if now != last {
                    (last, moved) = (now, Instant::now());
                }
            }
            let late = last - taps[i].2;
            if late > 2 {
                watch.late.push((taps[i].2, late));
            }
            Ok(true)
        })
    });
    // Until the attacks are over: a limit burst may hit seconds after all others, but not once the turn has ended, nor when
    // the units that did not act have waited quietly for a while.
    const QUIET: Duration = Duration::from_millis(1700);
    const LONGEST: u32 = 660;
    let end = taps.last().map_or(0, |t| t.2) + LONGEST;
    let (tapped, mut moved, mut frame) = (Instant::now(), Instant::now(), 0);
    let going = |watch: &Watch, frame: u32| frame < end && tapped.elapsed() < STALL && watch.left() > 0 && waiting(&unit_states()) == 0;
    while let Some((_, Some(c0))) = start.filter(|_| turn_count() == turn && (moved.elapsed() < QUIET || going(&watch, frame))) {
        let Some(now) = counter().filter(|_| class(scene()).ends_with("BattleScene")) else { break };
        frame = now.wrapping_sub(c0);
        if watch.look(frame) {
            moved = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    watch.look(frame); // the last blow may have ended the turn
    *HITS.lock().unwrap_or_else(|e| e.into_inner()) = watch;
    r
}

/// What the last `x` did.
static HITS: std::sync::Mutex<Watch> = std::sync::Mutex::new(Watch { foes: Vec::new(), hits: Vec::new(), late: Vec::new() });

/// The HP of the foes while attacks run.
#[derive(Default)]
struct Watch {
    /// Each foe with its name and HP.
    foes: Vec<(u64, String, i64)>,
    /// Frame, foe and damage of each hit.
    hits: Vec<(u32, usize, i64)>,
    /// The frames of taps that came too late, and by how many frames.
    late: Vec<(u32, u32)>,
}

impl Watch {
    fn new() -> Watch {
        let foe = |u| (u, sstr(u + 0x1168).trim().to_string(), cipher(u + 0x6c0));
        Watch { foes: party(0x318).into_iter().map(foe).collect(), ..Watch::default() }
    }

    fn left(&self) -> i64 {
        self.foes.iter().map(|f| f.2).sum()
    }

    /// Note what the foes lost since the last look; whether that was anything.
    fn look(&mut self, frame: u32) -> bool {
        let before = self.hits.len();
        // The units of a wave that is over are freed.
        let here = party(0x318);
        for (n, (unit, _, hp)) in self.foes.iter_mut().enumerate().filter(|f| here.contains(&f.1 .0)) {
            let now = cipher(*unit + 0x6c0);
            self.hits.extend((now != *hp).then_some((frame, n, *hp - now)));
            *hp = now;
        }
        self.hits.len() > before
    }

    /// The hits on each foe, a new line after 20 frames without one (which ends a chain): "@55-103 3330, 9 hit
    /// frames, most 1465 @103". Hits on the same frame are one here. Late taps come first.
    fn text(&self) -> String {
        let mut out: String = self.late.iter().map(|(at, late)| format!("the tap for @{at} came {late} frames late\n")).collect();
        let mut none = true;
        for (n, (_, name, _)) in self.foes.iter().enumerate() {
            let hits: Vec<(u32, i64)> = self.hits.iter().filter(|h| h.1 == n && h.2 > 0).map(|h| (h.0, h.2)).collect();
            none &= hits.is_empty();
            // Also when only one was hit: it may have covered the one that was aimed at.
            let name = if self.foes.len() > 1 { format!("{name} ") } else { String::new() };
            for c in hits.chunk_by(|a, b| b.0.saturating_sub(a.0) <= 20) {
                let most = c.iter().max_by_key(|h| h.1).unwrap_or(&c[0]);
                let (from, to, sum) = (c[0].0, c[c.len() - 1].0, c.iter().map(|h| h.1).sum::<i64>());
                out += &format!("{name}@{from}-{to} {sum}, {} hit frames, most {} @{}\n", c.len(), most.1, most.0);
            }
        }
        if none { out + "no hits in battle by the last x\n" } else { out }
    }
}

fn battle_speed() -> Option<u32> {
    // An update of the game may move it.
    rd(game_base()? + BATTLE_SPEED).filter(|s| (1..=3).contains(s))
}

fn battle_manager() -> u64 {
    game_base().map_or(0, |b| p(b + BATTLE_STATE + 0x38))
}

/// How many turns, of the party and of the enemies, this wave has had. (BattleManager::getTurnCnt)
fn turn_count() -> Option<i32> {
    rd(game_base()? + BATTLE_STATE + 0x104)
}

/// Battle units in party order: the player's (`party` 0x310) or the foes' (0x318).
fn party(party: u64) -> Vec<u64> {
    let list = p(p(p(battle_manager() + party) + 0x28) + 0x30); // BattleParty -> unit __Array -> ccArray
    (0..p(list).min(16)).map(|i| p(p(list + 0x10) + 8 * i)).filter(|u| *u != 0).collect()
}

/// " sleep 2t" for each ailment of a battle unit.
fn ailments(unit: u64) -> String {
    let list = p(p(p(unit + 0x448) + 0x28) + 0x30); // BattleUnitBadStateList -> __Array -> ccArray
    let one = |i: u64| {
        let [id, turns]: [i32; 2] = rd(p(p(list + 0x10) + 8 * i) + 0x4c)?;
        let name = data::BAD.get(usize::try_from(id - 1).ok()?)?;
        Some(if (1..20).contains(&turns) { format!(" {name} {turns}t") } else { format!(" {name}") })
    };
    (0..p(list).min(16)).filter_map(one).collect()
}

/// Write a unit's ailments after its HP: the panel shows "353" "/" "581" as three texts, or
/// "7669/" "7669" when the digits stand close. (The unit itself knows its maximum only without
/// gear.) The panels stand in party order, down the left column and then the right one, or in the
/// `wide` picture along the upper row and then the lower one: `nth` counts those with the same HP.
fn suffer(els: &mut [El], hp: i64, nth: usize, ailments: &str, wide: bool) {
    let hp = hp.to_string();
    let beside = |m: &El| els.iter().any(|e| e.s.trim_end_matches('/') == hp && e.r[0] < m.r[0] && m.r[0] - e.r[2] < 60.0 && (center(&e.r).1 - center(&m.r).1).abs() < 30.0);
    // An ailment may stand there already.
    let number = |s: &str| s.split(' ').next().is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()));
    let mut at: Vec<usize> = (0..els.len()).filter(|&i| els[i].k == Kind::Text && number(&els[i].s) && beside(&els[i])).collect();
    at.sort_by_key(|&i| {
        let [x, y, ..] = els[i].r;
        if wide { ((y / 100.0) as i32, x as i32) } else { ((x / 300.0) as i32, y as i32) }
    });
    if let Some(&m) = at.get(nth).filter(|_| !ailments.is_empty()) {
        els[m].s += ailments;
    }
}

/// A foe on screen: tap rect, "Hornet B 98/130", ailments.
type Foe = ([f32; 4], String, String);

/// The living foes from the battle model (the screen names only the targeted one): tap
/// rect in unscaled screen coordinates (x, y, w, h) and "Hornet B 98/130".
fn foes() -> Vec<Foe> {
    let foe = |u: u64| {
        let (hp, max) = (cipher(u + 0x6c0), cipher(u + 0x708));
        // The game letters same-named foes when they appear, so its own name matches the target's label.
        (hp > 0 && max > 0).then(|| Some((rd(u + 0x428)?, format!("{} {hp}/{max}", sstr(u + 0x1168).trim()), ailments(u)))).flatten()
    };
    party(0x318).into_iter().filter_map(foe).collect()
}

/// What each unit of the party holds, and what the button "reload" may give it, by either note of the game about its last
/// command: "1996 0  | 3 Auto Crossbow | 3 Auto Crossbow", after its HP (its maximum is known only without gear).
/// Two casts of one turn: "2 Thundaga && Drain". The number tells the kind: 0 attack, 1 guard, 2 magic, 3 ability, 4 item, 5 esper,
/// 6 limit burst. (BattleUnit::getReserveCmdID and getReserveSkillID, PlayerUnit::getOriginalLastCmdId and getOriginalLastSkillId,
/// getLastCmdId and getLastSkillId)
fn held(units: &[u64], db: &data::Db) -> String {
    let command = |unit: u64, [kind, id]: [u64; 2]| {
        let (kind, id) = (rd::<i32>(unit + kind)?, rd::<i32>(unit + id)?.to_string());
        Some(format!("{kind} {}", match kind { 2 => db.name("magic", &id), 3 => db.name("abi", &id), _ => String::new() }))
    };
    let one = |unit: &u64| {
        let mut all: Vec<String> = [[0xe38, 0xe3c], [0x6bc, 0xa18], [0x128c, 0x1290]].map(|at| command(*unit, at)).into_iter().collect::<Option<_>>()?;
        // Dualcast and the like: the command has the number of one of its skills. (BattleUnit::setSkillTerm, BattleSkillTerm::
        // getBranchSkillType and getBranchSkillId, getParentMagicId, getParentSpecialId, getMultiSkillTerm)
        let term = p(unit + 0xfd0);
        if rd::<[u32; 4]>(term + 0x30).is_some_and(|ids| ids != [0; 4]) || p(term + 0x48) != 0 {
            all[0] = "3 ".into();
        }
        // Two or more casts of one turn, and those of the last one, which "reload" gives: MultiActionData with its kind and skill.
        // (BattleUnit::getMultiActionList, getLastMultiActionList)
        let casts = |list: u64| -> Option<String> {
            let list = p(p(unit + list) + 0x30);
            let n = rd::<u32>(list).filter(|n| (2..=12).contains(n))?;
            let each: Vec<String> = (0..u64::from(n)).map(|i| command(p(p(list + 0x10) + 8 * i), [0x24, 0x28])).collect::<Option<_>>()?;
            let (kind, _) = each[0].split_once(' ')?;
            let names: Option<Vec<&str>> = each.iter().map(|c| c.split_once(' ').filter(|c| c.0 == kind).map(|c| c.1)).collect();
            // A spell with an ability has no such name.
            Some(names.map_or("3 ".into(), |names| format!("{kind} {}", names.join(chain::AND))))
        };
        let skill = |c: &str| c.starts_with("2 ") || c.starts_with("3 ");
        for (at, list) in [(0, 0x10c8), (1, 0x10d0), (2, 0x10d0)] {
            if let Some(casts) = casts(list).filter(|_| skill(&all[at])) {
                all[at] = casts;
            }
        }
        Some(format!("{} {}\n", cipher(unit + 0x6c0), all.join(" | ")))
    };
    units.iter().filter_map(one).collect()
}

/// The part of a foe's rect that no other foe's rect covers: where they overlap, a tap may take the
/// other one. A foe that is covered all over keeps its rect.
fn uncovered(foe: usize, rects: &[[f32; 4]]) -> [f32; 4] {
    let others = rects.iter().enumerate().filter(|(i, _)| *i != foe);
    others.fold(rects[foe], |r, (_, other)| {
        let o = overlap(&r, other);
        if o[0] >= o[2] || o[1] >= o[3] {
            return r;
        }
        let beside = [[r[0], r[1], o[0], r[3]], [o[2], r[1], r[2], r[3]], [r[0], r[1], r[2], o[1]], [r[0], o[3], r[2], r[3]]];
        beside.into_iter().max_by(|a, b| area(a).total_cmp(&area(b))).filter(|b| area(b) > 0.0).unwrap_or(r)
    })
}

/// Battle screens: field sprites, numbers and the target's name and HP% give way to
/// the foes as tappable items with their HP, the targeted one marked. The skill menus (`field`
/// false) cover the foes and show the target once, with its HP.
fn battle(els: &mut Vec<El>, foes: Vec<Foe>, field: bool, mid: f32) {
    const HEAD: &str = "Monster Elemental Resistance";
    let digits = |e: &El| e.k == Kind::Text && e.s.chars().all(|c| c.is_ascii_digit());
    let sprite = |e: &El| e.k == Kind::Anon && e.s.starts_with('[');
    // Not a skill's "LB, abilities, and magic ..".
    let gauge = |e: &El| e.s.starts_with("LB") && e.s.ends_with('%');
    // The smallest area around a gauge: that of the whole field can reach over the units.
    let around = |l: &El| els.iter().filter(|e| e.k == Kind::Touch && contains(&e.r, center(&l.r))).map(|e| e.r).min_by(|a, b| area(a).total_cmp(&area(b)));
    let panels: Vec<[f32; 4]> = els.iter().filter(|l| gauge(l)).filter_map(around).collect();
    let panel = |e: &El| panels.iter().any(|p| contains(p, center(&e.r)));
    // The target's label is on the left; a unit of the same name has it in its panel, and on
    // the right of its skill menu.
    let named = |e: &El, foe: &str| e.k == Kind::Text && foe.rsplit_once(' ').is_some_and(|n| n.0 == e.s) && center(&e.r).0 < mid && !panel(e);
    // The cells of a list ("button_item", "button_ability_rank"), not the buttons of a window.
    let cell = |e: &El| e.s.strip_prefix("button_").is_some_and(|n| !["mini", "middle", "large", "exlarge"].iter().any(|b| n.starts_with(b)));
    // The button that leaves a menu may lie over the lower edge of a panel and would take its
    // texts: only what is below counts.
    let back = els.iter().rposition(|e| e.s == "list_return");
    for e in back.map_or(&mut [][..], |i| &mut els[i..]) {
        let edges = panels.iter().filter(|p| p[0] < e.r[2] && e.r[0] < p[2] && (e.r[1]..e.r[3]).contains(&p[3]));
        e.r[1] = edges.fold(e.r[1], |top, p| top.max(p[3]));
    }
    // To choose a unit for an item there is neither a list nor the state of a foe.
    let bare = !field && back.is_some() && !panels.is_empty() && !els.iter().any(|e| e.s.starts_with("button_") || e.s == HEAD);
    els.retain(|e| !bare || e.k != Kind::Off && !matches!(&*e.s, "mp" | "speed"));
    if field {
        // Foes take the sprites' place in draw order, so that a window over the field hides them.
        let item = |(r, s, bad): &Foe| El { k: Kind::Foe, r: *r, s: s.clone() + bad + if els.iter().any(|e| named(e, s)) { " +target" } else { "" }, node: 0 };
        let items: Vec<El> = foes.iter().map(item).collect();
        let at = els.iter().position(sprite).unwrap_or(els.len());
        els.splice(at..at, items);
    } else if let Some(head) = els.iter().position(|e| cell(e) || e.s == HEAD) {
        // Of what lies behind a menu of skills, items, or targets only the units matter (to
        // choose one from). Their tap areas would take the texts of a list; its own button is
        // the last one drawn.
        let buttons = back.filter(|_| els.iter().any(cell)).unwrap_or(0);
        let mut target = None;
        for (_, foe, bad) in &foes {
            if let Some(i) = els.iter().rposition(|e| named(e, foe)) {
                els[i].s = foe.clone() + bad; // the menu's own label, drawn over the field's
                target = Some(i);
            }
        }
        const NOISE: [&str; 10] = [HEAD, "Unit Status Effects", "arrow_left", "arrow_right", "unitstatus", "auto", "memory", "reload", "speed", "menu"];
        let mut i = 0;
        els.retain(|e| {
            i += 1;
            let shown = match e.k {
                // The fighters on the field can stand behind the texts of a wide menu.
                Kind::Touch | Kind::Off => i > buttons && (i > head || panels.contains(&e.r)),
                _ => i > head || Some(i - 1) == target || panel(e),
            };
            shown && !NOISE.contains(&&*e.s) && !e.s.starts_with("evoke gauge")
        });
    }
    if let (Some(e), Some(n)) = (els.iter_mut().find(|e| e.s == "speed"), battle_speed()) {
        e.s = format!("speed x{n}");
    }
    // Numbers outside the unit panels are damage, healing and effect counters, except the turn's.
    let turn = els.iter().find(|e| e.s == "turn").map(|e| e.r);
    let turn = |e: &El| turn.is_some_and(|r| (r[1]..=r[3]).contains(&center(&e.r).1));
    els.retain(|e| !sprite(e) && !((field || bare) && digits(e) && !panel(e) && !turn(e)) && !(e.s == "mp" && panel(e)) && !foes.iter().any(|f| named(e, &f.1)));
    // A percentage is a resistance on the label's row (0% says nothing), the field's HP gauge,
    // or something else that a menu shows (a buff).
    let pct = |e: &El| e.k == Kind::Text && e.s.strip_suffix('%').is_some_and(|n| n.parse::<i32>().is_ok());
    let drop: Vec<u64> = els
        .iter()
        .filter(|e| pct(e))
        .flat_map(|e| {
            let y = center(&e.r).1;
            let label = els.iter().filter(|l| l.s.ends_with(" Resistance") && l.r[0] < e.r[0] && l.r[1] < y && y < l.r[3]).max_by(|a, b| a.r[0].total_cmp(&b.r[0]));
            match label {
                Some(l) if e.s == "0%" => vec![e.node, l.node],
                None if field || bare => vec![e.node],
                _ => vec![],
            }
        })
        .collect();
    els.retain(|e| !drop.contains(&e.node) || e.k != Kind::Text);
    // The value of a buff belongs to the sentence on its row: "Boosts ATK. 250%".
    for i in (0..els.len()).filter(|&i| !field && pct(&els[i])).collect::<Vec<_>>() {
        let (x, y) = (els[i].r[0], center(&els[i].r).1);
        let says = |e: &El| e.k == Kind::Text && e.s.ends_with('.') && e.r[2] < x && (e.r[1]..e.r[3]).contains(&y);
        if let Some(j) = els.iter().position(says) {
            let value = std::mem::take(&mut els[i].s);
            els[j].s = format!("{} {value}", els[j].s);
        }
    }
    els.retain(|e| !(e.s.is_empty() && e.k == Kind::Text));
    // Not "Fire Resistance", which would come before the skill "Fire" as a name to tap; only with
    // a value in its row, as a skill may have such a name too.
    let values: Vec<[f32; 4]> = els.iter().filter(|e| pct(e)).map(|e| e.r).collect();
    for e in els.iter_mut() {
        let valued = values.iter().any(|v| v[0] > e.r[0] && (e.r[1]..e.r[3]).contains(&center(v).1));
        if let Some(element) = e.s.strip_suffix(" Resistance").filter(|_| valued) {
            e.s = format!("res {element}");
        }
    }
}

/// Load address of libgame.so (cached once found).
pub(crate) fn game_base() -> Option<u64> {
    static BASE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let b = BASE.load(std::sync::atomic::Ordering::Relaxed);
    if b != 0 {
        return Some(b);
    }
    let b = host::library()?;
    BASE.store(b, std::sync::atomic::Ordering::Relaxed);
    Some(b)
}

/// All points are in a surface 900 wide, or 1800 for the wide picture of the PC version, so that
/// sizes hold for a game window of any size.
fn frame_size() -> Option<[f32; 2]> {
    surface().map(|s| s.map(|v| (v * points(s)).round()))
}

/// Size of the game's surface in pixels.
fn surface() -> Option<[f32; 2]> {
    rd(p(p(game_base()? + DIRECTOR) + 0x110) + 0x24).filter(|s: &[f32; 2]| s[0] > 0.0)
}

/// Whether the game shows its wide picture.
fn is_wide(w: f32, h: f32) -> bool {
    w > h
}

/// The area of a page, by which things count as small or large: in the wide picture that of an
/// upright one, as they have the same size there.
fn page(w: f32, h: f32) -> f32 {
    if is_wide(w, h) { 900.0 * 1600.0 } else { w * h }
}

/// Points for one pixel of the surface.
fn zoom() -> f32 {
    surface().map_or(1.0, points)
}

/// Points for one pixel of a surface: the wide picture shows two upright pages side by side, each
/// thing as large as on one of them.
fn points([w, h]: [f32; 2]) -> f32 {
    if is_wide(w, h) { 1800.0 / w } else { 900.0 / w }
}

/// How long the game has not drawn a frame: it notes the time of each (`Director::_lastUpdate`).
fn undrawn() -> Duration {
    let last = game_base().and_then(|b| rd::<u64>(p(b + DIRECTOR) + 0x1a8)).unwrap_or(0);
    if last == 0 { Duration::ZERO } else { Duration::from_nanos(host::now().saturating_sub(last)) }
}

/// How many frames the game has drawn since it started (`Director::_totalFrames`).
fn frames_drawn() -> u32 {
    game_base().and_then(|b| rd(p(b + DIRECTOR) + 0x154)).unwrap_or(0)
}

/// A span of time that is also at least `frames` long: with other programs busy the game may
/// draw only four frames a second, and it takes input and moves things frame by frame. A game
/// that draws nothing (Android paused it) holds it up for a few seconds at most.
struct Span(Instant, u32);
impl Span {
    const LONGEST: Duration = Duration::from_secs(3);
    fn new() -> Span {
        Span(Instant::now(), frames_drawn())
    }
    fn over(&self, time: Duration, frames: u32) -> bool {
        let t = self.0.elapsed();
        t >= time && (t >= Self::LONGEST || frames_drawn().wrapping_sub(self.1) >= frames)
    }
}

/// The game hangs, sleeps (Android paused it and never resumed it), or is not on the screen.
fn frozen() -> bool {
    undrawn() > Duration::from_secs(10)
}

/// The layers that show in the wide picture and take no touches. An upright window covers the pages
/// below it; here they stay in sight on both sides. (The menus of a battle need the units below them.)
/// The header bar, which only Home uses, can have a window over it.
fn idle_layers(dir: u64, scene: &str) -> Vec<u64> {
    let [first, end] = rd::<[u64; 2]>(dir + 0x178).unwrap_or_default(); // Director::_scenesStack
    let window = end >= first + 16 && !scene.contains("Battle");
    // The first layer of the page in front.
    let base = if window { rd::<i32>(p(end - 8) + 0x46c).unwrap_or(0).clamp(0, 186) as u64 } else { 0 };
    let all = p(p(p(game_base().unwrap_or(0) + LAYERS + 0x28) + 0x30) + 0x10);
    idle_numbers(base, scene.ends_with("HomeScene")).map(|n| p(all + 8 * n)).filter(|l| *l != 0).collect()
}

/// Their numbers for a page that begins at layer `base`.
fn idle_numbers(base: u64, home: bool) -> impl Iterator<Item = u64> {
    const HEADER: u64 = 104;
    // 100 to 107 are the bars above and below all pages.
    (0..base).filter(|n| !(100..108).contains(n)).chain((!home).then_some(HEADER))
}

/// Walk the running scene: its class name and the walk state (raw elements).
fn scan(view: View) -> Result<(String, Ctx), &'static str> {
    let base = game_base().ok_or("nogame")?;
    let dir = p(base + DIRECTOR);
    let (gl, scene) = (p(dir + 0x110), p(dir + 0x160));
    if gl == 0 || scene == 0 {
        return Err("loading");
    }
    let ([fw, fh], zoom) = (frame_size().unwrap_or([0.0; 2]), zoom());
    let mut cx = Ctx { view, scale: rd(gl + 0x60).unwrap_or(1.0) * zoom, vp: [0.0; 16], fw, fh, vpr: rd(gl + 0x34).unwrap_or([0.0; 4]).map(|v| v * zoom), out: Vec::new(), owned: Vec::new(), list: false, idle: if is_wide(fw, fh) { idle_layers(dir, &class(scene)) } else { Vec::new() }, scroll: None, player: None };
    let (mut a, e) = (p(scene + N_CHILD), p(scene + N_CHILD + 8));
    while a < e && a != 0 && e - a <= 8 * 4096 {
        let c = p(a);
        if class(c).contains("Camera") {
            cx.vp = mul(&rd(c + 0x300).unwrap_or([0.0; 16]), &rd(c + 0x340).unwrap_or([0.0; 16]));
            break;
        }
        a += 8;
    }
    list_textures(p(dir + 0x118));
    cx.walk(scene);
    let owned = std::mem::take(&mut cx.owned);
    cx.out.retain(|e| !owned.contains(&e.node));
    Ok((class(scene).to_string(), cx))
}

/// Join the glyphs of one parent to the numbers and words they make.
fn flush(run: &mut Vec<El>, out: &mut Vec<El>) {
    // One batch node may hold several lines of glyphs: order by line, then x.
    run.sort_by_key(|g| (((g.r[1] + g.r[3]) / 20.0) as i32, g.r[0] as i32));
    let start = out.len();
    for g in run.drain(..) {
        let fresh = out.len() > start;
        match out.last_mut() {
            // Not over the gap that a "/" of another font fills ("2" "50"), nor to one further left,
            // as the badges of two buttons can be glyphs of one parent.
            Some(t) if fresh && (g.r[0] - t.r[2]).abs() < 0.6 * (g.r[2] - g.r[0]) && (center(&g.r).1 - center(&t.r).1).abs() < 0.5 * (t.r[3] - t.r[1]) => {
                t.s += &g.s;
                union(&mut t.r, &g.r);
            }
            _ => out.push(El { k: Kind::Text, ..g }),
        }
    }
}

/// The scene and its elements, with the texts of bitmap fonts joined.
fn elements(view: View) -> Result<(String, Ctx), &'static str> {
    let (scene, mut cx) = scan(view)?;
    // Bitmap-font text is one sprite per glyph: join each parent's glyphs left to right.
    let mut out: Vec<El> = Vec::new();
    let mut run: Vec<El> = Vec::new();
    for e in cx.out {
        if !run.is_empty() && (e.k != Kind::Glyph || p(run[0].node + N_PARENT) != p(e.node + N_PARENT)) {
            flush(&mut run, &mut out);
        }
        if e.k == Kind::Glyph { run.push(e) } else { out.push(e) }
    }
    flush(&mut run, &mut out);
    cx.out = out;
    Ok((scene, cx))
}

/// One screen snapshot: scene name, then "id x y label" per item, top-to-bottom. A page of the web that lies over the game takes
/// the place of what it covers.
fn snapshot(view: View) -> String {
    let page = match web::read() {
        None => return game_snapshot(view),
        Some(Err(e)) => return web::unread(&e),
        Some(Ok(page)) => page,
    };
    match view {
        View::Raw => game_snapshot(view) + &page.raw(),
        _ if page.whole() => page.screen(),
        _ => page.over(&game_snapshot(view)),
    }
}

fn game_snapshot(view: View) -> String {
    let (scene, mut cx) = match elements(view) {
        Ok(s) => s,
        Err(e) => return format!("!{e}\n"),
    };
    if view == View::Raw { return cx.out.iter().map(|e| format!("{} {:?} {:x} {}\n", e.k as u8, e.r.map(|v| v as i32), p(e.node + N_PARENT), e.s)).collect(); }
    route::caption(&mut cx.out);
    show_sliders(&mut cx.out);
    count_things(&mut cx.out);
    if scene.ends_with("HomeScene") {
        cover_party(&mut cx.out);
    }
    if scene.contains("Beast") {
        espers(&mut cx.out, view == View::All);
    }
    // The menu of a battle is a page of its own, over all of the field.
    if scene.contains("Battle") && !scene.ends_with("BattleMenuScene") {
        // A big foe reaches over the edge: tap it on its visible part.
        let screen = [0.0, 0.0, cx.fw, cx.fh];
        let mut foes = foes();
        let rects: Vec<[f32; 4]> = foes.iter().map(|([x, y, w, h], ..)| overlap(&[*x, *y, x + w, y + h].map(|v| v * cx.scale), &screen)).collect();
        for (i, foe) in foes.iter_mut().enumerate() {
            foe.0 = uncovered(i, &rects);
        }
        let units: Vec<(i64, String)> = party(0x310).into_iter().map(|u| (cipher(u + 0x6c0), ailments(u))).collect();
        for (i, (hp, bad)) in units.iter().enumerate() {
            suffer(&mut cx.out, *hp, units[..i].iter().filter(|u| u.0 == *hp).count(), bad, is_wide(cx.fw, cx.fh));
        }
        // The wide menus have the target between the skills and the unit.
        let mid = if is_wide(cx.fw, cx.fh) { 0.72 * cx.fw } else { cx.fw / 2.0 };
        battle(&mut cx.out, foes, scene.ends_with("BattleScene"), mid);
        cx.out.iter_mut().for_each(|e| data::fill_monster_name(&mut e.s));
    }
    let s = format(&scene, cx.fw, cx.fh, cx.out, view == View::All);
    // Tells the CLI that there may be more rows than drawn, and between which heights they show.
    let ([_, y0, _, y1], _) = cx.scroll.unwrap_or_default();
    if view == View::All && cx.list { s.replacen('\n', &format!(" list {y0} {y1}\n"), 1) } else { s }
}

/// The Home of FFBE ReVision, the one with a tile for duels, draws its tiles over the names and the HP
/// of the party.
fn cover_party(els: &mut Vec<El>) {
    let Some(tile) = els.iter().position(|e| e.k == Kind::Cap && e.s == "duel") else { return };
    let [_, top, _, end] = els[tile].r;
    let mut i = 0;
    // What is drawn after the tile, like the text of a notice, lies over it.
    els.retain(|e| {
        i += 1;
        i > tile || e.k != Kind::Text || !(top..end).contains(&center(&e.r).1)
    });
}

/// A named picture takes the count written on it: "VIP Coin" "x50" -> "VIP Coin x50".
fn count_things(els: &mut Vec<El>) {
    let count = |e: &El| e.k == Kind::Text && e.s.trim_start_matches(['x', 'X']).chars().all(|c| c.is_ascii_digit() || c == ',');
    for i in (0..els.len()).rev().filter(|&i| els[i].k == Kind::Thing).collect::<Vec<_>>() {
        els[i].k = Kind::Cap;
        if let Some(j) = els.iter().position(|e| count(e) && contains(&els[i].r, center(&e.r))) {
            els[i].s = format!("{} {}", els[i].s, els[j].s);
            els[j].s.clear();
        }
    }
    // A kind of magic that the unit cannot use: its icon and a dash.
    let magic = |e: &El| e.k == Kind::Cap && matches!(&*e.s, "white" | "black" | "green" | "blue");
    let unused: Vec<u64> = els.iter().filter(|e| e.k == Kind::Cap && e.s == "-").filter_map(|d| {
        let icon = els.iter().find(|e| magic(e) && (0.0..0.5 * (e.r[3] - e.r[1])).contains(&(d.r[0] - e.r[2])) && (e.r[1]..e.r[3]).contains(&center(&d.r).1))?;
        Some([d.node, icon.node])
    }).flatten().collect();
    els.retain(|e| !unused.contains(&e.node));
    // An animated picture is drawn in parts: the smallest one stands for all.
    let parts: Vec<([f32; 4], String)> = els.iter().filter(|e| e.k == Kind::Cap).map(|e| (e.r, e.s.clone())).collect();
    els.retain(|e| match e.k {
        Kind::Text => !e.s.is_empty(),
        Kind::Cap => !parts.iter().any(|(r, s)| *s == e.s && area(r) < 0.9 * area(&e.r) && contains(&e.r, center(r))),
        _ => true,
    });
}

/// The screens of an esper: its CP and level, the stones that suit it, and the places on its board.
fn espers(els: &mut Vec<El>, all: bool) {
    let named = |els: &[El], n: &str| els.iter().filter(|e| e.s == n).map(|e| e.r).collect::<Vec<_>>();
    let number = |e: &El| e.k == Kind::Text && !e.s.is_empty() && e.s.chars().all(|c| c.is_ascii_digit());
    for plate in named(els, "summon_cp") {
        // The last one, as a board can lie under the plate.
        if let Some(e) = els.iter_mut().rfind(|e| number(e) && contains(&plate, center(&e.r))) {
            e.s += " CP";
        }
    }
    // "19/" and a smaller, lower "30".
    for i in 0..els.len() {
        let r = els[i].r;
        if els[i].k != Kind::Text || !els[i].s.ends_with('/') {
            continue;
        }
        if let Some(j) = els.iter().position(|e| number(e) && (-4.0..12.0).contains(&(e.r[0] - r[2])) && (r[1]..r[3]).contains(&center(&e.r).1)) {
            els[i].s = format!("{}{}", els[i].s, els[j].s);
            els[j].s.clear();
        }
    }
    // The middle stone has its name written below, which is what will be printed: "Magicite" "X9".
    let stones: Vec<([f32; 4], String)> = els.iter().filter(|e| e.k == Kind::Cap && e.s.contains(" X")).map(|e| (e.r, e.s.clone())).collect();
    for e in els.iter_mut().filter(|e| e.k == Kind::Text) {
        if let Some((_, full)) = stones.iter().find(|(r, s)| contains(r, center(&e.r)) && s.split(" X").next() == Some(&e.s)) {
            e.s.clone_from(full);
        }
    }
    // The badge "+1.5" on the upper edge of a stone that suits the esper; "_sp" for one that gives CP.
    let badges = [("summon_favorite", "EXP"), ("summon_favorite_sp", "CP")].map(|(n, what)| named(els, n).into_iter().map(move |r| (r, what)));
    for (badge, what) in badges.into_iter().flatten() {
        let below = (center(&badge).0, badge[3] + 5.0);
        let Some(stone) = els.iter().position(|e| e.k == Kind::Cap && contains(&e.r, below)) else { continue };
        let Some(rate) = els.iter().position(|e| e.k == Kind::Text && e.s.starts_with('+') && contains(&badge, center(&e.r))) else { continue };
        let name = els.iter().position(|e| e.k == Kind::Text && e.s == els[stone].s && contains(&els[stone].r, center(&e.r))).unwrap_or(stone);
        els[name].s = format!("{} {what} x{}", els[name].s, &els[rate].s[1..]);
        els[rate].s.clear();
    }
    // The board: hexagons around the esper, named by column and row as in `i esper NAME /board`.
    if let Some(middle) = named(els, "summon_frame").first().map(center) {
        // It can be dragged under the title and the footer, and takes touches only some way off them.
        let top = named(els, "pagetitlebg").first().map_or(f32::MIN, |r| r[3] + 6.0);
        let (bottom, end) = named(els, "home").first().map_or((f32::MAX, f32::MAX), |r| (r[1] - 99.0, r[3] + 25.0));
        let grid: Vec<([f32; 4], bool)> = els.iter().filter(|e| e.s.starts_with("sumboard_gridbg")).map(|e| (e.r, e.s.contains("learned"))).collect();
        for (r, taken) in grid {
            let (c, w) = (center(&r), r[2] - r[0]);
            // `pan` calls a node near enough that is up to 24 pixels past these limits. For one under
            // the title or the footer it gets a point beyond the screen, where no button is.
            let tap = c.1.clamp(top, bottom);
            let near = (tap - c.1).abs() < 25.0;
            let tap = if near { tap } else if c.1 < top { c.1.min(-1.0) } else { c.1.max(end) };
            let y = ((c.1 - middle.1) / (0.7 * w)).round();
            let x = ((c.0 - middle.0) / (0.8 * w) + y / 2.0).round();
            // The name is at the upper edge of the hexagon, the cost below its middle. The first ones,
            // as the title is drawn over the board.
            let on = |e: &El, side: f32, y: [f32; 2]| (center(&e.r).0 - c.0).abs() < side * w && (y[0] * w..y[1] * w).contains(&(center(&e.r).1 - c.1));
            let cost = els.iter_mut().find(|e| number(e) && on(e, 0.3, [0.0, 0.2])).map(|e| std::mem::take(&mut e.s));
            let note = if taken { " +taken".into() } else { cost.map_or(String::new(), |c| format!(" {c}CP")) };
            if let Some(e) = els.iter_mut().find(|e| e.k == Kind::Text && !e.s.is_empty() && on(e, 0.05, [-0.2, 0.0])) {
                e.s = if near || all { format!("({},{}) {}{note}", x as i32, y as i32, e.s) } else { String::new() };
                // No text, as two of them side by side would be one line.
                e.k = Kind::Cap;
                let down = tap - center(&e.r).1;
                (e.r[1], e.r[3]) = (e.r[1] + down, e.r[3] + down);
            }
        }
    }
    els.retain(|e| !(e.s.is_empty() && matches!(e.k, Kind::Text | Kind::Cap)) && !["summon_favorite", "summon_bait_arrow", "sumboard_"].iter().any(|n| e.s.starts_with(n)));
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
/// Icons popping in start at scale 0. An empty limit gauge has no width either, but is "LB0%".
fn collapsed(r: &[f32; 4], s: &str) -> bool {
    (r[2] - r[0] < 2.0 || r[3] - r[1] < 2.0) && !s.starts_with("LB")
}
fn parent(e: &El) -> u64 {
    p(e.node + N_PARENT)
}
/// The numbered layer of the game that a node lies in (all of them can scroll), 0 for none.
fn layer(mut n: u64) -> u64 {
    while n != 0 && &*class(n) != "9ScrlLayer" {
        n = p(n + N_PARENT);
    }
    n
}
/// A map stage is tapped on its icon, the upper part of its rect.
fn stage_point(r: &[f32; 4]) -> (f32, f32) {
    (center(r).0, r[1] + (r[3] - r[1]) / 3.2)
}
/// Where to tap an element.
fn tap_point(e: &El) -> (f32, f32) {
    if e.k == Kind::Stage { stage_point(&e.r) } else { center(&e.r) }
}
fn overlap(a: &[f32; 4], b: &[f32; 4]) -> [f32; 4] {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]
}
/// The part in view of a line that is longer than its place, where it slides to and fro: its middle
/// may be out of view for a while.
fn running(r: [f32; 4], clip: &[f32; 4]) -> [f32; 4] {
    let v = overlap(&r, clip);
    if r[2] - r[0] > clip[2] - clip[0] && v[0] < v[2] { [v[0], r[1], v[2], r[3]] } else { r }
}
fn union(a: &mut [f32; 4], b: &[f32; 4]) {
    *a = [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
}

/// The frame of a row in a list of goods, recipes, or quests.
fn list_row(e: &El) -> bool {
    e.s.starts_with("list_frame") || matches!(e.s.as_str(), "cre_recipe_bg" | "mission_plate_list")
}

/// Frames that only decorate (plates, frames, portraits' stands) never label anything.
fn decorative(name: &str) -> bool {
    name.split('_').any(|t| matches!(t, "plate" | "frame" | "bg" | "base" | "line" | "small" | "shadow" | "glow" | "charastand" | "nameplate" | "resistbg"))
}

/// The grey face of a button that is a choice and not taken ("commonR_btnS_bg-inactive-off").
const UNCHOSEN: &str = "bg_inactive";
/// State words in a panel's frame name ("quest_missionplate_clear" -> "+clear"); the limit
/// burst's cell in the skill menu says "+LB", and the lit button of a choice "+selected".
fn state(name: &str) -> String {
    if name == UNCHOSEN {
        return " +unselected".into();
    }
    if name.starts_with("button_limit") {
        return " +LB".into();
    }
    if name.starts_with("button_") && name.ends_with("_on") {
        return " +selected".into();
    }
    let words = ["clear", "complete", "lock", "new", "select", "selected", "active", "disable", "empty", "get", "max"];
    name.split('_').filter(|t| words.contains(t)).map(|t| format!(" +{t}")).collect()
}

/// One output line: tap rect, the elements labeling it, disabled flag; `talk` items (dialog
/// windows, map stage icons) take the texts inside them first, `dialog` ones print "»"; `map`
/// is the map layer of a stage, which takes its name from there only. `tap`: where to tap, when
/// that is not the middle; `row`: the frame of a list row; `cut`: partly scrolled out of view.
#[derive(Default)]
struct Item<'a> { row: bool, r: [f32; 4], tap: Option<(f32, f32)>, labels: Vec<&'a El>, off: bool, pics: bool, talk: bool, dialog: bool, cut: bool, map: Option<u64>, state: String }

/// Line by line, left to right: an element starts a new line when it is centered below the
/// current one.
fn reading_order(mut l: Vec<&El>) -> Vec<&El> {
    l.sort_by(|a, b| center(&a.r).1.total_cmp(&center(&b.r).1));
    let (mut line, mut below) = (0, f32::MIN);
    let mut l: Vec<(i32, i32, &El)> = l
        .into_iter()
        .map(|e| {
            if center(&e.r).1 > below {
                (line, below) = (line + 1, center(&e.r).1 + (0.4 * (e.r[3] - e.r[1])).min(18.0));
            }
            (line, e.r[0] as i32, e)
        })
        .collect();
    l.sort_by_key(|e| (e.0, e.1));
    l.into_iter().map(|e| e.2).collect()
}

impl Item<'_> {
    /// Labels in reading order, space separated.
    fn text(&self) -> String {
        let mut l = self.labels.clone();
        // An icon named like the text beside it ("itemList" "Items") only repeats it. A name of several
        // words has to stand whole at the start of the text, as a unit can share a word with its reward
        // ("Umbral Dragon Dark Fina" "Dark Empress Birch").
        let texts: Vec<String> = l.iter().filter(|e| e.k == Kind::Text && e.s.chars().count() >= 4).map(|e| e.s.to_lowercase()).collect();
        let repeats = |cap: &str| texts.iter().any(|t| {
            let stem: String = t.chars().take(4).collect();
            if cap.trim_end_matches(" +selected").contains(' ') { t.starts_with(cap) } else { cap.contains(&stem) }
        });
        l.retain(|e| e.k != Kind::Cap || e.s.starts_with("cmd=") || !repeats(&e.s.to_lowercase()));
        let mut l: Vec<&str> = reading_order(l).iter().map(|e| e.s.as_str()).collect();
        // Queued battle commands ("cmd=attack") and who wears it go last so the name leads.
        l.sort_by_key(|t| t.starts_with("cmd=") || t.starts_with("(worn by "));
        // Mission stars read as a count.
        let star = |t: &str| t == "★" || t == "☆";
        let (won, all) = (l.iter().filter(|t| **t == "★").count(), l.iter().filter(|t| star(t)).count());
        let stars;
        if let Some(i) = l.iter().position(|t| star(t)) {
            stars = format!("★{won}/{all}");
            l[i] = &stars;
            l.retain(|t| !star(t));
        }
        let mut s = String::new();
        for t in l.into_iter().chain(std::iter::once(self.state.trim())).filter(|t| !t.is_empty()) {
            if !s.is_empty() && !s.ends_with('/') {
                s.push(' ');
            }
            s += t;
        }
        s
    }
}

fn format(scene: &str, w: f32, h: f32, mut els: Vec<El>, all: bool) -> String {
    // The skills taken for this turn carry badges with their order, side by side for one taken twice.
    if scene.contains("Ability") || scene.contains("Magic") {
        // Only what is drawn after a badge is its number: the cost may lie under it.
        let mut badges: Vec<(f32, f32)> = Vec::new();
        for e in &mut els {
            let c = center(&e.r);
            if e.s == "badge" {
                badges.push(c);
            } else if e.k == Kind::Text && badges.iter().any(|b| (b.0 - c.0).abs() < 6.0 && (b.1 - c.1).abs() < 20.0) {
                e.s = format!("+pick{}", e.s);
            }
        }
    }
    // The lists to choose gear, materia and cards from show a small face on what a unit wears.
    if scene.ends_with("EquipListScene") || scene.ends_with("MateriaListScene") {
        for e in &mut els {
            if let Some(id) = e.s.strip_prefix("[unit_icon_").and_then(|s| s.strip_suffix(']')) {
                e.s = format!("(worn by {})", data::unit_name(id).as_deref().unwrap_or(id));
                e.k = Kind::Text;
            }
        }
    }
    // Drop what big opaque sprites hide (but not the button such a sprite is the face of),
    // then what is off screen. The header bar (rank, energy, money) shows on Home only.
    let header = els.iter().filter(|e| e.k == Kind::Bar && !scene.ends_with("HomeScene")).map(|e| e.r[3]).fold(0.0, f32::max);
    let mut vis: Vec<&El> = Vec::new();
    for e in els.iter().filter(|e| e.k != Kind::Bar && (e.k == Kind::Cover || !(0.0..header).contains(&center(&e.r).1))) {
        if e.k == Kind::Cover {
            let face = |v: &El| matches!(v.k, Kind::Touch | Kind::Off) && v.r.iter().zip(&e.r).all(|(a, b)| (a - b).abs() < 8.0);
            vis.retain(|v| !contains(&e.r, center(&v.r)) || face(v));
        } else if all || contains(&[0.0, 0.0, w, h], center(&e.r)) {
            vis.push(e);
        }
    }
    let dim: Vec<[f32; 4]> = vis.iter().filter(|e| e.s.ends_with(DIM)).map(|e| e.r).collect();
    vis.retain(|e| !e.s.ends_with(DIM));
    // The mark of a chosen option is drawn over the empty one.
    let chosen: Vec<[f32; 4]> = vis.iter().filter(|e| e.s == "(on)").map(|e| e.r).collect();
    vis.retain(|e| e.s != "(off)" || !chosen.contains(&e.r));
    // A type icon drawn on an unlit lamp ("cannot equip") says nothing.
    let unlit: Vec<[f32; 4]> = vis.iter().filter(|e| e.s == "unit_icon_off").map(|e| e.r).collect();
    vis.retain(|e| !unlit.contains(&e.r));
    // The picture in front of its own name says nothing more, unless it is a button by itself.
    let shown = vis.clone();
    vis.retain(|e| {
        let name = |t: &&El| t.k == Kind::Text && (0.0..60.0).contains(&(t.r[0] - e.r[2])) && (e.r[1]..e.r[3]).contains(&center(&t.r).1) && t.s.eq_ignore_ascii_case(&e.s);
        let button = |b: &&El, t: &El| matches!(b.k, Kind::Touch | Kind::Off) && contains(&b.r, center(&e.r)) && !contains(&b.r, center(&t.r));
        !matches!(e.k, Kind::Cap | Kind::Img) || shown.iter().find(|t| name(t)).is_none_or(|t| shown.iter().any(|b| button(b, t)))
    });
    // Unlabeled touch areas are the units on the field in battle, and invisible helpers on an
    // exploration map.
    let hush = scene.contains("Battle") || scene.ends_with("MapScene");
    // A stage under a button or the title of the screen cannot be tapped before it is scrolled clear.
    let covers = |b: &El| matches!(b.k, Kind::Touch | Kind::Off) && area(&b.r) < 0.25 * page(w, h) || b.s == "locationnamebg";
    let under = |i: usize, e: &El| !all && e.k == Kind::Stage && vis[i..].iter().any(|b| covers(b) && contains(&b.r, stage_point(&e.r)));
    let hidden: Vec<(usize, [f32; 4], u64)> = vis.iter().enumerate().filter(|(i, e)| under(*i, e)).map(|(i, e)| (i, e.r, parent(e))).collect();
    let maps: Vec<u64> = els.iter().filter(|e| e.k == Kind::Stage).map(parent).collect();
    let mut buttons: Vec<Item> = vis
        .iter()
        .enumerate()
        .filter(|(i, _)| !hidden.iter().any(|h| h.0 == *i))
        .map(|(_, e)| e)
        .filter(|e| matches!(e.k, Kind::Touch | Kind::Off | Kind::Talk | Kind::Stage) && area(&e.r) < if e.k == Kind::Talk { 0.5 } else { 0.25 } * page(w, h))
        .map(|e| Item { r: e.r, tap: Some(tap_point(e)), off: e.k == Kind::Off, talk: matches!(e.k, Kind::Talk | Kind::Stage), dialog: e.k == Kind::Talk, cut: e.s == CUT, map: (e.k == Kind::Stage).then(|| parent(e)), ..Default::default() })
        .collect();
    // A smaller button over the middle of another takes the tap: tap beside it.
    let small: Vec<[f32; 4]> = buttons.iter().filter(|b| !b.talk).map(|b| b.r).collect();
    for b in buttons.iter_mut().filter(|b| !b.talk) {
        let tap = center(&b.r);
        if let Some(o) = small.iter().find(|o| contains(o, tap) && area(o) < 0.5 * area(&b.r)) {
            let (left, right) = (o[0] - b.r[0], b.r[2] - o[2]);
            if left.max(right) > 40.0 {
                b.tap = Some((if left > right { b.r[0] + left / 2.0 } else { b.r[2] - right / 2.0 }, tap.1));
            }
        }
    }
    // The face of a button may tell its state.
    for b in &mut buttons {
        let face = vis.iter().find(|e| e.k == Kind::Img && (e.s.starts_with("button_") || e.s == UNCHOSEN) && e.r.iter().zip(&b.r).all(|(a, b)| (a - b).abs() < 2.0));
        b.state = face.map_or(String::new(), |e| state(&e.s));
    }
    // Mid-size framed panels (list cells, skill slots) group the texts drawn on them too.
    let panels = buttons.len();
    buttons.extend(
        vis.iter()
            .filter(|e| matches!(e.k, Kind::Img | Kind::Pic) && !e.s.starts_with('[') && (0.01..if list_row(e) { 0.2 } else { 0.125 }).contains(&(area(&e.r) / page(w, h))))
            .map(|e| Item { r: e.r, state: state(&e.s), off: dim.contains(&e.r), row: list_row(e), ..Default::default() }),
    );
    // The brave shift button has a face of its own: the third role of a unit, drawn over its edge, is no name for it.
    let shift: Vec<[f32; 4]> = vis.iter().filter(|e| e.k == Kind::Img && e.s == "brave shift").map(|e| e.r).collect();
    let mut loose: Vec<&El> = Vec::new();
    // Texts and captions first so that plain images only name otherwise unlabeled buttons.
    let mut items: Vec<&&El> = vis.iter().filter(|e| matches!(e.k, Kind::Text | Kind::Cap | Kind::Img | Kind::Pic | Kind::Anon)).collect();
    items.sort_by_key(|e| match e.k { Kind::Text => 0, Kind::Cap => 1, Kind::Img | Kind::Pic => 2, _ => 3 });
    for e in items {
        let c = center(&e.r);
        // Images never name panels; texts go to an enclosing dialog window or map stage
        // icon, else to the smallest enclosing button or panel.
        let n = if matches!(e.k, Kind::Img | Kind::Pic | Kind::Anon) { panels } else { buttons.len() };
        // A text that sticks out on one side belongs to what lies under both ("Ability", a tab
        // below the arrow to the next unit).
        let aside = |b: &[f32; 4]| {
            let (left, right) = ((b[0] - e.r[0]).max(0.0), (e.r[2] - b[2]).max(0.0));
            left.min(right) == 0.0 && left.max(right) > 0.3 * (e.r[2] - e.r[0])
        };
        // The name of a stage names only that, no button that lies over it. (Pages without stages are spared the look at the parent.)
        let on_map = e.k == Kind::Text && !maps.is_empty() && maps.contains(&parent(e));
        let rank = |i: usize| (!buttons[i].talk, aside(&buttons[i].r), area(&buttons[i].r));
        let best = (0..n).filter(|&i| contains(&buttons[i].r, c) && !(e.k == Kind::Cap && shift.contains(&buttons[i].r)) && buttons[i].map.map_or(!on_map, |map| e.s == "NEW" || parent(e) == map)).min_by(|&a, &b| rank(a).partial_cmp(&rank(b)).unwrap_or(std::cmp::Ordering::Equal));
        match best {
            Some(i) => {
                let b = &mut buttons[i];
                let pic = matches!(e.k, Kind::Img | Kind::Pic | Kind::Anon);
                let dist = |x: &El| (center(&x.r).0 - center(&b.r).0).hypot(center(&x.r).1 - center(&b.r).1);
                if pic && b.pics && b.labels.len() == 1 && dist(e) < dist(b.labels[0]) {
                    b.labels[0] = e; // a button named by a picture takes the one nearest its center
                } else if !(pic && !b.labels.is_empty()) && (e.k == Kind::Text || matches!(e.s.as_str(), "★" | "☆" | ">") || !b.labels.iter().any(|l| l.s == e.s)) {
                    b.pics = pic;
                    b.labels.push(e);
                }
            }
            // The name of a stage that cannot be tapped yet: like one that is scrolled out.
            None if on_map && (hidden.iter().any(|h| contains(&h.1, c) && parent(e) == h.2) || buttons.iter().any(|b| b.map.is_none() && contains(&b.r, c))) => {}
            // Decorative frames never label anything.
            None if e.k != Kind::Anon && !(e.k == Kind::Img && decorative(&e.s)) => loose.push(e),
            None => {}
        }
    }
    // The row of a list also says what the frames in it say, and is tapped on its "Details" or
    // "Claim" button if it has one.
    for p in (panels..buttons.len()).filter(|p| buttons[*p].row).collect::<Vec<_>>() {
        let row = buttons[p].r;
        for j in (panels..buttons.len()).filter(|j| *j != p && contains(&row, center(&buttons[*j].r))).collect::<Vec<_>>() {
            for l in std::mem::take(&mut buttons[j].labels) {
                // Only a picture repeats the row; equal numbers are two numbers.
                if l.k == Kind::Text || !buttons[p].labels.iter().any(|t| t.s == l.s) {
                    buttons[p].labels.push(l);
                }
            }
        }
        let detail = |b: &Item| contains(&row, center(&b.r)) && b.labels.len() == 1 && (b.labels[0].s.starts_with("detail") || b.labels[0].s == "Claim");
        if let Some(i) = buttons[..panels].iter().position(detail) {
            let label = std::mem::take(&mut buttons[i].labels);
            if !buttons[i].off {
                buttons[p].tap = buttons[i].tap;
                buttons[p].labels.extend(label.into_iter().filter(|l| l.s == "Claim"));
            }
        }
    }
    // Another frame is tapped on what it says, which may be far from its middle.
    for b in &mut buttons[panels..] {
        if let (None, [first, rest @ ..]) = (b.tap, &b.labels[..]) {
            let mut r = first.r;
            rest.iter().for_each(|l| union(&mut r, &l.r));
            b.tap = Some(center(&r));
        }
    }
    // Unlabeled buttons: keep enabled ones not overlapping a labeled button, shown as "?".
    // Empty panels are just decoration.
    // A button named only by an image yields to a texted panel over it (skill cells).
    let named: Vec<(usize, [f32; 4])> = buttons.iter().enumerate().filter(|b| !b.1.labels.is_empty()).map(|(i, b)| (i, b.r)).collect();
    let texted: Vec<(usize, [f32; 4])> = buttons.iter().enumerate().filter(|b| !b.1.labels.is_empty() && !b.1.pics).map(|(i, b)| (i, b.r)).collect();
    let mut i = 0;
    buttons.retain(|b| {
        let over = |rs: &[(usize, [f32; 4])], size: f32| rs.iter().any(|(j, r)| *j != i && contains(r, center(&b.r)) && area(r) < size * area(&b.r));
        // A disabled button that only a picture names says nothing an agent can act on, nor does
        // an empty slot that shows its background.
        let dead = b.labels.iter().all(|l| matches!(l.k, Kind::Img | Kind::Pic | Kind::Anon) && (b.off || l.s.ends_with("_bg"))) && (b.off || !b.labels.is_empty());
        let keep = !dead && if b.labels.is_empty() { i < panels && !hush && !b.cut && area(&b.r) < 0.1 * page(w, h) && !over(&named, f32::MAX) } else { !b.pics || !over(&texted, 4.0) };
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
            split.extend(l.into_iter().map(|e| Item { r: e.r, labels: vec![e], off: b.off, ..Default::default() }));
        }
        !tabs
    });
    buttons.extend(split);
    // Loose items on one visual row read as one line ("hp 24500"), unless all are captions
    // (tabs) or one is a picture. Plain images only survive as labels of a text row
    // ("energy 0").
    let mut rows: Vec<(Item, bool)> = Vec::new();
    for e in reading_order(loose) {
        let pic = e.s.starts_with('[');
        let text = e.k == Kind::Text;
        let sentence = |e: &El| e.k == Kind::Text && e.s.contains(' ');
        let near = rows.iter_mut().rev().take(8).find(|(row, has_text)| {
            let overlap = e.r[3].min(row.r[3]) - e.r[1].max(row.r[1]);
            let gap = (e.r[0] - row.r[2]).max(row.r[0] - e.r[2]);
            (text || *has_text) && !pic && !row.labels[0].s.starts_with('[') && overlap > 0.4 * (e.r[3] - e.r[1]).min(row.r[3] - row.r[1]) && gap < if sentence(e) && row.labels.iter().any(|l| sentence(l)) { 40.0 } else { 180.0 } // columns of text stay apart
                && (e.r[3] - e.r[1]).max(row.r[3] - row.r[1]) < 2.5 * (e.r[3] - e.r[1]).min(row.r[3] - row.r[1]) // a tall picture is no part of a row
        });
        match near {
            Some((row, has_text)) => {
                row.labels.push(e);
                union(&mut row.r, &e.r);
                *has_text |= text;
            }
            None => rows.push((Item { r: e.r, labels: vec![e], ..Default::default() }, text)),
        }
    }
    let plain = |row: &Item| row.labels.iter().all(|e| e.k == Kind::Img && !e.s.starts_with('['));
    // Wrapped text: lines starting at the same x, one under the other, form one paragraph; after
    // a short line comes no other (a menu's choices).
    let mut para: Vec<Item> = Vec::new();
    for (row, _) in rows.into_iter().filter(|r| r.1 || !plain(&r.0)) {
        let text = row.labels.iter().all(|e| e.k == Kind::Text);
        let follows = |p: &&mut Item| {
            text && p.labels.last().is_some_and(|l| l.r[2] - p.r[0] > 270.0) && p.labels.iter().all(|e| e.k == Kind::Text) && (row.r[0] - p.r[0]).abs() < 8.0 && row.r[1] - p.r[3] < 0.6 * (row.r[3] - row.r[1]) && row.r[1] >= p.r[1]
        };
        match para.iter_mut().rev().take(4).find(follows) {
            Some(p) => {
                p.labels.extend(row.labels);
                union(&mut p.r, &row.r);
            }
            None => para.push(row),
        }
    }
    buttons.extend(para);
    buttons.extend(vis.iter().filter(|e| e.k == Kind::Foe).map(|e| Item { r: e.r, labels: vec![e], ..Default::default() }));
    let key = |r: &[f32; 4]| ((center(r).1 / 24.0) as i32, center(r).0 as i32);
    buttons.sort_by_key(|b| key(&b.r));
    let mut o = format!("{} {w} {h}\n", scene.trim_start_matches(|c: char| c.is_ascii_digit()));
    // The return button of a battle menu lies over the last row of its list: tap that beside it.
    let back = vis.iter().find(|e| e.s == "list_return").map(|e| e.r);
    let clear = |b: &Item, (x, y): (f32, f32)| match back {
        Some(o) if contains(&o, (x, y)) && !b.labels.iter().any(|l| l.s == "list_return") => if b.r[1] < o[1] - 10.0 { (x, o[1] - 10.0) } else { (x.min(o[0] - 10.0).max(b.r[0]), y) },
        _ => (x, y),
    };
    // Same text twice on a row at nearly the same spot is one item drawn twice.
    let (mut prev, mut i) = ((String::new(), -1, f32::MIN), 0);
    for b in &buttons {
        let t = if b.labels.is_empty() { "?".to_string() } else { b.text() };
        let (row, (x, y)) = (key(&b.r).0, clear(b, b.tap.unwrap_or(center(&b.r))));
        if matches!(t.trim(), "" | "-") || (prev.0 == t && prev.1 == row && (prev.2 - x).abs() < 40.0) {
            continue;
        }
        let mark = if b.off { "~" } else if b.dialog { "»" } else if all && b.map.is_some() { "@" } else { "" };
        let _ = writeln!(o, "{i} {} {} {mark}{t}", x as i32, y as i32);
        (prev, i) = ((t, row, x), i + 1);
    }
    o
}

static PANIC: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
static MARK: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// When the last mark was made, and what the wait after it took, for `FFBE_TRACE`.
static WAITED: std::sync::Mutex<(Option<Instant>, String)> = std::sync::Mutex::new((None, String::new()));

/// `busy`: from the mark, so with all taps after it, until the game took input again for good, None when it did not in
/// the end; `still`: from then on, or from the input on, until the wait ended; `row`: the line of the screen that changed last;
/// `stood`: whether it stood still in the end.
fn waited(busy: Option<Duration>, still: Duration, row: &str, stood: bool) -> String {
    let Some(busy) = busy else { return format!("the wait ended {:.1} s after the input began, and the game was not ready then\n", still.as_secs_f32()) };
    let end = if stood { "the screen stood still" } else { "the wait gave up" };
    let row = if row.is_empty() { String::new() } else { format!("; last changed: {row}") };
    format!("the game was ready again {:.1} s after the input began, {end} {:.1} s later{row}\n", busy.as_secs_f32(), still.as_secs_f32())
}

/// Remember the screen before an input: `stable` then waits for it to react.
fn mark() {
    *WAITED.lock().unwrap_or_else(|e| e.into_inner()) = (Some(Instant::now()), String::new());
    *MARK.lock().unwrap_or_else(|e| e.into_inner()) = snapshot(View::Screen);
}

/// Ids of the dungeon, area, land and world the game is in.
fn location() -> [i32; 4] {
    rd(game_base().unwrap_or(0) + USER_STATE + 0x144).unwrap_or_default()
}

/// The running scene.
fn scene() -> u64 {
    game_base().map_or(0, |b| p(p(b + DIRECTOR) + 0x160))
}

/// A limit burst, brave shift or overdrive that plays on its own and then ends: the page of a
/// banner shows them one after the other.
fn film(scene: &str) -> bool {
    scene.contains("LibraryUnit") && (scene.ends_with("MovieScene") || scene.ends_with("CutinScene"))
}

/// Whether the game takes input now, as its GameScene::isTouchEnable() decides: no scene
/// change pending or running, no server call, no touch lock, no layer sliding in or out.
/// Our own addition: no `film` runs, as it covers the page that takes the input.
fn accepts_input() -> bool {
    let scene = scene();
    let name = class(scene);
    let connecting = p(scene + 0x370);
    if p(scene + 0x3a8) != 0
        || rd::<[u8; 2]>(scene + 0x379) != Some([0; 2])
        || (rd::<u8>(scene + 0x37c) == Some(1) && p(connecting + 0x28) != p(connecting + 0x30))
        || ["9BaseScene", "9StepScene", "17MissionStartScene", "12ConnectScene", "21DownloadSequencePopup"].contains(&&*name)
        || film(&name)
    {
        return false;
    }
    // ActionManager: a linked list of {actions, target node}. A sliding layer has an action.
    let mut e = p(p(scene + 0x1e8) + 0x28);
    for _ in 0..1000 {
        let Some([actions, target]) = rd::<[u64; 2]>(e) else { break };
        if &*class(target) == "9ScrlLayer" && rd::<u32>(actions).unwrap_or(0) > 0 {
            return false;
        }
        e = p(e + 0x38);
    }
    true
}

/// Whether the screen `s` waits for the player: it is drawn, and in battle a unit waits for
/// its command while none is acting, or somebody talks. The result of a fight on a map shows in
/// its battle scene, where nobody gets a command any more.
fn my_move(s: &str) -> bool {
    if web::loads(s) || s.starts_with("Page") {
        return !web::loads(s); // a whole page can be a single picture, which would be a game that loads
    }
    if !s.split(' ').next().is_some_and(|c| c.ends_with("BattleScene")) || s.lines().any(|l| l.ends_with(" battle_result")) {
        return !loading(s, 0);
    }
    // The rival of a duel takes up to a minute, in which there is nothing to do.
    if duel::rivals_turn() {
        return true;
    }
    let units = waiting(&unit_states());
    s.contains(" »") || (rd::<u8>(battle_manager() + 0x3ac) == Some(1) && commands_due(s, units))
}

/// Whether the units that wait for a command show it. One that an ailment keeps from acting waits too, but the
/// turn goes on without it.
fn commands_due(s: &str, waiting: usize) -> bool {
    waiting > 0 && s.contains(" cmd=") && !loading(s, waiting)
}

fn unit_states() -> Vec<i32> {
    party(0x310).iter().map(|u| rd(u + 0x310).unwrap_or(0)).collect()
}

/// Units that wait for a command; 0 while one is acting. Battle unit states: 2 waits, 3-9, 39 and
/// 44 (before what it does next, as at the start of a battle) are the steps of an action, 11 has acted.
fn waiting(states: &[i32]) -> usize {
    if states.iter().any(|s| matches!(s, 3..=9 | 39 | 44)) { 0 } else { states.iter().filter(|s| **s == 2).count() }
}

/// A screen with nothing but pictures (or nothing at all) is still loading; so is a list of
/// companions with neither anybody's stats nor "Depart without companion" (a tab without friends shows
/// that at once, a long list only at its end), and a battle in which not every one of the
/// `waiting` units shows its command yet.
fn loading(s: &str, waiting: usize) -> bool {
    let shows = |text| s.lines().skip(1).any(|l| l.splitn(4, ' ').nth(3) == Some(text));
    if s.starts_with("RbResultScene ") && shows("[rankingbattlebg_animation]") {
        return false; // the Arena result animation waits for a tap
    }
    if s.starts_with("RbResultRankingScene ") && shows("~ok") && !shows("ok") {
        return true;
    }
    s.matches(" cmd=").count() + helpless(s) < waiting || (s.starts_with("SupportSelect") && ![" friend ", " Depart without companion", " spr "].iter().any(|t| s.contains(t))) || s.lines().skip(1).all(|l| l.splitn(4, ' ').nth(3).is_some_and(|t| t.starts_with('[')))
}

/// How many units get no command because of an ailment, though they wait like the others:
/// "Kefka LB0% 642/2131 paralysis 10t 169".
fn helpless(s: &str) -> usize {
    const AILMENTS: [&str; 7] = ["paralysis", "sleep", "petrify", "stop", "confusion", "charm", "berserk"];
    let behind_hp = |l: &str| Some(l.split_once(" LB")?.1.split_once('/')?.1.to_string());
    s.lines().filter(|l| !l.contains(" cmd=")).filter_map(behind_hp).filter(|l| l.split(' ').any(|w| AILMENTS.contains(&w))).count()
}

/// Whether two screens list the same items at the same places, but for the few pixels that a
/// button floats up and down, a long text that scrolls by in a narrow line, and the money on
/// Home, whose numbers are made anew all the time. On a page of the web a clock may go on.
fn still(a: &str, b: &str) -> bool {
    let clocks = web::on(a) && web::on(b);
    a == b || a.lines().count() == b.lines().count() && a.lines().zip(b.lines()).all(|(a, b)| same_row(a, b, clocks))
}

/// Whether two screens as they are printed list the same items, but for clocks anywhere. The lines under the items do not count.
pub fn unchanged(now: &str, before: &str) -> bool {
    let shown = |s: &str| s.lines().enumerate().filter(|(n, l)| *n == 0 || l.starts_with(|c: char| c.is_ascii_digit())).map(|l| l.1.to_string()).collect::<Vec<_>>();
    let (now, before) = (shown(now), shown(before));
    now.len() == before.len() && now.iter().zip(&before).all(|(a, b)| same_row(a, b, true))
}

fn money(label: &str) -> bool {
    label.starts_with("coin ") && label.contains(" dia")
}

fn same_row(a: &str, b: &str, clocks: bool) -> bool {
    let near = |a: &str, b: &str| a == b || a.parse::<i32>().ok().zip(b.parse::<i32>().ok()).is_some_and(|(a, b)| (a - b).abs() < 12);
    let row = |l: &str| l.splitn(4, ' ').map(String::from).collect::<Vec<_>>();
    match (&row(a)[..], &row(b)[..]) {
        ([i, _, _, text], [j, _, _, other]) if money(text) && money(other) => i == j,
        ([i, x, y, text], [j, u, v, other]) => i == j && (text == other || clocks && web::ticks(text, other)) && near(y, v) && (near(x, u) || text.len() > 30),
        _ => a == b,
    }
}

/// The first line that changed on a screen. When it has more or fewer lines, the first one with a label that was not there
/// before, "" when there is none.
fn moved<'a>(now: &'a str, before: &str) -> &'a str {
    fn label(row: &str) -> &str {
        row.splitn(4, ' ').nth(3).unwrap_or(row)
    }
    let row = if now.lines().count() == before.lines().count() {
        now.lines().zip(before.lines()).find(|(a, b)| !same_row(a, b, false)).map(|rows| rows.0)
    } else {
        // Behind a line that is new all have other numbers.
        now.lines().skip(1).find(|a| !money(label(a)) && !before.lines().any(|b| label(a) == label(b)))
    };
    row.unwrap_or("")
}

/// Whether the screen has a button that answers a question.
pub fn asks(screen: &str) -> bool {
    screen.lines().skip(1).filter_map(|l| l.splitn(4, ' ').nth(3)).any(|l| ["yes", "no", "cancel"].contains(&&*l.to_lowercase()))
}

/// Whether an item is there on the screen, or a few pixels beside it, as a button can float.
fn shows(screen: &str, (x, y): (f32, f32)) -> bool {
    let near = |v: Option<&str>, to: f32| v.and_then(|v| v.parse::<f32>().ok()).is_some_and(|v| (v - to).abs() < 12.0);
    screen.lines().skip(1).any(|l| {
        let mut row = l.split(' ').skip(1);
        near(row.next(), x) && near(row.next(), y)
    })
}

/// Whether a summon plays, which goes on only when it is tapped.
fn plays() -> bool {
    let scene = class(scene());
    ["GachaEffectScene", "GachaVisionCardEffectScene", "UnitGetScene"].contains(&scene.trim_start_matches(|c: char| c.is_ascii_digit()))
}

/// How long a screen has to stand still, in ms and in frames, of the `settle` ms that were asked for; `mark` is
/// the screen before the input. In a fight `my_move` knows by itself when a command is due, so little is left
/// to wait for.
fn rest(settle: u64, screen: &str, mark: &str) -> (u64, u32) {
    let scene = |s: &str| s.split(' ').next().unwrap_or("").to_string();
    let (now, before) = (scene(screen), scene(mark));
    let opened = !mark.is_empty() && now != before;
    let menu = ["BattleAbilityMenu", "BattleItemMenu"].iter().any(|m| now.starts_with(m));
    if menu && !mark.is_empty() && (!opened || before.contains("TargetSelect")) && settle >= 250 {
        // After a choice, also of its target, it closes by itself, a while later. (When the CLI
        // scrolls its list by itself, it asks for less.)
        return (2 * settle, 6);
    }
    if menu || now.contains("TargetSelect") || now.starts_with("Page") {
        return (settle.min(60), 6);
    }
    if now.ends_with("BattleScene") {
        return (settle.min(100), 6);
    }
    // A tab of the summon screen lists its banners a while after it opens; another page may still be filling.
    let empty = now == "GachaTopScene" && !screen.lines().any(|l| l.splitn(4, ' ').nth(3).is_some_and(|t| t.starts_with(|c: char| c.is_ascii_digit()) && t.contains(' ')));
    (settle * if empty { 6 } else if opened { 2 } else { 1 }, 4)
}

/// Wait up to `react` ms for the marked screen to react (it changes, or the game stops taking
/// input), then until the game takes input and the screen is unchanged for `settle` ms, both
/// for a few drawn frames at least; at most `max` ms, or 20 s more while the game is busy after
/// an input or shows a film (one takes some 15 s). Returns the screen.
fn stable(settle: u64, max: u64, react: u64) -> String {
    const SCENE: Duration = Duration::from_secs(4);
    let ms = Duration::from_millis;
    // A look at the screen beside another request leaves it its mark.
    let mark = if react > 0 { std::mem::take(&mut *MARK.lock().unwrap_or_else(|e| e.into_inner())) } else { String::new() };
    let (t0, mut since, mut first, mut last, mut reacted) = (Span::new(), Span::new(), String::new(), String::new(), mark.is_empty());
    let (mut ready, mut moves) = (Instant::now(), String::new());
    loop {
        stay();
        let t = Instant::now();
        let plays = plays();
        let mut idle = plays || web::covers() || accepts_input() || duel::rivals_turn();
        if idle {
            let s = snapshot(View::Screen);
            reacted |= !still(&s, &mark);
            // A new scene that still shows the old one's items has not drawn its own yet.
            let (old, new) = (mark.split_once('\n').unwrap_or_default(), s.split_once('\n').unwrap_or_default());
            let opened = !mark.is_empty() && old.0 != new.0;
            idle = plays || !(opened && old.1 == new.1) && my_move(&s);
            // A scene on a map goes on after an answer, sometimes with a pause before its next words.
            idle &= mark.is_empty() || t0.0.elapsed() > SCENE || !silent_scene(&s, map::scripted());
            // Compared with the first screen of a still time, so that slow movement adds up; the
            // newest one with all its numbers is returned.
            if !still(&s, &first) {
                if !first.is_empty() {
                    moves = moved(&s, &first).to_string();
                }
                (first, last, since) = (s.clone(), s, Span::new());
            } else if s.len() >= last.len() {
                last = s;
            }
        } else {
            reacted = true;
        }
        if !idle {
            (since, ready) = (Span::new(), Instant::now());
        }
        let (still_for, frames) = rest(settle, &last, &mark);
        let settling = if reacted { !since.over(ms(still_for), frames) } else { !t0.over(ms(react), 6) };
        if !settling || t0.0.elapsed() >= ms(if idle || (react == 0 && !film(&class(scene()))) { max } else { max + 20_000 }) {
            // Only for the wait that this mark was for: a request can wait once more without one.
            if !mark.is_empty() {
                let mut told = WAITED.lock().unwrap_or_else(|e| e.into_inner());
                told.1 = told.0.map_or(String::new(), |marked| match idle {
                    true => waited(Some(ready.saturating_duration_since(marked)), ready.elapsed(), &moves, !settling),
                    false => waited(None, marked.elapsed(), "", false),
                });
            }
            // `last` may be older than the busy phase.
            return if idle && !last.is_empty() { last } else { snapshot(View::Screen) };
        }
        // Poll at most half the time: sleep at least as long as a look takes.
        std::thread::sleep(t.elapsed().max(ms(40)));
    }
}

/// Whether the page is a map to walk on, not its menu or a fight.
fn on_map() -> bool {
    class(scene()).ends_with("8MapScene")
}

/// Whether a scene runs on the map without anything to answer.
fn silent_scene(s: &str, scripted: bool) -> bool {
    scripted && s.starts_with("MapScene") && !dialog(s)
}

/// Screen points of map tiles, from the leader's sprite (the camera follows the player);
/// None for a tile under a window drawn over the map, or when the leader is not shown.
fn tile_points(m: &map::Map, tiles: &[(i32, i32)]) -> Vec<Option<(f32, f32)>> {
    let shown = scan(View::Screen).ok().and_then(|(_, cx)| Some((cx.player?, cx)));
    let Some((((sx, sy), drawn), cx)) = shown else { return vec![None; tiles.len()] };
    let (tile, p0) = (map::TILE * cx.scale, m.player);
    let covered = |at| cx.out[drawn..].iter().any(|e| e.k == Kind::Cover && contains(&e.r, at));
    let at = |t: &(i32, i32)| (sx + (t.0 - p0.0) as f32 * tile, sy + (t.1 - p0.1) as f32 * tile);
    tiles.iter().map(|t| Some(at(t)).filter(|p| !covered(*p))).collect()
}

/// Info the screen alone does not give (kept out of the settle comparison): on an
/// exploration map the events on screen as tappable items ("npc 4,23", unless a dialog
/// covers the map) and a line with the player's tile and nearby events.
fn with_info(mut s: String) -> String {
    if !s.starts_with("MapScene") {
        // What comes before or after the visit of a map, not its menus and fights.
        if ["Result", "Dungeon", "Area", "Gate", "Home", "SupportSelect", "ReadyForMission"].iter().any(|b| s.starts_with(b)) {
            map::leave();
        }
        // Not under a page of the web, whose last line tells that it is there, nor under a screen that shows nothing yet.
        if web::on(&s) || !web::told(&s) {
            return s;
        }
        let fight = s.split(' ').next().is_some_and(|c| c.contains("Battle"));
        return s + &if fight { duel::info() } else { bag::news() };
    }
    let Some(mut m) = map::read(false) else { return s };
    let mut id = s.lines().filter_map(|l| l.split(' ').next()?.parse::<usize>().ok()).max().map_or(0, |i| i + 1);
    let size = header_size(&s).unwrap_or((0.0, 0.0));
    if !dialog(&s) && !m.events.is_empty() {
        let tiles: Vec<(i32, i32)> = m.events.iter().map(|e| e.at).collect();
        let mut points = tile_points(&m, &tiles).into_iter();
        // Events on screen become items; the summary lists only the others.
        m.events.retain(|e| match points.next().flatten() {
            Some((x, y)) if x > 0.0 && y > 140.0 && x < size.0 && y < size.1 - 160.0 => {
                s += &format!("{id} {} {} {} {},{}\n", x as i32, y as i32, e.name(), e.at.0, e.at.1);
                id += 1;
                false
            }
            _ => true,
        });
    }
    s + &format!("{}\n", m.summary())
}

/// Whether a screen shows dialog.
fn dialog(s: &str) -> bool {
    s.lines().any(|l| l.splitn(4, ' ').nth(3).is_some_and(|t| t.starts_with('»')))
}

/// "Scene w h" header -> (w, h).
fn header_size(s: &str) -> Option<(f32, f32)> {
    let mut it = s.lines().next()?.split(' ').skip(1).map(|v| v.parse().ok());
    Some((it.next()??, it.next()??))
}

/// A screen as a part of a request, which is one line with ';' between its commands; or that back into the screen.
pub fn packed(screen: &str, pack: bool) -> String {
    [("\n", "\u{1}"), (";", "\u{2}")].iter().fold(screen.to_string(), |s, (plain, packed)| if pack { s.replace(plain, packed) } else { s.replace(packed, plain) })
}

/// The first screen that is another one than `before` and stays so, or the last one when it is `over`. `look(true)` waits until the screen
/// stands still. A page that loads anew shows nothing meanwhile, or does not answer: that is no change.
fn until_changed(before: &str, mut over: impl FnMut() -> bool, mut look: impl FnMut(bool) -> String) -> String {
    let other = |s: &str| web::told(s) && !unchanged(s, before);
    loop {
        let (t, now) = (Instant::now(), look(false));
        std::thread::sleep(t.elapsed()); // half the time at most
        if other(&now) {
            let now = look(true);
            if other(&now) {
                return now;
            }
        }
        if over() {
            return look(true);
        }
    }
}

/// Nothing, or what went wrong, as a reply.
fn told(done: Result<(), String>) -> String {
    done.map_or_else(|e| format!("!{e}\n"), |()| String::new())
}

/// Gesture through the cocos view; the handles are (re)made on first use or failure.
fn gesture(finger: &mut Option<host::Finger>, from: (f32, f32), to: (f32, f32), ms: u64) -> String {
    stay();
    if let Some(done) = web::gesture(from, to, ms) {
        return told(done);
    }
    for _ in 0..2 {
        if finger.is_none() {
            match host::Finger::new() {
                Ok(j) => *finger = Some(j),
                Err(e) => return format!("!touch: {e}\n"),
            }
        }
        match finger.as_ref().map(|j| j.gesture(from, to, ms)) {
            Some(Ok(())) => return String::new(),
            _ => *finger = None,
        }
    }
    "!touch failed\n".into()
}

/// A slider that chooses a number: its handle, its two arrows, the number now and the highest.
#[derive(Debug, PartialEq)]
struct Slider { at: (f32, f32), less: (f32, f32), more: (f32, f32), now: Option<u32>, max: Option<u32> }

impl Slider {
    /// Where to take hold of the handle: at the ends of the bar its middle lies on the edge of
    /// the area that takes touches.
    fn grip(&self) -> (f32, f32) {
        let edge = 0.12 * (self.more.0 - self.less.0);
        (self.at.0.clamp(self.less.0 + edge, self.more.0 - edge), self.at.1)
    }
}

/// The slider among the elements of a screen, unless a window lies over it.
fn slider(els: &[El]) -> Option<Slider> {
    let handle = els.iter().position(|e| e.s == "num_slider_handle")?;
    if els[handle..].iter().any(|e| e.k == Kind::Cover && contains(&e.r, center(&els[handle].r))) {
        return None;
    }
    let named = |n: &str| els.iter().filter(|e| e.s == n).map(|e| center(&e.r)).collect::<Vec<_>>();
    let at = center(&els[handle].r);
    let arrow = |n: &str| named(n).into_iter().find(|p| (p.1 - at.1).abs() < 40.0);
    let (less, more) = (arrow("arrow_large_l")?, arrow("arrow_large_r")?);
    let number = |e: &El| {
        let digits: String = e.s.chars().filter(char::is_ascii_digit).collect();
        digits.parse().ok()
    };
    // Above it stand the lowest number, the present one, and the highest ("1Times .. 7 .. 100Times"),
    // each in one word; the sentences are of the page behind the slider's.
    let above = |x: f32| {
        els.iter()
            .filter(|e| e.k == Kind::Text && !e.s.contains(' ') && (10.0..150.0).contains(&(at.1 - center(&e.r).1)))
            .map(|e| ((center(&e.r).0 - x).abs(), e))
            .filter(|(d, _)| *d < 0.17 * (more.0 - less.0))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .and_then(|(_, e)| number(e))
    };
    Some(Slider { at, less, more, now: above((less.0 + more.0) / 2.0), max: above(more.0 - 0.08 * (more.0 - less.0)) })
}

/// A slider without arrows (the volumes in the options) shows no number: all its parts say how far
/// its handle is along the bar, "slider 87%".
fn show_sliders(els: &mut [El]) {
    let named = |els: &[El], n: &str| els.iter().filter(|e| e.s == n).map(|e| e.r).collect::<Vec<_>>();
    let arrows = named(els, "arrow_large_l");
    let frames = named(els, "num_slider_frame");
    for at in named(els, "num_slider_handle").iter().map(center) {
        let level = |r: &[f32; 4]| (center(r).1 - at.1).abs() < 40.0;
        let Some(f) = frames.iter().find(|f| level(f)).filter(|_| !arrows.iter().any(level)) else { continue };
        // The bar in the picture of the frame, which has a shadow on the right.
        let (from, to) = (f[0] + 0.005 * (f[2] - f[0]), f[0] + 0.974 * (f[2] - f[0]));
        let percent = ((at.0 - from) / (to - from) * 100.0).round().clamp(0.0, 100.0);
        for e in els.iter_mut().filter(|e| e.s.starts_with("num_slider_") && level(&e.r)) {
            e.s = format!("slider {}%", percent as u32);
        }
    }
}

/// Where the handle of a slider has been, as (x, number): the nearest points below and above the goal.
struct Search { lo: (f32, f32), hi: (f32, f32), drags: u32 }

/// How the number comes closer to the goal: tap an arrow, or drag the handle to this x.
#[derive(Debug, PartialEq)]
enum Nudge { More, Less, Drag(f32) }

impl Search {
    fn new(s: &Slider, max: u32) -> Search {
        let edge = 0.06 * (s.more.0 - s.less.0);
        Search { lo: (s.less.0 + edge, 1.0), hi: (s.more.0 - edge, max as f32), drags: 0 }
    }
    /// The next step from `now` with the handle at `x`. The scale of some sliders grows (the middle
    /// of 1 to 100 is 13): every other drag goes to the middle instead of the proportion.
    fn next(&mut self, x: f32, now: u32, goal: u32) -> Nudge {
        // Before the first drag the handle may stand elsewhere than the number says.
        if self.drags > 0 {
            *(if now < goal { &mut self.lo } else { &mut self.hi }) = (x, now as f32);
        }
        // Near the goal the arrows count one by one.
        if now.abs_diff(goal) <= 12 || self.drags > 12 || self.drags > 0 && self.hi.0 - self.lo.0 < 2.0 {
            return if now < goal { Nudge::More } else { Nudge::Less };
        }
        self.drags += 1;
        let (lo, hi) = (self.lo, self.hi);
        let part = if self.drags % 2 == 0 || hi.1 <= lo.1 { 0.5 } else { ((goal as f32 - lo.1) / (hi.1 - lo.1)).clamp(0.05, 0.95) };
        Nudge::Drag(lo.0 + part * (hi.0 - lo.0))
    }
}

/// Set the number slider of the screen to `goal`; `None` = its far end (which may mean "no limit").
fn set_number(finger: &mut Option<host::Finger>, goal: Option<u32>) -> String {
    // The arrows are missing for a moment now and then.
    let read = || (0..5).find_map(|n| {
        if n > 0 {
            std::thread::sleep(Duration::from_millis(100));
        }
        elements(View::Screen).ok().and_then(|(_, cx)| slider(&cx.out))
    });
    let Some(first) = read() else { return "!no number slider on this screen\n".into() };
    const LOCKED: &str = "!the slider does not move; is its option turned on?\n";
    let Some(goal) = goal else {
        let r = gesture(finger, first.grip(), (first.more.0, first.at.1), 500);
        stable(250, 2000, 400);
        let at_end = read().is_some_and(|s| s.now >= s.max || s.now.is_none());
        return if r.is_empty() && !at_end { LOCKED.into() } else { r };
    };
    let Some(max) = first.max else { return "!the slider shows no number\n".into() };
    if goal == 0 || goal > max {
        return format!("!the number has to be 1 to {max}\n");
    }
    let mut search = Search::new(&first, max);
    let (mut last, mut same) = (None, 0);
    for _ in 0..60 {
        let Some(s) = read() else { break };
        // Past the highest number may stand a word ("Infinite").
        let now = s.now.unwrap_or(max + 1);
        if now == goal {
            return String::new();
        }
        same = if last == Some(now) { same + 1 } else { 0 };
        last = Some(now);
        if same > 3 {
            return LOCKED.into();
        }
        // All taps that are missing at once: one that gets lost is made up for in the next round.
        let mut count = |at| (0..now.abs_diff(goal).min(12)).map(|n| {
            std::thread::sleep(Duration::from_millis(if n > 0 { 40 } else { 0 }));
            gesture(finger, at, at, 60)
        }).find(|r| r.starts_with('!')).unwrap_or_default();
        let (r, settle) = match search.next(s.at.0, now, goal) {
            Nudge::More => (count(s.more), 100),
            Nudge::Less => (count(s.less), 100),
            Nudge::Drag(x) => (gesture(finger, s.grip(), (x, s.at.1), 500), 250),
        };
        if r.starts_with('!') {
            return r;
        }
        stable(settle, 2000, 400);
    }
    "!the slider does not take this number\n".into()
}

fn handle(cmd: &str, finger: &mut Option<host::Finger>) -> String {
    let mut a = cmd.split_whitespace();
    let name = a.next().unwrap_or("d");
    // Durations are capped so that one request cannot stall the server for long.
    let n: Vec<f32> = a.clone().filter_map(|x| x.parse().ok()).collect();
    let dur = |v: f32| v.clamp(0.0, 30000.0) as u64;
    match (name, &n[..]) {
        ("v", _) => VERSION.into(),
        ("u", _) => undrawn().as_millis().to_string(),
        ("r", _) => snapshot(View::Raw),
        ("a", _) => snapshot(View::All),
        // Scroll the map or list so that the point comes into the middle.
        ("pan", [x, y]) => {
            pan(finger, (*x, *y));
            String::new()
        }
        // To the next rows of a list, or back.
        ("page", [n]) => {
            if let Some(at) = scrolled() {
                drag(finger, at, (0.0, -n * 0.8 * (at[3] - at[1])));
            }
            String::new()
        }
        ("to", _) if web::covers() => "!a page lies over the game: leave it first, by its button Close or Back\n".into(),
        ("to", _) => route::to(finger, cmd[2..].trim()),
        ("map", n) => map::read(true).map_or("!no map\n".into(), |m| m.ascii(n.first().map_or(10, |r| (*r as i32).clamp(2, 40)))),
        // The menu of a map keeps the map loaded below it, where a walk would press the menu's buttons.
        // A step before this one may have closed it just now.
        ("g" | "mv", _) if !(0..30).any(|n| {
            std::thread::sleep(Duration::from_millis(if n > 0 { 50 } else { 0 }));
            on_map()
        }) => "!no map to walk on is open: close this page first\n".into(),
        ("g", [x, y]) => go(finger, (*x as i32, *y as i32), false),
        ("g", _) if cmd.trim() == "g" => {
            let to = WALK.lock().unwrap_or_else(|e| e.into_inner()).take();
            to.map_or(String::new(), |to| go(finger, to, false))
        }
        ("g", _) => {
            let name = cmd[1..].trim().to_lowercase();
            match map::read(true).map(|m| m.find(&name)) {
                Some(Some(to)) => go(finger, to, false),
                Some(None) => format!("!no way to '{name}' on this map\n"),
                None => "!no map\n".into(),
            }
        }
        ("visit", _) if !on_map() => "!no map to walk on is open: nothing was done\n".into(),
        ("tour", _) if !on_map() => "!no map to walk on is open\n".into(),
        ("tour", _) => tour::tour(cmd[4..].trim()),
        ("talk", _) => talk::talk(finger),
        ("hear", _) => talk::hear(finger),
        ("visit", _) => talk::visit(finger, cmd[5..].trim()),
        ("num", [n]) => set_number(finger, Some(*n as u32)),
        ("num", _) => set_number(finger, None),
        ("mv", _) => moves(finger, &cmd.split_whitespace().skip(1).collect::<Vec<_>>()),
        ("own" | "st" | "opt", _) if host::online() => format!("!{}\n", data::NO_SAVE),
        ("i", _) => data::info(cmd[1..].trim()),
        // What stands behind it is not to wait for the lookups of others (see `way`).
        ("ahead", _) => String::new(),
        ("ranking", _) if a.next() == Some("ask") => ranking::ask(),
        ("ranking", _) => ranking::copy(),
        ("stock", _) => tour::stock(),
        ("craft", _) => craft::craft(),
        ("trophies", _) => trophy::trophies(cmd[8..].trim()),
        ("bag", _) => bag::bag(cmd[3..].trim()),
        ("quest", _) => tour::quest(cmd[5..].trim()),
        ("grow", _) => tour::grow(cmd[4..].trim()),
        ("board", _) => data::board(cmd[5..].trim()),
        ("goals", _) => data::objectives(cmd[5..].trim()),
        ("own", _) => data::own(cmd[3..].trim()),
        ("waited", _) => std::mem::take(&mut WAITED.lock().unwrap_or_else(|e| e.into_inner()).1),
        ("held", _) => held(&party(0x310), &data::Db::kept(&host::package_dir())),
        // Tap only while this page takes input: its numbers may still count, but no other page is on its way, on which the tap
        // would press something, and no question has opened, which is the player's.
        ("past", [x, y]) => {
            let page = cmd.split_whitespace().nth(1).unwrap_or("").to_string();
            let here = || class(scene()).trim_start_matches(|c: char| c.is_ascii_digit()) == page;
            let t = Instant::now();
            while here() && !accepts_input() && t.elapsed() < Duration::from_secs(20) {
                stay();
                std::thread::sleep(Duration::from_millis(10));
            }
            if here() && accepts_input() && !asks(&snapshot(View::Screen)) { gesture(finger, (*x, *y), (*x, *y), 60) } else { String::new() }
        }
        // Tap an arrow so often, each time when the row behind it stands still and the arrow shows again.
        ("again", [x, y, n]) => {
            for _ in 0..(*n as u32).min(100) {
                mark();
                let r = gesture(finger, (*x, *y), (*x, *y), 60);
                if r.starts_with('!') {
                    return r;
                }
                // Another page may lie over it: then what is there is not tapped.
                if !(0..10).any(|look| shows(&stable(60, 1500, if look == 0 { 400 } else { 0 }), (*x, *y))) {
                    break;
                }
            }
            String::new()
        }
        ("hits", _) => HITS.lock().unwrap_or_else(|e| e.into_inner()).text(),
        ("chain", _) => {
            chain::command(cmd[5..].trim(), battle_speed())
        }
        ("sim", _) => chain::sim(cmd[3..].trim(), battle_speed()),
        ("taps", _) => chain::turn(cmd[4..].trim(), battle_speed()),
        ("opt", _) => stats::opt::optimize(&host::package_dir(), cmd[3..].trim()),
        ("st", _) => stats::stats(cmd[2..].trim()),
        // Tap / hold at a point, swipe between two.
        ("t", [x, y]) => gesture(finger, (*x, *y), (*x, *y), 60),
        ("t", [x, y, ms]) => gesture(finger, (*x, *y), (*x, *y), dur(*ms)),
        ("s", [x, y, ex, ey, ms]) => gesture(finger, (*x, *y), (*ex, *ey), dur(*ms)),
        ("x", v) if !v.is_empty() && v.len() % 3 == 0 => {
            let mut taps: Vec<(f32, f32, u32)> = v.chunks(3).map(|c| (c[0], c[1], c[2].clamp(0.0, 1800.0) as u32)).collect();
            taps.sort_by_key(|t| t.2);
            timed_taps(finger, &taps).map_or_else(|e| format!("!touch: {e}\n"), |()| String::new())
        }
        // Press what has this label on a page over the game: "press X Y LABEL". When no page has it, it is of the game, at this point.
        ("press", [x, y, ..]) => {
            let label = packed(cmd.splitn(4, ' ').nth(3).unwrap_or(""), false);
            web::press((*x, *y), &label).map_or_else(|| gesture(finger, (*x, *y), (*x, *y), 60), told)
        }
        // Write into a field of a page over the game: "type X Y TEXT".
        ("type", _) => {
            let words: Vec<&str> = cmd.splitn(4, ' ').collect();
            let at = words.get(1).zip(words.get(2)).and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
            at.map_or("!bad command: type X Y TEXT\n".into(), |at| told(web::write(at, words.get(3).unwrap_or(&""))))
        }
        // "change MS SCREEN": until the screen is another one, clocks aside: what a rival does in a duel. The new one.
        ("change", [ms, ..]) => {
            let (t, before) = (Instant::now(), packed(cmd.splitn(3, ' ').nth(2).unwrap_or(""), false));
            let over = || {
                std::thread::sleep(Duration::from_millis(100));
                gone() || t.elapsed().as_millis() as f32 > *ms
            };
            until_changed(&before, over, |settle| with_info(if settle { stable(60, 1000, 0) } else { snapshot(View::Screen) }))
        }
        // "mine MS": until it is our turn in a duel, or the fight is over. The screen of then.
        ("mine", [ms]) => {
            let t = Instant::now();
            while !gone() && (t.elapsed().as_millis() as f32) < *ms && duel::rivals_turn() {
                std::thread::sleep(Duration::from_millis(100));
            }
            with_info(stable(100, 6000, 0))
        }
        #[cfg(windows)]
        ("k", [66.0]) if web::open() => told(web::enter()),
        #[cfg(windows)]
        ("k", [code]) => host::key(*code as u32),
        #[cfg(windows)]
        ("wake", _) => host::wake(),
        #[cfg(windows)]
        ("dir", _) => host::data_dir(),
        #[cfg(windows)]
        ("quit", _) => host::quit(),
        // Copy a game data file out to shared storage (`ffbe pull`, to refresh offline tables).
        #[cfg(not(windows))]
        ("c", _) => match (a.next(), a.next()) {
            (Some(from), Some(to)) if from.starts_with("/data/data/") && to.starts_with("/sdcard/Download/") && !cmd.contains("..") => {
                format!("{:?}\n", std::fs::copy(from, to))
            }
            _ => "!bad copy\n".into(),
        },
        ("m", _) => {
            // The input that comes next is meant for the page below a film.
            if film(&class(scene())) {
                stable(0, 0, 0);
            }
            mark();
            String::new()
        }
        // Wait for the screen to rest, then up to 4 s for the next words of a scene on a map.
        ("scene", _) => {
            stable(500, 3000, 0);
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(4) && !frozen() && silent_scene(&snapshot(View::Screen), map::scripted()) {
                std::thread::sleep(Duration::from_millis(100));
            }
            String::new()
        }
        ("d", n) => {
            let ms = |i: usize| n.get(i).map_or(0, |v| *v as u64);
            let mut s = stable(ms(0), ms(1), ms(2));
            // What has just opened shows nothing yet: a page of the game, too.
            let t = Instant::now();
            while n.is_empty() && (s.lines().count() == 1 && !s.starts_with('!') || web::loads(&s)) && t.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_millis(100));
                s = snapshot(View::Screen);
            }
            let s = with_info(s);
            // The items stay readable when the game hangs, but no tap works any more.
            if frozen() { format!("!frozen\n{s}") } else { s }
        }
        _ => format!("!bad command: {cmd}\n"),
    }
}

/// The port of the agent for the game in this folder. Every folder has its own: a copy of the game,
/// for tests, must not answer for the one that is played.
#[cfg(any(windows, test))]
fn port_of(folder: &str) -> u16 {
    let hash = folder.to_lowercase().bytes().fold(0x811c_9dc5_u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
    47200 + (hash % 1000) as u16
}

/// How a request is answered.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// From the tables only: by a few threads of low priority, so that many of them do not slow the game down.
    /// `ranking` also looks at the places that the game holds, and `ranking ask` sends it a message that is no input.
    Data,
    /// From the tables too, but `play` waits for it in a fight: not behind the others. `held` also reads the units of the
    /// game; it is here for the names, which this thread keeps (`Db::kept`).
    Plan,
    /// By a look at the game: at once, beside anything else.
    Look,
    /// It touches the game or waits for it: one after the other.
    Act,
    /// The agent ends.
    Quit,
}

fn way(line: &str) -> Way {
    let one = |cmd: &str| {
        let words: Vec<&str> = cmd.split_whitespace().collect();
        match words[..] {
            ["q"] => Way::Quit,
            ["i" | "own" | "st" | "opt" | "chain" | "taps" | "sim" | "board" | "grow" | "ranking", ..] => Way::Data,
            ["goals" | "ahead" | "held", ..] => Way::Plan,
            // With a third number `d` waits for the effect of an input.
            ["d", ..] if words.len() > 3 => Way::Act,
            ["v" | "u" | "r" | "a" | "d" | "map" | "tour" | "hits" | "waited" | "dir" | "scene" | "stock" | "bag" | "craft" | "trophies" | "quest" | "change" | "mine", ..] => Way::Look,
            _ => Way::Act,
        }
    };
    let all: Vec<Way> = line.split(';').map(str::trim).filter(|c| !c.is_empty()).map(one).collect();
    [Way::Quit, Way::Act, Way::Plan, Way::Data].into_iter().find(|w| all.contains(w)).unwrap_or(Way::Look)
}

/// How long a request waits for the one that acts now, before it is given up. The CLI waits longer.
const PATIENCE: Duration = Duration::from_secs(20);

/// A request that waits for its turn. Who takes the connection, answers it: the thread that acts, or the one
/// that is tired of waiting.
struct Job { stream: std::sync::Arc<std::sync::Mutex<Option<std::net::TcpStream>>>, line: String }

fn take(stream: &std::sync::Mutex<Option<std::net::TcpStream>>) -> Option<std::net::TcpStream> {
    stream.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// What acts now, and since when.
static ACTS: std::sync::Mutex<Option<(String, Instant)>> = std::sync::Mutex::new(None);

/// One request per connection: ';'-separated commands in, their replies out (on an error:
/// the error, then the current screen). "q" stops the server so that a newer agent can
/// take the port. This thread does all input to the game. `halves`: see `Server`.
fn serve(port: u16, halves: bool) {
    std::panic::set_hook(Box::new(|i| *PANIC.lock().unwrap_or_else(|e| e.into_inner()) = i.to_string()));
    let Ok(l) = TcpListener::bind(("127.0.0.1", port)) else { return };
    serve_on(l, halves, PATIENCE);
}

/// The name tells the agent that replaces this one when all of it has ended.
fn thread<'scope>(threads: &'scope std::thread::Scope<'scope, '_>, f: impl FnOnce() + Send + 'scope) {
    let _ = std::thread::Builder::new().name(host::THREAD.into()).stack_size(8 << 20).spawn_scoped(threads, f);
}

fn serve_on(l: TcpListener, halves: bool, patience: Duration) {
    let server = std::sync::Arc::new(Server { halves, ..Server::default() });
    let (acts, act) = std::sync::mpsc::channel::<Job>();
    let (lookups, lookup) = std::sync::mpsc::channel();
    let (plans, plan) = std::sync::mpsc::channel();
    let (lookup, plan) = (std::sync::Mutex::new(lookup), std::sync::Mutex::new(plan));
    // They all end before this returns, as the code of an old agent is unloaded then.
    std::thread::scope(|threads| {
        for (jobs, slow) in [(&lookup, true), (&lookup, true), (&plan, false)] {
            let server = server.clone();
            thread(threads, move || {
                if slow {
                    host::priority(false);
                }
                loop {
                    let next = jobs.lock().unwrap_or_else(|e| e.into_inner()).recv();
                    let Ok::<(std::net::TcpStream, String), _>((stream, line)) = next else { return };
                    answer(stream, &line, &server, &mut None);
                }
            });
        }
        let ours = server.clone();
        thread(threads, move || {
            for s in l.incoming().flatten() {
                let (acts, server) = (acts.clone(), ours.clone());
                let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
                let mut line = String::new();
                // The CLI sends its request at once; `change` has a whole screen in it.
                if BufReader::new(std::io::Read::take(&s, 1 << 20)).read_line(&mut line).is_err() {
                    continue;
                }
                let line = line.trim().to_string();
                match way(&line) {
                    Way::Quit => {
                        server.ends.store(true, std::sync::atomic::Ordering::Relaxed);
                        let _ = (&s).write_all(b"bye\n");
                        return;
                    }
                    way @ (Way::Data | Way::Plan) => {
                        let _ = if way == Way::Data { &lookups } else { &plans }.send((s, line));
                    }
                    Way::Look => {
                        thread(threads, move || answer(s, &line, &server, &mut None));
                    }
                    Way::Act => {
                        thread(threads, move || wait_for_turn(s, line, &acts, patience));
                    }
                }
            }
        });
        if host::online() {
            let server = server.clone();
            thread(threads, move || ranking::watch(|| !server.ends.load(std::sync::atomic::Ordering::Relaxed)));
        }
        host::priority(true);
        let mut finger = None;
        while let Ok(job) = act.recv() {
            if let Some(stream) = take(&job.stream) {
                *ACTS.lock().unwrap_or_else(|e| e.into_inner()) = Some((job.line.clone(), Instant::now()));
                WAITED.lock().unwrap_or_else(|e| e.into_inner()).1.clear(); // of a request that nobody asked about
                answer(stream, &job.line, &server, &mut finger);
                *ACTS.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
        }
        host::ended();
    });
    // Leave as little behind as possible: a replaced agent stays mapped.
    data::clear();
    *TEXTURES.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *CLASSES.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Hand a request to the thread that acts, and say what holds the game when that takes too long.
fn wait_for_turn(s: std::net::TcpStream, line: String, acts: &std::sync::mpsc::Sender<Job>, patience: Duration) {
    let stream = std::sync::Arc::new(std::sync::Mutex::new(Some(s)));
    let _ = acts.send(Job { stream: stream.clone(), line });
    let start = Instant::now();
    while start.elapsed() < patience {
        if stream.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if let Some(mut s) = take(&stream) {
        let acts = ACTS.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let (what, since) = acts.map_or((String::new(), 0), |(line, since)| (line, since.elapsed().as_secs()));
        let _ = s.write_all(format!("!nothing was done: the game has been busy with '{what}' for {since} s\n").as_bytes());
    }
}

/// The answer to a lookup without the game: only its tables are read.
#[cfg(any(windows, test))]
pub(crate) fn lookup(line: &str) -> String {
    if way(line) != Way::Data {
        return "!no lookup\n".into();
    }
    host::refresh();
    handle(line.trim(), &mut None)
}

/// The answer to a request that only looks at the game.
#[cfg(windows)]
pub(crate) fn look(line: &str) -> String {
    if ![Way::Look, Way::Data, Way::Plan].contains(&way(line)) {
        return "!this touches the game\n".into();
    }
    host::refresh();
    line.split(';').map(|cmd| handle(cmd.trim(), &mut None)).collect()
}

/// Answer one request.
fn answer(s: std::net::TcpStream, line: &str, server: &std::sync::Arc<Server>, finger: &mut Option<host::Finger>) {
    CLIENT.set(s.try_clone().ok().map(|s| (s, server.clone())));
    if gone() {
        return; // while it waited
    }
    if line != "v" {
        host::refresh();
    }
    let mut out = String::new();
    for cmd in line.split(';').map(str::trim).filter(|c| !c.is_empty()) {
        // A panic must never unwind into (or abort) the game process.
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle(cmd, finger)));
        if r.as_ref().is_err_and(|e| e.is::<Gone>()) {
            break;
        }
        let r = r.unwrap_or_else(|_| format!("!agent error: {}\n", PANIC.lock().unwrap_or_else(|e| e.into_inner())));
        // After a failed step, skip the rest; a failed gesture or walk also reports the
        // screen.
        let failed = r.starts_with('!');
        out += &r;
        if failed {
            if cmd.split(' ').next().is_some_and(|c| ["t", "s", "press", "type", "x", "k", "again", "past", "mv", "g", "to", "num", "tour", "visit", "talk", "hear"].contains(&c)) {
                out += &with_info(snapshot(View::Screen));
            }
            break;
        }
    }
    CLIENT.set(None);
    let _ = (&s).write_all(out.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoration_is_not_reported() {
        assert!(["battle_unit_wait", "battle_unit_off", "unit_exp_gauge", "unit_status_up_mini", "battle_icon_buff_attack", "battle_icon_debuff_mind", "commonR_AreaTitle_dungeon-2", "Expedition_TitleSub_Plate"].iter().all(|f| decor(f)));
        assert!(["unit_wait_icon_on", "battle_com_auto_btn", "quest_missionstar_mini"].iter().all(|f| !decor(f)));
        assert!(["land_animation", "area_animation", "mapchip12"].into_iter().all(scenery) && !["quest_animation", "world_map"].into_iter().any(scenery));
    }

    #[test]
    fn each_folder_of_the_game_has_its_own_port() {
        let [game, same, copy, other] = [r"C:\Users\me\Exvius", r"c:\users\me\exvius", r"C:\Users\me\Exvius-test", r"C:\Users\me\ReVision"].map(port_of);
        assert_eq!(game, same);
        assert!(game != copy && game != other && copy != other);
        assert!((47200..48200).contains(&game));
    }

    #[test]
    fn a_long_title_that_slides_keeps_its_place() {
        let clip = [177.0, 260.0, 500.0, 320.0];
        assert_eq!(running([177.0, 269.0, 799.0, 310.0], &clip), [177.0, 269.0, 500.0, 310.0]);
        assert_eq!(running([-240.0, 269.0, 382.0, 310.0], &clip), [177.0, 269.0, 382.0, 310.0]);
        let as_is = [[20.0, 269.0, 200.0, 310.0], [-500.0, 269.0, 122.0, 310.0]];
        assert_eq!(as_is.map(|r| running(r, &clip)), as_is, "short, out of view");
    }

    #[test]
    fn films_of_units_are_told_from_pages() {
        assert!(["31LibraryUnitLimitBurstMovieScene", "31LibraryUnitBraveShiftCutinScene", "33LibraryUnitOverDriveDotCutinScene", "35LibraryUnitOverDriveMovieCutinScene"].iter().all(|s| film(s)));
        assert!(["16LibraryUnitScene", "22LibraryUnitDetailScene", "17LibraryMovieScene", "19GachaPayDetailScene"].iter().all(|s| !film(s)));
    }

    #[test]
    fn no_unit_waits_while_another_one_acts() {
        assert_eq!([[2, 2, 2], [2, 11, 2], [5, 2, 7], [44, 2, 44], [17, 17, 17]].map(|s| waiting(&s)), [3, 2, 0, 0, 0]);
    }

    /// Send a request to an agent; its answer and the time that took.
    fn ask(port: u16, request: &str) -> (String, Duration) {
        let t = Instant::now();
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(format!("{request}\n").as_bytes()).unwrap();
        let mut reply = String::new();
        let _ = std::io::Read::read_to_string(&mut s, &mut reply);
        (reply, t.elapsed())
    }

    #[test]
    fn a_screen_is_unchanged_but_for_what_is_told_beside_it() {
        let screen = |rows: &str, info: &str| format!("MapScene 900 1600\n0 9 9 menu\n{rows}{info}");
        assert!(unchanged(&screen("", "map you 4,5; npc 9,9\n"), &screen("", "map you 4,6; npc 9,9\n")));
        assert!(!unchanged(&screen("1 9 90 npc 4,23\n", ""), &screen("", "")));
        assert!(unchanged("HomeScene 9 9\n0 9 9 remaining 57:41 9/10 arena\n", "HomeScene 9 9\n0 9 9 remaining 57:42 9/10 arena\n"), "a clock of the game");
        let packed = packed("a;b\nc\n", true);
        assert_eq!((packed.contains([';', '\n']), super::packed(&packed, false)), (false, "a;b\nc\n".into()));
    }

    #[test]
    fn a_page_that_loads_anew_is_no_change() {
        let (pick, ban) = ("Page/duel 9 9\n0 9 9 ·Pick 0:30\n", "Page/duel 9 9\n0 9 9 ·Ban 0:30\n");
        let wait = |looks: &[&str], most: usize| {
            let (mut looks, mut rounds) = (looks.iter(), 0);
            until_changed(pick, || { rounds += 1; rounds > most }, |_| looks.next().unwrap().to_string())
        };
        assert_eq!(wait(&[pick, "!the page does not answer\n", "Page/duel 9 9\n", ban, ban], 9), ban);
        assert_eq!(wait(&[ban, pick, ban, ban], 9), ban, "only for a moment");
        assert_eq!(wait(&[pick, pick, pick], 1), pick, "the time is over");
    }

    #[test]
    fn requests_that_only_read_run_beside_one_that_acts() {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let agent = std::thread::spawn(move || serve_on(l, false, Duration::from_millis(1500)));
        // `talk` waits for a game that takes no input here, for 240 s.
        let mut talk = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        talk.write_all(b"talk\n").unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let quick = |request: &str| {
            let (reply, time) = ask(port, request);
            assert!(time < Duration::from_secs(2), "{request}: {time:?}");
            reply
        };
        assert_eq!(quick("v"), VERSION);
        assert!(quick("i rain").starts_with("!no game tables"));
        assert_eq!(quick("hits"), "no hits in battle by the last x\n");
        // As long as one with a whole screen in it.
        assert_eq!(quick(&"v;".repeat(20_000)), VERSION.repeat(20_000));
        // Another one that acts waits, and gets its turn when the client of the first goes away.
        let next = move || std::thread::spawn(move || ask(port, "mv u1"));
        let waits = next();
        std::thread::sleep(Duration::from_millis(300));
        assert!(!waits.is_finished());
        drop(talk);
        assert!(waits.join().unwrap().0.starts_with("!no map to walk on is open"));
        // It gives up when that takes too long, and the end of the agent breaks off what still runs.
        let talk = std::thread::spawn(move || ask(port, "talk"));
        std::thread::sleep(Duration::from_millis(100));
        assert!(quick("mv u1").starts_with("!nothing was done: the game has been busy with 'talk' for "));
        assert_eq!(quick("q"), "bye\n");
        agent.join().unwrap();
        assert_eq!(talk.join().unwrap().0, "");
    }

    #[test]
    fn a_lookup_needs_no_game_and_nothing_else_goes_that_way() {
        assert!(lookup("i rain\n").starts_with("!no game tables"));
        assert!(lookup("ranking").starts_with("!only FFBE ReVision"));
        assert_eq!(["t 1 2", "i rain;t 1 2", "g 3 4", "q"].map(lookup), ["!no lookup\n"; 4]);
    }

    #[test]
    fn a_request_whose_client_is_gone_does_nothing() {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let mark = || MARK.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let send = |stays: bool| {
            *MARK.lock().unwrap_or_else(|e| e.into_inner()) = "before".into();
            let client = std::net::TcpStream::connect(l.local_addr().unwrap()).unwrap();
            let (served, _) = l.accept().unwrap();
            let client = Some(client).filter(|_| stays);
            answer(served, "m", &Default::default(), &mut None);
            drop(client);
            mark()
        };
        assert_eq!(send(false), "before");
        assert_ne!(send(true), "before", "it takes the mark of the screen");
    }

    #[test]
    fn a_request_is_known_by_what_it_does() {
        assert_eq!(["i rain", "chain a / b", "v;d", "d 300 5000", "tour plan", "scene;d 100 2000", "m;t 1 2;d 250 6000 1500", "x 1 2 0", "talk;d 100 2000", "d 250 6000 1500", "v;i rain", "q", "to gacha", "ahead;i quest x", "ahead;chain a / b", "goals x", "taps a", "ahead;taps a", "held", "waited", "mine 120000"].map(way), [
            Way::Data, Way::Data, Way::Look, Way::Look, Way::Look, Way::Look, Way::Act, Way::Act, Way::Act, Way::Act, Way::Data, Way::Quit, Way::Act, Way::Plan, Way::Plan, Way::Plan, Way::Data, Way::Plan, Way::Plan, Way::Look, Way::Look]);
    }

    #[test]
    fn nothing_is_touched_for_a_walk_without_a_map() {
        for walk in ["g 25 13", "mv u3 r5"] {
            assert_eq!(handle(walk, &mut None), "!no map to walk on is open: close this page first\n", "{walk}");
        }
    }

    #[test]
    fn a_scene_on_a_map_is_silent_between_its_words() {
        let map = "MapScene 900 1600\n0 98 1510 menu\n";
        assert!(silent_scene(map, true) && !silent_scene(map, false));
        assert!(!silent_scene(&format!("{map}1 450 1200 »Do you wish to proceed?\n"), true));
        assert!(!silent_scene("ShopScene 900 1600\n0 90 270 return\n", true), "a shop that a scene opened waits for the player");
    }

    #[test]
    fn foes_are_tapped_where_no_other_foe_lies() {
        // A boss between two soldiers: the middle of the lower one lies on the boss.
        let rects = [[10.0, 347.0, 329.0, 710.0], [323.0, 278.0, 476.0, 559.0], [233.0, 553.0, 386.0, 835.0]];
        assert_eq!(uncovered(0, &rects), [10.0, 347.0, 233.0, 710.0]);
        assert_eq!(uncovered(1, &rects), [329.0, 278.0, 476.0, 553.0]);
        assert_eq!(uncovered(2, &rects), [233.0, 710.0, 386.0, 835.0]);
        // In front of a boss that covers it: the boss still has a free side.
        let rects = [[0.0, 300.0, 400.0, 700.0], [100.0, 400.0, 180.0, 500.0]];
        assert_eq!(uncovered(1, &rects), rects[1]);
        assert_eq!(uncovered(0, &rects), [180.0, 300.0, 400.0, 700.0]);
    }

    #[test]
    fn battle_lists_foes_as_items_and_marks_the_target() {
        let el = |k, r, s: &str, node| El { k, r, s: s.into(), node };
        let foes = || vec![([100.0, 200.0, 200.0, 300.0], "Ochu 340/850".into(), " sleep 2t".into()), ([300.0, 200.0, 400.0, 300.0], "Hornet 9/9".into(), String::new())];
        let mut els = vec![
            el(Kind::Touch, [100.0, 200.0, 200.0, 300.0], "", 1),
            el(Kind::Anon, [100.0, 200.0, 200.0, 300.0], "[unit_effect]", 2),
            el(Kind::Text, [120.0, 220.0, 150.0, 240.0], "71", 7),
            el(Kind::Text, [80.0, 660.0, 180.0, 690.0], "Ochu", 3),
            el(Kind::Text, [280.0, 710.0, 310.0, 730.0], "40%", 4),
            el(Kind::Touch, [0.0, 780.0, 450.0, 940.0], "", 5),
            el(Kind::Text, [60.0, 800.0, 200.0, 830.0], "Hornet", 6),
            el(Kind::Text, [300.0, 800.0, 400.0, 830.0], "LB5%", 8),
            el(Kind::Text, [380.0, 850.0, 420.0, 880.0], "20", 9),
            el(Kind::Text, [500.0, 600.0, 520.0, 620.0], "5", 10),
            el(Kind::Img, [700.0, 45.0, 795.0, 80.0], "turn", 11),
            el(Kind::Text, [825.0, 44.0, 853.0, 78.0], "2", 12),
            el(Kind::Touch, [0.0, 150.0, 450.0, 830.0], "", 13), // the field, which reaches over a panel
        ];
        battle(&mut els, foes(), true, 450.0);
        assert_eq!(format("15WaveBattleScene", 900.0, 1600.0, els, false), "WaveBattleScene 900 1600\n0 776 62 turn 2\n1 150 250 Ochu 340/850 sleep 2t +target\n2 350 250 Hornet 9/9\n3 225 860 Hornet LB5% 20\n");

        let mut item = vec![
            el(Kind::Text, [619.0, 216.0, 642.0, 241.0], "5", 1), // turns of a buff on the field
            el(Kind::Text, [280.0, 710.0, 310.0, 730.0], "40%", 8),
            el(Kind::Cap, [724.0, 722.0, 850.0, 759.0], "mp", 9),
            el(Kind::Pic, [500.0, 1276.0, 663.0, 1389.0], "speed", 10),
            el(Kind::Touch, [0.0, 1103.0, 450.0, 1266.0], "", 2),
            el(Kind::Text, [60.0, 1140.0, 200.0, 1170.0], "Lan", 3),
            el(Kind::Text, [300.0, 1140.0, 400.0, 1170.0], "LB5%", 4),
            el(Kind::Text, [340.0, 1220.0, 400.0, 1245.0], "1680", 5),
            el(Kind::Touch, [470.0, 1265.0, 895.0, 1429.0], "", 11), // beside the button, and lower
            el(Kind::Text, [500.0, 1300.0, 600.0, 1330.0], "LB7%", 12),
            el(Kind::Off, [220.0, 1271.0, 460.0, 1394.0], "", 6),
            el(Kind::Pic, [220.0, 1203.0, 460.0, 1414.0], "list_return", 7),
            el(Kind::Touch, [220.0, 1203.0, 460.0, 1414.0], "", 7),
        ];
        battle(&mut item, foes(), false, 450.0);
        assert_eq!(format("22BattleItemTargetSelectScene", 900.0, 1600.0, item, false), "BattleItemTargetSelectScene 900 1600\n0 225 1184 Lan LB5% 1680\n1 340 1340 list_return\n2 682 1347 LB7%\n");

        // A question over the battle keeps its text.
        let mut ask = vec![el(Kind::Text, [100.0, 700.0, 500.0, 730.0], "Give up this quest?", 1), el(Kind::Img, [200.0, 800.0, 400.0, 900.0], "button_middle", 2), el(Kind::Touch, [200.0, 800.0, 400.0, 900.0], "", 3), el(Kind::Text, [270.0, 835.0, 330.0, 865.0], "Yes", 4)];
        battle(&mut ask, foes(), false, 450.0);
        assert_eq!(format("18BattleGiveupScene", 900.0, 1600.0, ask, false), "BattleGiveupScene 900 1600\n0 300 715 Give up this quest?\n1 300 850 Yes\n");

        // A window drawn over the field hides the foes under it.
        let mut boxed = vec![el(Kind::Anon, [100.0, 200.0, 200.0, 300.0], "[monster_anime_1]", 1), el(Kind::Cover, [0.0, 0.0, 280.0, 900.0], "", 2)];
        battle(&mut boxed, foes(), true, 450.0);
        assert_eq!(format("15WaveBattleScene", 900.0, 1600.0, boxed, false), "WaveBattleScene 900 1600\n0 350 250 Hornet 9/9\n");

        // To choose a unit for a skill, the state of the target stands over the fighters.
        let mut choose = vec![
            el(Kind::Touch, [1064.0, 393.0, 1162.0, 528.0], "", 1),
            el(Kind::Touch, [16.0, 688.0, 461.0, 845.0], "", 2),
            el(Kind::Text, [300.0, 750.0, 400.0, 780.0], "LB5%", 3),
            el(Kind::Text, [996.0, 136.0, 1243.0, 161.0], "Monster Elemental Resistance", 4),
        ];
        for (y, name, value) in [(384.0, "Wind Resistance", "-80%"), (429.0, "Earth Resistance", "-130%")] {
            choose.extend([el(Kind::Text, [966.0, y, 1102.0, y + 25.0], name, 5), el(Kind::Text, [1168.0, y, 1252.0, y + 23.0], value, 6)]);
        }
        battle(&mut choose, foes(), false, 1296.0);
        assert_eq!(format("28BattleMagicTargetSelectScene", 1800.0, 1013.0, choose, false), "BattleMagicTargetSelectScene 1800 1013\n0 1109 396 res Wind -80%\n1 1109 441 res Earth -130%\n2 238 766 LB5%\n");

        let mut menu = vec![
            el(Kind::Touch, [50.0, 240.0, 330.0, 420.0], "", 11),
            el(Kind::Text, [80.0, 660.0, 180.0, 690.0], "Ochu", 1),
            el(Kind::Text, [280.0, 710.0, 310.0, 730.0], "40%", 8),
            el(Kind::Text, [765.0, 269.0, 789.0, 294.0], "4", 13), // turns of a buff on the field
            el(Kind::Text, [146.0, 57.0, 250.0, 88.0], "Ochu", 2),
            el(Kind::Text, [76.0, 136.0, 319.0, 161.0], "Monster Elemental Resistance", 15),
            el(Kind::Text, [510.0, 58.0, 597.0, 89.0], "Ochu", 7),
            el(Kind::Text, [68.0, 200.0, 182.0, 228.0], "Fire Resistance", 3),
            el(Kind::Text, [290.0, 200.0, 320.0, 228.0], "0%", 4),
            el(Kind::Text, [68.0, 250.0, 182.0, 278.0], "Ice Resistance", 5),
            el(Kind::Text, [290.0, 250.0, 320.0, 278.0], "-50%", 6),
            el(Kind::Text, [437.0, 402.0, 524.0, 426.0], "Boosts ATK.", 25),
            el(Kind::Text, [600.0, 400.0, 640.0, 428.0], "250%", 9),
            el(Kind::Off, [0.0, 900.0, 165.0, 1000.0], "", 14),
            el(Kind::Touch, [2.0, 900.0, 452.0, 1063.0], "", 24), // a unit's panel behind the list
            el(Kind::Pic, [500.0, 1276.0, 663.0, 1389.0], "speed", 18),
            el(Kind::Touch, [500.0, 1276.0, 663.0, 1389.0], "", 18),
            el(Kind::Cap, [724.0, 722.0, 850.0, 759.0], "mp", 16),
            el(Kind::Text, [783.0, 718.0, 853.0, 743.0], "240", 17),
            el(Kind::Img, [8.0, 860.0, 438.0, 1012.0], "button_ability_rank2", 20),
            el(Kind::Text, [80.0, 900.0, 180.0, 930.0], "Crush Resistance", 12),
            el(Kind::Text, [80.0, 940.0, 380.0, 965.0], "LB, abilities, and magic for ...", 21),
            el(Kind::Cap, [32.0, 980.0, 74.0, 1006.0], "mp", 22),
            el(Kind::Text, [80.0, 982.0, 110.0, 1004.0], "40", 23),
            el(Kind::Pic, [663.0, 1316.0, 900.0, 1526.0], "list_return", 19),
            el(Kind::Touch, [663.0, 1316.0, 900.0, 1526.0], "", 19),
        ];
        battle(&mut menu, foes(), false, 450.0);
        assert_eq!(format("1BattleAbilityMenuScene", 900.0, 1600.0, menu, false), "BattleAbilityMenuScene 900 1600\n0 198 72 Ochu 340/850 sleep 2t\n1 553 73 Ochu\n2 194 264 res Ice -50%\n3 480 414 Boosts ATK. 250%\n4 788 738 mp 240\n5 206 953 Crush Resistance LB, abilities, and magic for ... mp 40\n6 781 1421 list_return\n");
    }

    #[test]
    fn a_skill_under_the_return_button_is_tapped_beside_it() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let tap = |top: f32| {
            let els = vec![
                el(Kind::Img, [444.0, top, 874.0, top + 152.0], "button_item1"),
                el(Kind::Text, [587.0, top + 20.0, 634.0, top + 45.0], "Enfira"),
                el(Kind::Text, [587.0, top + 55.0, 814.0, top + 80.0], "Add fire element"),
                el(Kind::Pic, [663.0, 1363.0, 914.0, 1574.0], "list_return"),
            ];
            format("22BattleAbilityMenuScene", 900.0, 1600.0, els, false).lines().find_map(|l| l.strip_suffix(" Enfira Add fire element")).map(String::from)
        };
        assert_eq!([1246.0, 1317.0, 1360.0].map(tap), ["0 700 1296", "0 700 1353", "0 653 1410"].map(|t| Some(t.to_string())), "clear of it, above it, left of it");
    }

    #[test]
    fn header_bar_shows_on_home_only_and_a_button_keeps_its_own_face() {
        let els = || {
            let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
            vec![
                el(Kind::Touch, [5.0, 400.0, 895.0, 640.0], ""),
                el(Kind::Cover, [5.0, 400.0, 895.0, 640.0], ""),
                el(Kind::Text, [100.0, 420.0, 300.0, 450.0], "Latius"),
                el(Kind::Cap, [500.0, 420.0, 530.0, 450.0], "★"),
                el(Kind::Cap, [530.0, 420.0, 560.0, 450.0], "☆"),
                el(Kind::Text, [100.0, 500.0, 200.0, 530.0], "level 2"),
                el(Kind::Bar, [47.0, 26.0, 824.0, 93.0], ""),
                el(Kind::Text, [136.0, 30.0, 194.0, 61.0], "RANK 5"),
            ]
        };
        assert_eq!(format("1DungeonScene", 900.0, 1600.0, els(), false), "DungeonScene 900 1600\n0 450 520 Latius ★1/2 level 2\n");
        assert!(format("1HomeScene", 900.0, 1600.0, els(), false).contains("RANK 5"));
    }

    #[test]
    fn a_visit_of_a_map_goes_on_in_its_menus_and_fights() {
        let used = || map::USED.lock().unwrap().len();
        map::USED.lock().unwrap().push((7, (1, 0)));
        for s in ["MapMenuScene 9 9\n", "UnitDetailScene 9 9\n", "EncountBattleScene 9 9\n"] {
            with_info(s.into());
        }
        assert_eq!(used(), 1);
        with_info("DungeonScene 9 9\n".into());
        assert_eq!(used(), 0);
    }

    #[test]
    fn a_floating_button_does_not_change_the_screen() {
        let s = |y: i32, t: &str| format!("GachaConfirmScene 900 1552\n0 89 240 return\n1 379 {y} {t}\n");
        assert!(still(&s(884, "free 1"), &s(892, "free 1")));
        assert!(!still(&s(884, "free 1"), &s(920, "free 1")));
        assert!(!still(&s(884, "3 left"), &s(884, "2 left")));
        assert!(!still(&s(884, "free 1"), ""));
        let skill = |x: i32, t: &str| format!("UnitTopScene 900 1552\n0 {x} 342 {t}\n");
        assert!(still(&skill(169, "Boost ATK and MAG by 2000% for units"), &skill(90, "Boost ATK and MAG by 2000% for units")));
        assert!(!still(&skill(169, "Rain"), &skill(90, "Rain")));
        assert!(still(&skill(623, "coin 627 dia 3,170"), &skill(568, "coin 627 dia")));
    }

    #[test]
    fn a_span_ends_with_time_and_frames_or_late() {
        let ago = |ms| Span(Instant::now() - Duration::from_millis(ms), 0); // no game, so no frame is drawn
        let ms = Duration::from_millis;
        assert!(!ago(100).over(ms(200), 0), "too early");
        assert!(ago(300).over(ms(200), 0));
        assert!(!ago(300).over(ms(200), 4), "too few frames");
        assert!(ago(3100).over(ms(200), 4), "the game is paused");
    }

    #[test]
    fn the_result_of_a_fight_on_a_map_waits_for_the_player() {
        assert!(my_move("EncountBattleScene 900 1600\n0 450 200 battle_result\n1 450 500 Potion x 1\n"));
        assert!(!my_move("EncountBattleScene 900 1600\n0 700 1540 menu\n"), "nobody has a command");
    }

    #[test]
    fn a_screen_of_pictures_is_loading() {
        assert!(loading("LoginScene 900 1600\n", 0) && loading("LoginScene 900 1600\n0 450 775 [common_animation]\n", 0));
        assert!(!loading("PictureTutoScene 900 1600\n0 855 261 [tuto_close_btn]\n1 32 775 arrow_large_l\n", 0));
        assert!(loading("SupportSelectScene 900 1600\n0 89 56 return\n", 0) && !loading("SupportSelectScene 900 1600\n0 89 56 friend Lan 200\n", 0));
        assert!(!loading("SupportSelectScene 900 1600\n0 89 56 Yatos 19 hp 1117 mp 46 atk 42 def 41 mag 37 spr 37\n", 0), "companions who are no friends");
        assert!(!loading("SupportSelectScene 1800 1013\n0 119 56 return\n1 900 700 Depart without companion\n", 0));
        assert!(loading("WaveBattleScene 900 1600\n0 9 900 Rain LB5% 9/9 20 cmd=attack\n1 9 990 Lan LB5% 9/9 20\n", 2));
        assert!(!loading("WaveBattleScene 900 1600\n0 9 900 Rain LB5% 9/9 20\n1 9 990 Lan LB5% 9/9 20 cmd=attack\n", 1));
    }

    #[test]
    fn a_fight_needs_no_long_rest() {
        let (field, unit) = ("WaveBattleScene 900 1600\n", "UnitTopScene 900 1600\n");
        let menu = |picks: &str| format!("BattleAbilityMenuScene 900 1600\n0 450 300 Fira mp 9 black 3{picks}\n");
        assert_eq!(rest(250, field, &menu("")), (100, 6));
        assert_eq!(rest(250, &menu(""), field), (60, 6), "it has just opened");
        assert_eq!(rest(250, &menu(" +selected"), &menu("")), (500, 6), "it closes by itself after a choice");
        assert_eq!(rest(250, &menu(" +pick1"), &menu("")), (500, 6), "that may be the last one");
        let target = "BattleMagicTargetSelectScene 900 1600\n";
        assert_eq!([rest(250, target, &menu("")), rest(250, &menu(" +pick1"), target)], [(60, 6), (500, 6)]);
        assert_eq!(rest(200, &menu(""), &menu("")), (60, 6), "only scrolled");
        assert_eq!([rest(250, unit, unit), rest(250, unit, field), rest(0, unit, "")], [(250, 4), (500, 4), (0, 4)]);
        assert_eq!(rest(250, "GachaTopScene 900 1600\n0 9 9 return\n", unit), (1500, 4), "its banners still come");
        assert_eq!(rest(250, "GachaTopScene 900 1600\n0 9 9 9200009 Weekly\n", ""), (250, 4));
    }

    #[test]
    fn units_that_cannot_act_are_not_waited_for() {
        let row = |ailment: &str, end: &str| format!("8 450 970 Kefka LB0% 642/2131{ailment} 169{end}\n");
        let others = "7 150 970 Edgar LB0% 1547/1547 70 cmd=attack\n9 750 970 Xiao LB0% 3259/3578 paralysis 10t 136\n10 150 1130 Terra LB0% 2040/2240 115 cmd=magic\n11 450 1130 Edgar LB0% 1996/1996 90 cmd=attack\n";
        let screen = |ailment, end| format!("RbBattleScene 900 1600\n{others}{}", row(ailment, end));
        assert!(commands_due(&screen(" paralysis 10t", ""), 5));
        for ailment in [" sleep 2t", " petrify", " blind 3t stop 1t", " confusion 1t", " charm 1t", " berserk 1t"] {
            assert!(commands_due(&screen(ailment, ""), 5), "{ailment}");
        }
        assert!(!commands_due(&screen(" poison 2t", ""), 5) && !commands_due(&screen("", ""), 5), "its command still comes");
        assert!(commands_due(&screen(" poison 2t", " cmd=attack"), 5));
        let acted = screen(" paralysis 10t", "").replace(" cmd=attack", "").replace(" cmd=magic", "");
        assert!(!commands_due(&acted, 2), "all others have acted: now the foes do");
    }

    #[test]
    fn arena_results_wait_for_the_ranking_button_but_let_the_player_skip_the_animation() {
        assert!(!loading("RbResultScene 900 1600\n0 450 305 [rankingbattlebg_animation]\n", 0));
        assert!(loading("RbResultRankingScene 900 1600\n0 450 1400 ~ok\n", 0));
        assert!(!loading("RbResultRankingScene 900 1600\n0 450 1400 ok\n", 0));
    }

    #[test]
    fn a_texture_without_a_path_is_known_by_its_frame() {
        assert_eq!(atlas([644.0, 578.0, 100.0, 100.0]), Some("image/ui/footer/footer.png"));
        assert_eq!(atlas([60.0, 0.0, 60.0, 75.0]), None, "digits of two fonts");
        assert_eq!(atlas([1.0, 2.0, 3.0, 4.0]), None);
        let tiles = ["homeBanner_01_blank", "homeBanner_02", "homeBanner_03_blank", "duel-home-en", "home_bg_blurgradation"];
        assert_eq!(tiles.map(|f| route::old_tile(f, false)), [Some("arena".into()), Some("world".into()), Some("vortex".into()), Some("duel".into()), None]);
        assert_eq!(tiles.map(|f| route::old_tile(f, true)), [Some("arena (locked)".into()), Some("world".into()), Some("vortex (locked)".into()), Some("duel".into()), None]);
    }

    #[test]
    fn frame_names_become_short_labels() {
        assert_eq!(classify("middlebutton_label_close").1, "close");
        assert_eq!(classify("footer_btn_home_off").1, "home");
        assert_eq!(classify("sq_label_quest2").1, "quest");
        assert_eq!(["cre_label_magic_black_2", "cre_label_armor_1"].map(|n| classify(n).1), ["magic_black +selected", "armor"]);
        assert_eq!(["spd_tab_event2", "spd_tab_enemy1", "gacha_tab_pay_1", "gacha_tab_free_2", "unit_tab_UOC_units_1", "unit_tab_UOC_unitprism_2"].map(|n| classify(n).1), ["event +selected", "enemy", "pay +selected", "free", "UOC_units +selected", "UOC_unitprism"]);
        assert_eq!(classify("battle_com_auto_btn").1, "auto");
        assert_eq!(classify("event_skipbutton").1, "skip");
        assert_eq!(["unit_btn9_text_all_1", "unit_btn9_text_buttlesupport_1", "unit_btn9_text_statussupport_2", "unit_btn9_text_magic_2"].map(|n| classify(n).1), ["all", "battle support", "status support +selected", "magic +selected"]);
        assert_eq!(["sort_label_handr_s1", "sort_label_attack2_s2", "sort_label_ability1_s1", "sort_btn_att1_1", "sort_btn_att9_2", "sort_btn_badst1_1", "sort_btn_badst12_1", "sort_btn_msword_2", "sort_label_no_l1"].map(|n| classify(n).1), ["handr", "atk +selected", "ability1", "fire", "no element +selected", "poison", "stop", "msword +selected", "number"]);
        assert_eq!((classify("unit_status_label_attack").1, classify("fellow_status_label_mind").1), ("atk".into(), "spr".into()));
        assert_eq!(classify("battle_com_mini_defense").1, "cmd=defense");
        assert_eq!(classify("advent_icon1_1").1, SCORN);
        assert_eq!(classify("advent_icon_lock").1, "Scorn trials (locked)");
        assert!(!classify("battle_com_mini_baloon_jump").1.starts_with("cmd="));
        assert!(classify("footer_btn_bg").0 == Kind::Img);
        assert_eq!(classify("commonR_btnDiamondL_back-off").1, "back");
        assert_eq!(classify("unit_equip_category_rhand").1, "rhand");
        assert_eq!(["quest_missionstar_mini", "quest_missionstar_silver_mini", "quest_missionstar_mini_frame"].map(|n| classify(n).1), ["★", "★", "☆"]);
        assert_eq!(["quest_stamina", "text_mp"].map(|n| classify(n).1), ["energy", "mp"]);
    }

    #[test]
    fn panel_state_words() {
        assert_eq!(state("quest_missionplate_clear"), " +clear");
        assert_eq!(state("quest_missionplate"), "");
        assert_eq!(state("button_limit1"), " +LB");
        assert_eq!(state("button_middle_long_on"), " +selected");
        assert_eq!(state("button_middle_long"), "");
        assert_eq!(classify("middlebutton_label_off").1, "OFF");
        assert_eq!(classify("unavailable_ability").1, "(unavailable)");
        assert_eq!(classify("mb_unavailable").1, "(unavailable)");
    }

    #[test]
    fn skills_of_a_turn_show_their_order_and_what_cannot_be_chosen() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let (left, right) = ([8.0, 775.0, 438.0, 927.0], [444.0, 775.0, 874.0, 927.0]);
        let els = vec![
            el(Kind::Img, left, "button_limit"),
            el(Kind::Img, right, "button_item"),
            el(Kind::Text, [151.0, 795.0, 285.0, 820.0], "Omnibus Omega"),
            el(Kind::Text, [587.0, 795.0, 700.0, 820.0], "Graviton Gun"),
            el(Kind::Text, [518.0, 893.0, 539.0, 915.0], "5"),
            // The black copy lies over the cell of the limit burst.
            el(Kind::Img, left, "button_limit1_dim"),
            // Two badges side by side: taken as the first and the second skill. The second lies over the cost.
            el(Kind::Img, [450.0, 885.0, 495.0, 935.0], "badge"),
            el(Kind::Img, [495.0, 885.0, 562.0, 935.0], "badge"),
            el(Kind::Text, [462.0, 893.0, 483.0, 918.0], "1"),
            el(Kind::Text, [517.0, 893.0, 538.0, 918.0], "2"),
        ];
        let out = format("17BattleAbilityMenu", 900.0, 1600.0, els, false);
        assert_eq!(out, "BattleAbilityMenu 900 1600\n0 218 807 ~Omnibus Omega +LB\n1 581 856 Graviton Gun +pick1 +pick2 5\n");
    }

    #[test]
    fn options_say_whether_they_are_on() {
        assert_eq!(["common_radiobutton_on", "checkbox_on_yell", "checkbox_off"].map(|n| classify(n).1), ["(on)", "(on)", "(off)"]);
        assert_eq!(classify("commonR_btnS_bg-inactive-off").1, UNCHOSEN);
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let (off, on) = ([158.0, 352.0, 459.0, 492.0], [447.0, 352.0, 748.0, 492.0]);
        let (first, second) = ([104.0, 688.0, 149.0, 733.0], [104.0, 748.0, 149.0, 793.0]);
        let els = vec![
            el(Kind::Touch, off, ""),
            el(Kind::Img, off, "bg_blue"),
            el(Kind::Text, [284.0, 399.0, 333.0, 437.0], "OFF"),
            el(Kind::Img, on, UNCHOSEN),
            el(Kind::Touch, on, ""),
            el(Kind::Text, [578.0, 399.0, 616.0, 437.0], "ON"),
            el(Kind::Cap, first, "(off)"),
            el(Kind::Touch, [104.0, 688.0, 338.0, 733.0], ""),
            el(Kind::Cap, second, "(off)"),
            el(Kind::Touch, [104.0, 748.0, 319.0, 793.0], ""),
            el(Kind::Cap, first, "(on)"),
            el(Kind::Text, [156.0, 696.0, 338.0, 725.0], "on Repeat"),
            el(Kind::Text, [156.0, 756.0, 319.0, 786.0], "on Auto"),
        ];
        let out = format("20MissionRepeatSetting", 900.0, 1600.0, els, false);
        assert_eq!(out, "MissionRepeatSetting 900 1600\n0 308 422 OFF\n1 597 422 ON +unselected\n2 221 710 (on) on Repeat\n3 211 770 (off) on Auto\n");
    }

    #[test]
    fn a_volume_slider_says_how_far_it_is() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let mut els = vec![
            el(Kind::Touch, [32.0, 988.0, 745.0, 1081.0], ""),
            el(Kind::Text, [120.0, 963.0, 241.0, 993.0], "BGM Volume"),
            el(Kind::Img, [92.0, 1025.0, 109.0, 1044.0], "num_slider_gauge"),
            el(Kind::Img, [98.0, 1015.0, 745.0, 1060.0], "num_slider_frame"),
            el(Kind::Img, [109.0, 1150.0, 654.0, 1169.0], "num_slider_gauge"),
            el(Kind::Img, [98.0, 1140.0, 745.0, 1185.0], "num_slider_frame"),
            el(Kind::Img, [46.0, 964.0, 156.0, 1105.0], "num_slider_handle"),
            el(Kind::Img, [591.0, 1089.0, 700.0, 1230.0], "num_slider_handle"),
            el(Kind::Touch, [32.0, 1113.0, 745.0, 1206.0], ""),
            el(Kind::Text, [120.0, 1093.0, 234.0, 1122.0], "SFX Volume"),
        ];
        show_sliders(&mut els);
        assert_eq!(format("16MenuSettingScene", 900.0, 1600.0, els, false), "MenuSettingScene 900 1600\n0 180 978 BGM Volume\n1 388 1034 slider 0%\n2 177 1107 SFX Volume\n3 388 1159 slider 87%\n");

        let part = |r, s| el(Kind::Img, r, s);
        let mut counted = vec![part([91.0, 1042.0, 142.0, 1130.0], "arrow_large_l"), part([150.0, 1070.0, 740.0, 1100.0], "num_slider_frame"), part([130.0, 1031.0, 218.0, 1144.0], "num_slider_handle")];
        show_sliders(&mut counted);
        assert_eq!(counted[2].s, "num_slider_handle", "one with arrows shows its number");
    }

    #[test]
    fn the_screens_of_an_esper_say_what_suits_it_and_name_the_board() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let labels = |mut els: Vec<El>| {
            espers(&mut els, false);
            els.into_iter().map(|e| e.s).collect::<Vec<_>>()
        };
        // The stones as `count_things` leaves them: at the side with their number, in the middle with the name below.
        assert_eq!(labels(vec![
            el(Kind::Img, [573.0, 261.0, 900.0, 340.0], "summon_cp"),
            el(Kind::Text, [815.0, 279.0, 869.0, 313.0], "32"),
            el(Kind::Text, [217.0, 1185.0, 302.0, 1219.0], "19/"),
            el(Kind::Text, [307.0, 1199.0, 340.0, 1219.0], "30"),
            el(Kind::Cap, [371.0, 1331.0, 528.0, 1489.0], "Red Esper Ore X0"),
            el(Kind::Cap, [586.0, 1355.0, 696.0, 1465.0], "Blue Magicite X2"),
            el(Kind::Cap, [701.0, 1355.0, 811.0, 1465.0], "Red Magicite X0"),
            el(Kind::Text, [404.0, 1468.0, 495.0, 1486.0], "Red Esper Ore"),
            el(Kind::Img, [365.0, 1313.0, 534.0, 1349.0], "summon_favorite_sp"),
            el(Kind::Text, [450.0, 1321.0, 509.0, 1341.0], "+1.5"),
            el(Kind::Img, [697.0, 1342.0, 815.0, 1368.0], "summon_favorite"),
            el(Kind::Text, [756.0, 1349.0, 797.0, 1363.0], "+1.5"),
        ]), ["summon_cp", "32 CP", "19/30", "Red Esper Ore X0", "Blue Magicite X2", "Red Magicite X0 EXP x1.5", "Red Esper Ore X0 CP x1.5"]);
        assert_eq!(labels(vec![
            el(Kind::Pic, [489.0, 797.0, 590.0, 898.0], "sumboard_arrow_r"),
            el(Kind::Img, [392.0, 790.0, 507.0, 905.0], "summon_frame"),
            el(Kind::Img, [250.0, 577.0, 475.0, 802.0], "sumboard_gridbg_attack_learned"),
            el(Kind::Img, [430.0, 577.0, 655.0, 802.0], "sumboard_gridbg_deffence"),
            el(Kind::Img, [331.0, 1050.0, 556.0, 1275.0], "sumboard_gridbg_magic"),
            el(Kind::Text, [330.0, 654.0, 395.0, 675.0], "ATK+30"),
            el(Kind::Text, [511.0, 654.0, 574.0, 675.0], "DEF+20"),
            el(Kind::Text, [530.0, 700.0, 555.0, 720.0], "5"),
            el(Kind::Text, [410.0, 1126.0, 480.0, 1148.0], "MAG+15"),
            el(Kind::Img, [-115.0, 892.0, 110.0, 1117.0], "sumboard_gridbg_mp"),
            el(Kind::Text, [-7.0, 1012.0, 40.0, 1043.0], "30"),
            el(Kind::Img, [-109.0, 577.0, 115.0, 802.0], "sumboard_gridbg_attack"),
            el(Kind::Text, [-29.0, 654.0, 35.0, 675.0], "ATK+50"),
            el(Kind::Text, [-1.0, 697.0, 46.0, 728.0], "30"),
        ]), ["summon_frame", "(-1,-1) ATK+30 +taken", "(0,-1) DEF+20 5CP", "(1,2) MAG+15", "(-3,-1) ATK+50 30CP"]);
        // The list of espers has frames too, but no board.
        assert_eq!(labels(vec![el(Kind::Img, [20.0, 400.0, 140.0, 520.0], "summon_frame"), el(Kind::Text, [10.0, 540.0, 30.0, 560.0], "18")]), ["summon_frame", "18"]);
        // The board takes no touch at y 350, where the top row has its names, and none near the footer.
        let edges = || vec![
            el(Kind::Img, [392.0, 790.0, 507.0, 905.0], "summon_frame"),
            el(Kind::Img, [0.0, 245.0, 596.0, 347.0], "pagetitlebg"),
            el(Kind::Pic, [28.0, 1439.0, 168.0, 1580.0], "home"),
            el(Kind::Img, [255.0, 262.0, 480.0, 487.0], "sumboard_gridbg_special"),
            el(Kind::Text, [326.0, 339.0, 409.0, 360.0], "Raging Fist"),
            el(Kind::Text, [364.0, 382.0, 412.0, 413.0], "30"),
            el(Kind::Img, [59.0, 1207.0, 284.0, 1432.0], "sumboard_gridbg_magicspell"),
            el(Kind::Text, [157.0, 1284.0, 185.0, 1305.0], "Fira"),
            el(Kind::Img, [331.0, 1250.0, 556.0, 1475.0], "sumboard_gridbg_magic"),
            el(Kind::Text, [410.0, 1326.0, 480.0, 1348.0], "MAG+15"),
            el(Kind::Img, [500.0, 1300.0, 725.0, 1525.0], "sumboard_gridbg_mind"),
            el(Kind::Text, [570.0, 1376.0, 640.0, 1398.0], "SPR+10"),
            el(Kind::Text, [600.0, 1420.0, 625.0, 1450.0], "10"),
            el(Kind::Img, [59.0, 1500.0, 284.0, 1725.0], "sumboard_gridbg_magicspell"),
            el(Kind::Text, [140.0, 1577.0, 200.0, 1599.0], "Firaga"),
            el(Kind::Img, [703.0, 192.0, 928.0, 417.0], "sumboard_gridbg_deffence"),
            el(Kind::Text, [783.0, 269.0, 847.0, 291.0], "DEF+50"),
            el(Kind::Text, [811.0, 312.0, 859.0, 343.0], "30"),
            el(Kind::Img, [793.0, 178.0, 1018.0, 403.0], "sumboard_gridbg_mind"),
            el(Kind::Text, [890.0, 298.0, 938.0, 329.0], "80"),
            el(Kind::Img, [523.0, 228.0, 748.0, 453.0], "sumboard_gridbg_hp"),
            el(Kind::Text, [600.0, 306.0, 670.0, 327.0], "HP+300"),
            el(Kind::Img, [572.0, 260.0, 898.0, 338.0], "summon_cp"),
            el(Kind::Text, [822.0, 277.0, 876.0, 311.0], "72"),
        ];
        let texts = |mut els: Vec<El>, all| {
            espers(&mut els, all);
            els.into_iter().filter(|e| matches!(e.k, Kind::Text | Kind::Cap)).map(|e| format!("{:.1} {}", center(&e.r).1, e.s)).collect::<Vec<_>>()
        };
        assert_eq!(texts(edges(), false), ["374.5 (-2,-3) Raging Fist 30CP", "1319.5 (0,3) Fira", "1340.0 (1,3) MAG+15", "353.0 (0,-3) HP+300", "294.0 72 CP"]);
        // Two long names side by side are two items.
        let mut els = vec![
            el(Kind::Img, [392.0, 790.0, 507.0, 905.0], "summon_frame"),
            el(Kind::Img, [151.0, 1007.0, 376.0, 1232.0], "sumboard_gridbg_special"),
            el(Kind::Text, [180.0, 1085.0, 347.0, 1107.0], "ST Reflection Boost"),
            el(Kind::Img, [331.0, 1007.0, 556.0, 1232.0], "sumboard_gridbg_special"),
            el(Kind::Text, [354.0, 1085.0, 533.0, 1107.0], "Beast Killer [Stat Break I]"),
        ];
        espers(&mut els, false);
        assert_eq!(format("15BeastBoardScene", 900.0, 1600.0, els, false), "BeastBoardScene 900 1600\n0 263 1119 (0,2) ST Reflection Boost\n1 443 1119 (1,2) Beast Killer [Stat Break I]\n");
        // `t` looks up here where to drag the board.
        assert_eq!(texts(edges(), true), ["374.5 (-2,-3) Raging Fist 30CP", "1319.5 (0,3) Fira", "1340.0 (1,3) MAG+15", "1605.0 (3,4) SPR+10 10CP", "1612.5 (1,5) Firaga", "-1.0 (1,-3) DEF+50 30CP", "353.0 (0,-3) HP+300", "294.0 72 CP"]);
    }

    #[test]
    fn a_number_slider_is_read_and_searched() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let mut els = vec![
            el(Kind::Pic, [91.0, 1042.0, 142.0, 1130.0], "arrow_large_l"),
            el(Kind::Pic, [749.0, 1042.0, 800.0, 1130.0], "arrow_large_r"),
            el(Kind::Pic, [749.0, 642.0, 800.0, 730.0], "arrow_large_r"),
            el(Kind::Text, [97.0, 923.0, 548.0, 952.0], "Set the number of times"),
            el(Kind::Text, [410.0, 987.0, 427.0, 1028.0], "7"),
            el(Kind::Text, [184.0, 1004.0, 672.0, 1029.0], "[STM (ALL) 50%] Fuse to increase a unit's super trust mastery"),
            el(Kind::Text, [109.0, 999.0, 179.0, 1028.0], "1Times"),
            el(Kind::Text, [665.0, 999.0, 757.0, 1028.0], "100Times"),
        ];
        assert_eq!(slider(&els), None, "arrows without a handle belong to something else");
        els.push(el(Kind::Img, [130.0, 1031.0, 218.0, 1144.0], "num_slider_handle"));
        let s = Slider { at: (174.0, 1087.5), less: (116.5, 1086.0), more: (774.5, 1086.0), now: Some(7), max: Some(100) };
        assert_eq!(s.grip().0.round(), 195.0, "the middle of the handle is not touched at the end of the bar");
        assert_eq!(slider(&els), Some(s));
        els.push(el(Kind::Cover, [0.0, 500.0, 900.0, 1200.0], ""));
        assert_eq!(slider(&els), None, "a window over it");
        els.pop();
        els[4].s = "Infinite".into();
        assert_eq!(slider(&els).map(|s| (s.now, s.max)), Some((None, Some(100))));

        // The number under the handle for scales that grow in step, or as those of the autoplay do.
        for (max, scale) in [(376, (|part| 1.0 + part * 375.0) as fn(f32) -> f32), (100, |part| 100f32.powf(part)), (9999, |part| 1.0 + part * part * 9998.0)] {
            for goal in (1..=max).step_by(if max > 1000 { 7 } else { 1 }) {
                let track = Slider { at: (400.0, 0.0), less: (100.0, 0.0), more: (800.0, 0.0), now: None, max: None };
                // The handle stands in the middle, but the page has remembered the highest number.
                let (mut search, mut x, mut now, mut steps) = (Search::new(&track, max), 450.0, max + 1, 0);
                while now != goal {
                    steps += 1;
                    assert!(steps <= 60, "{goal} of {max} not found: {now} at {x}");
                    match search.next(x, now, goal) {
                        Nudge::More => now += 1,
                        Nudge::Less => now -= 1,
                        Nudge::Drag(to) => {
                            x = to.round();
                            now = scale(((x - 142.0) / 616.0).clamp(0.0, 1.0)).round() as u32;
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_text_in_a_wide_frame_is_tapped_on_itself() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let els = vec![el(Kind::Img, [2.0, 250.0, 900.0, 340.0], "title"), el(Kind::Text, [632.0, 289.0, 757.0, 324.0], "Season 4")];
        assert_eq!(format("13GachaTopScene", 900.0, 1600.0, els, false), "GachaTopScene 900 1600\n0 694 306 Season 4\n");
    }

    #[test]
    fn a_picture_in_front_of_its_own_name_is_left_out() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let row = |text: &str| format("Unit", 900.0, 1600.0, vec![el(Kind::Cap, [23.0, 1131.0, 108.0, 1216.0], "Transcension Pearl"), el(Kind::Text, [123.0, 1137.0, 291.0, 1164.0], text)], false);
        assert_eq!(row("Transcension Pearl"), "Unit 900 1600\n0 207 1150 Transcension Pearl\n");
        assert_eq!(row("Fragment"), "Unit 900 1600\n0 207 1150 Fragment\n1 65 1173 Transcension Pearl\n");
        let button = vec![el(Kind::Touch, [20.0, 1130.0, 110.0, 1220.0], ""), el(Kind::Cap, [23.0, 1131.0, 108.0, 1216.0], "Pearl"), el(Kind::Text, [123.0, 1137.0, 291.0, 1164.0], "Pearl")];
        assert_eq!(format("Unit", 900.0, 1600.0, button, false), "Unit 900 1600\n0 207 1150 Pearl\n1 65 1175 Pearl\n");
    }

    #[test]
    fn each_pair_of_values_in_a_panel_keeps_its_arrow() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let mut els = vec![el(Kind::Touch, [0.0, 100.0, 400.0, 200.0], "")];
        for y in [110.0, 160.0] {
            els.extend([el(Kind::Text, [20.0, y, 60.0, y + 20.0], "100"), el(Kind::Cap, [80.0, y, 100.0, y + 20.0], ">"), el(Kind::Text, [120.0, y, 160.0, y + 20.0], "120")]);
        }
        assert_eq!(format("Unit", 900.0, 1600.0, els, false), "Unit 900 1600\n0 200 150 100 > 120 100 > 120\n");
    }

    #[test]
    fn a_tab_under_an_arrow_keeps_its_name() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let s = format("Unit", 900.0, 1600.0, vec![el(Kind::Touch, [599.0, 738.0, 876.0, 794.0], ""), el(Kind::Text, [707.0, 751.0, 766.0, 780.0], "Ability"), el(Kind::Pic, [676.0, 674.0, 741.0, 784.0], "arrow_r"), el(Kind::Touch, [676.0, 674.0, 741.0, 784.0], "")], false);
        assert_eq!(s, "Unit 900 1600\n0 708 729 arrow_r\n1 808 766 Ability\n");
    }

    #[test]
    fn a_slot_that_shows_only_its_background_is_left_out() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let slot = |s: &str| format("Card", 900.0, 1600.0, vec![el(Kind::Touch, [450.0, 400.0, 890.0, 470.0], ""), el(Kind::Img, [450.0, 400.0, 890.0, 470.0], s)], false);
        assert_eq!(slot("visioncard_ability_list_half_bg"), "Card 900 1600\n");
        assert_eq!(slot("lock"), "Card 900 1600\n0 670 435 lock\n");
    }

    #[test]
    fn choices_stay_apart_and_wrapped_lines_join() {
        let el = |y: f32, right: f32, s: &str| El { k: Kind::Text, r: [100.0, y, right, y + 30.0], s: s.into(), node: 0 };
        let els = vec![el(500.0, 260.0, "Season 1"), el(535.0, 260.0, "Season 2"), el(900.0, 700.0, "A peaceful town"), el(935.0, 200.0, "by the sea.")];
        assert_eq!(format("9TestScene", 900.0, 1600.0, els, false), "TestScene 900 1600\n0 180 515 Season 1\n1 180 550 Season 2\n2 400 932 A peaceful town by the sea.\n");
    }

    #[test]
    fn the_wide_picture_is_two_upright_pages_wide() {
        assert_eq!([[720.0, 1280.0], [540.0, 960.0], [1280.0, 720.0]].map(|s| (s[0] * points(s), s[1] * points(s))), [(900.0, 1600.0), (900.0, 1600.0), (1800.0, 1012.5)]);
        // A cell of a list groups its texts, a frame around the tabs of a page does not.
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let page = |right: f32| format("Craft", 1800.0, 1013.0, vec![el(Kind::Img, [0.0, 250.0, right, 460.0], "tabs_bg"), el(Kind::Text, [20.0, 290.0, 165.0, 380.0], "recovery"), el(Kind::Text, [376.0, 290.0, 523.0, 380.0], "support")], false);
        assert_eq!(page(560.0), "Craft 1800 1013\n0 271 335 recovery support\n");
        assert_eq!(page(900.0), "Craft 1800 1013\n0 92 335 recovery\n1 449 335 support\n");
    }

    #[test]
    fn pages_below_a_window_and_the_header_are_idle() {
        let idle = |base, home| idle_numbers(base, home).collect::<Vec<_>>();
        assert_eq!((idle(0, true), idle(0, false), idle(3, false)), (vec![], vec![104], vec![0, 1, 2, 104]));
        let high = idle(110, true);
        assert_eq!((high.len(), high.last()), (102, Some(&109)), "all but the bars");
    }

    #[test]
    fn a_row_that_scrolls_out_of_view_is_no_button_without_a_name() {
        let el = |r, s: &str| El { k: Kind::Touch, r, s: s.into(), node: 0 };
        assert_eq!(format("Unit", 1800.0, 1013.0, vec![el([8.0, 752.0, 174.0, 852.0], CUT), el([200.0, 752.0, 366.0, 852.0], "")], false), "Unit 1800 1013\n0 283 802 ?\n");
    }

    #[test]
    fn counters_of_two_buttons_stay_apart() {
        let glyph = |x: f32, y: f32, s: &str| El { k: Kind::Glyph, r: [x, y, x + 24.0, y + 30.0], s: s.into(), node: 0 };
        // "1" of the quests hangs a little lower than "18" of the mail, further right.
        let (mut run, mut out) = (vec![glyph(1430.0, 116.0, "1"), glyph(1568.0, 104.0, "1"), glyph(1590.0, 104.0, "8")], Vec::new());
        flush(&mut run, &mut out);
        assert_eq!(out.iter().map(|e| e.s.as_str()).collect::<Vec<_>>(), ["18", "1"]);
    }

    #[test]
    fn hits_show_where_a_chain_ended() {
        let foes = |n: usize| ["Edgar", "Cecil"][..n].iter().map(|f| (0, f.to_string(), 0)).collect();
        let hits = vec![(55, 0, 234), (61, 0, 233), (103, 0, 1465), (106, 0, -50), (120, 0, 1), (566, 0, 618_343_557)];
        assert_eq!(Watch { foes: foes(1), hits, late: vec![] }.text(), "@55-61 467, 2 hit frames, most 234 @55\n@103-120 1466, 2 hit frames, most 1465 @103\n@566-566 618343557, 1 hit frames, most 618343557 @566\n");
        // Cecil takes a blow for Edgar, later: the chain on Edgar goes on without it.
        let covered = Watch { foes: foes(2), hits: vec![(180, 0, 50), (190, 0, 60), (195, 0, 70), (241, 1, 30)], late: vec![(174, 31)] };
        assert_eq!(covered.text(), "the tap for @174 came 31 frames late\nEdgar @180-195 180, 3 hit frames, most 70 @195\nCecil @241-241 30, 1 hit frames, most 30 @241\n");
        let only = Watch { foes: foes(2), hits: vec![(241, 1, 30)], late: vec![] };
        assert_eq!(only.text(), "Cecil @241-241 30, 1 hit frames, most 30 @241\n", "though Edgar was aimed at");
        assert_eq!(Watch::default().text(), "no hits in battle by the last x\n");
    }

    #[test]
    fn ailments_follow_the_units_hp() {
        let el = |r, s: &str| El { k: Kind::Text, r, s: s.into(), node: 0 };
        let mut els = vec![
            el([600.0, 1205.0, 640.0, 1228.0], "581"),
            el([140.0, 880.0, 183.0, 905.0], "353"), el([185.0, 880.0, 202.0, 905.0], "/"), el([204.0, 886.0, 240.0, 905.0], "581"),
        ];
        suffer(&mut els, 353, 0, " sleep 2t", false);
        assert_eq!(els.iter().map(|e| e.s.as_str()).collect::<Vec<_>>(), ["581", "353", "/", "581 sleep 2t"]);
        suffer(&mut els, 90, 0, " poison", false);
        assert_eq!(els[0].s, "581", "no panel with this HP");
        let mut full = vec![el([91.0, 879.0, 202.0, 905.0], "7669/"), el([201.0, 885.0, 264.0, 905.0], "7669")];
        suffer(&mut full, 7669, 0, " paralysis 1t", false);
        assert_eq!(full[1].s, "7669 paralysis 1t");
        // Three units with 1 HP; the second (below the first) and the third (right column) suffer.
        let mut low: Vec<El> = [(600.0, 880.0), (140.0, 880.0), (140.0, 1042.0)].into_iter().flat_map(|(x, y)| [el([x, y, x + 60.0, y + 25.0], "1/"), el([x + 61.0, y, x + 110.0, y + 25.0], "99")]).collect();
        suffer(&mut low, 1, 1, " blind", false);
        suffer(&mut low, 1, 2, " sleep", false);
        assert_eq!(low.iter().map(|e| e.s.as_str()).collect::<Vec<_>>(), ["1/", "99 sleep", "1/", "99", "1/", "99 blind"]);
        // The wide picture has the second one beside the first, and the third below.
        let mut low: Vec<El> = [(100.0, 946.0), (550.0, 786.0), (100.0, 786.0)].into_iter().flat_map(|(x, y)| [el([x, y, x + 60.0, y + 25.0], "1/"), el([x + 61.0, y, x + 110.0, y + 25.0], "99")]).collect();
        suffer(&mut low, 1, 1, " blind", true);
        suffer(&mut low, 1, 2, " sleep", true);
        assert_eq!(low.iter().map(|e| e.s.as_str()).collect::<Vec<_>>(), ["1/", "99 sleep", "1/", "99 blind", "1/", "99"]);
    }

    #[test]
    fn a_list_row_is_one_item_tapped_on_its_details() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let els = vec![
            el(Kind::Img, [9.0, 503.0, 887.0, 705.0], "list_frame"),
            el(Kind::Img, [25.0, 517.0, 182.0, 674.0], "item_frame"),
            el(Kind::Cap, [25.0, 517.0, 182.0, 674.0], "Antidote"),
            el(Kind::Touch, [707.0, 563.0, 864.0, 676.0], ""),
            el(Kind::Cap, [725.0, 583.0, 846.0, 656.0], "detail_town"),
            el(Kind::Text, [190.0, 532.0, 260.0, 558.0], "Antidote"),
            el(Kind::Text, [674.0, 532.0, 731.0, 558.0], "100"),
            el(Kind::Img, [300.0, 600.0, 660.0, 680.0], "window_caption"),
            el(Kind::Text, [310.0, 620.0, 360.0, 650.0], "Held"),
            el(Kind::Text, [400.0, 620.0, 440.0, 650.0], "100"),
        ];
        assert_eq!(format("18StoreItemListScene", 900.0, 1600.0, els, false), "StoreItemListScene 900 1600\n0 785 619 Antidote 100 Held 100\n");
    }

    #[test]
    fn a_quest_row_is_tapped_on_claim_only_when_it_is_done() {
        let row = |k| {
            let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
            let els = vec![
                el(Kind::Img, [0.0, 300.0, 877.0, 536.0], "mission_plate_list"),
                el(k, [680.0, 382.0, 838.0, 493.0], ""),
                el(Kind::Text, [715.0, 420.0, 800.0, 450.0], "Claim"),
                el(Kind::Text, [49.0, 326.0, 306.0, 356.0], "Use a limit burst!"),
                el(Kind::Text, [618.0, 385.0, 660.0, 410.0], "1 / 1"),
            ];
            format("SpChallengeListScene", 900.0, 1600.0, els, false)
        };
        assert_eq!(row(Kind::Touch), "SpChallengeListScene 900 1600\n0 759 437 Use a limit burst! 1 / 1 Claim\n");
        assert_eq!(row(Kind::Off), "SpChallengeListScene 900 1600\n0 354 368 Use a limit burst! 1 / 1\n");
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
            false,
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
                el(Kind::Cap, [0.0, 300.0, 50.0, 330.0], "cmd=magic"),
                el(Kind::Text, [60.0, 320.0, 200.0, 350.0], "Magi Pot"),
            ],
            false,
        );
        assert_eq!(out, "S 900 1600\n0 100 50 quest\n1 300 50 episode\n2 200 350 Magi Pot cmd=magic\n");
    }

    #[test]
    fn wrapped_lines_join_into_a_paragraph() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let out = format(
            "1S",
            900.0,
            1600.0,
            vec![
                el(Kind::Text, [100.0, 500.0, 700.0, 530.0], "A vortex between dimensions"),
                el(Kind::Text, [100.0, 532.0, 650.0, 562.0], "reachable only by visions."),
                el(Kind::Text, [100.0, 700.0, 300.0, 730.0], "Tower of Earth"),
            ],
            false,
        );
        assert_eq!(out, "S 900 1600\n0 400 531 A vortex between dimensions reachable only by visions.\n1 200 715 Tower of Earth\n");
    }

    #[test]
    fn a_unit_keeps_its_name_beside_a_reward_with_the_same_word() {
        let shown = |cap: &str, text: &str| {
            let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
            let row = vec![el(Kind::Touch, [43.0, 961.0, 251.0, 1197.0], ""), el(Kind::Cap, [-11.0, 906.0, 332.0, 1174.0], cap), el(Kind::Text, [78.0, 1112.0, 217.0, 1134.0], text)];
            format("1S", 900.0, 1600.0, row, false).lines().nth(1).unwrap().to_string()
        };
        assert_eq!(shown("Umbral Dragon Dark Fina", "Dark Empress Birch"), "0 147 1079 Umbral Dragon Dark Fina Dark Empress Birch");
        // The same name twice is still one, however it is written.
        assert_eq!(shown("Dark Fina", "DARK FINA"), "0 147 1079 DARK FINA");
        // A count is written on the picture only.
        assert_eq!(shown("VIP Coin x50", "VIP Coin"), "0 147 1079 VIP Coin x50 VIP Coin");
        assert_eq!(shown("vision card", "Vision Cards"), "0 147 1079 Vision Cards");
        assert_eq!(shown("itemList +selected", "Items"), "0 147 1079 Items");
    }

    #[test]
    fn a_list_to_equip_from_tells_who_wears_a_piece() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let row = || vec![
            el(Kind::Touch, [450.0, 700.0, 880.0, 850.0], ""),
            el(Kind::Anon, [810.0, 715.0, 865.0, 755.0], "[unit_icon_7]"),
            el(Kind::Text, [560.0, 730.0, 780.0, 760.0], "Celestite Rod"),
            el(Kind::Text, [560.0, 790.0, 700.0, 820.0], "MAG +190"),
        ];
        assert_eq!(format("15ChangeEquipListScene", 900.0, 1600.0, row(), false), "ChangeEquipListScene 900 1600\n0 665 775 Celestite Rod MAG +190 (worn by 7)\n");
        assert_eq!(format("8UnitList", 900.0, 1600.0, row(), false), "UnitList 900 1600\n0 665 775 Celestite Rod MAG +190\n");
    }

    /// A node that is no part of the map, as those of the other tests are: it has another parent.
    fn beside_the_map() -> [u64; N_PARENT as usize / 8 + 1] {
        std::array::from_fn(|i| if i == N_PARENT as usize / 8 { 7 } else { 0 })
    }

    #[test]
    fn redundant_labels_and_unlit_types_are_left_out() {
        let bar = beside_the_map();
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let out = format(
            "1S",
            900.0,
            1600.0,
            vec![
                el(Kind::Touch, [0.0, 0.0, 400.0, 100.0], ""),
                el(Kind::Cap, [0.0, 10.0, 100.0, 90.0], "itemList"),
                El { node: bar.as_ptr() as u64, ..el(Kind::Text, [150.0, 30.0, 300.0, 60.0], "Items") },
                el(Kind::Text, [500.0, 30.0, 520.0, 60.0], "-"),
                el(Kind::Img, [310.0, 540.0, 350.0, 580.0], "unit_icon_off"),
                el(Kind::Cap, [310.0, 540.0, 350.0, 580.0], "hammer"),
                el(Kind::Cap, [360.0, 540.0, 400.0, 580.0], "rod"),
                el(Kind::Stage, [600.0, 500.0, 800.0, 700.0], ""),
                el(Kind::Text, [620.0, 640.0, 780.0, 670.0], "Earth Shrine"),
            ],
            false,
        );
        assert_eq!(out, "S 900 1600\n0 200 50 Items\n1 380 560 rod\n2 700 562 Earth Shrine\n");
    }

    #[test]
    fn icons_at_scale_0_are_skipped_but_not_an_empty_gauge() {
        assert!(collapsed(&[450.0, 800.0, 450.0, 800.0], "home"));
        assert!(!collapsed(&[300.0, 1020.0, 300.0, 1030.0], "LB0%"));
        assert!(!collapsed(&[300.0, 1020.0, 340.0, 1050.0], "home"));
    }

    #[test]
    fn the_party_under_the_tiles_of_home_is_left_out() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let duel = el(Kind::Cap, [727.0, 1248.0, 856.0, 1406.0], "duel");
        let mut els = vec![el(Kind::Text, [385.0, 1282.0, 427.0, 1300.0], "Miyuki"), el(Kind::Text, [100.0, 90.0, 200.0, 120.0], "RANK 3"), el(Kind::Cap, [465.0, 1248.0, 698.0, 1406.0], "world"), duel];
        cover_party(&mut els);
        assert_eq!(els.iter().map(|e| e.s.as_str()).collect::<Vec<_>>(), ["RANK 3", "world", "duel"]);
        els.push(el(Kind::Text, [385.0, 1300.0, 527.0, 1330.0], "OK"));
        cover_party(&mut els);
        assert_eq!(els.pop().map(|e| e.s).as_deref(), Some("OK"), "a notice lies over the tiles");
        els.pop();
        els.push(el(Kind::Text, [385.0, 1282.0, 427.0, 1300.0], "Miyuki"));
        cover_party(&mut els);
        assert_eq!(els.len(), 3, "another Home keeps its texts");
    }

    #[test]
    fn named_pictures_take_their_count() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let mut els = vec![
            el(Kind::Thing, [100.0, 100.0, 200.0, 200.0], "VIP Coin"),
            el(Kind::Thing, [300.0, 100.0, 400.0, 200.0], "Potion"),
            el(Kind::Text, [120.0, 170.0, 180.0, 195.0], "x50"),
            el(Kind::Text, [120.0, 110.0, 180.0, 130.0], "new"),
            el(Kind::Cap, [500.0, 100.0, 800.0, 400.0], "bundles"),
            el(Kind::Cap, [600.0, 200.0, 700.0, 300.0], "bundles"),
        ];
        count_things(&mut els);
        assert_eq!(els.iter().map(|e| (e.k == Kind::Cap, e.s.as_str())).collect::<Vec<_>>(), [(true, "VIP Coin x50"), (true, "Potion"), (false, "new"), (true, "bundles")]);
    }

    #[test]
    fn glyphs_join_within_a_number_only() {
        let glyph = |x: f32, y: f32, s: &str| El { k: Kind::Glyph, r: [x, y, x + 18.0, y + 31.0], s: s.into(), node: 0 };
        // "2 /50" with a "/" of another font in the gap, and the "0" and "5" of two lines.
        let mut run = vec![glyph(123.0, 1077.0, "2"), glyph(174.0, 1077.0, "0"), glyph(156.0, 1077.0, "5"), glyph(408.0, 660.0, "0"), glyph(410.0, 690.9, "5")];
        let mut out = Vec::new();
        flush(&mut run, &mut out);
        assert_eq!(out.iter().map(|e| e.s.as_str()).collect::<Vec<_>>(), ["0", "5", "2", "50"]);
    }

    #[test]
    fn a_kind_of_magic_shows_only_with_its_level() {
        let el = |x: f32, s: &str| El { k: Kind::Cap, r: [x, 511.0, x + 23.0, 534.0], s: s.into(), node: x as u64 };
        let mut els = vec![el(497.0, "white"), el(523.0, "8"), el(587.0, "black"), el(613.0, "-"), el(850.0, "-")];
        count_things(&mut els);
        assert_eq!(els.iter().map(|e| e.s.as_str()).collect::<Vec<_>>(), ["white", "8", "-"]);
    }

    #[test]
    fn disabled_buttons_show_only_with_a_text_or_caption() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let out = format(
            "1S",
            900.0,
            1600.0,
            vec![
                el(Kind::Off, [0.0, 0.0, 200.0, 100.0], ""),
                el(Kind::Cap, [10.0, 10.0, 190.0, 90.0], "memory"),
                el(Kind::Off, [300.0, 0.0, 500.0, 100.0], ""),
                el(Kind::Pic, [310.0, 10.0, 490.0, 90.0], "ev_arrow"),
                el(Kind::Touch, [0.0, 300.0, 200.0, 400.0], ""),
                el(Kind::Img, [0.0, 300.0, 200.0, 400.0], "button_middle_long_on"),
                el(Kind::Cap, [10.0, 310.0, 190.0, 390.0], "ON"),
            ],
            false,
        );
        assert_eq!(out, "S 900 1600\n0 100 50 ~memory\n1 100 350 ON +selected\n");
    }

    #[test]
    fn the_commands_of_the_units_are_told_with_their_names() {
        let g = data::tests::game("held");
        g.write("data/static/text_decoded/F_TEXT_ABILITY_NAME.ndjson", "{\"key\":\"MST_ABILITY_NAME_13\",\"v\":[\"Chainsaw\"]}\n");
        g.write("data/static/text_decoded/F_TEXT_MAGIC_NAME.ndjson", "{\"key\":\"MST_MAGIC_NAME_13\",\"v\":[\"Fire\"]}\n{\"key\":\"MST_MAGIC_NAME_14\",\"v\":[\"Drain\"]}\n");
        let mut unit = vec![0u32; 0x1300 / 4];
        // HP: key, x, y with (y - x) ^ key.
        unit[0x6c0 / 4 + 4] = 50;
        for (at, value) in [(0xe38, 3), (0xe3c, 13), (0x6bc, 2), (0xa18, 13), (0x128c, 6), (0x1290, 13)] {
            unit[at / 4] = value;
        }
        let told = |unit: &[u32]| held(&[unit.as_ptr() as u64], &data::Db::new(g.to_string()));
        assert_eq!(told(&unit), "50 3 Chainsaw | 2 Fire | 6 \n");
        let mut term = [0u32; 0x50 / 4];
        let at = term.as_ptr() as u64;
        (unit[0xfd0 / 4], unit[0xfd0 / 4 + 1]) = (at as u32, (at >> 32) as u32);
        assert_eq!(told(&unit), "50 3 Chainsaw | 2 Fire | 6 \n");
        std::hint::black_box(&mut term)[0x38 / 4] = 40;
        assert_eq!(told(&unit), "50 3  | 2 Fire | 6 \n", "one of several skills");
        let term = std::hint::black_box(&mut term);
        (term[0x38 / 4], term[0x48 / 4]) = (0, 40);
        assert_eq!(told(&unit), "50 3  | 2 Fire | 6 \n", "several skills");
        // Two casts of now, and those of the last time.
        let long = |list: u64| [list as u32, (list >> 32) as u32];
        let casts = [(2u32, 13u32), (2, 14), (3, 13)].map(|(kind, id)| {
            let mut cast = [0u32; 16];
            (cast[0x24 / 4], cast[0x28 / 4]) = (kind, id);
            cast
        });
        let list = |of: &[usize]| of.iter().map(|i| casts[*i].as_ptr() as u64).collect::<Vec<u64>>();
        let (two, mixed, one) = (list(&[0, 1]), list(&[0, 2]), list(&[1]));
        let arrays = [&two, &mixed, &one].map(|l| [l.len() as u64, 4, l.as_ptr() as u64]);
        let lists = arrays.each_ref().map(|a| [0, 0, 0, 0, 0, 0, a.as_ptr() as u64]);
        let mut with = |now: usize, last: usize| {
            unit[0x10c8 / 4..][..2].copy_from_slice(&long(lists[now].as_ptr() as u64));
            unit[0x10d0 / 4..][..2].copy_from_slice(&long(lists[last].as_ptr() as u64));
            told(&unit)
        };
        assert_eq!([with(0, 0), with(0, 1), with(1, 2)], ["50 2 Fire && Drain | 2 Fire && Drain | 6 \n", "50 2 Fire && Drain | 3  | 6 \n", "50 3  | 2 Fire | 6 \n"], "a burst is none of them, and one is not two");
    }

    #[test]
    fn a_question_is_known_by_its_buttons() {
        let page = |button: &str| format!("BattleGameOverScene 900 1600\n0 450 300 Continue?\n1 650 900 {button}\n");
        assert_eq!(["Yes", "no", "Next", "No. 970 Player"].map(|b| asks(&page(b))), [true, true, false, false]);
    }

    #[test]
    fn the_line_that_changed_last_is_found() {
        assert_eq!([moved("A 9 9\n0 1 1 x\n1 5 5 y\n", "A 9 9\n0 1 1 x\n1 50 5 y\n"), moved("A 9 9\n", "A 9 9\n0 1 1 x\n"), moved("A 9 9\n0 2 2 coin 7 dia\n1 3 3 z\n2 1 1 x\n", "A 9 9\n0 2 2 coin 5 dia\n1 1 1 x\n")], ["1 5 5 y", "", "1 3 3 z"]);
    }

    #[test]
    fn the_time_of_a_wait_is_told() {
        let ms = Duration::from_millis;
        assert_eq!(waited(Some(ms(9840)), ms(120), "3 450 300 Imp 9/9", true), "the game was ready again 9.8 s after the input began, the screen stood still 0.1 s later; last changed: 3 450 300 Imp 9/9\n");
        assert_eq!(waited(Some(ms(500)), ms(6000), "", false), "the game was ready again 0.5 s after the input began, the wait gave up 6.0 s later\n");
        assert_eq!(waited(None, ms(26000), "", false), "the wait ended 26.0 s after the input began, and the game was not ready then\n");
    }

    #[test]
    fn an_arrow_shows_where_it_was() {
        let s = "BeastMixScene 900 1600\n0 32 1410 arrow_large_l\n1 450 1477 Red Megacite X1\n";
        assert_eq!([(32.0, 1410.0), (38.0, 1405.0), (867.0, 1410.0), (900.0, 1600.0)].map(|at| shows(s, at)), [true, true, false, false]);
    }

    #[test]
    fn a_freed_texture_leaves_no_name_behind() {
        // Nodes: next, key hash, key (three words), texture.
        let mut nodes = [[0u64, 11, 0, 0, 0, 0xa], [0, 12, 0, 0, 0, 0xb]];
        nodes[0][0] = nodes[1].as_ptr() as u64;
        let mut cache = [0u64; 0x168 / 8];
        (cache[0x158 / 8], cache[0x160 / 8]) = (nodes.as_ptr() as u64, 2);
        let textures = || TEXTURES.lock().unwrap().as_ref().unwrap().iter().map(|(t, e)| (*t, e.2.clone())).collect::<std::collections::BTreeMap<_, _>>();
        list_textures(cache.as_ptr() as u64);
        TEXTURES.lock().unwrap().as_mut().unwrap().values_mut().for_each(|e| e.2 = format!("{}.png", e.1));
        list_textures(cache.as_ptr() as u64);
        assert_eq!(textures(), [(0xa, "11.png".into()), (0xb, "12.png".into())].into(), "known names are kept");
        // The second one is freed: its node still looks the same, but is in the list no more.
        std::hint::black_box(&mut nodes)[0][0] = 0;
        std::hint::black_box(&mut cache)[0x160 / 8] = 1;
        list_textures(cache.as_ptr() as u64);
        assert_eq!(textures(), [(0xa, "11.png".into())].into());
    }

    #[test]
    fn the_role_beside_the_brave_shift_button_does_not_name_it() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let role = |x: f32, s: &str| el(Kind::Cap, [x, 565.0, x + 50.0, 604.0], s);
        let button = [172.0, 472.0, 330.0, 596.0];
        let page = vec![el(Kind::Touch, button, ""), el(Kind::Text, [25.0, 567.0, 90.0, 601.0], "type"), role(98.0, "patk"), role(149.0, "mdef"), role(199.0, "obstruct"), el(Kind::Img, button, "brave shift")];
        assert_eq!(format("15UnitDetailScene", 900.0, 1600.0, page, false), "UnitDetailScene 900 1600\n0 251 534 brave shift\n1 137 584 type patk mdef obstruct\n");
    }

    #[test]
    fn the_whole_view_lists_what_is_scrolled_out() {
        let els = || {
            let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
            vec![el(Kind::Stage, [100.0, -500.0, 300.0, -180.0], ""), el(Kind::Text, [150.0, -230.0, 250.0, -200.0], "Lanzelt Ruins"), el(Kind::Text, [100.0, 700.0, 200.0, 730.0], "here")]
        };
        assert_eq!(format("1AreaScene", 900.0, 1600.0, els(), true), "AreaScene 900 1600\n0 200 -400 @Lanzelt Ruins\n1 150 715 here\n");
        assert_eq!(format("1AreaScene", 900.0, 1600.0, els(), false), "AreaScene 900 1600\n0 150 715 here\n");
        // A stage under a button does not count as on screen, nor takes the button's texts.
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let bar = beside_the_map();
        let of_bar = |k, r, s: &str| El { node: bar.as_ptr() as u64, ..el(k, r, s) };
        let hud = vec![el(Kind::Stage, [100.0, 100.0, 300.0, 420.0], ""), of_bar(Kind::Touch, [50.0, 150.0, 400.0, 260.0], ""), of_bar(Kind::Text, [120.0, 180.0, 200.0, 210.0], "Quest Report")];
        assert_eq!(format("1AreaScene", 900.0, 1600.0, hud, false), "AreaScene 900 1600\n0 225 205 Quest Report\n");
        // Nor does the button take the name of a stage below it or beside the screen: `to` looks for "return".
        for stage in [[-40.0, 90.0, 160.0, 410.0], [-160.0, 90.0, 140.0, 410.0]] {
            let area = vec![el(Kind::Stage, stage, ""), el(Kind::Text, [10.0, 230.0, 140.0, 260.0], "Lechios Hills"), of_bar(Kind::Touch, [0.0, 170.0, 160.0, 270.0], ""), of_bar(Kind::Cap, [20.0, 190.0, 140.0, 250.0], "return")];
            assert_eq!(format("9AreaScene", 900.0, 1600.0, area, false), "AreaScene 900 1600\n0 80 220 return\n");
        }
        // Nor does one under the title: the map of Dark Visions as it opens.
        let map = |y: f32| vec![el(Kind::Stage, [270.0, y, 630.0, y + 325.0], ""), el(Kind::Text, [306.0, y + 184.0, 593.0, y + 211.0], "Domain 2"), el(Kind::Img, [0.0, 245.0, 596.0, 347.0], "locationnamebg")];
        assert_eq!(format("15ParadeAreaScene", 900.0, 1600.0, map(210.0), false), "ParadeAreaScene 900 1600\n");
        assert_eq!(format("15ParadeAreaScene", 900.0, 1600.0, map(347.0), false), "ParadeAreaScene 900 1600\n0 450 448 Domain 2\n");
    }

    #[test]
    fn columns_of_sentences_stay_apart() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let out = format(
            "1S",
            900.0,
            1600.0,
            vec![
                el(Kind::Text, [20.0, 500.0, 400.0, 530.0], "Awaken your unit"),
                el(Kind::Text, [480.0, 500.0, 800.0, 530.0], "Trust Master Reward"),
                el(Kind::Pic, [410.0, 400.0, 450.0, 640.0], "arrow"),
                el(Kind::Text, [470.0, 340.0, 560.0, 361.0], "Boosts SPR."),
                el(Kind::Text, [258.0, 340.0, 300.0, 362.0], "50%"),
                el(Kind::Text, [68.0, 341.0, 172.0, 361.0], "Water Resistance"),
            ],
            false,
        );
        assert_eq!(out, "S 900 1600\n0 184 351 Water Resistance 50%\n1 515 350 Boosts SPR.\n2 210 515 Awaken your unit\n3 430 520 arrow\n4 640 515 Trust Master Reward\n");
    }

    #[test]
    fn a_cinema_window_is_dialog_but_a_huge_touch_area_is_no_button() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let els = vec![el(Kind::Touch, [0.0, 0.0, 900.0, 600.0], ""), el(Kind::Talk, [0.0, 700.0, 900.0, 1307.0], ""), el(Kind::Text, [50.0, 900.0, 500.0, 930.0], "Long ago")];
        assert_eq!(format("1S", 900.0, 1600.0, els, false), "S 900 1600\n0 450 1003 »Long ago\n");
    }

    #[test]
    fn cover_hides_earlier_items() {
        let el = |k, r, s: &str| El { k, r, s: s.into(), node: 0 };
        let out = format(
            "1S",
            900.0,
            1600.0,
            vec![el(Kind::Text, [10.0, 10.0, 90.0, 40.0], "behind"), el(Kind::Cover, [0.0, 0.0, 900.0, 1600.0], ""), el(Kind::Text, [10.0, 10.0, 90.0, 40.0], "front")],
            false,
        );
        assert_eq!(out, "S 900 1600\n0 50 25 front\n");
    }
}
