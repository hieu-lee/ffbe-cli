//! Effective stats of owned units: save + master tables, with the formulas and caps of the
//! shipped libgame.so (`BattleUnitPassive`, `BattleUnit::getTotal*`, `RateUpLimitUtil`).

#[path = "opt.rs"]
pub mod opt;

use crate::host::package_dir;
use crate::esper::{board_bit, board_mask};
use crate::data::{card_ids, deck, wear, Deck, field, members, part, Db, BAD, ELEM, EQUIP, TRIBE};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

// ---- stat table -----------------------------------------------------------------------

const ST: &[&str] = &["atk", "def", "mag", "spr", "hp", "mp"];

// First index of each group of totals.
const PCT: usize = 0; // passive % of base stats
const FLAT: usize = 6;
const DH: usize = 12; // % of equipment stats with one weapon
const DW: usize = 18; // % of equipment stats with two weapons
const RES: usize = 24;
const AILS: usize = 32;
const KP: usize = 48;
const KM: usize = 60;
const KL: usize = 72;
const ESP: usize = 84; // % of esper stats passed to the unit
const ONE: usize = 90; // single values, see SINGLE
const FIN: usize = ONE + SINGLE.len(); // final stats
const N: usize = FIN + 6;

const EVADE: usize = ONE;
const MEVADE: usize = ONE + 1;
const HIT: usize = ONE + 4;
const CHAIN: usize = ONE + 13;
const NONE: i32 = i32::MAX;

/// Single totals: name, cap (that of chaincap depends on the unit: `Totals::cap`).
const SINGLE: &[(&str, i32)] = &[
    ("evade", 100), ("mevade", 100), ("provoke", 100), ("camouflage", 100), ("accuracy", 300), ("crit", 300),
    ("lbdmg", 300), ("lbfill", 1000), ("lb/turn", 1200), ("mp/turn%", 100), ("jump", NONE), ("evokedmg", NONE),
    ("evokestats", 300), ("chaincap", NONE), ("chaindmg", 300), ("elemchaindmg", 300), ("breakkiller", 300),
    ("mbreakkiller", 300), ("counter", 100), ("mcounter", 100), ("hits", NONE), ("exp", 100), ("gil", 100),
    ("drop", 100), ("raredrop", NONE), ("steal", NONE), ("raresteal", NONE), ("encounter", NONE), ("itempotency", 700), ("mpcost-", 80),
];

/// Printed groups of totals: first index, names, cap, title.
const GROUPS: &[(usize, &[&str], i32, &str)] = &[
    (PCT, ST, 400, "stat%"),
    (DH, ST, 400, "doublehand%"),
    (DW, ST, 400, "dualwield%"),
    (KP, &TRIBE, 300, "phys killer"),
    (KM, &TRIBE, 300, "mag killer"),
    (KL, &TRIBE, NONE, "LB killer, over cap"),
    (RES, &ELEM, NONE, "resist"),
    (AILS, &BAD, 100, "ailment"),
    (ESP, ST, 200, "esper stats%"),
];

#[derive(Clone, Copy, PartialEq)]
enum Add { Sum, Max }
use Add::{Max, Sum};

/// Unconditional passive effects: effect type, first parameter, parameter count, first total.
const FX: &[(i32, usize, usize, usize, Add)] = &[
    (1, 0, 6, PCT, Sum), (1, 6, 1, ONE + 5, Sum), (2, 0, 8, AILS, Sum), (3, 0, 8, RES, Sum),
    (89, 0, 6, FLAT, Sum), (55, 0, 4, AILS + 12, Sum), (55, 4, 3, AILS + 8, Sum), (22, 0, 1, EVADE, Sum), (54, 1, 1, MEVADE, Max),
    (24, 0, 1, ONE + 2, Sum), (25, 0, 1, ONE + 3, Sum), (68, 0, 1, ONE + 6, Sum), (31, 0, 1, ONE + 7, Sum),
    (33, 0, 1, ONE + 8, Sum), (32, 0, 1, ONE + 9, Sum), (17, 0, 1, ONE + 10, Sum), (84, 0, 1, ONE + 14, Sum),
    (85, 0, 1, ONE + 15, Sum), (12, 0, 1, ONE + 18, Max), (41, 0, 1, ONE + 19, Max), (44, 0, 1, ONE + 20, Max),
    (45, 0, 1, ONE + 21, Sum), (37, 0, 1, ONE + 22, Sum), (47, 0, 2, ONE + 23, Sum), (16, 0, 2, ONE + 25, Sum),
    (43, 0, 1, ONE + 27, Sum), (9, 0, 1, ONE + 28, Sum),
];

// The optimizer consults all six stat caps for every gear candidate.
const CAPS: [i32; N] = {
    let mut caps = [NONE; N];
    let mut j = 0;
    while j < GROUPS.len() {
        let (start, labels, limit, _) = GROUPS[j];
        let mut i = 0;
        while i < labels.len() {
            caps[start + i] = limit;
            i += 1;
        }
        j += 1;
    }
    let mut i = FLAT;
    while i < DH {
        caps[i] = 10000;
        i += 1;
    }
    i = ONE;
    while i < FIN {
        caps[i] = SINGLE[i - ONE].1;
        i += 1;
    }
    caps
};

fn cap(i: usize, nvp: bool) -> i32 {
    CAPS[i] + if i < FLAT && nvp { 200 } else { 0 }
}

/// Name of a total, with its group where the bare name is not enough.
fn stat_name(i: usize) -> String {
    match i {
        FLAT..DH => format!("{} flat", ST[i - FLAT]),
        FIN.. => ST[i - FIN].into(),
        ONE..FIN => SINGLE[i - ONE].0.into(),
        _ => {
            let g = GROUPS.iter().rev().find(|g| i >= g.0 && i < g.0 + g.1.len()).unwrap_or(&GROUPS[0]);
            let n = g.1[i - g.0];
            match g.0 {
                PCT => format!("{n}%"),
                RES | AILS => format!("{n} resist"),
                _ => format!("{n} {}", g.3),
            }
        }
    }
}

/// Totals a "+STAT" query means: a final stat, or every total with that name.
fn find_stat(q: &str) -> Vec<usize> {
    let q = q.to_lowercase();
    if let Some(i) = ST.iter().position(|n| *n == q) {
        return vec![FIN + i];
    }
    let mut v: Vec<usize> = SINGLE.iter().position(|s| s.0 == q).map(|i| ONE + i).into_iter().collect();
    let (name, dh) = q.strip_suffix(".dh").map_or((q.as_str(), false), |n| (n, true));
    let (name, dw) = name.strip_suffix(".dw").map_or((name, false), |n| (n, true));
    for g in GROUPS.iter().filter(|g| if dh { g.0 == DH } else if dw { g.0 == DW } else { g.1.len() != 6 }) {
        v.extend(g.1.iter().position(|n| *n == name).map(|i| g.0 + i));
    }
    v
}

// ---- small readers --------------------------------------------------------------------

fn int(s: &str) -> i32 {
    let s = s.trim();
    let end = s.char_indices().find(|(i, c)| !(c.is_ascii_digit() || *i == 0 && *c == '-')).map_or(s.len(), |x| x.0);
    s[..end].parse().unwrap_or(0)
}

fn ints(s: &str, sep: char) -> Vec<i32> {
    s.split(sep).filter(|x| !x.is_empty()).map(int).collect()
}

fn array<const K: usize>(s: &str) -> [i32; K] {
    let v = ints(s, ',');
    std::array::from_fn(|i| v.get(i).copied().unwrap_or(0))
}

/// String or number member of a JSON object, as written; "" when missing.
fn raw<'a>(json: &'a str, key: &str) -> &'a str {
    part(json, key).trim_matches('"')
}

fn col(line: &str, k: &str) -> String {
    field(line, k).unwrap_or_default()
}

/// The entries of a list column.
fn list(line: &str, k: &str) -> Vec<String> {
    col(line, k).split(',').filter(|s| !s.is_empty()).map(String::from).collect()
}

fn is(line: &str, k: &str, v: &str) -> bool {
    field(line, k).as_deref() == Some(v)
}

/// Stat columns in the order of `ST` (atk def mag spr hp mp).
const UNIT_COLS: [&str; 6] = ["o7Ynu1XP", "6tyb58Kc", "Y9H6TWnv", "sa8Ewx3H", "em5hx4FX", "L0MX7edB"];
const EQUIP_COLS: [&str; 6] = ["9NBV1XCS", "Pn5w9dfh", "84FJM3PD", "T8xMDAZ4", "fh31sk7B", "PC97pWQj"];
/// `ST` index of each entry of an "hp mp atk def mag spr" list, and of "hp mp atk mag def spr".
const HMADMS: [usize; 6] = [4, 5, 0, 1, 2, 3];
const HMAMDS: [usize; 6] = [4, 5, 0, 2, 1, 3];

/// min + (max - min) * percent / 100 for the six stat columns.
fn grown(row: &str, pct: i32) -> [i32; 6] {
    UNIT_COLS.map(|c| {
        let [lo, hi] = array(&col(row, c));
        lo + (hi - lo) * pct / 100
    })
}

/// Percent of the way from the lowest to the highest stats of a row at a level.
fn growth(db: &Db, table: &str, row: &str, lv: i32) -> i32 {
    let same = |l: &String| ["aU3o2D4t", "uk6Wh8mw"].iter().all(|k| field(l, k) == field(row, k));
    db.mst(table, "7wV3QZ80").all(&lv.to_string()).iter().find(|l| same(l)).map_or(0, |l| int(&col(l, "UjKF93ok")))
}

// ---- model ----------------------------------------------------------------------------

/// A passive ability: its effects as (type, parameters).
struct Skill { owner: String, cond: String, stacks: bool, fx: Vec<(i32, String)> }
type Skills = HashMap<String, Skill>;

const HAND: u8 = 1;
const SHIELD: u8 = 2;
const MATERIA: u8 = 6;
const CARD: u8 = 7;
const ESPER: u8 = 8;

/// Anything a unit can wear: equipment (slot kind 1..=5), materia, vision card or esper.
#[derive(Default)]
struct Item {
    mst: i32,
    name: String,
    kind: u8,
    cat: i32,
    two_handed: bool,
    stats: [i32; 6],
    hit: i32,
    elem: [i32; 8],
    res: [i32; 8],
    ail: [i32; 8],
    death: i32,
    variance: String,
    cond: String,
    skills: Vec<String>,
    /// Materia for the fifth slot, which takes no other.
    fifth: bool,
}

#[derive(Default)]
struct Unit {
    iid: String,
    name: String,
    lv: i32,
    max: String,
    rarity: i32,
    nv: i32, // 1 = Neo Vision, 2 = NV+
    series: String,
    sex: String,
    chara: String,
    game: String,
    tribes: Vec<i32>,
    cats: Vec<String>, // leader skill / rule categories
    subcats: Vec<String>,
    equips: Vec<i32>,
    materia: usize,
    base: [i32; 6],
    res: [i32; 8],
    ail: [i32; 8],
    skills: Vec<String>,
    lead: [i32; 6],
    leader: bool,
}

impl Unit {
    fn from_row(l: &str, id: &str, name: String, lv: i32, base: [i32; 6], leader: bool) -> Self {
        Unit {
            iid: id.into(),
            name,
            base,
            lv,
            max: col(l, "aU3o2D4t"),
            rarity: int(&col(l, "9fW0TePj")),
            nv: int(&col(l, "5Mgpv8hJ")),
            series: col(l, "woghJa61"),
            sex: col(l, "UbSL8C7i"),
            chara: col(l, "IWv3u1xX"),
            game: col(l, "taQ69cIx"),
            tribes: ints(&col(l, "a9qg8vnP"), ','),
            cats: list(l, "GPUkhv72"),
            subcats: list(l, "27GkYdEu"),
            equips: ints(&col(l, "yY7U9TsP"), ','),
            materia: int(&col(l, "19ykfMgL")) as usize,
            res: array(&col(l, "hn42BL3Q")),
            ail: array(&col(l, "D9Nb7jgd")),
            leader,
            ..Default::default()
        }
    }
}

/// Slots: right hand, left hand, head, body, accessory x2, card, esper, then materia.
type Gear<'a> = Vec<Option<&'a Item>>;
const SLOTS: [(&str, u8); 8] =
    [("R", HAND), ("L", SHIELD), ("head", 3), ("body", 4), ("acc", 5), ("acc", 5), ("card", CARD), ("esper", ESPER)];

/// The fifth materia slot, which only NV+ units have.
const FIFTH: usize = SLOTS.len() + 4;

/// What fits a slot: a kind, and whether it is the fifth materia.
fn slot_kind(i: usize) -> (u8, bool) {
    (SLOTS.get(i).map_or(MATERIA, |s| s.1), i == FIFTH)
}

#[derive(Default)]
struct Totals {
    v: Vec<i32>,
    /// Two weapons are held without an ability that allows it.
    overarmed: bool,
    /// Limit of the chain limit boost: 200%, or 400% with "Master Dual Wield" (type 106).
    chain_cap: i32,
    /// Inactive conditional effects: condition -> totals it would add.
    off: BTreeMap<String, BTreeMap<usize, i32>>,
    /// Effects that are not totals: a text, and the ability whose game text follows it.
    other: Vec<(String, String)>,
}

impl Totals {
    fn cap(&self, i: usize, u: &Unit) -> i32 {
        if i == CHAIN { self.chain_cap } else { cap(i, u.nv == 2) }
    }
}

fn cat_name(c: i32) -> &'static str {
    let id = c.to_string();
    EQUIP.iter().find(|e| e.0 == id).map_or("any", |e| e.1)
}

fn cat_names(cats: &[i32]) -> String {
    if cats.len() >= 16 || cats.contains(&0) { String::new() } else { cats.iter().map(|c| cat_name(*c)).collect::<Vec<_>>().join("/") }
}

/// Name of a 1-based game id.
fn nth(names: &[&'static str], id: i32) -> &'static str {
    usize::try_from(id - 1).ok().and_then(|i| names.get(i)).copied().unwrap_or("?")
}

/// Parameters of one effect.
struct P<'a>(Vec<&'a str>);

impl P<'_> {
    fn n(&self, i: usize) -> i32 {
        self.0.get(i).map_or(0, |s| int(s))
    }
    fn list(&self, i: usize) -> Vec<i32> {
        self.0.get(i).map_or(Vec::new(), |s| ints(s, '&'))
    }
}

/// One conditional effect: Err(condition) when it is not active now, plus what it adds.
type Effect = (Result<(), String>, Vec<(usize, i32)>);

/// Weapons in the hands as seen by conditions.
struct Hands<'a> { worn: Vec<&'a Item>, right: Option<&'a Item>, left: Option<&'a Item>, dual: bool }

impl Hands<'_> {
    fn weapon(i: Option<&Item>) -> Option<&Item> {
        i.filter(|i| i.kind == HAND)
    }
    /// The only weapon held; `alone`: the other hand holds no shield either.
    fn single(&self, alone: bool) -> Option<&Item> {
        let (r, l) = (Self::weapon(self.right), Self::weapon(self.left));
        if r.is_some() == l.is_some() || alone && self.right.is_some() && self.left.is_some() { None } else { r.or(l) }
    }
    fn count(&self, cat: i32) -> i32 {
        self.worn.iter().filter(|i| i.cat == cat).count() as i32
    }
}

fn when(on: bool, label: impl FnOnce() -> String) -> Result<(), String> {
    if on { Ok(()) } else { Err(label()) }
}

/// Killer values "races, values": a short value list repeats its last value.
fn killers(p: &P, races: usize, values: usize, start: usize) -> Vec<(usize, i32)> {
    let v = p.list(values);
    let at = |i: usize| v.get(i).or(v.last()).copied().unwrap_or(0);
    p.list(races).iter().enumerate().filter(|(_, r)| (1..=12).contains(*r)).map(|(i, r)| (start + *r as usize - 1, at(i))).collect()
}

fn span(p: &P, first: usize, start: usize, n: usize) -> Vec<(usize, i32)> {
    (0..n).map(|i| (start + i, p.n(first + i))).collect()
}

/// Effects with a condition or a layout of their own. None: not a total.
fn conditional(ty: i32, p: &P, u: &Unit, h: &Hands, esper: i32) -> Option<Effect> {
    let beast = |i: usize| {
        let b = p.list(i);
        let on = b.is_empty() || b.contains(&0) || b.contains(&esper);
        when(on, || format!("esper {}", b.iter().map(i32::to_string).collect::<Vec<_>>().join("/")))
    };
    // Single weapon, other hand empty. Mode: 0 = one-handed weapon, 1 = two-handed, 2 = any.
    let alone = |mode: i32| {
        let on = h.single(true).is_some_and(|w| mode == 2 || w.two_handed == (mode == 1));
        when(on, || format!("{} weapon alone", ["1-handed", "2-handed", "any"][mode.clamp(0, 2) as usize]))
    };
    let worn = |cats: &[i32]| when(cats.iter().any(|c| h.count(*c) > 0), || cat_names(cats));
    Some(match ty {
        6 => {
            let c = p.n(0);
            let on = h.worn.iter().any(|i| i.cat == c && match p.n(7) {
                1 => i.kind == HAND && i.two_handed,
                2 => i.kind == HAND && (i.two_handed || h.single(true).is_some()),
                _ => true,
            });
            (when(on, || format!("{}{}", if p.n(7) > 0 { "two-handed " } else { "" }, cat_name(c))), span(p, 1, PCT, 6))
        }
        7 => (when(u.tribes.contains(&p.n(0)), || format!("{} unit", nth(&TRIBE, p.n(0)))), span(p, 1, PCT, 6)),
        11 => (Ok(()), [killers(p, 0, 1, KP), killers(p, 0, 2, KM)].concat()),
        105 => (Ok(()), killers(p, 0, 1, KL)),
        75 => (worn(&p.list(0)), [killers(p, 1, 2, KP), killers(p, 1, 3, KM)].concat()),
        76 => {
            let cats = p.list(0);
            // Each worn category of the list adds the values again.
            let n = cats.iter().filter(|c| h.count(**c) > 0).count().max(1) as i32;
            (worn(&cats), span(p, 1, RES, 8).into_iter().map(|(i, v)| (i, v * n)).collect())
        }
        74 => {
            let ids = p.list(0);
            let n = ids.iter().collect::<HashSet<_>>().iter().filter(|id| h.worn.iter().any(|w| w.mst == ***id)).count() as i32;
            let label = || format!("item {}", ids.iter().map(i32::to_string).collect::<Vec<_>>().join("/"));
            (when(n > 0, label), span(p, 1, PCT, 6).into_iter().map(|(i, v)| (i, v * n.max(1))).collect())
        }
        13 => (alone(p.n(2)), vec![(DH, p.n(0)), (HIT, p.n(1))]),
        70 => (alone(p.n(2)), vec![(DH + 2, p.n(0))]),
        10003 => (alone(if p.n(6) == 1 { 2 } else { 0 }), HMAMDS.iter().enumerate().map(|(i, s)| (DH + s, p.n(i))).collect()),
        99 => {
            let cats = p.list(2);
            let w = h.single(false);
            let n = cats.iter().filter(|c| **c == 0 || w.is_some_and(|w| w.cat == **c)).count() as i32;
            let label = || format!("one {} (shield ok)", if cat_names(&cats).is_empty() { "weapon".into() } else { cat_names(&cats) });
            (when(w.is_some() && n > 0, label), vec![(DH + dual_stat(p.n(0)), p.n(1) * n.max(1))])
        }
        69 => {
            let cats: Vec<i32> = p.list(2).into_iter().filter(|c| *c != 0).collect();
            let (mut r, mut l) = (h.right.map(|i| i.cat), h.left.map(|i| i.cat));
            let mut take = |c: i32| [&mut l, &mut r].into_iter().any(|x| *x == Some(c) && x.take().is_some());
            let all = cats.iter().all(|c| take(*c));
            (when(h.dual && all, || format!("two weapons {}", cat_names(&cats)).trim().into()), vec![(DW + dual_stat(p.n(0)), p.n(1))])
        }
        81 | 106 => (Err("two weapons".into()), vec![(CHAIN, 200)]), // `totals` handles the active ones
        19 => (when(h.right.is_none() && h.left.is_none(), || "unarmed".into()), vec![(PCT, p.n(0))]),
        10004 => {
            let els = p.list(0);
            let on = [h.right, h.left].iter().flatten().map(|w| els.iter().map(|e| usize::try_from(e - 1).ok().and_then(|e| w.elem.get(e)).copied().unwrap_or(0)).sum::<i32>()).sum::<i32>() > 0;
            let label = || format!("{} weapon", els.iter().map(|e| nth(&ELEM, *e)).collect::<Vec<_>>().join("/"));
            (when(on, label), HMAMDS.iter().enumerate().map(|(i, s)| (PCT + s, p.n(i + 1))).collect())
        }
        63 => (beast(6), span(p, 0, ESP, 6)),
        21 => (beast(1), vec![(ONE + 12, p.n(0))]),
        64 => (beast(1), vec![(ONE + 11, p.n(0))]),
        77 if p.n(1) < 2 && p.n(2) == 0 => (Ok(()), vec![(ONE + 29, p.n(0))]),
        95 => (Ok(()), [(0, p.n(1)), (1, p.n(1))].into_iter().filter(|(i, _)| p.n(0) == 0 || p.n(0) == i + 1).map(|(i, v)| (ONE + 16 + i as usize, v)).collect()),
        // HP threshold: stat 1..=4, value, uses, HP %, 1 = above.
        4 if (1..=4).contains(&p.n(0)) => {
            (Err(format!("HP{}{}%", if p.n(4) == 1 { ">" } else { "<" }, p.n(3))), vec![(PCT + p.n(0) as usize - 1, p.n(1))])
        }
        _ => return None,
    })
}

/// An effect that is not a total. Unlocked gear (5) shows in "+STAT" lists, and boosts of
/// single abilities (73) are no unit stat.
fn describe(ty: i32, p: &P, id: &str) -> Option<(String, String)> {
    let raw = |s: String| Some((s, String::new()));
    match ty {
        0 | 5 | 73 => None,
        8 | 59 => raw(format!("cover {} {}%, damage -{}..{}%", if ty == 8 { "phys" } else { "mag" }, p.n(4), p.n(2), p.n(3))),
        49 | 50 => Some((format!("counter {} {}%{}: ", if ty == 49 { "phys" } else { "mag" }, p.n(0), if p.n(3) > 0 { format!(" x{}/turn", p.n(3)) } else { String::new() }), p.n(2).to_string())),
        51 => raw(format!("survive a fatal hit {}% x{} if HP>{}%", p.n(1), p.n(3), p.n(0))),
        _ => Some((String::new(), id.into())),
    }
}

/// Stat index of the "atk def mag spr" parameter of types 69 and 99.
fn dual_stat(p: i32) -> usize {
    (p.clamp(1, 4) - 1) as usize
}

/// v + pct %, rounded toward zero as in the game.
fn percent(v: i32, pct: i32) -> i32 {
    (i64::from(v) * i64::from(100 + pct) / 100) as i32
}

/// Everything a unit has with this gear (`BattleUnit::getTotal*`).
fn totals(u: &Unit, gear: &[Option<&Item>], skills: &Skills) -> Totals {
    // An ability that does not stack counts once.
    let mut ids: Vec<&String> = Vec::new();
    for id in u.skills.iter().chain(gear.iter().flatten().flat_map(|i| &i.skills)) {
        if skills.get(id).is_some_and(|s| (s.stacks || !ids.contains(&id)) && owner_ok(&s.owner, u) && worn_ok(&s.cond, gear)) {
            ids.push(id);
        }
    }
    let effects: Vec<_> = ids.iter().map(|id| (id.as_str(), skills[*id].fx.as_slice())).collect();
    let (t, unarmed) = passive_totals(u, gear, &effects, true);
    finish(u, gear, t, unarmed)
}

type Effects<'a> = (&'a str, &'a [(i32, String)]);

fn passive_totals(u: &Unit, gear: &[Option<&Item>], effects: &[Effects], details: bool) -> (Totals, i32) {
    let equip: Vec<&Item> = gear.iter().take(6).flatten().copied().collect();
    let esper = gear.get(7).copied().flatten();
    let two = [0, 1].iter().all(|i| Hands::weapon(gear.get(*i).copied().flatten()).is_some());
    // A dual wield ability may name weapon categories.
    let allows = |f: &(i32, String)| f.0 == 81 || f.0 == 106 || f.0 == 14 && (f.1 == "none" || gear.iter().take(2).flatten().all(|i| ints(&f.1, ',').contains(&i.cat)));
    let overarmed = two && !effects.iter().any(|(_, fx)| fx.iter().any(allows));
    let hands = Hands {
        right: gear.first().copied().flatten(),
        left: gear.get(1).copied().flatten(),
        dual: two && !overarmed,
        worn: equip,
    };
    let mut t = Totals { v: vec![0; N], overarmed, ..Default::default() };
    let (mut chain_sum, mut chain_max, mut unarmed) = (0, 0, 0);
    let (mut true_dual, mut master_dual) = (false, false);
    for &(id, fx) in effects {
        for (ty, params) in fx {
            let p = P(params.split(',').collect());
            let mut known = false;
            for (_, first, n, start, add) in FX.iter().filter(|f| f.0 == *ty) {
                known = true;
                for i in 0..*n {
                    let (x, v) = (&mut t.v[start + i], p.n(first + i));
                    *x = if *add == Max { v.max(*x) } else { *x + v };
                }
            }
            if *ty == 98 {
                // Chain limit: per listed weapon category (0 = always); only flagged ones add up.
                let (cats, each) = (p.list(0), p.n(2) != 0);
                let mut v = 0;
                for c in &cats {
                    let n = if *c == 0 { 1 } else { hands.count(*c) };
                    if n > 0 && (v == 0 || each) {
                        v += p.n(1) * if each { n } else { 1 };
                    }
                }
                if details && v == 0 {
                    *t.off.entry(cat_names(&cats)).or_default().entry(CHAIN).or_default() += p.n(1);
                }
                chain_max = v.max(chain_max);
                chain_sum += if p.n(3) != 0 { v } else { 0 };
            } else if hands.dual && matches!(*ty, 81 | 106) {
                *(if *ty == 81 { &mut true_dual } else { &mut master_dual }) = true;
            } else if let Some((on, adds)) = conditional(*ty, &p, u, &hands, esper.map_or(0, |e| e.mst)) {
                for (i, v) in adds.into_iter().filter(|a| a.1 != 0) {
                    match &on {
                        Ok(()) if *ty == 19 => unarmed += v,
                        Ok(()) => t.v[i] += v,
                        Err(_) if !details => (),
                        Err(label) => *t.off.entry(label.clone()).or_default().entry(i).or_default() += v,
                    }
                }
            } else if details && !known {
                t.other.extend(describe(*ty, &p, id));
            }
        }
    }
    // `BattleUnit::getChainDamageLimitUpRate`: only "Master Dual Wield" adds to the others.
    let chain = chain_max.max(chain_sum);
    t.chain_cap = if master_dual { 400 } else { 200 };
    t.v[CHAIN] = match (master_dual, true_dual) {
        (true, true) => 400,
        (true, false) => 200 + chain,
        (false, true) => 200,
        _ => chain,
    };
    (t, unarmed)
}

fn finish(u: &Unit, gear: &[Option<&Item>], mut t: Totals, unarmed: i32) -> Totals {
    let (card, esper) = (gear.get(6).copied().flatten(), gear.get(7).copied().flatten());
    for i in gear.iter().take(8).flatten() {
        (0..8).for_each(|e| (t.v[RES + e] += i.res[e], t.v[AILS + e] += i.ail[e]).0);
        t.v[AILS + 11] += i.death;
        t.v[HIT] += i.hit;
    }
    (0..8).for_each(|e| (t.v[RES + e] += u.res[e], t.v[AILS + e] += u.ail[e]).0);
    let raw = |i: usize| t.v[i].min(cap(i, u.nv == 2));
    let mut stats = [0; 6];
    for (s, stat) in stats.iter_mut().enumerate() {
        let base = u.base[s] + card.map_or(0, |c| c.stats[s]);
        let pct = raw(PCT + s) + u.lead[s] + if s == 0 { unarmed } else { 0 };
        let mut eq: i32 = gear.iter().take(6).flatten().map(|i| i.stats[s]).sum();
        eq = percent(eq, raw(DH + s).max(0));
        eq = percent(eq, raw(DW + s).max(0));
        let grant = (100 + raw(ESP + s)).clamp(0, 300);
        let total = percent(base, pct) + eq + raw(FLAT + s) + esper.map_or(0, |e| e.stats[s] * grant / 10000);
        *stat = total.max(1);
    }
    t.v[FIN..].copy_from_slice(&stats);
    t.v[PCT] += unarmed;
    t
}

/// Shown value of a total: capped.
fn capped(t: &Totals, i: usize, u: &Unit) -> i32 {
    t.v[i].min(t.cap(i, u))
}

/// `UnitEquipUtil::checkEquipCondition` for worn-item conditions "6@KIND:ID[@1 = or]"
/// (21 equipment, 22 materia) and "8@ESPER".
fn worn_ok(cond: &str, gear: &[Option<&Item>]) -> bool {
    conditions(cond, |ty, v| match ty {
        6 => gear.iter().flatten().any(|i| Some(&i.mst) == v.get(1) && (i.kind == MATERIA) == (v[0] == 22) && i.kind <= MATERIA),
        8 => gear.iter().flatten().any(|i| i.kind == ESPER && Some(&i.mst) == v.first()),
        _ => true,
    })
}

/// Comma list of TYPE@VALUES[@OP]: an entry without OP 1 must hold; OP 1 entries: one is enough.
fn conditions(cond: &str, ok: impl Fn(i32, &[i32]) -> bool) -> bool {
    let mut any = None;
    for c in cond.split(',').filter(|c| !c.is_empty()) {
        let f: Vec<&str> = c.split('@').collect();
        let hold = ok(int(f[0]), &ints(f.get(1).unwrap_or(&""), ':'));
        match f.get(2).map(|o| int(o)) {
            Some(1) if hold => return true,
            Some(1) => any = Some(false),
            _ if !hold => return false,
            _ => any = Some(true),
        }
    }
    any.unwrap_or(true)
}

/// Owner limit of an ability: unit series ids, or resolved rules after "2@" (one is
/// enough) or "&" (all).
fn owner_ok(owner: &str, u: &Unit) -> bool {
    match owner.strip_prefix("2@") {
        Some(rules) => rules.split(',').any(|r| rule_ok(r, u)),
        None if owner.starts_with('&') => owner[1..].split(',').all(|r| rule_ok(r, u)),
        None => owner.is_empty() || owner.split(',').any(|s| s.trim() == u.series),
    }
}

/// A rule "TYPE:x:VALUE...@TYPE:..." from F_RULE_MST: one part is enough.
fn rule_ok(rule: &str, u: &Unit) -> bool {
    rule.split('@').any(|part| {
        let f: Vec<&str> = part.split(':').collect();
        let v = f.get(2..).unwrap_or(&[]);
        let has = |s: &String| v.contains(&s.as_str());
        match int(f[0]) {
            1001 => has(&u.series),
            1003 => has(&u.game),
            1005 => has(&u.sex),
            1007 => has(&u.chara),
            1009 => u.nv == 0 && has(&u.rarity.to_string()),
            1015 => u.subcats.iter().any(has),
            1021 => u.cats.iter().any(has),
            _ => false,
        }
    })
}

/// Can the unit wear this (its own categories plus those its gear unlocks, item conditions)?
fn can_wear(u: &Unit, i: &Item, gear: &[Option<&Item>], skills: &Skills) -> bool {
    let opens = |s: &String, ty: i32| skills.get(s).filter(|s| owner_ok(&s.owner, u)).and_then(|s| s.fx.iter().find(|f| f.0 == ty)).map(|f| int(&f.1));
    match i.kind {
        MATERIA => i.skills.is_empty() || i.skills.iter().any(|s| skills.get(s).is_none_or(|s| owner_ok(&s.owner, u))),
        CARD => u.nv > 0,
        ESPER => true,
        _ => {
            let cat = u.equips.contains(&i.cat) || gear.iter().flatten().flat_map(|g| &g.skills).any(|s| opens(s, 5) == Some(i.cat));
            cat && conditions(&i.cond, |ty, v| {
                let has = |s: &str| v.contains(&int(s));
                match ty {
                    1 => has(&u.sex),
                    2 => has(&u.iid),
                    3 => has(&u.series),
                    4 => has(&u.chara),
                    5 => has(&u.game),
                    _ => true,
                }
            }) && i.cond.split(',').filter_map(|c| c.strip_prefix("7@")).all(|r| r.split('|').any(|r| rule_ok(r, u)))
        }
    }
}

// ---- loading --------------------------------------------------------------------------

/// The save plus every item and ability the request needs.
struct World<'a> {
    db: &'a Db,
    save: &'a str,
    roster: Vec<&'a str>,
    deck: Deck<'a>,
    /// Roster rows of the party in display order; the flag marks the leader (the member of type 0).
    party: Vec<(&'a str, bool)>,
    /// Esper id by the instance id of its party member.
    espers: HashMap<&'a str, &'a str>,
    items: HashMap<Key<'a>, Item>,
    skills: Skills,
}

/// Kind (0 = equipment) and save key: item id, user card id or esper id.
type Key<'a> = (u8, &'a str);

impl<'a> World<'a> {
    fn new(db: &'a Db, save: &'a str, deck: Deck<'a>) -> Self {
        let (roster, slots) = (members(part(save, "roster")), members(deck.espers));
        let mut rows = members(deck.members);
        rows.sort_by_key(|m| int(raw(m, "disp_order")));
        let (mut party, mut espers) = (Vec::new(), HashMap::new());
        for m in rows {
            let id = raw(m, "instance_id");
            party.extend(roster.iter().find(|u| raw(u, "instance_id") == id).map(|u| (*u, raw(m, "member_type") == "0")));
            espers.extend(slots.get(int(raw(m, "disp_order")) as usize).map(|e| (id, e.trim_matches('"'))));
        }
        World { db, save, roster, deck, party, espers, items: HashMap::new(), skills: HashMap::new() }
    }
    fn unit_name(&self, u: &str) -> String {
        self.db.name("unit", raw(u, "master_id"))
    }
    /// Worn things of a roster row, per slot.
    fn worn(&self, u: &'a str, shift: bool) -> Vec<Option<Key<'a>>> {
        let worn = wear(self.deck, u);
        let set = |k: &str| part(worn, &if shift { format!("shift_{k}") } else { k.into() });
        let some = |kind: u8, id: &'a str| (!["", "0"].contains(&id)).then_some((kind, id));
        let equip = set("equipment");
        let mut g: Vec<_> = (1..=6).map(|s| some(0, raw(equip, &s.to_string()))).collect();
        // The Brave Shift form keeps the card unless it was given one of its own.
        let card = Some(set("vision_card")).filter(|c| !c.is_empty()).unwrap_or(part(worn, "vision_card"));
        g.push(some(CARD, card_ids(card).1));
        g.push(self.espers.get(raw(u, "instance_id")).and_then(|e| some(ESPER, e)));
        g.extend(members(set("materia")).into_iter().map(|m| some(MATERIA, m.trim_matches('"'))));
        g
    }

    /// Definition of a rule for `rule_ok`.
    fn rule(&self, id: &str) -> String {
        col(&self.db.mst("RULE", "Nd1B6ioG").get(id), "Pzn5h0Ga")
    }

    fn load_items(&mut self, want: &HashSet<Key<'a>>) {
        let db = self.db;
        let mut items = HashMap::new();
        for &(kind, id) in want.iter().filter(|w| w.0 == 0) {
            let l = db.mst("EQUIP_ITEM", "J1YX9kmM").get(id);
            let death = ints(&col(&l, "zPu2iUK8"), ':');
            let cond = col(&l, "t5Q4wZ7v");
            items.insert((kind, id), Item {
                mst: int(id),
                name: db.name("gear", id),
                kind: int(&col(&l, "znGsI4f8")) as u8,
                cat: int(&col(&l, "8DZGF4Nn")),
                two_handed: is(&l, "fUnkv59o", "1"),
                stats: EQUIP_COLS.map(|c| int(&col(&l, c))),
                hit: int(&col(&l, "ECbv61DK")),
                elem: array(&col(&l, "Jn6BbR2P")),
                res: array(&col(&l, "hn42BL3Q")),
                ail: array(&col(&l, "D9Nb7jgd")),
                death: if death.first() == Some(&1) { death.get(1).copied().unwrap_or(100) } else { 0 },
                variance: col(&l, "u2I6pR9T").replace(',', "-"),
                cond: cond.strip_prefix("7@").map_or(cond.clone(), |r| format!("7@{}", r.split(':').map(|r| self.rule(r)).collect::<Vec<_>>().join("|"))),
                skills: list(&l, "t42Xb3jV"),
                fifth: false,
            });
        }
        for &(kind, id) in want.iter().filter(|w| w.0 == MATERIA) {
            let l = db.mst("MATERIA", "H5jBL0Vf").get(id);
            items.insert((kind, id), Item { mst: int(id), name: db.name("materia", id), kind, skills: list(&l, "t42Xb3jV"), fifth: is(&l, "g5bs7Y4j", "1"), ..Default::default() });
        }
        for c in members(part(self.save, "vision_cards")) {
            let (key, id, lv) = ((CARD, raw(c, "user_vc_id")), raw(c, "vc_id"), int(raw(c, "level")).max(1));
            if !want.contains(&key) {
                continue;
            }
            let l = db.mst("VISION_CARD", "5giCMUd2").get(id);
            let learn = db.mst("VISION_CARD_LV_ACQUIRE", "5giCMUd2").all(id);
            items.insert(key, Item {
                mst: int(id),
                name: format!("{} lv{lv}", db.name("card", id)),
                kind: CARD,
                stats: grown(&l, growth(db, "VISION_CARD_GROW", &l, lv)),
                res: array(&col(&l, "hn42BL3Q")),
                ail: array(&col(&l, "D9Nb7jgd")),
                skills: learn.iter().filter(|a| int(&col(a, "7wV3QZ80")) <= lv).flat_map(|a| list(a, "1Zsh27mS")).collect(),
                ..Default::default()
            });
        }
        for b in members(part(self.save, "beasts")) {
            let (id, rarity) = (raw(b, "esper_id"), raw(b, "rarity"));
            if !want.contains(&(ESPER, id)) {
                continue;
            }
            let Some(l) = db.mst("BEAST_STATUS", "Iwfx42Wo").all(id).into_iter().find(|l| is(l, "9fW0TePj", rarity)) else { continue };
            let lv = int(raw(b, "level")).min(int(&col(&l, "aU3o2D4t")));
            let mut e = Item {
                mst: int(id),
                name: format!("{} {rarity}* lv{lv}", db.name("esper", id)),
                kind: ESPER,
                stats: grown(&l, growth(db, "BEAST_GROW", &l, lv)),
                res: array(&col(&l, "hn42BL3Q")),
                ail: array(&col(&l, "D9Nb7jgd")),
                ..Default::default()
            };
            let board = board_mask(b);
            for p in db.mst("BEAST_BOARD_PIECE", "Iwfx42Wo").all(id).iter().filter(|l| board_bit(board, int(&col(l, "xFsTMd83")))) {
                let v = int(&col(p, "Hxy8VP56"));
                match int(&col(p, "5oQ2TBpX")) as usize {
                    t @ 10..=15 => e.stats[HMADMS[t - 10]] += v,
                    t @ 100..=107 => e.res[t - 100] += v,
                    21 => e.skills.push(v.to_string()),
                    _ => {}
                }
            }
            items.insert((ESPER, id), e);
        }
        self.items = items;
    }

    fn load_skills<'u>(&mut self, units: impl IntoIterator<Item = &'u Unit>) {
        let want: HashSet<&String> = units.into_iter().flat_map(|u| &u.skills).chain(self.items.values().flat_map(|i| &i.skills)).collect();
        let rules = |ids: &str| ids.split([',', '@']).map(|r| self.rule(r)).filter(|r| !r.is_empty()).collect::<Vec<_>>().join(",");
        let mut skills = Skills::new();
        for id in want {
            let l = self.db.mst("ABILITY", "Ga5V42LZ").get(id);
            if is(&l, "KosY4a18", "1") {
                let owner = col(&l, "6p90IFnC");
                skills.insert(id.clone(), Skill {
                    owner: owner.strip_prefix("2@").map_or(owner.clone(), |r| format!("2@{}", rules(r))),
                    cond: col(&l, "t5Q4wZ7v"),
                    stacks: is(&l, "z1q8AIXD", "1"),
                    fx: col(&l, "2kq0BpnD").split('@').map(int).zip(col(&l, "Ha9G5sCS").split('@').map(String::from)).collect(),
                });
            }
        }
        // Card abilities for certain units: "a,b" = all rules, "a@b" = one of them. Kept as a
        // copy of the ability with these owner rules, because the wearer decides.
        let cards: HashSet<i32> = self.items.values().filter(|i| i.kind == CARD).map(|i| i.mst).collect();
        let mut limited = Vec::new();
        for card in cards {
            for l in self.db.mst("VISION_CARD_ABILITY_ACT_COND", "5giCMUd2").all(&card.to_string()) {
                let cond = col(&l, "9qQg2zjH");
                let need = rules(&cond);
                for id in list(&l, "a4hXTIm0").into_iter().filter(|_| !need.is_empty()) {
                    let Some(s) = skills.get(&id) else { continue };
                    let copy = Skill { owner: format!("{}{need}", if cond.contains(',') { "&" } else { "2@" }), cond: s.cond.clone(), stacks: s.stacks, fx: s.fx.clone() };
                    skills.insert(format!("{id}/{card}"), copy);
                    limited.push((card, id));
                }
            }
        }
        for (card, id) in limited {
            for i in self.items.values_mut().filter(|i| i.kind == CARD && i.mst == card) {
                i.skills.iter_mut().filter(|s| **s == id).for_each(|s| *s = format!("{id}/{card}"));
            }
        }
        self.skills = skills;
    }

    /// The effects that are not totals with the game's texts, each line once.
    fn texts(&self, other: &[(String, String)]) -> Vec<String> {
        let text = |s: &str| {
            let id = s.split('/').next().unwrap_or(s);
            let t = self.db.text("ABILITY_EXPLAIN_SHORT", "MST_ABILITY_SHORTDESCRIPTION_", id).replace("<br>", " ");
            if t.is_empty() || t.starts_with("Refer to") { self.db.skill_name(id) } else { t }
        };
        let mut seen = HashSet::new();
        other.iter().map(|(pre, s)| pre.clone() + text(s).trim()).filter(|t| !t.is_empty() && seen.insert(t.clone())).collect()
    }

    /// Roster rows with their base stats, learned abilities and leader bonus.
    fn units(&self, picks: &[(&str, bool)], shift: bool) -> Vec<Unit> {
        let db = self.db;
        let row = |id: &str| db.mst("UNIT", "3HriTp6B").get(id);
        let lead = self.party.iter().find(|p| p.1).map_or(String::new(), |p| row(raw(p.0, "master_id")));
        let lead = db.mst("LEADER_SKILL", "Uv6Rj1b0").get(&col(&lead, "Uv6Rj1b0"));
        let bonus = db.mst("ABILITY", "Ga5V42LZ").get(&col(&lead, "Ga5V42LZ"));
        let mut out: Vec<Unit> = Vec::new();
        for (u, leader) in picks {
            let id = raw(u, "master_id");
            let mut l = row(id);
            if l.is_empty() {
                continue;
            }
            // The Brave Shift form is the other master row of the same Neo Vision group.
            let group = col(&l, "JPW8Vs40");
            let form = Some(&group).filter(|g| shift && *g != "0").and_then(|g| db.mst("UNIT", "3HriTp6B").rows("JPW8Vs40", g).into_iter().find(|l| is(l, "I3SKJ4q0", "1")));
            let name = self.unit_name(u) + if form.is_some() { " (shift)" } else { "" };
            l = form.unwrap_or(l);
            let lv = int(raw(u, "level"));
            let base = grown(&l, growth(db, "UNIT_GROW", &l, lv));
            let mut x = Unit::from_row(&l, id, name, lv, base, *leader);
            if self.party.iter().any(|p| std::ptr::eq(p.0, *u)) {
                x.lead = leader_bonus(&col(&lead, "SVT5aU9n"), &col(&bonus, "2kq0BpnD"), &col(&bonus, "Ha9G5sCS"), &x.cats);
            }
            // Over-levels (1% of the unit's own stats each), pots (with what the doors allow), EX bonus
            // and NV EX levels are separate parts of the base.
            let ex = int(raw(u, "nv_ex_level"));
            let over = int(raw(u, "limit_ex_level"));
            x.base.iter_mut().for_each(|b| *b += *b * over / 100);
            let mut add = |v: &[i32]| HMADMS.iter().zip(v).for_each(|(s, v)| x.base[*s] += v);
            for k in ["stat_pots", "exbonus_stats"] {
                add(&members(part(u, k)).into_iter().map(int).collect::<Vec<_>>());
            }
            if ex > 0 {
                let steps = db.mst("NV_EX_CLASS_UP", "JPW8Vs40").all(&group);
                steps.iter().filter(|l| (1..=ex).contains(&int(&col(l, "f8vk4JrD")))).for_each(|l| add(&array::<6>(&col(l, "3X2V5mxS"))));
            }
            let first = row(raw(u, "first_get_unit_id"));
            x.skills = self.learned(u, &x, ex, if first.is_empty() { x.rarity } else { int(&col(&first, "9fW0TePj")) });
            out.push(x);
        }
        out
    }

    /// Abilities learned by rarity, level, NV type and EX level, after enhancements.
    fn learned(&self, u: &str, x: &Unit, ex: i32, first_rarity: i32) -> Vec<String> {
        let of_unit = |path: [&str; 2]| part(path.iter().fold(self.save, |j, k| part(j, k)), raw(u, "instance_id"));
        let got = members(part(of_unit(["exvius_exbonus", "units"]), "details"));
        let bonus: HashSet<String> = got.iter().filter_map(|d| d.split_once(':')).filter(|d| int(d.1.trim_matches([' ', '"'])) > 0)
            .map(|d| self.db.mst("UNIT_EX_BONUS", "L3Nx1Jpb").get(d.0.trim_matches([' ', '"']))).filter(|l| is(l, "xm7c08IS", "7")).map(|l| col(&l, "xHZj7Va5")).collect();
        let mut ids: Vec<String> = Vec::new();
        for l in self.db.mst("UNIT_SERIES_LV_ACQUIRE", "woghJa61").all(&x.series) {
            let n = |k: &str| int(&col(&l, k));
            let (rarity, nv) = (n("2EusAP6T"), n("5Mgpv8hJ"));
            let level = first_rarity < x.rarity && rarity != x.rarity || n("7wV3QZ80") <= x.lv;
            if rarity > x.rarity || nv > x.nv || !level || n("f8vk4JrD") > ex {
                continue;
            }
            for a in list(&l, "1Zsh27mS") {
                if !ids.contains(&a) && (n("59kRbpKz") != 1 || bonus.contains(&a)) {
                    ids.push(a);
                }
            }
        }
        let better = of_unit(["exvius_sublimation", "skills"]);
        ids.into_iter().map(|a| Some(raw(better, &a)).filter(|b| !b.is_empty()).map_or(a.clone(), String::from)).collect()
    }

    fn gear(&self, u: &'a str, x: &Unit, shift: bool) -> Gear<'_> {
        let mut g: Gear = self.worn(u, shift).iter().map(|w| self.items.get(w.as_ref()?)).collect();
        g.resize(8 + x.materia, None);
        g
    }
}

/// Leader skill % by stat. Effect i applies to units of category list i ("a:b&c" = (a or b)
/// and c). Type 1001: the best counts; type 20001 adds, and needs its own category list too.
fn leader_bonus(cats: &str, types: &str, params: &str, unit: &[String]) -> [i32; 6] {
    let has = |c: &str| unit.iter().any(|u| u == c);
    let (mut best, mut sum) = ([0; 6], [0; 6]);
    for ((c, ty), p) in cats.split('@').zip(types.split('@')).zip(params.split('@')) {
        let p = P(p.split(',').collect());
        if !c.split('&').all(|c| c.split(':').any(has)) {
            continue;
        }
        for s in 0..6 {
            match int(ty) {
                1001 => best[s] = p.n(s).max(best[s]),
                20001 if p.0.get(6).is_some_and(|c| c.split(':').any(has)) => sum[s] += p.n(s),
                _ => {}
            }
        }
    }
    std::array::from_fn(|s| best[s] + sum[s])
}

// ---- output ---------------------------------------------------------------------------

/// Final stats in the game's order.
fn main_stats(t: &Totals) -> String {
    HMADMS.iter().map(|s| format!("{}{}", ST[*s].to_uppercase(), t.v[FIN + s])).collect::<Vec<_>>().join(" ")
}

fn gear_line(g: &[Option<&Item>]) -> String {
    let name = |i: usize| g[i].map_or("-", |x| x.name.as_str());
    let mut o: Vec<String> = SLOTS.iter().enumerate().map(|(i, s)| format!("{} {}", s.0, name(i))).collect();
    if g.len() > 8 {
        o.push(format!("materia {}", (8..g.len()).map(name).collect::<Vec<_>>().join(", ")));
    }
    o.join("; ")
}

fn signed(i: usize, v: i32) -> String {
    let n = stat_name(i);
    n.strip_suffix('%').map_or(format!("{n}{v:+}"), |n| format!("{n}{v:+}%"))
}

fn detail(w: &World, u: &Unit, g: &Gear, t: &Totals) -> String {
    let rank = match u.nv { 1 => "NV".into(), 2 => "NV+".into(), _ => format!("{}*", u.rarity) };
    let mut o = format!("{} {} {rank} lv{}/{}{}\n", u.iid, u.name, u.lv, u.max, if u.leader { " leader" } else { "" });
    let _ = writeln!(o, "{}", gear_line(g));
    // Total = base, passive % and everything that no % applies to.
    let parts = HMADMS.iter().map(|&s| {
        let base = u.base[s] + g[6].map_or(0, |c| c.stats[s]);
        let pct = capped(t, PCT + s, u) + u.lead[s];
        let rest = t.v[FIN + s] - percent(base, pct);
        let mut p = format!("{}{} ({base}", ST[s].to_uppercase(), t.v[FIN + s]);
        if pct != 0 { let _ = write!(p, "{pct:+}%"); }
        if rest != 0 { let _ = write!(p, "{rest:+}"); }
        p + ")"
    });
    let _ = writeln!(o, "{}", parts.collect::<Vec<_>>().join(" "));
    let show = |i: usize| match (t.v[i], t.cap(i, u)) {
        (v, c) if v > c => format!("{c}(+{} over)", v - c),
        (v, _) => v.to_string(),
    };
    let limit = |c: i32| if c == NONE { String::new() } else { format!(" (cap {c})") };
    for (start, names, _, title) in GROUPS.iter().filter(|g| g.0 != KP && g.0 != KM) {
        let v: Vec<String> = (0..names.len()).filter(|i| t.v[start + i] != 0).map(|i| format!("{} {}", names[i], show(start + i))).collect();
        if !v.is_empty() {
            let _ = writeln!(o, "{title}{}: {}", limit(t.cap(*start, u)), v.join(" "));
        }
    }
    // Killers: physical/magic; a value that most races share is given once.
    let kill: Vec<String> = (0..12).map(|i| format!("{}/{}", show(KP + i), show(KM + i))).collect();
    let common = kill.iter().max_by_key(|k| kill.iter().filter(|x| x == k).count()).filter(|k| kill.iter().filter(|x| x == k).count() > 6);
    let zero = common.is_none_or(|k| k == "0/0");
    let mut v: Vec<String> = (0..12).filter(|i| Some(&kill[*i]) != common && kill[*i] != "0/0" || !zero && kill[*i] == "0/0").map(|i| format!("{} {}", TRIBE[i], kill[i])).collect();
    if let Some(k) = common.filter(|_| !zero) {
        v.push(format!("{} {k}", if v.is_empty() { "all" } else { "others" }));
    }
    if !v.is_empty() {
        let _ = writeln!(o, "killer phys/mag{}: {}", limit(t.cap(KP, u)), v.join(" "));
    }
    let singles: Vec<String> = (ONE..FIN).filter(|i| t.v[*i] != 0).map(|i| {
        let c = t.cap(i, u);
        format!("{} {}{}", stat_name(i), show(i), if c == NONE || t.v[i] > c { String::new() } else { format!("/{c}") })
    }).collect();
    if !singles.is_empty() {
        let _ = writeln!(o, "{}", singles.join(", "));
    }
    for i in g.iter().take(2).flatten().filter(|i| i.kind == HAND) {
        let el: Vec<&str> = (0..8).filter(|e| i.elem[*e] != 0).map(|e| ELEM[e]).collect();
        let _ = writeln!(o, "{}: {}{}{} dmg {}%", i.name, if i.two_handed { "two-handed " } else { "" }, cat_name(i.cat), if el.is_empty() { String::new() } else { format!(" {}", el.join("/")) }, i.variance);
    }
    for (label, adds) in &t.off {
        let label = label.strip_prefix("esper ").map_or(label.clone(), |ids| format!("esper {}", ids.split('/').map(|b| w.db.name("esper", b)).collect::<Vec<_>>().join("/")));
        let _ = writeln!(o, "if {label}: {}", adds.iter().map(|(i, v)| signed(*i, *v)).collect::<Vec<_>>().join(" "));
    }
    w.texts(&t.other).iter().for_each(|x| { let _ = writeln!(o, "- {x}"); });
    o
}

/// Owned things that raise the wanted totals of a unit, best first, then what it wears for them.
fn suggest(w: &World, u: &Unit, g: &Gear, want: &[usize], q: &str) -> String {
    let owner = w.owners();
    let value = |g: &[Option<&Item>]| {
        let t = totals(u, g, &w.skills);
        want.iter().map(|i| capped(&t, *i, u)).collect::<Vec<i32>>() // what is over a cap gains nothing
    };
    let sum = |v: &[i32]| v.iter().sum::<i32>();
    let join = |v: &[i32], plus: bool| v.iter().map(|x| if plus { format!("{x:+}") } else { x.to_string() }).collect::<Vec<_>>().join("/");
    let worn = totals(u, g, &w.skills);
    let names: Vec<String> = want.iter().map(|i| {
        let c = worn.cap(*i, u);
        stat_name(*i) + &if c == NONE { String::new() } else { format!(" (cap {c})") }
    }).collect();
    let now = value(g);
    let change = |to: &[i32], from: &[i32]| to.iter().zip(from).map(|(a, b)| a - b).collect::<Vec<i32>>();
    let mut o = format!("{} {} {}\n{}\n", u.name, names.join("/"), join(&now, false), gear_line(g));
    let without = |s: usize| { let mut e = g.clone(); e[s] = None; e };
    // Per slot kind: the slot that is lost with the least harm.
    let mut free: HashMap<(u8, bool), usize> = HashMap::new();
    let mut slots: Vec<usize> = (0..g.len()).collect();
    slots.sort_by_key(|s| (-sum(&value(&without(*s))), g[*s].is_some()));
    slots.into_iter().for_each(|s| { free.entry(slot_kind(s)).or_insert(s); });
    let mut groups = Vec::new();
    w.db.mst("MATERIA_LIMIT", "H5jBL0Vf").each(|l| groups.push((ints(&col(l, "H5jBL0Vf"), ','), int(&col(l, "cNSmWmn1")))));
    let (mut found, mut kept) = (Vec::new(), Vec::new());
    for (key, i) in &w.items {
        let mine: Vec<usize> = (0..g.len()).filter(|s| g[*s].is_some_and(|x| std::ptr::eq(x, i))).collect();
        let who = owner.get(key);
        // What wearing it in a slot would change; None: impossible there.
        let try_in = |slot: usize| {
            let base = without(slot);
            let full = groups.iter().any(|(ids, n)| i.kind == MATERIA && ids.contains(&i.mst) && base.iter().flatten().filter(|x| x.kind == MATERIA && ids.contains(&x.mst)).count() as i32 >= *n);
            if full || !can_wear(u, i, &base, &w.skills) {
                return None;
            }
            let mut with = base;
            with[slot] = Some(i);
            // A two-handed weapon needs both hands.
            if slot < 2 && (i.two_handed && i.kind == HAND || with[1 - slot].is_some_and(|x| x.kind == HAND && x.two_handed)) {
                with[1 - slot] = None;
            }
            (!totals(u, &with, &w.skills).overarmed).then(|| (change(&value(&with), &now), slot))
        };
        let slots = if i.kind == HAND { vec![1, 0] } else { free.get(&(i.kind, i.fifth)).copied().into_iter().collect() };
        // A worn item counts against its empty slot, a further copy against the gear worn now.
        let more = who.map_or(1, |w| w.0) > mine.len() as i32;
        let best = slots.into_iter().filter(|_| more).filter_map(try_in).max_by_key(|x| sum(&x.0));
        let worn_gain = mine.first().map(|s| (change(&now, &value(&without(*s))), *s));
        for (kept_one, (gain, slot)) in [(false, best), (true, worn_gain)].into_iter().filter_map(|(k, x)| Some((k, x?))) {
            if sum(&gain) <= 0 {
                continue;
            }
            let mut worn: Vec<&str> = who.map_or(Vec::new(), |w| w.1.iter().map(String::as_str).collect());
            worn.sort_unstable();
            let (some, more) = worn.split_at(worn.len().min(4));
            let more = if more.is_empty() { String::new() } else { format!(" and {} more", more.len()) };
            let left = who.map_or(0, |w| w.0 - w.1.len() as i32);
            let place = if i.kind == HAND || i.kind == SHIELD { "hand" } else { SLOTS.get(slot).map_or(if i.fifth { "fifth materia" } else { "materia" }, |s| s.0) };
            let free = if left > 0 && !kept_one { format!(" free{}", if left > 1 { format!(" x{left}") } else { String::new() }) } else { String::new() };
            let (list, mark) = if kept_one { (&mut kept, "worn ") } else { (&mut found, "") };
            list.push((-sum(&gain), format!("{mark}{} {place} {}{free}{}\n", join(&gain, true), i.name, if some.is_empty() { String::new() } else { format!(" [{}{more}]", some.join(", ")) })));
        }
    }
    found.sort();
    kept.sort();
    if found.is_empty() {
        let _ = writeln!(o, "nothing owned raises {q} more");
    }
    const MAX: usize = 60;
    found.iter().take(MAX).for_each(|f| o += &f.1);
    if found.len() > MAX {
        let _ = writeln!(o, "{} weaker ones not shown", found.len() - MAX);
    }
    kept.iter().for_each(|k| o += &k.1);
    o
}

impl<'a> World<'a> {
    /// Stock only. Stored parties may reference the same copy.
    fn inventory(&self) -> HashMap<Key<'a>, (i32, Vec<String>)> {
        let mut m: HashMap<Key<'a>, (i32, Vec<String>)> = HashMap::new();
        let mut own = |kind: u8, id: &'a str, n: i32| m.entry((kind, id)).or_default().0 += n;
        let inv = part(self.save, "inventory");
        members(part(inv, "equipment")).iter().for_each(|i| own(0, raw(i, "item_id"), int(raw(i, "count"))));
        members(part(inv, "items")).iter().filter(|i| raw(i, "item_type") == "22").for_each(|i| own(MATERIA, raw(i, "item_id"), int(raw(i, "count"))));
        members(part(self.save, "vision_cards")).iter().for_each(|c| own(CARD, raw(c, "user_vc_id"), 1));
        members(part(self.save, "beasts")).iter().for_each(|b| own(ESPER, raw(b, "esper_id"), 1));
        m
    }

    fn owners(&self) -> HashMap<Key<'a>, (i32, Vec<String>)> {
        let mut m = self.inventory();
        for u in &self.roster {
            let name = self.unit_name(u);
            let mut set: Vec<Key> = self.worn(u, false).into_iter().flatten().collect();
            // The same piece in the Brave Shift set is one piece.
            let mut same = set.clone();
            for w in self.worn(u, true).into_iter().flatten() {
                match same.iter().position(|x| *x == w) {
                    Some(i) => drop(same.swap_remove(i)),
                    None => set.push(w),
                }
            }
            for w in set {
                m.entry(w).or_default().1.push(name.clone());
            }
        }
        // Worn things are always owned, also when the inventory does not list them.
        m.values_mut().for_each(|v| v.0 = v.0.max(v.1.len() as i32));
        m
    }
}

/// Answer of `st` for the game directory `root`.
pub fn stats_in(root: &str, q: &str) -> String {
    let Ok(save) = std::fs::read_to_string(format!("{root}/state/campaign.json")) else { return "!no save\n".into() };
    let db = Db::new(root.into());
    let word = q.split_whitespace().next().unwrap_or("");
    let dv = word.strip_prefix("dv").filter(|n| n.bytes().all(|b| b.is_ascii_digit()));
    let q = if dv.is_some() { q.trim_start()[word.len()..].trim_start() } else { q };
    let Some(deck) = deck(&save, dv) else { return format!("!no Dark Visions party {}\n", dv.unwrap_or("")) };
    let mut w = World::new(&db, &save, deck);
    let (q, stat) = q.rsplit_once('+').map_or((q.trim(), None), |(a, b)| (a.trim(), Some(b.trim())));
    let (q, shift) = q.strip_suffix(" shift").map_or((q, false), |q| (q.trim(), true));
    let want = stat.map(find_stat).unwrap_or_default();
    if stat.is_some() && (want.is_empty() || q.is_empty()) {
        let names = |v: &[&str]| v.join(" ");
        return format!("!st UNIT +STAT; stats: {} atk.dh atk.dw(..spr) {} {} {} {}\n", names(ST), names(&SINGLE.iter().map(|s| s.0).collect::<Vec<_>>()), names(&TRIBE), names(&ELEM), names(&BAD));
    }
    // Worn or owned things first, then abilities, then the pure calculation.
    // "NAME#2" is the second owned unit that matches.
    let (q, nth) = q.split_once('#').map_or((q, 1), |(q, n)| (q.trim(), int(n).max(1) as usize));
    let mut picks = if q.is_empty() && nth == 1 { w.party.clone() } else { w.find(q) };
    let mut also = String::new();
    if !q.is_empty() || nth > 1 {
        if picks.len() > 1 {
            let others = picks.iter().enumerate().filter(|(i, _)| i + 1 != nth).take(8);
            also = format!("also: {}\n", others.map(|(i, p)| format!("#{} {} lv{}", i + 1, w.unit_name(p.0), raw(p.0, "level"))).collect::<Vec<_>>().join(", "));
        }
        picks = picks.into_iter().skip(nth - 1).take(1).collect();
    }
    if picks.is_empty() {
        return format!("!no owned unit: {q}\n");
    }
    let units = w.units(&picks, shift);
    let mut wanted: HashSet<Key> = picks.iter().flat_map(|(u, _)| w.worn(u, shift)).flatten().collect();
    if stat.is_some() {
        wanted.extend(w.owners().into_keys());
    }
    w.load_items(&wanted);
    w.load_skills(&units);
    let mut o = String::new();
    for (i, (u, (row, _))) in units.iter().zip(&picks).enumerate() {
        let g = w.gear(row, u, shift);
        let t = totals(u, &g, &w.skills);
        if stat.is_some() {
            o = also.clone() + &suggest(&w, u, &g, &want, stat.unwrap_or(""));
        } else if q.is_empty() && nth == 1 {
            let _ = writeln!(o, "{} {} lv{}{} {} | {}", i + 1, u.name, u.lv, if u.leader { " leader" } else { "" }, main_stats(&t), gear_line(&g));
        } else {
            o = also.clone() + &detail(&w, u, &g, &t);
        }
    }
    o
}

impl<'a> World<'a> {
    /// Owned units a query names: a party slot 1-6, else by name part or unit id; members of
    /// the party first, then exact names, then high levels.
    fn find(&self, q: &str) -> Vec<(&'a str, bool)> {
        if let Some(p) = q.parse::<usize>().ok().and_then(|n| self.party.get(n.checked_sub(1)?)) {
            return vec![*p];
        }
        let q = q.to_lowercase();
        let mut hits: Vec<_> = self.roster.iter().filter_map(|u| {
            let name = self.unit_name(u).to_lowercase();
            let slot = self.party.iter().find(|p| std::ptr::eq(p.0, *u));
            (name.contains(&q) || raw(u, "master_id") == q).then(|| ((slot.is_none(), name != q, -int(raw(u, "level"))), *u, slot.is_some_and(|s| s.1)))
        }).collect();
        hits.sort_by_key(|h| h.0);
        hits.into_iter().map(|h| (h.1, h.2)).collect()
    }
}

/// `st [dvN] [UNIT [shift]] [+STAT]`
pub fn stats(q: &str) -> String {
    stats_in(&package_dir(), q)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(fx: &[(i32, &str)]) -> Skill {
        Skill { owner: String::new(), cond: String::new(), stacks: true, fx: fx.iter().map(|f| (f.0, f.1.to_string())).collect() }
    }

    fn item(kind: u8, cat: i32, atk: i32, skills: &[&str]) -> Item {
        Item { kind, cat, stats: [atk, 0, 0, 0, 0, 0], skills: skills.iter().map(|s| s.to_string()).collect(), ..Default::default() }
    }

    fn unit(skills: &[&str]) -> Unit {
        Unit { base: [100; 6], series: "7".into(), skills: skills.iter().map(|s| s.to_string()).collect(), ..Default::default() }
    }

    #[test]
    fn doublehand_needs_one_weapon_and_an_empty_hand() {
        let skills = Skills::from([("dh".into(), skill(&[(13, "50,25,2"), (1, "20,0,0,0,10,0")]))]);
        let (sword, shield, u) = (item(HAND, 2, 80, &[]), item(SHIELD, 30, 0, &[]), unit(&["dh"]));
        let t = totals(&u, &[Some(&sword), None], &skills);
        assert_eq!((t.v[FIN], t.v[FIN + 4], t.v[HIT]), (240, 110, 25)); // 100 + 20% + 80 * 1.5
        let t = totals(&u, &[Some(&sword), Some(&shield)], &skills);
        assert_eq!(t.v[FIN], 200);
        assert_eq!(t.off["any weapon alone"][&DH], 50);
    }

    #[test]
    fn dual_wield_boost_needs_two_weapons_and_the_ability() {
        let skills = Skills::from([("boost".into(), skill(&[(69, "1,30")])), ("dual".into(), skill(&[(14, "none")]))]);
        let (a, b) = (item(HAND, 2, 100, &[]), item(HAND, 1, 50, &[]));
        assert_eq!(totals(&unit(&["boost", "dual"]), &[Some(&a), Some(&b)], &skills).v[FIN], 295);
        assert_eq!(totals(&unit(&["boost", "dual"]), &[Some(&a), None], &skills).v[FIN], 200);
        assert_eq!(totals(&unit(&["boost"]), &[Some(&a), Some(&b)], &skills).v[FIN], 250);
    }

    #[test]
    fn some_abilities_work_for_certain_units_only() {
        let u = unit(&[]);
        assert_eq!(["", "7", "8,7", "8, 7", "8"].map(|o| owner_ok(o, &u)), [true, true, true, true, false]);
    }

    #[test]
    fn only_a_master_dual_wielder_chains_past_the_limit() {
        let skills = Skills::from([("true".into(), skill(&[(81, "none")])), ("master".into(), skill(&[(106, "none")])), ("half".into(), skill(&[(98, "0,100,0,1")]))]);
        let (a, b) = (item(HAND, 2, 0, &[]), item(HAND, 2, 0, &[]));
        let limit = |s: &[&str], left: Option<&Item>| { let t = totals(&unit(s), &[Some(&a), left], &skills); (t.v[CHAIN], t.chain_cap) };
        assert_eq!(limit(&["half", "half", "half"], None), (300, 200));
        assert_eq!(limit(&["true", "half"], Some(&b)), (200, 200));
        assert_eq!(limit(&["master", "half"], Some(&b)), (300, 400));
        assert_eq!(limit(&["master", "true"], Some(&b)), (400, 400));
        assert_eq!(limit(&["master", "half"], None), (100, 200));
    }

    #[test]
    fn caps_depend_on_the_unit_and_do_not_hide_the_excess() {
        let skills = Skills::from([("big".into(), skill(&[(1, "700"), (22, "70")]))]);
        let mut u = unit(&["big"]);
        assert_eq!(totals(&u, &[], &skills).v[FIN], 500);
        u.nv = 2;
        assert_eq!(totals(&u, &[], &skills).v[FIN], 700);
        u.skills.push("big".into());
        let t = totals(&u, &[], &skills);
        assert_eq!((t.v[EVADE], capped(&t, EVADE, &u)), (140, 100));
    }

    #[test]
    fn abilities_that_do_not_stack_or_belong_to_others_are_left_out() {
        let mut once = skill(&[(24, "30")]);
        once.stacks = false;
        let mut other = skill(&[(24, "50")]);
        other.owner = "8,9".into();
        let skills = Skills::from([("once".into(), once), ("other".into(), other)]);
        let ring = item(5, 60, 0, &["once", "other"]);
        let gear = [None, None, None, None, Some(&ring), Some(&ring)];
        assert_eq!(totals(&unit(&[]), &gear, &skills).v[ONE + 2], 30);
    }

    #[test]
    fn killers_share_the_last_value_of_a_short_list() {
        let skills = Skills::from([("k".into(), skill(&[(11, "1&7&12,50&75,0"), (75, "2,7,100,25")]))]);
        let sword = item(HAND, 2, 0, &[]);
        let t = totals(&unit(&["k"]), &[Some(&sword)], &skills);
        assert_eq!((t.v[KP], t.v[KP + 6], t.v[KP + 11], t.v[KM + 6]), (50, 175, 75, 25));
        assert_eq!(find_stat("dragon"), [KP + 6, KM + 6, KL + 6]);
    }

    #[test]
    fn esper_passes_one_percent_plus_its_boosts() {
        let skills = Skills::from([("up".into(), skill(&[(63, "50,50,50,50,50,50,15")]))]);
        let (siren, mut bahamut) = (item(ESPER, 0, 5550, &[]), item(ESPER, 0, 5550, &[]));
        bahamut.mst = 15;
        let gear = |e| [None, None, None, None, None, None, None, Some(e)];
        assert_eq!(totals(&unit(&["up"]), &gear(&siren), &skills).v[FIN], 155);
        assert_eq!(totals(&unit(&["up"]), &gear(&bahamut), &skills).v[FIN], 183);
    }

    #[test]
    fn a_shifted_unit_keeps_the_card_unless_it_has_its_own() {
        let db = Db::new(String::new());
        let card = |own: &str| {
            let save = format!(r#"{{"roster": [{{"instance_id": "1"}}], "party": {{"active_deck": 9, "decks": [{{"id": 9, "loadouts": {{"1": {{"vision_card": "0-71"{own}}}}}}}]}}}}"#);
            let w = World::new(&db, &save, deck(&save, None).unwrap());
            [false, true].map(|shift| w.worn(w.roster[0], shift)[6].map(|k| k.1.to_string()))
        };
        assert_eq!(card(""), [Some("71".into()), Some("71".into())]);
        assert_eq!(card(r#", "shift_vision_card": "0-72""#), [Some("71".into()), Some("72".into())]);
    }

    #[test]
    fn board_and_leader_conditions() {
        assert!(!board_bit("78", 0) && board_bit("78", 1) && board_bit("78", 4) && !board_bit("78", 5) && !board_bit("78", 99));
        assert_eq!(leader_bonus("10:20&30", "1001", "1500", &["10".into()]), [0; 6]);
        let cats = ["10".to_string(), "20".to_string()];
        assert_eq!(leader_bonus("10@30:10&20@30", "1001@1001@1001", "100,0,50@80,60@900", &cats), [100, 60, 50, 0, 0, 0]);
    }

    /// A whole request on small tables. The numbers are those of the running game.
    #[test]
    fn party_unit_and_suggestion_from_tables() {
        let dir = std::env::temp_dir().join(format!("ffbe-stats-{}", std::process::id()));
        let put = |f: &str, s: &str| {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
        };
        // Some rows of the real tables do not start with their key column.
        put("data/static/mst_decoded/F_UNIT_MST.ndjson", r#"{"19ykfMgL":"1","3HriTp6B":"100000102","9fW0TePj":"2","woghJa61":"100000102","aU3o2D4t":"30","uk6Wh8mw":"1","yY7U9TsP":"2,41","em5hx4FX":"378,1144,900,450","L0MX7edB":"15,45,150,75","o7Ynu1XP":"14,41,65,32","6tyb58Kc":"13,40,65,32","Y9H6TWnv":"13,39,65,32","sa8Ewx3H":"12,37,65,32"}"#);
        put("data/static/mst_decoded/F_UNIT_GROW_MST.ndjson", r#"{"aU3o2D4t":"30","uk6Wh8mw":"1","7wV3QZ80":"6","UjKF93ok":"17"}"#);
        put("data/static/mst_decoded/F_UNIT_SERIES_LV_ACQUIRE_MST.ndjson", "{\"woghJa61\":\"100000102\",\"2EusAP6T\":\"0\",\"7wV3QZ80\":\"3\",\"1Zsh27mS\":\"100010\"}\n{\"woghJa61\":\"100000102\",\"2EusAP6T\":\"0\",\"7wV3QZ80\":\"7\",\"1Zsh27mS\":\"100010\"}\n");
        put("data/static/mst_decoded/F_ABILITY_MST.ndjson", r#"{"Ga5V42LZ": "100010", "2kq0BpnD": "1", "KosY4a18": "1", "z1q8AIXD": "1", "Ha9G5sCS": "0,0,0,0,10,0,0"}
{"Ga5V42LZ": "100020", "2kq0BpnD": "89", "KosY4a18": "1", "z1q8AIXD": "1", "Ha9G5sCS": "0,500,0,0,0,0"}"#);
        put("data/static/mst_decoded/F_MATERIA_MST.ndjson", r#"{"H5jBL0Vf": "500", "t42Xb3jV": "100020", "g5bs7Y4j": "1"}"#);
        put("data/static/mst_decoded/F_EQUIP_ITEM_MST.ndjson", "{\"J1YX9kmM\": \"302000100\", \"znGsI4f8\": \"1\", \"8DZGF4Nn\": \"2\", \"9NBV1XCS\": \"15\", \"u2I6pR9T\": \"105,125\"}\n{\"J1YX9kmM\": \"404000200\", \"znGsI4f8\": \"3\", \"8DZGF4Nn\": \"41\", \"Pn5w9dfh\": \"7\"}\n{\"J1YX9kmM\": \"301000100\", \"znGsI4f8\": \"1\", \"8DZGF4Nn\": \"2\", \"9NBV1XCS\": \"5\"}\n{\"J1YX9kmM\": \"302000300\", \"znGsI4f8\": \"1\", \"8DZGF4Nn\": \"2\", \"9NBV1XCS\": \"21\"}\n");
        put("data/static/text_decoded/F_TEXT_UNITS_NAME.ndjson", r#"{"key": "MST_UNIT_NAME_100000102", "v": ["Rain"]}"#);
        put("data/static/text_decoded/F_TEXT_ITEM_EQUIP_NAME.ndjson", "{\"key\": \"MST_EQUIP_ITEM_NAME_302000100\", \"v\": [\"Broadsword\"]}\n{\"key\": \"MST_EQUIP_ITEM_NAME_404000200\", \"v\": [\"Bronze Helm\"]}\n{\"key\": \"MST_EQUIP_ITEM_NAME_302000300\", \"v\": [\"Long Sword\"]}\n");
        put("data/static/mst_decoded/F_BEAST_STATUS_MST.ndjson", r#"{"Iwfx42Wo": "1", "9fW0TePj": "1", "aU3o2D4t": "30"}"#);
        put("data/static/text_decoded/F_TEXT_BEAST_NAME.ndjson", r#"{"key": "MST_BEAST_NAME_1", "v": ["Siren"]}"#);
        put("state/campaign.json", r#"{"roster": [{"instance_id": "1", "master_id": "100000102", "level": 6, "equipment": {"1": "302000100", "3": "0"}, "materia": ["0"], "vision_card": "", "shift_equipment": {"1": "302000100", "2": "302000300"}}],
            "party": {"active_deck": 9, "decks": [{"id": 9, "members": [{"member_type": 0, "disp_order": 0, "instance_id": "1"}]}]},
            "inventory": {"items": [{"item_type": "22", "item_id": "500", "count": 1}], "equipment": [{"item_id": "404000200", "count": 2}, {"item_id": "301000100", "count": 1}]}, "vision_cards": [], "beasts": [], "beast_decks": {"9": [0]}}"#);
        let ask = |q: &str| stats_in(dir.to_str().unwrap(), q);
        let (party, one, def, atk, bad) = (ask(""), ask("rai"), ask("rain +def"), ask("rain +atk"), ask("rain +nope"));
        // The party has its own set of gear.
        let save = dir.join("state/campaign.json");
        let text = std::fs::read_to_string(&save).unwrap();
        std::fs::write(&save, text.replace(r#"{"id": 9, "#, r#"{"id": 9, "loadouts": {"1": {"equipment": {"1": "0", "3": "404000200"}, "materia": ["0"]}}, "#)).unwrap();
        let own_set = ask("");
        // Dark Visions: party 3 has a set of its own, the chosen party 2 wears the common one.
        let member = r#""members": [{"member_type": 1, "disp_order": 0, "instance_id": "1"}]"#;
        let set = |head: &str| format!(r#""loadouts": {{"1": {{"equipment": {{"1": "{head}"}}, "materia": ["0"]}}}}"#);
        let special = format!(r#""special": {{"8": {{"active_deck": 1, "decks": [{{"id": 1, {member}}}, {{"id": 2, {}, {member}}}], {}, "beast_decks": {{"1": [1]}}}}}}, "active_deck""#, set("302000300"), set("302000100"));
        std::fs::write(&save, text.replace(r#""active_deck""#, &special).replace(r#""beasts": []"#, r#""beasts": [{"esper_id": 1, "rarity": 1, "level": 1}]"#)).unwrap();
        let dark = ["dv", "dv2 rain", "dv3", "dv4", "dv0", ""].map(ask);
        // Over-levels raise the unit's own stats; the pots already hold what the doors allow.
        std::fs::write(&save, text.replace(r#""level": 6,"#, r#""level": 6, "limit_ex_level": 10, "stat_pots": [5, 0, 3, 0, 0, 0], "stat_doors": [2, 0, 1, 0, 0, 0],"#)).unwrap();
        let trained = ask("");
        // A member of the party comes before a unit outside of it with exactly the name.
        for (file, one, other) in [("mst_decoded/F_UNIT_MST", "100000102", "100000202"), ("text_decoded/F_TEXT_UNITS_NAME", "100000102\", \"v\": [\"Rain", "100000202\", \"v\": [\"Crimson Rain")] {
            let file = dir.join(format!("data/static/{file}.ndjson"));
            let row = std::fs::read_to_string(&file).unwrap();
            std::fs::write(&file, format!("{row}\n{}\n", row.replace(one, other))).unwrap();
        }
        std::fs::write(&save, text.replace(r#""roster": ["#, r#""roster": [{"instance_id": "2", "master_id": "100000202", "level": 6}, "#).replace(r#""instance_id": "1"}]}]"#, r#""instance_id": "2"}]}]"#)).unwrap();
        let member = ask("rain");
        std::fs::remove_dir_all(&dir).unwrap();
        let gear = "R Broadsword; L -; head -; body -; acc -; acc -; card -; esper -; materia -";
        assert_eq!(party, format!("1 Rain lv6 leader HP558 MP20 ATK33 DEF17 MAG17 SPR16 | {gear}\n"));
        assert_eq!(one, format!("100000102 Rain 2* lv6/30 leader\n{gear}\nHP558 (508+10%) MP20 (20) ATK33 (18+15) DEF17 (17) MAG17 (17) SPR16 (16)\nstat% (cap 400): hp 10\nBroadsword: sword dmg 105-125%\n"));
        // The materia for the fifth slot is no help to a unit with one slot.
        assert_eq!(def, format!("Rain def 17\n{gear}\n+7 head Bronze Helm free x2\n"));
        // The sword of the shift set is owned too; the ATK 5 one is worse than the worn one.
        assert_eq!(atk, format!("Rain atk 33\n{gear}\n+6 hand Long Sword [Rain]\nworn +15 hand Broadsword [Rain]\n"));
        assert!(bad.starts_with("!st UNIT +STAT; stats: atk def"));
        assert!(dark[0].starts_with("1 Rain lv6 HP558 MP20 ATK33 ") && dark[0].contains("| R Broadsword;") && dark[0].contains("esper Siren"), "{}", dark[0]);
        assert!(dark[1].starts_with("100000102 Rain 2* lv6/30\nR Broadsword;"), "{}", dark[1]);
        assert!(dark[2].contains("| R Long Sword;") && dark[2].contains("esper -"), "{}", dark[2]);
        assert_eq!(dark[3..5], ["!no Dark Visions party 4\n", "!no Dark Visions party 0\n"]);
        assert_eq!(dark[5], party, "the active party stays the normal one");
        assert!(trained.starts_with("1 Rain lv6 leader HP619 MP22 ATK37 "), "{trained}"); // 508 + 50 + 5, 18 + 1 + 3
        assert!(member.starts_with("also: #2 Rain lv6\n100000202 Crimson Rain "), "{member}");
        assert!(own_set.starts_with("1 Rain lv6 leader HP558 MP20 ATK18 DEF24 MAG17 SPR16 | R -; L -; head Bronze Helm; body -;"), "{own_set}");
    }

    #[test]
    fn suggestions_for_the_second_hand_and_a_second_copy() {
        let db = Db::new(String::new());
        let save = r#"{"inventory": {"equipment": [{"item_id": "1", "count": 2}, {"item_id": "2", "count": 1}, {"item_id": "3", "count": 3}]}}"#;
        let mut w = World::new(&db, save, Deck::default());
        let named = |i: Item, name: &str| Item { name: name.into(), ..i };
        w.items = HashMap::from([((0, "1"), named(item(HAND, 2, 100, &[]), "Big")), ((0, "2"), named(item(HAND, 2, 50, &[]), "Small")), ((0, "3"), named(item(5, 60, 10, &[]), "Ring"))]);
        w.skills = Skills::from([("dual".into(), skill(&[(14, "2,3")]))]);
        let ask = |skills: &[&str], worn: [Option<&str>; 2]| {
            let u = Unit { equips: vec![2, 60], ..unit(skills) };
            let mut g: Gear = vec![None; 8];
            g[0] = worn[0].map(|k| &w.items[&(0, k)]);
            g[4] = worn[1].map(|k| &w.items[&(0, k)]);
            suggest(&w, &u, &g, &[FIN], "atk").lines().skip(2).map(String::from).collect::<Vec<_>>()
        };
        assert_eq!(ask(&["dual"], [Some("1"), None]), ["+100 hand Big free x2", "+50 hand Small free", "+10 acc Ring free x3", "worn +100 hand Big"]);
        assert_eq!(ask(&[], [Some("1"), None]), ["+10 acc Ring free x3", "worn +100 hand Big"], "no second weapon without dual wield");
        assert_eq!(ask(&[], [Some("2"), Some("3")]), ["+50 hand Big free x2", "+10 acc Ring free x3", "worn +50 hand Small", "worn +10 acc Ring"]);
    }

    #[test]
    fn some_materia_fit_the_fifth_slot_only() {
        let db = Db::new(String::new());
        let mut w = World::new(&db, r#"{"inventory": {"items": [{"item_type": "22", "item_id": "1", "count": 1}, {"item_type": "22", "item_id": "2", "count": 1}]}}"#, Deck::default());
        let materia = |name: &str, fifth| Item { name: name.into(), fifth, ..item(MATERIA, 0, 0, &[if fifth { "much" } else { "some" }]) };
        w.items = HashMap::from([((MATERIA, "1"), materia("Plain", false)), ((MATERIA, "2"), materia("Special", true))]);
        w.skills = Skills::from([("some".into(), skill(&[(1, "20,0,0,0,0,0")])), ("much".into(), skill(&[(1, "30,0,0,0,0,0")]))]);
        let ask = |slots: usize| suggest(&w, &unit(&[]), &vec![None; SLOTS.len() + slots], &[FIN], "atk").lines().skip(2).map(String::from).collect::<Vec<_>>();
        assert_eq!(ask(5), ["+30 fifth materia Special free", "+20 materia Plain free"]);
        assert_eq!(ask(4), ["+20 materia Plain free"], "a unit without that slot");
    }

    #[test]
    fn a_suggestion_ends_at_the_cap() {
        let db = Db::new(String::new());
        let mut w = World::new(&db, r#"{"inventory": {"equipment": [{"item_id": "1", "count": 1}]}}"#, Deck::default());
        w.items = HashMap::from([((0, "1"), Item { name: "Cape".into(), ..item(5, 60, 0, &["dodge"]) })]);
        w.skills = Skills::from([("dodge".into(), skill(&[(22, "30")])), ("most".into(), skill(&[(22, "90")]))]);
        let ask = |skills: &[&str]| suggest(&w, &Unit { equips: vec![60], ..unit(skills) }, &vec![None; 8], &[EVADE], "evade").lines().nth(2).map(String::from);
        assert_eq!(ask(&["most"]).as_deref(), Some("+10 acc Cape free"));
        assert_eq!(ask(&["most", "most"]).as_deref(), Some("nothing owned raises evade more"));
    }
}
