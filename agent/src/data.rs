//! Lookup (`i`) and inventory (`own`) from the game's decoded tables (NDJSON with obfuscated
//! keys) and the offline server's save. Tables are streamed: a query keeps only row offsets.

use crate::host::package_dir;
use crate::fx::{names, percents, skill, strip, Blow};
use crate::esper::{self, Gives};
use crate::{foes, monster, summon};
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::io::{Read, Seek, SeekFrom};

pub const ELEM: [&str; 8] = ["fire", "ice", "lightning", "water", "wind", "earth", "light", "dark"];
/// Ailments in the order of the game's lists of 8, then the others.
pub const BAD: [&str; 16] = ["poison", "blind", "sleep", "silence", "paralysis", "confusion", "disease", "petrify",
    "stop", "charm", "berserk", "death", "atkbreak", "defbreak", "magbreak", "sprbreak"];
pub const TRIBE: [&str; 12] = ["beast", "avian", "aquatic", "demon", "human", "machina", "dragon", "fairy", "insect", "stone", "plant", "reaper"];
pub const EQUIP: &[(&str, &str)] = &[
    ("0", "any weapon"), ("1", "dagger"), ("2", "sword"), ("3", "greatsword"), ("4", "katana"), ("5", "staff"), ("6", "rod"), ("7", "bow"),
    ("8", "axe"), ("9", "hammer"), ("10", "spear"), ("11", "instrument"), ("12", "whip"), ("13", "throwing"), ("14", "gun"),
    ("15", "mace"), ("16", "fist"), ("30", "light shield"), ("31", "heavy shield"), ("40", "hat"), ("41", "helm"),
    ("50", "clothes"), ("51", "light armor"), ("52", "heavy armor"), ("53", "robe"), ("60", "accessory"),
];

/// One detail of a kind's row. `{}` in a pattern is replaced with the value; an empty or zero
/// value prints nothing.
enum F {
    /// Value; its nth csv item.
    V(&'static str, &'static str),
    N(&'static str, &'static str, usize),
    /// Value or csv of values, by (id, name) table; ids without a name are left out.
    Ids(&'static str, &'static str, &'static [(&'static str, &'static str)]),
    /// Csv of percentages by name; csv of flags by name.
    Pct(&'static str, &'static str, &'static [&'static str]),
    Set(&'static str, &'static str, &'static [&'static str]),
    /// "kind:id:count,..." goods; goods by (kind key, id key); csv of ids of a kind; csv of rules
    /// or unit categories; csv of skill ids, names only.
    Goods(&'static str, &'static str),
    Made(&'static str, &'static str),
    Ref(&'static str, &'static str, &'static str),
    Rule(&'static str, &'static str),
    /// Who may join the party of a quest, or what its entry costs.
    Party(&'static str),
    Names(&'static str, &'static str),
    /// The units that can wear a piece of gear.
    Wearers(&'static str),
    /// Text by this value: (pattern, key, text table, key prefix).
    Text(&'static str, &'static str, &'static str, &'static str),
    /// Csv of skill ids, one line each: (label, key).
    Skills(&'static str, &'static str),
    /// Neo Vision shift: the other form and the turn limits.
    Shift,
    /// EXP and CP of an esper's levels. Csv of "esper:percent" that a stone gives.
    Levels,
    Espers(&'static str, &'static str),
    /// Esper board node; shop product; exchange offer as "prize price".
    Node,
    Product,
    Offer,
    /// Everything that gives this thing (`SOURCES` and summon banners).
    From,
    /// "for 10 Ticket, max 1" of an exchange row; the shop that has an exchange product.
    Price,
    Store(&'static str),
    Rows(Rows),
}
use F::*;

/// The rows of `table` (keyed by `key`) whose field `by` holds this row's field `own` ("" = its
/// id), written as in `find`; "" = `by` holds one id only, so an index finds the rows.
struct Rows {
    table: &'static str,
    key: &'static str,
    by: &'static str,
    own: &'static str,
    find: &'static str,
    /// Pattern to join all rows on one line; "" = own lines for each row, equal rows once.
    join: &'static str,
    fields: &'static [F],
}

const fn rows(table: &'static str, key: &'static str, by: &'static str, own: &'static str, fields: &'static [F]) -> F {
    Rows(Rows { table, key, by, own, find: "{}", join: "", fields })
}

const fn list(join: &'static str, table: &'static str, key: &'static str, by: &'static str, find: &'static str, fields: &'static [F]) -> F {
    Rows(Rows { table, key, by, own: "", find, join, fields })
}

struct Kind {
    tag: &'static str,
    /// Type number in "kind:id:count" lists.
    num: &'static str,
    /// Text table and key prefix of the names; master table and its key.
    name: (&'static str, &'static str),
    mst: (&'static str, &'static str),
    fields: &'static [F],
}

const ELEM_RES: F = Pct("res {}", "hn42BL3Q", &ELEM);
const BAD_RES: F = Pct("res {}", "D9Nb7jgd", &BAD);
const PHYS_RES: F = V("phys res {}%", "f67khsQZ");
const MAG_RES: F = V("mag res {}%", "Q1qLbx93");
const MATS: F = Goods("{}", "HS7V6Ww1");
const GIL: F = V("{} gil", "7UR4J2SE");
const EX: F = V("EX{}", "f8vk4JrD");
/// The recipe that makes this row's thing, and where the recipe comes from.
const MADE_BY: F = rows("RECIPE", "MpNE6gB5", "6uIYE15X", "", &[
    V("recipe {}:", "MpNE6gB5"), MATS, GIL, V("makes {}", "Qy5EvcK1"), Text("({})", "MpNE6gB5", "RECIPE_EXPLAIN_LONG", "MST_RECIPE_EXPLAINLONG_"),
]);
const fn used_for(find: &'static str) -> F {
    list("used for {}", "RECIPE", "MpNE6gB5", "HS7V6Ww1", find, &[Made("gak9Gb3N", "6uIYE15X")])
}
const fn reward(join: &'static str, key: &'static str, find: &'static str) -> F {
    list(join, "UNIT", "3HriTp6B", key, find, &[Ref("{}", "unit", "3HriTp6B")])
}
const TMR: &str = "9mu4boy7";
const STMR: &str = "C74EmZ1I";

/// All kinds, in the order in which equal matches are preferred.
const KINDS: &[Kind] = &[
    Kind { tag: "unit", num: "10", name: ("UNITS_NAME", "MST_UNIT_NAME_"), mst: ("UNIT", "3HriTp6B"), fields: &[
        V("{}*", "9fW0TePj"), V("max L{}:", "aU3o2D4t"),
        N("hp{}", "em5hx4FX", 1), N("mp{}", "L0MX7edB", 1), N("atk{}", "o7Ynu1XP", 1), N("def{}", "6tyb58Kc", 1), N("mag{}", "Y9H6TWnv", 1), N("spr{}", "sa8Ewx3H", 1),
        Ids("{}", "UbSL8C7i", &[("1", "male"), ("2", "female")]),
        Ids("{}", "27GkYdEu", ROLE), ELEM_RES, BAD_RES, PHYS_RES, MAG_RES,
        N("white magic {}", "5VtY0SIU", 0), N("black magic {}", "5VtY0SIU", 1), N("green magic {}", "5VtY0SIU", 2), N("blue magic {}", "5VtY0SIU", 3),
        V("{} ability slots", "19ykfMgL"), Ids("equip {}", "yY7U9TsP", EQUIP),
        Rule("tags {}", "GPUkhv72"), Goods("TMR {}", TMR), Goods("STMR {}", STMR), Shift,
        rows("UNIT_CLASS_UP", "3HriTp6B", "3HriTp6B", "", &[V("awaken to {}:", "t74crqAL"), Goods("{}", "KCk8u0am"), GIL]),
        rows("NV_EX_CLASS_UP", "JPW8Vs40", "JPW8Vs40", "JPW8Vs40", &[V("awaken to EX{}:", "f8vk4JrD"), Goods("{}", "KCk8u0am"), GIL, Goods("gives {}", "dX6cor8j")]),
        Skills("LB", "PR2HIc71"),
        rows("LEADER_SKILL", "Uv6Rj1b0", "Uv6Rj1b0", "Uv6Rj1b0", &[V("leader", "Uv6Rj1b0"), Rule("of {}", "SVT5aU9n"), Skills("", "Ga5V42LZ")]),
        rows("UNIT_SERIES_LV_ACQUIRE", "woghJa61", "woghJa61", "woghJa61", &[
            EX, V("EX-bonus", "59kRbpKz"), V("{}*", "2EusAP6T"), V("L{}", "7wV3QZ80"), Skills("", "1Zsh27mS"), Skills("", "i6kc1jN0"),
        ]),
        rows("OVER_DRIVE", "woghJa61", "woghJa61", "woghJa61", &[V("overdrive", "woghJa61"), EX, Skills("", "Ga5V42LZ")]),
        rows("UNIT_SERIES_HIDDEN_SKILL", "woghJa61", "woghJa61", "woghJa61", &[
            rows("HIDDEN_SKILL", "uNQgv5QM", "uNQgv5QM", "uNQgv5QM", &[V("hidden {}EP", "3V7vwrcM"), Skills("", "ULAYukCb")]),
        ]),
        rows("SUBLIMATION_RECIPE", "SJ56uhz2", "25oxcKwN", "woghJa61", &[V("enhanced", "SJ56uhz2"), Skills("", "Q1n9iYgz")]),
        From,
    ] },
    Kind { tag: "gear", num: "21", name: ("ITEM_EQUIP_NAME", "MST_EQUIP_ITEM_NAME_"), mst: ("EQUIP_ITEM", "J1YX9kmM"), fields: &[
        V("+{}", "uj0xM8dH"), V("{}*", "52KBR9qV"), Ids("{}", "8DZGF4Nn", EQUIP), Ids("{}", "fUnkv59o", &[("1", "2-handed")]),
        V("hp{}", "fh31sk7B"), V("mp{}", "PC97pWQj"), V("atk{}", "9NBV1XCS"), V("def{}", "Pn5w9dfh"), V("mag{}", "84FJM3PD"), V("spr{}", "T8xMDAZ4"),
        V("roll {}%", "u2I6pR9T"), Set("{} element", "Jn6BbR2P", &ELEM), Pct("inflict {}", "SxREt1M0", &BAD), ELEM_RES, BAD_RES, PHYS_RES, MAG_RES,
        Ids("{}", "zPu2iUK8", &[("1", "KO immune"), ("1:50", "KO res 50%")]), Wearers("t5Q4wZ7v"),
        Skills("", "t42Xb3jV"), Skills("", "GiBvPK84"), MADE_BY, used_for("21:{}"), reward("TMR of {}", TMR, "21:{}"), reward("STMR of {}", STMR, "21:{}"), From,
    ] },
    Kind { tag: "materia", num: "22", name: ("MATERIA_NAME", "MST_MATERIA_NAME_"), mst: ("MATERIA", "H5jBL0Vf"), fields: &[
        Ids("{}", "g5bs7Y4j", &[("1", "for the fifth slot (NV+) only")]),
        rows("MATERIA_LIMIT", "H5jBL0Vf", "H5jBL0Vf", "", &[V("max {} per unit", "cNSmWmn1")]),
        Skills("", "t42Xb3jV"), Skills("", "GiBvPK84"), MADE_BY, used_for("22:{}"), reward("TMR of {}", TMR, "22:{}"), reward("STMR of {}", STMR, "22:{}"), From,
    ] },
    Kind { tag: "card", num: "27", name: ("VISION_CARD_NAME", "MST_VISION_CARD_NAME_"), mst: ("VISION_CARD", "5giCMUd2"), fields: &[
        V("max L{}:", "aU3o2D4t"),
        N("hp{}", "em5hx4FX", 1), N("mp{}", "L0MX7edB", 1), N("atk{}", "o7Ynu1XP", 1), N("def{}", "6tyb58Kc", 1), N("mag{}", "Y9H6TWnv", 1), N("spr{}", "sa8Ewx3H", 1),
        ELEM_RES, BAD_RES, PHYS_RES, MAG_RES,
        rows("VISION_CARD_LV_ACQUIRE", "5giCMUd2", "5giCMUd2", "", &[V("L{}", "7wV3QZ80"), Skills("", "1Zsh27mS"), Skills("", "i6kc1jN0")]),
        rows("VISION_CARD_ABILITY_ACT_COND", "5giCMUd2", "5giCMUd2", "", &[Names("{}", "a4hXTIm0"), Rule("only for {}", "9qQg2zjH")]),
        reward("STMR of {}", STMR, "27:{}"), From,
    ] },
    Kind { tag: "esper", num: "", name: ("BEAST_NAME", "MST_BEAST_NAME_"), mst: ("BEAST", "Iwfx42Wo"), fields: &[
        rows("BEAST_STATUS", "Iwfx42Wo", "Iwfx42Wo", "", &[
            V("{}*", "9fW0TePj"), V("max L{}:", "aU3o2D4t"),
            N("hp{}", "em5hx4FX", 1), N("mp{}", "L0MX7edB", 1), N("atk{}", "o7Ynu1XP", 1), N("def{}", "6tyb58Kc", 1), N("mag{}", "Y9H6TWnv", 1), N("spr{}", "sa8Ewx3H", 1),
            ELEM_RES, BAD_RES, Skills("", "76LymtEu"),
        ]),
        rows("BEAST_STATUS", "Iwfx42Wo", "Iwfx42Wo", "", &[V("{}*", "9fW0TePj"), Levels]),
        list("EXP and CP x1.5 from {}", "ITEM_EXT_BEAST", "tL6G9egd", "Mnm4UZT9", "{}:150", &[Ref("{}", "item", "tL6G9egd")]),
        rows("BEAST_BOARD_PIECE", "wY0Wj9Bt", "Iwfx42Wo", "", &[Node]),
    ] },
    Kind { tag: "item", num: "20", name: ("ITEM_NAME", "MST_ITEM_NAME_"), mst: ("ITEM", "tL6G9egd"), fields: &[
        Text("{}", "tL6G9egd", "ITEM_EXPLAIN_SHORT", "MST_ITEM_SHORTDESCRIPTION_"), V("sells for {}", "bz6RS3pI"),
        rows("ITEM_EXT_BEAST", "tL6G9egd", "tL6G9egd", "", &[V("gives an esper {} EXP", "B6H34Mea"), V("gives an esper {} CP", "0A1BkNWb"), Espers("({})", "Mnm4UZT9")]),
        MADE_BY, used_for("20:{}"),
        list("buys {}", "MEDAL_EXCHANGE", "S21FT3L8", "ak2dhKm3", "{}", &[Offer]), From,
    ] },
    Kind { tag: "key", num: "23", name: ("IMPORTANT_ITEM_NAME", "MST_IMPORTANT_ITEM_NAME_"), mst: ("IMPORTANT_ITEM", "2dfixko3"), fields: &[
        Text("{}", "2dfixko3", "IMPORTANT_ITEM_EXPLAIN_SHORT", "MST_IMPORTANT_ITEM_SHORTDESCRIPTION_"), From,
    ] },
    Kind { tag: "abi", num: "", name: ("ABILITY_NAME", "MST_ABILITY_NAME_"), mst: ("ABILITY", "Ga5V42LZ"), fields: SKILL },
    Kind { tag: "magic", num: "", name: ("MAGIC_NAME", "MST_MAGIC_NAME_"), mst: ("MAGIC", "QV1HE7Wq"), fields: &[
        Skills("", "QV1HE7Wq"),
        list("from {}", "MATERIA", "H5jBL0Vf", "GiBvPK84", "{}", &[Ref("materia {}", "materia", "H5jBL0Vf")]),
        list("from {}", "EQUIP_ITEM", "J1YX9kmM", "GiBvPK84", "{}", &[Ref("gear {}", "gear", "J1YX9kmM")]),
        list("learned by {}", "UNIT_SERIES_LV_ACQUIRE", "woghJa61", "i6kc1jN0", "{}", &[Ref("{}", "unit", "woghJa61")]),
    ] },
    Kind { tag: "lb", num: "", name: ("LIMIT_BURST_NAME", "MST_LIMITBURST_NAME_"), mst: ("LIMITBURST", "PR2HIc71"), fields: &[
        Skills("", "PR2HIc71"), list("LB of {}", "UNIT", "3HriTp6B", "PR2HIc71", "{}", &[Ref("{}", "unit", "3HriTp6B")]),
    ] },
    Kind { tag: "recipe", num: "60", name: ("RECIPE_BOOK_NAME", "MST_RECIPE"), mst: ("RECIPE", "MpNE6gB5"), fields: &[
        V("makes {}", "Qy5EvcK1"), Made("gak9Gb3N", "6uIYE15X"), Goods("from {}", "HS7V6Ww1"), GIL,
        Text("({})", "MpNE6gB5", "RECIPE_EXPLAIN_LONG", "MST_RECIPE_EXPLAINLONG_"), From,
    ] },
    Kind { tag: "quest", num: "", name: ("DUNGEON_NAME", "MST_DUNGEONS_NAME_"), mst: ("DUNGEON", "U9iHsau3"), fields: &[
        rows("MISSION", "qo3PECw6", "U9iHsau3", "", &[
            Text("{}:", "qo3PECw6", "MISSION", "MST_MISSION_NAME_"), V("{}NRG", "B6kyCQ9M"), V("{} battles", "8xi6Xvyk"), V("{} rank exp", "B6H34Mea"), V("{} unit exp (shared)", "C2Hani5g"), V("{} gil", "7UR4J2SE"), Party("Kn03YQLk"),
            list("objectives: {}", "CHALLENGE", "V36ygRYs", "qo3PECw6", "", &[
                Text("{}", "V36ygRYs", "CHALLENGE_NAME", "MST_CHALLENGE_NAME_"), Goods("= {}", "dX6cor8j"),
            ]),
            list("hints: {}", "CAPTURE", "1tA8EWxe", "qo3PECw6", "", &[Text("{}", "1tA8EWxe", "CAPTURE_INFO", "MST_CAPTURE_INFO_")]),
        ]),
    ] },
    Kind { tag: "shop", num: "", name: ("TOWN_STORE", "MST_TOWNSTORE_NAME_"), mst: ("TOWN_STORE", "Z20mNDvL"), fields: &[
        Text("in {}", "Gh92V3Tx", "TOWN_NAME", "MST_TOWN_NAME_"),
        list("sells {}", "STORE_ITEM", "Z20mNDvL", "Z20mNDvL", "{}", &[Product]),
    ] },
    Kind { tag: "banner", num: "", name: ("", ""), mst: ("", ""), fields: &[] },
    Kind { tag: "event", num: "", name: ("", ""), mst: ("", ""), fields: &[] },
    Kind { tag: "monster", num: "", name: ("MONSTER_NAME", "MST_MONSTER_NAME_"), mst: ("MONSTER_SKILL_SET", "A5x02C6a"), fields: &[] },
];

/// Where things come from: tables whose field holds "kind:id" goods.
const fn source(join: &'static str, table: &'static str, key: &'static str, by: &'static str, fields: &'static [F]) -> F {
    Rows(Rows { table, key, by, own: "", find: "{k}:{}", join, fields })
}
const SOURCES: &[F] = &[
    source("from exchange {}", "MEDAL_EXCHANGE", "S21FT3L8", "7iJpH5zZ", &[Price, Store("S21FT3L8")]),
    source("from quest objective {}", "CHALLENGE", "V36ygRYs", "dX6cor8j", &[Text("{}", "qo3PECw6", "MISSION", "MST_MISSION_NAME_")]),
    source("from side quest {}", "QUEST", "Z34jU7ue", "dX6cor8j", &[Text("{}", "Z34jU7ue", "QUEST", "MST_QUEST_NAME_")]),
    source("from event points {}", "SEASON_EVENT_REWARD", "rYGk3Q7t", "dX6cor8j", &[Text("{}", "pvS5A4kE", "SEASON_EVENT_NAME", "MST_SEASON_EVENT_NAME_")]),
    source("from daily quest {}", "SP_CHALLENGE", "V36ygRYs", "dX6cor8j", &[Text("{}", "V36ygRYs", "SPCHALLENGE", "MST_SPCHALLENGE_NAME_")]),
];

const SKILL: &[F] = &[
    Skills("", "Ga5V42LZ"),
    rows("SUBLIMATION_RECIPE", "SJ56uhz2", "hxu12ZFS", "", &[V("enhances to {}:", "Q1n9iYgz"), Names("{}", "Q1n9iYgz"), Goods("for {}", "HS7V6Ww1"), GIL]),
    list("from {}", "MATERIA", "H5jBL0Vf", "t42Xb3jV", "{}", &[Ref("materia {}", "materia", "H5jBL0Vf")]),
    list("from {}", "EQUIP_ITEM", "J1YX9kmM", "t42Xb3jV", "{}", &[Ref("gear {}", "gear", "J1YX9kmM")]),
    list("from {}", "VISION_CARD_LV_ACQUIRE", "5giCMUd2", "1Zsh27mS", "{}", &[Ref("card {}", "card", "5giCMUd2")]),
    list("learned by {}", "UNIT_SERIES_LV_ACQUIRE", "woghJa61", "1Zsh27mS", "{}", &[Ref("{}", "unit", "woghJa61")]),
];

pub const ROLE: &[(&str, &str)] = &[
    ("1", "phys attacker"), ("2", "mag attacker"), ("3", "phys tank"), ("4", "mag tank"), ("5", "healer"), ("6", "support"),
    ("7", "debuffer"), ("8", "versatile"),
];

/// Value of the first JSON string or number field with this key (`"k":"v"`, `"k": ["v"`, `"k": 5`), unescaped.
pub fn field(line: &str, key: &str) -> Option<String> {
    let mut at = 0;
    let rest = loop {
        let i = at + line[at..].find(key)?;
        at = i + key.len();
        if let Some(r) = line[at..].strip_prefix('"').and_then(|r| r.trim_start().strip_prefix(':')).filter(|_| line[..i].ends_with('"')) {
            break r;
        }
    };
    text(rest)
}

/// The JSON string or number at the start of the text, or the first one of a list, unescaped.
fn text(json: &str) -> Option<String> {
    let rest = json.trim_start();
    let rest = rest.strip_prefix('[').map_or(rest, str::trim_start);
    let Some(rest) = rest.strip_prefix('"') else {
        let n = &rest[..rest.find(|c: char| !c.is_ascii_digit() && c != '-').unwrap_or(rest.len())];
        return (!n.is_empty()).then(|| n.to_string());
    };
    let (mut out, mut it) = (String::new(), rest.chars());
    while let Some(c) = it.next() {
        match c {
            '"' => return Some(out),
            '\\' => match it.next()? {
                'n' | 't' => out.push(' '),
                'u' => {
                    let hex = |it: &mut std::str::Chars| u32::from_str_radix(&it.take(4).collect::<String>(), 16).ok();
                    let mut c = hex(&mut it)?;
                    // UTF-16 surrogate pair: "😀".
                    if (0xD800..0xDC00).contains(&c) && it.next() == Some('\\') && it.next() == Some('u') {
                        c = 0x10000 + ((c - 0xD800) << 10) + hex(&mut it)?.wrapping_sub(0xDC00);
                    }
                    out.push(char::from_u32(c).unwrap_or('?'));
                }
                c => out.push(c),
            },
            c => out.push(c),
        }
    }
    None
}

/// The elements of the JSON array or object that follows `"key":`.
pub fn elements<'a>(json: &'a str, key: &str) -> Vec<&'a str> {
    let pat = format!("\"{key}\"");
    members(json.match_indices(&pat).find_map(|(i, _)| json[i + pat.len()..].trim_start().strip_prefix(':')).unwrap_or(""))
}

/// The elements of the JSON array or object at the start of the text.
pub fn members(json: &str) -> Vec<&str> {
    let mut v = Vec::new();
    each_member(json, |m| {
        v.push(m);
        true
    });
    v
}

/// Text of a member of a JSON object, those of nested objects left out; "" when there is none.
pub fn part<'a>(json: &'a str, key: &str) -> &'a str {
    let mut found = "";
    each_member(json, |m| {
        let value = m.strip_prefix('"').and_then(|m| m.strip_prefix(key)?.strip_prefix('"')?.trim_start().strip_prefix(':'));
        found = value.unwrap_or("").trim_start();
        value.is_none()
    });
    found
}

/// A party of the save.
#[derive(Clone, Copy, Default)]
pub struct Deck<'a> {
    pub members: &'a str,
    /// Gear sets by the instance id of the unit.
    sets: &'a str,
    pub espers: &'a str,
}

/// The active party, or one of Dark Visions (`dv`): the chosen one, or the one with this number.
/// Without an active party it is empty; None = no such party in Dark Visions.
pub fn deck<'a>(save: &'a str, dv: Option<&str>) -> Option<Deck<'a>> {
    let party = part(save, "party");
    let (list, espers) = match dv {
        None => (party, part(save, "beast_decks")),
        Some(_) => {
            // Dark Visions keeps parties of six units, as kind 8 of the special ones.
            let list = part(part(party, "special"), "8");
            (list, part(list, "beast_decks"))
        }
    };
    let id = match dv.filter(|n| !n.is_empty()) {
        Some(n) => (n.parse::<usize>().ok()?.checked_sub(1)?).to_string(),
        None => part(list, "active_deck").trim_matches('"').to_string(),
    };
    let deck = members(part(list, "decks")).into_iter().find(|d| part(d, "id").trim_matches('"') == id);
    let deck = if dv.is_some() { deck? } else { deck.unwrap_or_default() };
    // Parties of Dark Visions without sets of their own share common ones.
    let sets = [deck, if dv.is_some() { list } else { "" }].map(|d| part(d, "loadouts")).into_iter().find(|s| s.starts_with('{')).unwrap_or_default();
    Some(Deck { members: part(deck, "members"), sets, espers: part(espers, &id) })
}

/// What a unit (row `u` of the roster) wears in a party. A party that was changed once has a
/// set of its own for each unit that was in it, and none for the others; before that, the
/// units wear what their rows say.
pub fn wear<'a>(deck: Deck<'a>, u: &'a str) -> &'a str {
    if deck.sets.is_empty() { u } else { part(deck.sets, part(u, "instance_id").trim_matches('"')) }
}

/// `part` as an unescaped string; None when it is empty or zero.
pub fn top(json: &str, key: &str) -> Option<String> {
    text(part(json, key)).filter(|v| !v.is_empty() && v != "0")
}

/// A text as a string of JSON.
pub fn quoted(s: &str) -> String {
    let mut q = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => q.extend(['\\', c]),
            c if c < ' ' => q += &format!("\\u{:04x}", c as u32),
            c => q.push(c),
        }
    }
    q + "\""
}

/// Call `f` with each element of the JSON array or object at the start of the text until it
/// returns false.
fn each_member<'a>(json: &'a str, mut f: impl FnMut(&'a str) -> bool) {
    let body = json.trim_start();
    if !body.starts_with(['[', '{']) {
        return;
    }
    let (mut depth, mut start, mut quoted, mut escaped) = (0, 1, false, false);
    for (i, c) in body.bytes().enumerate() {
        match c {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'"' => quoted = !quoted,
            _ if quoted => {}
            b'[' | b'{' => depth += 1,
            b']' | b'}' => depth -= 1,
            _ => {}
        }
        if depth == 0 || (depth == 1 && c == b',' && !quoted) {
            let e = body[start..i].trim();
            if depth == 0 && e.is_empty() || !f(e) || depth == 0 {
                return;
            }
            start = i + 1;
        }
    }
}

/// A table file, read line by line on demand; only the index of its rows stays in memory.
pub struct Table {
    file: Option<std::fs::File>,
    key: String,
    prefix: String,
    /// (id, line start, line length), sorted.
    index: OnceCell<Vec<(u64, u32, u32)>>,
}

/// Call `f` with blocks of whole lines and their position, in one reused buffer, until it
/// returns false.
fn each_block(mut source: impl Read, mut f: impl FnMut(u64, &[u8]) -> bool) {
    let (mut buf, mut len, mut at) = (vec![0; 1 << 18], 0, 0);
    loop {
        if len == buf.len() {
            buf.resize(len * 2, 0); // a line longer than the buffer
        }
        let n = source.read(&mut buf[len..]).unwrap_or(0);
        let new = buf[len..len + n].iter().rposition(|&c| c == b'\n').map(|i| len + i + 1);
        len += n;
        let end = if n == 0 { len } else { new.unwrap_or(0) };
        if (end > 0 && !f(at, &buf[..end])) || n == 0 {
            return;
        }
        buf.copy_within(end..len, 0);
        (len, at) = (len - end, at + end as u64);
    }
}

/// The lines of a block with their positions.
fn lines(b: &[u8]) -> impl Iterator<Item = (usize, &[u8])> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let rest = b.get(at..).filter(|r| !r.is_empty())?;
        let l = &rest[..find(rest, b"\n").unwrap_or(rest.len())];
        at += l.len() + 1;
        Some((at - l.len() - 1, l))
    })
}

/// Call `f` with the position and bytes of each line until it returns false.
pub fn each_line(source: impl Read, mut f: impl FnMut(u64, &[u8]) -> bool) {
    each_block(source, |at, b| lines(b).all(|(i, l)| f(at + i as u64, l)));
}

impl Table {
    fn open(path: &str, key: &str, prefix: &str) -> Table {
        Table { file: crate::files::open(path).ok(), key: format!("\"{key}\""), prefix: format!("\"{prefix}"), index: OnceCell::new() }
    }

    /// The file from its start.
    fn start(&self) -> impl Read + use<'_> {
        let mut file = self.file.as_ref();
        if let Some(f) = file.as_mut() {
            let _ = f.seek(SeekFrom::Start(0));
        }
        // No file reads as empty.
        file.map_or(Box::new(std::io::empty()) as Box<dyn Read>, |f| Box::new(f))
    }

    /// Call `f` with each row.
    pub fn each(&self, mut f: impl FnMut(&str)) {
        each_line(self.start(), |_, l| {
            f(std::str::from_utf8(l).unwrap_or(""));
            true
        });
    }

    /// Call `f` with each row that holds this word, given in lower case.
    fn with(&self, word: &str, mut f: impl FnMut(&[u8])) {
        each_block(self.start(), |_, b| {
            if word.is_empty() {
                lines(b).for_each(|(_, l)| f(l));
                return true;
            }
            let (low, mut at) = (b.to_ascii_lowercase(), 0);
            while let Some(i) = find(&low[at..], word.as_bytes()).map(|i| at + i) {
                let start = b[..i].iter().rposition(|&c| c == b'\n').map_or(0, |n| n + 1);
                at = i + find(&b[i..], b"\n").unwrap_or(b.len() - i);
                f(&b[start..at]);
            }
            true
        });
    }

    /// Row id: the number at the end of the key field, when the field starts with the prefix.
    pub fn id(&self, line: &[u8]) -> Option<u64> {
        let mut v = &line[find(line, self.key.as_bytes())? + self.key.len()..];
        v = &v[v.iter().position(|&c| c == b'"')?..];
        let v = v.strip_prefix(self.prefix.as_bytes())?;
        let v = &v[..v.iter().position(|&c| c == b'"')?];
        let digits = v.iter().rev().take_while(|c| c.is_ascii_digit()).count();
        std::str::from_utf8(&v[v.len() - digits..]).ok()?.parse().ok()
    }

    /// The row with an id; "" when there is none.
    pub fn get(&self, id: &str) -> String {
        self.all(id).into_iter().next().unwrap_or_default()
    }

    /// All rows with an id.
    pub fn all(&self, id: &str) -> Vec<String> {
        let (Ok(id), Some(mut file)) = (id.parse::<u64>(), self.file.as_ref()) else { return Vec::new() };
        // Where it goes back to in the end: `each` may be reading on.
        let Ok(back) = file.stream_position() else { return Vec::new() };
        let index = self.index.get_or_init(|| {
            let mut v = Vec::new();
            each_line(self.start(), |at, l| {
                v.extend(self.id(l).map(|id| (id, at as u32, l.len() as u32)));
                true
            });
            v.sort_unstable();
            v
        });
        let same = index[index.partition_point(|x| x.0 < id)..].iter().take_while(|x| x.0 == id);
        let rows = same.filter_map(|x| {
            let mut line = vec![0; x.2 as usize];
            file.seek(SeekFrom::Start(x.1 as u64)).ok()?;
            file.read_exact(&mut line).ok()?;
            String::from_utf8(line).ok()
        }).collect();
        let _ = file.seek(SeekFrom::Start(back));
        rows
    }

    /// The rows whose field `key` holds `what` as a whole list item (not as part of a number).
    pub fn rows(&self, key: &str, what: &str) -> Vec<String> {
        let mut v = Vec::new();
        each_block(self.start(), |_, b| {
            let mut at = 0;
            while let Some(i) = find(&b[at..], what.as_bytes()) {
                let start = b[..at + i].iter().rposition(|&c| c == b'\n').map_or(0, |n| n + 1);
                let l = &b[start..start + find(&b[start..], b"\n").unwrap_or(b.len() - start)];
                at = start + l.len();
                v.extend(std::str::from_utf8(l).ok().filter(|l| field(l, key).is_some_and(|f| holds(&f, what))).map(String::from));
            }
            true
        });
        v
    }
}

/// Does a list text hold `what`, not as part of a longer number?
pub fn holds(list: &str, what: &str) -> bool {
    let digit = |c: char| c.is_ascii_digit();
    list.match_indices(what).any(|(i, _)| !list[..i].ends_with(digit) && !(what.ends_with(digit) && list[i + what.len()..].starts_with(digit)))
}

pub fn find(b: &[u8], what: &[u8]) -> Option<usize> {
    match what {
        [c] => memchr::memchr(*c, b),
        _ => memchr::memmem::find(b, what),
    }
}

/// The tables opened by one query, or by all lookups of a thread (`kept`).
pub struct Db {
    pub root: String,
    tables: RefCell<HashMap<(String, String), Box<Table>>>,
}

/// Counts how often the tables may have changed.
static CHANGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Db {
    pub fn new(root: String) -> Db {
        Db { root, tables: RefCell::default() }
    }

    /// The tables of this folder with the indexes that lookups of this thread have made, until they change.
    pub fn kept(root: &str) -> std::rc::Rc<Db> {
        thread_local!(static KEPT: RefCell<Option<(u64, std::rc::Rc<Db>)>> = const { RefCell::new(None) });
        let now = CHANGES.load(std::sync::atomic::Ordering::Relaxed);
        KEPT.with_borrow_mut(|kept| match kept {
            Some((then, db)) if *then == now && db.root == root => {
                // A table that was missing may be there by now. Nobody reads the tables when this holds the only `Rc`.
                if let Some(idle) = std::rc::Rc::get_mut(db) {
                    idle.tables.get_mut().retain(|_, t| t.file.is_some());
                }
                db.clone()
            }
            _ => kept.insert((now, std::rc::Rc::new(Db::new(root.into())))).1.clone(),
        })
    }

    fn table(&self, file: String, key: &str, prefix: &str) -> &Table {
        let mut t = self.tables.borrow_mut();
        let id = (file, format!("{key}{prefix}"));
        let t = t.entry(id).or_insert_with_key(|k| Box::new(Table::open(&format!("{}/data/static/{}.ndjson", self.root, k.0), key, prefix)));
        // Boxed tables do not move and stay until the Db is dropped.
        unsafe { &*(&**t as *const Table) }
    }

    /// Master table `F_<name>_MST` with its id field.
    pub fn mst(&self, name: &str, key: &str) -> &Table {
        self.table(format!("mst_decoded/F_{name}_MST"), key, "")
    }

    pub fn texts(&self, name: &str, prefix: &str) -> &Table {
        self.table(format!("text_decoded/F_TEXT_{name}"), "key", prefix)
    }

    /// English text `<prefix><id>` of a text table, with the game's markup.
    pub fn text(&self, name: &str, prefix: &str, id: &str) -> String {
        field(&self.texts(name, prefix).get(id), "v").unwrap_or_default()
    }

    /// Name of a thing by kind and id; the id when it has none.
    pub fn name(&self, tag: &str, id: &str) -> String {
        KINDS.iter().find(|k| k.tag == tag).map_or(id.into(), |k| self.kind_name(k, id))
    }

    fn kind_name(&self, k: &Kind, id: &str) -> String {
        let n = clean(&self.text(k.name.0, k.name.1, id));
        if n.is_empty() { id.into() } else { n }
    }

    /// Name of "kind number, id" goods.
    pub fn goods_name(&self, num: &str, id: &str) -> String {
        match num {
            "30" => "gil".into(),
            "50" => "lapis".into(),
            "26" => "emblem".into(),
            _ => KINDS.iter().find(|k| k.num == num && !num.is_empty()).map_or(format!("{num}:{id}"), |k| self.kind_name(k, id)),
        }
    }

    /// What a trust moogle among the goods gives, and in words: "10:904000105:1:100:1:0:PATTERN" and
    /// "10:906000105:1:100:1:0:0:0:1PATTERN" so much trust ("50%"); with a unit in place of the
    /// pattern "only for UNIT", by an amount that no table has.
    fn moogle(&self, goods: &[&str]) -> Option<(u32, String)> {
        if goods[0] != "10" || !goods.get(1)?.starts_with("90") {
            return None;
        }
        let what = goods.get(6..)?.last()?;
        let what = what.strip_prefix('1').filter(|_| what.len() == 10).unwrap_or(what);
        // As the shops that sell them say.
        let patterns = [("100000001", 5), ("100000002", 10), ("100000005", 1), ("100000006", 100), ("100000008", 50), ("100000050", 50), ("100000100", 100)];
        if let Some((_, percent)) = patterns.iter().find(|p| p.0 == what) {
            return Some((*percent, format!("{percent}%")));
        }
        // The unit may be given in a rarity that it does not have, the last digit.
        let group = what.get(..8)?;
        let rarities = (1..=7).map(|rarity| format!("{group}{rarity}"));
        let (unit, _) = std::iter::once(what.to_string()).chain(rarities).map(|id| (self.name("unit", &id), id)).find(|(name, id)| name != id)?;
        Some((1, format!("only for {unit}")))
    }

    /// Goods list "kind:id:count,..." as "Name x3, ...".
    pub fn goods(&self, csv: &str) -> String {
        let one = |g: &str| {
            let v: Vec<&str> = g.split(':').map(str::trim).collect();
            let moogle = self.moogle(&v).map(|m| format!(" ({})", m.1)).unwrap_or_default();
            let n = self.goods_name(v[0], v.get(1)?) + &moogle;
            Some(match v.get(2) {
                None | Some(&"1") => n,
                Some(c) => format!("{n} x{c}"),
            })
        };
        csv.split(',').filter_map(one).collect::<Vec<_>>().join(", ")
    }

    /// Unit condition: rule text or unit category.
    pub fn rule(&self, id: &str) -> String {
        for (table, prefix) in [("RULE_DESCRIPTION", "MST_RULE_NAME_"), ("UNIT_SUB_CATEGORY_NAME", "MST_UNIT_SUB_CATEGORY_NAME_"), ("RULE_DESCRIPTION", "MST_RULE_COND_"), ("UNITS_NAME", "MST_UNIT_NAME_")] {
            let t = clean(&self.text(table, prefix, id));
            if !t.is_empty() {
                return t;
            }
        }
        String::new()
    }

    /// The rule of a quest "TYPE:x:VALUE:..,TYPE:..": the units it takes, a party of its own, or what
    /// each entry costs. Empty for a rule of another kind.
    fn party_rule(&self, id: &str) -> String {
        let rule = field(&self.mst("RULE", "Nd1B6ioG").get(id), "Pzn5h0Ga").unwrap_or_default();
        let one = |part: &str| {
            let v: Vec<&str> = part.split(':').collect();
            let names = |name: &dyn Fn(&str) -> String| {
                // The forms of a unit share its name; some categories have none.
                let mut all: Vec<String> = Vec::new();
                v[2..].iter().map(|id| Some(name(id)).filter(|n| !n.is_empty()).unwrap_or(format!("category {id}"))).for_each(|n| if !all.contains(&n) { all.push(n) });
                all.join("/")
            };
            let (head, list) = match v[..] {
                ["1001", "1", _, ..] => ("party with", names(&|id| self.name("unit", id))),
                ["1001", _, _, ..] => ("party only of", names(&|id| self.name("unit", id))),
                ["1003", _, _, ..] => ("party only of", names(&|id| self.text("GAME_TITLE_NAME", "MST_GAME_TITLE_NAME_", id)) + " units"),
                ["1021", _, _, ..] => ("party only of", names(&|id| self.rule(id)) + " units"),
                ["1013", _, stars, ..] => ("party only of", format!("units that start with {stars}*")),
                ["1014", ..] => ("party", "given by the quest".into()),
                ["12001" | "12002", num, id, n, ..] => ("costs", self.goods(&format!("{num}:{id}:{n}"))),
                _ => return None,
            };
            Some(format!("{head} {list}"))
        };
        rule.split(',').filter_map(one).collect::<Vec<_>>().join(", ")
    }

    /// Kind and row of a skill id: an ability, magic, LB or ("b" + id) esper skill.
    pub fn skill_row(&self, id: &str) -> Option<(&'static str, String)> {
        if let Some(id) = id.strip_prefix('b') {
            return Some(("evoke", self.mst("BEAST_SKILL", "76LymtEu").get(id)));
        }
        SKILL_TAGS.iter().find_map(|tag| {
            let k = kind(tag)?;
            Some((k.tag, self.mst(k.mst.0, k.mst.1).get(id))).filter(|r| !r.1.is_empty())
        })
    }

    pub fn skill_name(&self, id: &str) -> String {
        if let Some(id) = id.strip_prefix('b') {
            return self.text("BEAST_SKILL_NAME", "MST_BEASTSKILL_NAME_", id);
        }
        let mut names = SKILL_TAGS.iter().map(|tag| self.name(tag, id));
        names.find(|n| n != id).unwrap_or(id.into())
    }

    /// The game's short text of a skill.
    pub fn skill_text(&self, id: &str) -> String {
        let t = [
            ("ABILITY_EXPLAIN_SHORT", "MST_ABILITY_SHORTDESCRIPTION_"), ("MAGIC_EXPLAIN_SHORT", "MST_MAGIC_SHORTDESCRIPTION_"),
            ("LIMIT_BURST_DES", "MST_LIMITBURST_DESCRIPTION_"), ("BEAST_SKILL_DES", "MST_BEASTSKILL_DESCRIPTION_"),
        ];
        let t = if id.starts_with('b') { &t[3..] } else { &t[..3] };
        let id = id.trim_start_matches('b');
        t.iter().map(|t| self.text(t.0, t.1, id)).find(|t| !t.is_empty()).unwrap_or_default().replace("<br>", " ")
    }

    /// The game's template that explains an effect type.
    pub fn effect(&self, passive: bool, ty: &str) -> String {
        if passive {
            self.text("PROCESS_PASSIVE_TYPE_EXPLAIN_LONG", "MST_PROCESS_PASSIVE_TYPE_EXPLAIN_LONG_", ty)
        } else {
            self.text("PROCESS_TYPE_EXPLAIN_LONG", "MST_PROCESS_TYPE_EXPLAIN_LONG_", ty)
        }
    }
}

const SKILL_TAGS: [&str; 3] = ["abi", "magic", "lb"];

/// Kind by the word a player may use: its tag, a plural, or a longer form.
fn kind(word: &str) -> Option<&'static Kind> {
    let w = word.to_lowercase();
    let tag = match w.as_str() {
        "equip" | "equipment" => "gear",
        "ability" | "abilities" => "abi",
        "vc" => "card",
        w => w.trim_end_matches('s'),
    };
    KINDS.iter().find(|k| k.tag == tag)
}

/// Master id and user card id of a worn vision card: "MASTER-USER", or only the user card id.
pub fn card_ids(worn: &str) -> (&str, &str) {
    worn.trim_matches('"').split_once('-').unwrap_or_else(|| (worn.trim_matches('"'), worn.trim_matches('"')))
}

/// The ids of a thing of the kind `num`: for a unit, also those of its base and shifted form.
fn forms(num: &str, id: &str, row: &str) -> Vec<String> {
    let mut ids = vec![id.to_string()];
    if num == "10" {
        ids.extend(["JPW8Vs40", "woghJa61"].iter().filter_map(|k| field(row, k)).filter(|v| v != "0"));
        ids.sort();
        ids.dedup();
    }
    ids
}

/// Keep the first 20 names and count the others, unless `all`.
pub fn shorten(names: &mut Vec<String>, all: bool) {
    let more = names.len().saturating_sub(20);
    if more > 0 && !all {
        names.truncate(20);
        names.push(format!("+{more} more"));
    }
}

/// The start of the line with the hints of the game, the last one of a mission.
const HINTS: &str = "\nhints: ";

/// Text on one line, without markup.
pub fn clean(s: &str) -> String {
    strip(&s.replace("<br>", " ").replace("<br/>", " ")).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Details of one row while its fields are written.
struct Show<'a> {
    db: &'a Db,
    /// Finished lines, skills already written, skills to add because others unlock them.
    lines: Vec<String>,
    seen: HashSet<String>,
    refs: Vec<String>,
    /// Kind of the thing shown; look for drops; the currency written last.
    num: &'static str,
    drops: bool,
    /// Asked with "/new": other sources, slow to find, are not shown.
    new: bool,
    /// The `/TEXT` filter (lower case): long lists keep what has it, others are complete.
    filter: String,
    currency: String,
}

impl Show<'_> {
    /// Shorten a list (unless it is wanted `whole`), or keep the entries of a long one that the
    /// filter wants.
    fn cut(&self, names: &mut Vec<String>, whole: bool) {
        let wanted = |n: &String| plain(n).contains(&self.filter);
        if self.filter.is_empty() {
            shorten(names, whole);
        } else if names.len() > 20 && names.iter().any(wanted) {
            names.retain(wanted);
        }
    }

    /// Write the fields of a row; returns the parts that go on the row's own line. The parts of
    /// a `nested` row label its skills.
    fn row(&mut self, id: &str, row: &str, fields: &[F], nested: bool) -> Vec<String> {
        let db = self.db;
        let get = |k: &str| field(row, k).unwrap_or_default();
        let mut head: Vec<String> = Vec::new();
        for f in fields {
            let (pattern, value) = match f {
                V(p, k) => (*p, get(k).replace(',', "-")),
                N(p, k, n) => (*p, get(k).split(',').nth(*n).unwrap_or("").to_string()),
                Ids(p, k, names) => {
                    let v = get(k);
                    let name = |id: &str| names.iter().find(|n| n.0 == id).map(|n| n.1);
                    (*p, v.split(',').filter_map(name).collect::<Vec<_>>().join(","))
                }
                Pct(p, k, n) => (*p, percents(&get(k), n)),
                Set(p, k, n) => (*p, names(&get(k), n).join("/")),
                Goods(p, k) => (*p, db.goods(&get(k))),
                Made(k, i) => ("{}", db.goods_name(&get(k), &get(i))),
                Ref(p, tag, k) => (*p, db.name(tag, &get(k))),
                Rule(p, k) => {
                    // Categories 2000000x repeat the role.
                    let v = get(k);
                    let v = v.split(',').filter(|r| !r.starts_with("2000000")).map(|r| db.rule(r)).filter(|r| !r.is_empty());
                    (*p, v.collect::<Vec<_>>().join(", "))
                }
                Party(k) => ("{}", db.party_rule(&get(k))),
                Wearers(k) => ("only for {}", self.wearers(&get(k))),
                Names(p, k) => (*p, get(k).split(',').map(|i| db.skill_name(i)).collect::<Vec<_>>().join(", ")),
                Text(p, k, table, prefix) => (*p, clean(&db.text(table, prefix, &get(k)))),
                Skills(label, k) => {
                    let label = if nested { head.join(" ") } else { label.to_string() };
                    for s in get(k).split(',') {
                        let s = if *k == "76LymtEu" { format!("b{s}") } else { s.to_string() };
                        self.skill(label.trim(), &s);
                    }
                    continue;
                }
                Levels => ("{}", esper::levels(db, row)),
                Espers(p, k) => {
                    let of = |e: &str| e.split_once(':').map(|(id, pct)| format!("x{} for {}", pct.parse::<f32>().unwrap_or(0.0) / 100.0, db.name("esper", id)));
                    (*p, get(k).split(',').filter_map(of).collect::<Vec<_>>().join(", "))
                }
                Shift => ("{}", self.shift(id, row)),
                Offer => ("{}", self.offer(row, false)),
                Product => ("{}", self.product(row)),
                Price => {
                    let count = get("7iJpH5zZ").split(':').nth(2).filter(|n| *n != "1").map_or(String::new(), |n| format!("x{n} "));
                    ("{}", format!("{count}for {} {}{}", get("Qy5EvcK1"), db.name("item", &get("ak2dhKm3")), limit(row)))
                }
                Store(k) => {
                    let id = get(k);
                    let shop = db.mst("STORE_ITEM", "6uIYE15X").all(&id).into_iter().find(|l| field(l, "YWF08vZS").as_deref() == Some("50"));
                    ("at shop {}", shop.and_then(|l| field(&l, "Z20mNDvL")).map(|s| format!("{s}{}", self.closed(&s))).unwrap_or_default())
                }
                From => {
                    if !self.new {
                        self.from(id, row);
                    }
                    continue;
                }
                Node => {
                    self.node(row);
                    continue;
                }
                Rows(r) => {
                    let own = if r.own.is_empty() { id.to_string() } else { get(r.own) };
                    if matches!(own.as_str(), "" | "0") {
                        continue;
                    }
                    let mut rows = match r.find {
                        "" => db.mst(r.table, r.by).all(&own),
                        find => db.mst(r.table, r.key).rows(r.by, &find.replace("{k}", self.num).replace("{}", &own)),
                    };
                    let num = |l: &str, k: &str| field(l, k).and_then(|v| v.parse().ok()).unwrap_or(0);
                    // By EX level, rarity, level; the file order is arbitrary.
                    rows.sort_by_cached_key(|l| ["f8vk4JrD", "2EusAP6T", "9fW0TePj", "7wV3QZ80"].map(|k| num(l, k)));
                    // Of a chain of ability enhancements, only the last one.
                    if r.table == "SUBLIMATION_RECIPE" && !r.own.is_empty() {
                        let from: HashSet<String> = rows.iter().filter_map(|l| field(l, "hxu12ZFS")).collect();
                        rows.retain(|l| field(l, "Q1n9iYgz").is_some_and(|to| !from.contains(&to)));
                    }
                    let mut joined: Vec<String> = Vec::new();
                    // Equal blocks are counted; one without hints is equal to one with them.
                    let mut blocks: Vec<(String, String, usize)> = Vec::new();
                    for l in rows {
                        let row_id = field(&l, r.key).unwrap_or_default();
                        let n = self.lines.len();
                        let parts = self.row(&row_id, &l, r.fields, true).join(" ");
                        if r.join.is_empty() {
                            // A row with skills has its parts on the skill lines.
                            if !parts.is_empty() && !r.fields.iter().any(|f| matches!(f, Skills(..))) {
                                let block = std::iter::once(parts).chain(self.lines.drain(n..)).collect::<Vec<_>>().join("\n");
                                let (block, hints) = block.find(HINTS).map_or((block.as_str(), ""), |i| block.split_at(i));
                                match blocks.iter_mut().find(|b| b.0 == block && (b.1 == hints || b.1.is_empty() || hints.is_empty())) {
                                    Some(b) => {
                                        b.2 += 1;
                                        if b.1.is_empty() {
                                            b.1 = hints.into();
                                        }
                                    }
                                    None => blocks.push((block.into(), hints.into(), 1)),
                                }
                            }
                        } else if !parts.is_empty() && !joined.contains(&parts) {
                            joined.push(parts);
                        }
                    }
                    self.cut(&mut joined, r.fields.iter().any(|f| matches!(f, Offer | Product | Made(..))));
                    // The levels of one fight often share their hints: these get a number and stand only
                    // once, unless a filter may hide that place.
                    let shared = |hints: &str| self.filter.is_empty() && !hints.is_empty() && blocks.iter().filter(|b| b.1 == hints).count() > 1;
                    let mut told: Vec<&str> = Vec::new();
                    let mut blocks = blocks.iter().map(|(b, hints, n)| {
                        let hints = match told.iter().position(|t| t == hints) {
                            Some(i) => format!("{HINTS}as {}", i + 1),
                            None if shared(hints) => {
                                told.push(hints);
                                hints.replacen(':', &format!(" {}:", told.len()), 1)
                            }
                            None => hints.clone(),
                        };
                        if *n > 1 { format!("x{n} {b}{hints}") } else { format!("{b}{hints}") }
                    }).collect();
                    shorten(&mut blocks, !self.filter.is_empty());
                    self.lines.extend(blocks.iter().flat_map(|b| b.split('\n')).map(String::from));
                    if !joined.is_empty() {
                        let between = if r.table == "CAPTURE" { " " } else { ", " }; // hints are sentences
                        self.lines.push(r.join.replace("{}", &joined.join(between)));
                    }
                    continue;
                }
            };
            // "L1" is no information: known from the start.
            if !matches!(value.as_str(), "" | "0") && !(pattern == "L{}" && value == "1") {
                head.push(pattern.replace("{}", &value));
            }
        }
        head
    }

    /// "prize price", with the currency when it is not the last one written.
    fn offer(&mut self, row: &str, currency: bool) -> String {
        let get = |k: &str| field(row, k).unwrap_or_default();
        let mut o = format!("{} {}", self.db.goods(&get("7iJpH5zZ")), get("Qy5EvcK1"));
        let c = get("ak2dhKm3");
        // A filter may drop the entry that names it.
        if currency && (c != self.currency || !self.filter.is_empty()) {
            let _ = write!(o, " {}", self.db.name("item", &c));
            self.currency = c;
        }
        o + &limit(row)
    }

    /// Product of a shop with its price.
    fn product(&mut self, row: &str) -> String {
        let (kind, id) = (field(row, "YWF08vZS").unwrap_or_default(), field(row, "6uIYE15X").unwrap_or_default());
        if kind == "50" {
            let offer = self.db.mst("MEDAL_EXCHANGE", "S21FT3L8").get(&id);
            return self.offer(&offer, true);
        }
        let Some(k) = KINDS.iter().find(|k| k.num == kind && !kind.is_empty()) else { return String::new() };
        let thing = self.db.mst(k.mst.0, k.mst.1).get(&id);
        let name = self.db.kind_name(k, &id);
        match field(&thing, "E61qF5Lp") {
            _ if k.tag == "recipe" => format!("recipe {name}"),
            Some(price) => format!("{name} {price}gil"),
            None => name,
        }
    }

    /// Mark of a shop that no schedule in the tables opens.
    fn closed(&self, shop: &str) -> &'static str {
        let open = matches!(shop, "7000458" | "900105") || !self.db.mst("GACHA_STORE", "Z20mNDvL").get(shop).is_empty();
        if open { "" } else { " (maybe closed)" }
    }

    /// Everything that gives this thing; for a unit, also as its base and shifted form.
    fn from(&mut self, id: &str, row: &str) {
        let ids = forms(self.num, id, row);
        // Units a ticket buys: their banners may give the ticket.
        let mut buys: Vec<String> = Vec::new();
        if self.num == "20" {
            for l in self.db.mst("MEDAL_EXCHANGE", "S21FT3L8").rows("ak2dhKm3", id) {
                buys.extend(field(&l, "7iJpH5zZ").and_then(|p| p.strip_prefix("10:")?.split(':').next().filter(|u| !u.starts_with('9')).map(String::from)));
            }
            buys.sort();
            buys.dedup();
        }
        let mut banners = match self.num {
            "10" => summon::featuring(self.db, &ids),
            "20" if (1..=3).contains(&buys.len()) => summon::giving(self.db, &buys, id),
            _ => Vec::new(),
        };
        self.cut(&mut banners, false);
        if !banners.is_empty() {
            self.lines.push(format!("from banner {}", banners.join(", ")));
        }
        // Not under "/drop": the Obnixus Drop pages have it in their names.
        let (pages, mut sold) = if self.drops { Default::default() } else { summon::permanent(self.db, &ids.iter().map(|id| format!("{}:{id}", self.num)).collect::<Vec<_>>()) };
        for (page, mut list) in pages {
            self.cut(&mut list, false);
            self.lines.push(format!("buys at {page}: {}", list.join(", ")));
        }
        let before = self.lines.len();
        for id in &ids {
            self.row(id, "", SOURCES, false);
        }
        if !sold.is_empty() {
            // The pages of one kind sell the same for nearly the same: a few of them will do.
            if self.filter.is_empty() && sold.len() > 6 {
                let more = sold.split_off(6).len();
                sold.push(format!("+{more} more"));
            }
            self.cut(&mut sold, false);
            self.lines.push(format!("from permanent exchange {}", sold.join(", ")));
        }
        // The drop tables are slow to read: only on request, or when nothing else gives it (a
        // recipe says itself where it comes from).
        if self.num != "10" && (self.drops || (self.num != "60" && banners.is_empty() && self.lines.len() == before)) {
            let d = monster::drops(self.db, &format!("{}:{id}:", self.num), !self.filter.is_empty());
            if !d.is_empty() {
                self.lines.push(format!("from drop {}", d.join(", ")));
            }
        }
    }

    /// Lines for the skills that those shown so far unlock.
    fn unlocked(&mut self) {
        while !self.refs.is_empty() {
            for id in std::mem::take(&mut self.refs) {
                self.skill("+", &id);
            }
        }
    }

    /// One skill on its own line, once.
    fn skill(&mut self, label: &str, id: &str) {
        if matches!(id, "" | "0") || !self.seen.insert(id.to_string()) {
            return;
        }
        let name = self.db.skill_name(id);
        let body = skill(self.db, id, 0, &mut self.refs);
        let label = if label.is_empty() { String::new() } else { format!("{label} ") };
        self.lines.push(format!("{label}{name}: {body}"));
    }

    /// Who can wear gear with this condition: a sex "1@2", units "3@id:id", or a rule "7@id".
    fn wearers(&self, cond: &str) -> String {
        let (kind, ids) = cond.split_once('@').unwrap_or_default();
        let mut names: Vec<String> = Vec::new();
        for id in ids.split(':') {
            let name = match (kind, id) {
                ("1", "1") => "male units".into(),
                ("1", "2") => "female units".into(),
                ("3", _) => self.db.name("unit", id),
                // The game has no name for the rule of the role support.
                ("7", _) => Some(self.db.rule(id)).filter(|n| !n.is_empty()).unwrap_or_else(|| {
                    let rule = field(&self.db.mst("RULE", "Nd1B6ioG").get(id), "Pzn5h0Ga").unwrap_or_default();
                    let role = ROLE.iter().find(|r| rule.strip_prefix("1015:0:") == Some(r.0));
                    role.map_or(id.into(), |r| format!("{} units", r.1))
                }),
                _ => String::new(),
            };
            // The forms of a unit share its name.
            if !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
        }
        names.join("/")
    }

    /// Id of the form a unit shifts to or from. Turns: wait at battle start, length, cooldown.
    fn shift(&self, id: &str, row: &str) -> String {
        let own = field(row, "JPW8Vs40").unwrap_or_default();
        if matches!(own.as_str(), "" | "0") {
            return String::new();
        }
        let units = self.db.mst("UNIT", "3HriTp6B");
        let other = if own != id { own } else {
            let base = units.rows("JPW8Vs40", id).into_iter().filter_map(|l| field(&l, "3HriTp6B")).find(|x| x != id);
            let Some(base) = base else { return String::new() };
            base
        };
        let s = self.db.mst("NV_SHIFT", "rZhG3M4b").get(&field(row, "rZhG3M4b").unwrap_or_default());
        let turns = field(&s, "f7yISEz8").unwrap_or_default();
        let t: Vec<&str> = turns.split(':').collect();
        let mut o = format!("{} {other}", if field(&s, "4fbM3gWc").as_deref() == Some("3") { "super LB form" } else { "shift form" });
        for (i, what) in ["ready after", "lasts", "cooldown"].iter().enumerate() {
            if let Some(n) = t.get(i).filter(|n| !matches!(**n, "" | "0")) {
                let _ = write!(o, " {what} {n}t");
            }
        }
        o
    }

    fn node(&mut self, row: &str) {
        let get = |k: &str| field(row, k).unwrap_or_default();
        let label = format!("board {}* {}CP", get("9fW0TePj"), get("0A1BkNWb"));
        match esper::gives(row) {
            // Stat nodes of the same cost share a line.
            Gives::Stat(stat) => {
                let label = format!("{label} each: ");
                match self.lines.iter_mut().find(|l| l.starts_with(&label)) {
                    Some(l) => l.push_str(&format!(", {stat}")),
                    None => self.lines.push(label + &stat),
                }
            }
            Gives::Skill(id) => self.skill(&label, &id),
            Gives::Res(res) => self.lines.push(format!("{label} {res}")),
            Gives::Nothing => {}
        }
    }

    /// Tribe, lore, stats, skills and AI of a monster: from all monsters with its name.
    fn monster(&mut self, ids: &[String], name: &str) {
        let dict = self.db.texts("MONSTER_DICTIONARY_NAME", "MST_MONSTERDICTIONARY_NAME_");
        let same = dict.rows("v", name).into_iter().find(|l| field(l, "v").is_some_and(|v| clean(&v) == name));
        if let Some(id) = same.as_ref().and_then(|l| dict.id(l.as_bytes())).map(|i| i.to_string()) {
            let row = self.db.mst("MONSTER_DICTIONARY", "V9j8wJcC").get(&id);
            let tribe = tribes(&field(&row, "a9qg8vnP").unwrap_or_default());
            let text = clean(&self.db.text("MONSTER_DIC_EXPLAIN_SHORT", "MST_MONSTERDICTIONARY_SHORTDESCRIPTION_", &id));
            self.lines.push(format!("{tribe}: {text}"));
        }
        let all = !self.filter.is_empty();
        let (mut lines, mut minds) = monster::stats(self.db, ids, all);
        // "/hp306000000": all about this version; "/ai": the rules. Not the lines with that text.
        let version_only = self.filter.split(' ').all(of_version);
        let hp = self.filter.split(' ').find_map(|f| f.strip_prefix("hp")).filter(|_| version_only).map(String::from);
        let rules = version_only && self.filter.split(' ').any(|f| f == "ai");
        if let Some(hp) = &hp {
            let version = |l: &str| l.starts_with('L') && l.contains(" hp");
            lines.retain(|l| !version(l) || l.contains(&format!(" hp{hp} ")));
            minds.retain(|m| m.has(hp));
            if !lines.iter().any(|l| version(l)) {
                self.filter.clear();
                self.lines = vec![format!("!no version with hp{hp}")];
                return;
            }
        }
        let whole = rules || hp.is_some();
        if whole {
            self.filter.clear();
        }
        let (skills, ai) = monster::habits(self.db, &minds, whole);
        if rules {
            self.lines.clear();
        } else {
            self.lines.extend(lines);
            self.lines.extend(skills);
        }
        self.lines.extend(ai);
    }
}

/// "beast/dragon" for "1,7".
pub fn tribes(ids: &str) -> String {
    ids.split(',').filter_map(|t| TRIBE.get(t.parse::<usize>().ok()?.wrapping_sub(1)).copied()).collect::<Vec<_>>().join("/")
}

/// "ai" or "hp220000": a filter for the versions of a monster.
fn of_version(filter: &str) -> bool {
    filter == "ai" || filter.strip_prefix("hp").is_some_and(|n| n.parse::<u64>().is_ok())
}

/// Purchase limit of an exchange offer.
fn limit(row: &str) -> String {
    match (field(row, "kR4n5DxP").as_deref(), field(row, "x0NDnEC9")) {
        (Some("1"), Some(n)) => format!(" (max {n})"),
        _ => String::new(),
    }
}

struct Match {
    /// Lower is better: exact, prefix, substring; kind; preference within the kind.
    rank: (u8, usize, u64),
    kind: &'static Kind,
    id: String,
    name: String,
}

/// A name as it is compared: in lower case, with the apostrophe of the keyboard.
pub fn plain(s: &str) -> String {
    s.replace('\u{2019}', "'").to_lowercase()
}

/// How well a name fits: 0 exact, 1 prefix, 2 substring, 3 all words. `want` is lower case.
pub fn fit(name: &str, want: &str) -> Option<u8> {
    let (n, w) = (name.as_bytes(), want.as_bytes());
    let at = |i: usize| n.get(i..i + w.len()).is_some_and(|x| x.eq_ignore_ascii_case(w));
    match () {
        _ if w.is_empty() => None,
        _ if at(0) => Some((n.len() > w.len()) as u8),
        _ if (1..n.len().saturating_sub(w.len() - 1)).any(|i| n[i].eq_ignore_ascii_case(&w[0]) && at(i)) => Some(2),
        _ => (w.contains(&b' ') && want.split(' ').all(|w| fit(name, w).is_some())).then_some(3),
    }
}

/// Whether a row of a menu begins with this name, the longest name first. '/' and ';' separate attacks and commands, so
/// a row has none.
fn begins(name: &str, row: &str) -> Option<u8> {
    let name = plain(name).replace(['/', ';'], " ");
    row.strip_prefix(&name)?.starts_with(' ').then(|| u8::MAX - name.len().min(250) as u8)
}

/// Does each word of a name (lower case) occur with at most one wrong letter in four?
fn near(name: &str, want: &str) -> Option<u8> {
    let distance = |a: &[u8], b: &[u8]| {
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, x) in a.iter().enumerate() {
            let mut diagonal = std::mem::replace(&mut row[0], i + 1);
            for (j, y) in b.iter().enumerate() {
                let new = (diagonal + !x.eq_ignore_ascii_case(y) as usize).min(row[j] + 1).min(row[j + 1] + 1);
                diagonal = std::mem::replace(&mut row[j + 1], new);
            }
        }
        row[b.len()]
    };
    let close = |w: &str| name.split(' ').any(|n| n.len().abs_diff(w.len()) <= w.len() / 4 && distance(n.as_bytes(), w.as_bytes()) <= w.len() / 4);
    want.split(' ').all(close).then_some(0)
}

/// All things whose id is `q`, or whose name matches it by `fit`.
fn search(db: &Db, q: &str, only: Option<&'static Kind>, owned: &dyn Fn(&str) -> bool) -> Vec<Match> {
    // Each word of `q` is in a name that fits, so most rows need no closer look than for the longest one.
    let word = plain(q).split(|c: char| !c.is_ascii_alphanumeric()).max_by_key(|w| w.len()).filter(|w| !w.is_empty()).map(String::from);
    search_by(db, q, only, owned, fit, word.as_deref())
}

/// `search` by another measure than `fit`. Only rows with `word`, in lower case, are looked at.
fn search_by(db: &Db, q: &str, only: Option<&'static Kind>, owned: &dyn Fn(&str) -> bool, fit: fn(&str, &str) -> Option<u8>, word: Option<&str>) -> Vec<Match> {
    let want = plain(q);
    let by_id = !q.is_empty() && q.bytes().all(|c| c.is_ascii_digit());
    let mut v: Vec<Match> = Vec::new();
    for (i, k) in KINDS.iter().enumerate().filter(|(_, k)| only.is_none_or(|o| o.tag == k.tag)) {
        let mut add = |id: String, level: u8, name: &str| {
            let n: u64 = id.parse().unwrap_or(0);
            // Units: an owned one, else the highest form (ids 700000000+ are event copies).
            let prefer = match k.tag {
                "unit" if owned(&id) => 0,
                "unit" => 1 + if n < 700_000_000 { 700_000_000 - n } else { n },
                _ => n,
            };
            let name = clean(name);
            // Recipes share the name of what they make: only when asked for.
            if !name.is_empty() && (k.tag != "recipe" || only.is_some() || by_id) {
                v.push(Match { rank: (level, i, prefer), kind: k, id, name });
            }
        };
        // The rule files are slow to read: only when asked for or when no table has the name.
        let listed = match k.tag {
            "banner" => Some(summon::banners as fn(&Db) -> Vec<(String, String)>),
            "event" => Some(summon::events as _),
            _ => None,
        };
        if let Some(list) = listed {
            if only.is_some() {
                for (id, name) in list(db) {
                    if let Some(level) = if by_id { (id == q).then_some(0) } else { fit(&name, &want) } {
                        add(id, level, &name);
                    }
                }
            }
            continue;
        }
        let table = db.texts(k.name.0, k.name.1);
        if by_id {
            let named = |id: &str| table.rows("key", &format!("_{id}")).into_iter().find(|l| table.id(l.as_bytes()).is_some());
            // The levels of a quest have numbers of their own, some the same as those of shops.
            let of_level = || {
                let id = if k.tag == "quest" && only.is_some() { field(&db.mst("MISSION", "qo3PECw6").get(q), k.mst.1)? } else { return None };
                named(&id).map(|l| (id, l))
            };
            if let Some((id, l)) = named(q).map(|l| (q.to_string(), l)).or_else(of_level) {
                add(id, 0, &field(&l, "v").unwrap_or_default());
            }
            continue;
        }
        let look = |l: &[u8]| {
            // The first text after "v": is the English one; compare it before any decoding.
            let Some(at) = find(l, b"\"v\":").map(|i| i + 4) else { return };
            let Some(start) = l[at..].iter().position(|&c| c == b'"').map(|i| at + i + 1) else { return };
            let end = find(&l[start..], b"\"").map_or(l.len(), |e| start + e);
            let Ok(raw) = std::str::from_utf8(&l[start..end]) else { return };
            let level = if raw.is_ascii() && !raw.contains('\\') { fit(raw, &want) } else {
                std::str::from_utf8(l).ok().and_then(|l| field(l, "v")).and_then(|n| fit(&plain(&n), &want))
            };
            if let Some((level, id)) = level.and_then(|x| Some((x, table.id(l)?))) {
                let name = std::str::from_utf8(l).ok().and_then(|l| field(l, "v")).unwrap_or_default();
                add(id.to_string(), level, &name);
            }
        };
        table.with(word.unwrap_or(""), look);
    }
    v.sort_by_key(|m| m.rank);
    v
}

/// `i [KIND] NAME|ID [/TEXT]`: details of the best match and a list of the others. `/TEXT`
/// keeps only the lines with that text, of a quest whole missions.
pub fn info(q: &str) -> String {
    info_of(&package_dir(), crate::host::online(), q)
}

/// `info` from the tables below `root`. `online`: they are those of FFBE ReVision.
pub fn info_of(root: &str, online: bool, q: &str) -> String {
    if online {
        let named = |name: &str| search(&Db::kept(root), name, None, &|_| false).first().is_some_and(|m| m.rank.0 <= 1);
        if let Some(why) = offline_only(q, named) {
            return format!("!{why}\n");
        }
    }
    info_in(root, q)
}

/// The objectives in these lines of a screen, parted by '|', where each has its reward behind it; one
/// line each, empty for one that no table knows. In the letters of `plain`.
pub fn objectives(lines: &str) -> String {
    objectives_in(&package_dir(), lines)
}

fn objectives_in(root: &str, lines: &str) -> String {
    let lines: Vec<String> = lines.split('|').map(plain).collect();
    let mut found = vec![String::new(); lines.len()];
    Db::new(root.into()).texts("CHALLENGE_NAME", "MST_CHALLENGE_NAME_").each(|row| {
        let Some(name) = field(row, "v").map(|v| plain(&clean(&v))).filter(|n| !n.is_empty()) else { return };
        for (line, best) in lines.iter().zip(&mut found) {
            // "use magic break", not "use magic".
            if name.len() > best.len() && line.strip_prefix(name.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with(' ')) {
                best.clone_from(&name);
            }
        }
    });
    found.join("\n") + "\n"
}

pub const NO_SAVE: &str = "FFBE ReVision keeps your units, items and progress on its server: own, st, opt, /new and /board cannot read them";
pub const NO_RULES: &str = "FFBE ReVision keeps its battles, drops and banners on its server: look on the screen";

/// Why a query of `i` has no answer in FFBE ReVision, where save and rules are on the server.
fn offline_only(q: &str, named: impl Fn(&str) -> bool) -> Option<&'static str> {
    let q = q.trim().to_lowercase();
    let first = |s: &str| s.split_whitespace().next().unwrap_or("").to_string();
    let (name, filter) = q.rsplit_once(" /").unwrap_or((&q, ""));
    match &*first(filter) {
        "new" | "board" => Some(NO_SAVE),
        "ai" | "banner" => Some(NO_RULES),
        f if f.starts_with("drop") => Some(NO_RULES),
        f if f.strip_prefix("hp").is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())) => Some(NO_RULES),
        _ if ["foe", "foes"].contains(&&*first(name)) => Some(NO_RULES),
        // Not when it is a name: "Event Coin".
        _ => (kind(&first(name)).is_some_and(|k| ["banner", "event"].contains(&k.tag)) && !named(name)).then_some(NO_RULES),
    }
}

/// Ids of the units in the save.
fn owned_units(root: &str) -> HashSet<String> {
    let save = std::fs::read_to_string(format!("{root}/state/campaign.json")).unwrap_or_default();
    members(part(&save, "roster")).iter().filter_map(|u| field(u, "master_id")).collect()
}

fn info_in(root: &str, q: &str) -> String {
    let db = Db::kept(root);
    if db.texts("UNITS_NAME", "MST_UNIT_NAME_").file.is_none() {
        return format!("!no game tables under {root}\n");
    }
    let q = q.trim();
    // What `tour` found in the script of a map.
    if let Some(id) = q.strip_prefix("fight ").filter(|id| id.bytes().all(|c| c.is_ascii_digit())) {
        return monster::fight(&db, id).map_or("!no match\n".into(), |f| f + "\n");
    }
    if let Some(q) = q.strip_prefix("foe ") {
        return foes::one(&db, q.trim());
    }
    if let Some(q) = q.strip_prefix("foes ") {
        return foes::stages(&db, q.trim());
    }
    // The filter starts at the last " /": a few names have one.
    let (name, filter) = q.rsplit_once(" /").map_or((q, ""), |(n, f)| (n.trim(), f.trim()));
    // "/hp220000 /ai" in any order: the rules of that version.
    let (name, both) = name.rsplit_once(" /").filter(|n| of_version(n.1.trim()) && of_version(filter)).map_or((name, String::new()), |(n, f)| (n.trim(), format!("{} {filter}", f.trim())));
    let filter = if both.is_empty() { filter } else { &both };
    let roster = OnceCell::new();
    let owned = |id: &str| roster.get_or_init(|| owned_units(root)).contains(id);
    let words: Vec<&str> = name.split_whitespace().collect();
    let tries = [
        words.split_first().and_then(|(k, rest)| Some((kind(k)?, rest.join(" ")))),
        // "ID KIND ...", as the list of matches prints it.
        words.get(1).filter(|_| words[0].bytes().all(|c| c.is_ascii_digit())).and_then(|k| Some((kind(k)?, words[0].into()))),
    ];
    // A name that starts with the whole text wins over a kind word: "Magic Break".
    let mut found = search(&db, name, None, &owned);
    if found.first().is_none_or(|m| m.rank.0 > 1) {
        let mut kinds = tries.into_iter().flatten().filter(|t| !t.1.is_empty()).map(|(k, rest)| search(&db, &rest, Some(k), &owned));
        found = kinds.find(|v| !v.is_empty()).unwrap_or(found);
    }
    let mut filter = filter;
    if found.is_empty() && !filter.is_empty() {
        found = search(&db, q, None, &owned);
        if !found.is_empty() {
            filter = "";
        }
    }
    for tag in ["banner", "event"] {
        if found.is_empty() {
            found = search(&db, name, kind(tag), &owned);
        }
    }
    if let Some(k) = kind("monster").filter(|_| found.is_empty()) {
        let want = name.trim_start_matches("monster ").trim_end_matches(" monster").to_lowercase();
        found.extend(monster::event_names(&db).into_iter().filter_map(|(id, name)| Some(Match { rank: (if id == want { 0 } else { fit(&name, &want)? }, 0, id.parse().unwrap_or(0)), kind: k, id, name })));
        found.sort_by_key(|m| m.rank);
        found.dedup_by(|a, b| a.id == b.id);
    }
    // A level of a quest: that quest, with only the levels of this name.
    let whole = filter.is_empty();
    let mut level = plain(name.trim_start_matches("quest "));
    if found.is_empty() && !level.bytes().all(|c| c.is_ascii_digit()) {
        let mut levels: Vec<(u8, u64)> = Vec::new();
        db.texts("MISSION", "MST_MISSION_NAME_").each(|l| {
            let id = field(l, "key").and_then(|k| k.strip_prefix("MST_MISSION_NAME_")?.parse().ok());
            levels.extend(id.and_then(|id| Some((fit(&plain(&field(l, "v")?), &level)?, id))));
        });
        levels.sort_unstable();
        let best = levels.first().copied();
        // Many quests may have a level of this name.
        let missions = db.mst("MISSION", "qo3PECw6");
        let mut quests: Vec<String> = Vec::new();
        for id in levels.iter().take_while(|l| Some(l.0) == best.map(|b| b.0)).filter_map(|l| field(&missions.get(&l.1.to_string()), "U9iHsau3")) {
            if !quests.contains(&id) {
                quests.push(id);
            }
        }
        found = quests.iter().flat_map(|id| search(&db, id, kind("quest"), &owned)).collect();
        // Only some words of it were asked for: its whole name is what the lines have in one piece.
        if let Some((3, id)) = best {
            level = plain(&clean(&db.text("MISSION", "MST_MISSION_NAME_", &id.to_string())));
        }
        if !found.is_empty() && filter.is_empty() {
            filter = &level;
        }
    }
    if found.is_empty() {
        found = search_by(&db, name, None, &owned, near, None);
    }
    let Some(best) = found.first() else { return "!no match\n".into() };
    let k = best.kind;
    let mut show = Show { db: &db, lines: Vec::new(), seen: HashSet::new(), refs: Vec::new(), num: k.num, drops: filter.starts_with("drop"), new: !k.num.is_empty() && ["new", "new all"].contains(&filter.to_lowercase().as_str()), filter: plain(filter), currency: String::new() };
    let row = db.mst(k.mst.0, k.mst.1).get(&best.id);
    let head = show.row(&best.id, &row, k.fields, false);
    // Things of one name are often one thing for a player: the rarities of a unit, the moogles.
    let same_name = || found.iter().filter(|m| m.kind.tag == k.tag && m.name == best.name).map(|m| m.id.clone());
    if k.tag == "banner" {
        show.lines = summon::banner(&db, &best.id, !filter.is_empty());
    }
    if k.tag == "event" {
        show.lines = summon::event(&db, &best.id);
    }
    if k.tag == "esper" {
        // "/board", "/board atk": the way over the board.
        if let Some(goal) = show.filter.strip_prefix("board").map(|g| g.trim().to_string()) {
            show.lines = esper::board(&db, &best.id, if goal.is_empty() { "killer" } else { &goal });
            show.filter.clear();
            show.refs.clear();
        } else {
            show.lines.extend(monster::esper(&db, &best.name).map(|f| f.clone() + &crate::route::hidden(&f)));
        }
    }
    if show.new {
        let mut ids = forms(k.num, &best.id, &row);
        ids.extend(same_name());
        show.lines = unearned(&db, k.num, &ids, show.filter == "new all");
        show.filter.clear();
        show.refs.clear();
    }
    if k.tag == "monster" {
        show.monster(&same_name().collect::<Vec<_>>(), &best.name);
    }
    show.unlocked();
    let mut o = format!("{} {} {}", best.id, k.tag, best.name);
    if !head.is_empty() {
        let _ = write!(o, " {}", head.join(" "));
    }
    o.push('\n');
    // The objectives and hints of a mission go with its name.
    let more = |l: &String| k.tag == "quest" && ["objectives: ", "hints"].iter().any(|p| l.starts_with(p));
    for lines in show.lines.chunk_by(|_, next| more(next)).filter(|lines| lines.iter().any(|l| plain(l).contains(&show.filter))) {
        o.push_str(&lines.join("\n"));
        o.push('\n');
    }
    if whole {
        o.push_str(&others(&found));
    }
    o
}

/// The quest objectives that give one of these things of the kind `num` and that the save has not
/// met yet, those that give most first, 20 of them or `all`; whether a quest is open is another question.
fn unearned(db: &Db, num: &str, ids: &[String], all: bool) -> Vec<String> {
    let save = std::fs::read_to_string(format!("{}/state/campaign.json", db.root)).unwrap_or_default();
    let done = part(part(&save, "progress"), "cleared_challenges"); // {"quest": ["objective", ..]}
    let mut found: Vec<(u32, u32, String)> = Vec::new();
    db.mst("CHALLENGE", "V36ygRYs").each(|row| {
        // "kind:id:count,..", some with spaces in it.
        let goods = field(row, "dX6cor8j").unwrap_or_default();
        let goods: Vec<Vec<&str>> = goods.split(',').map(|g| g.split(':').map(str::trim).collect::<Vec<_>>()).filter(|g| g[0] == num && g.get(1).is_some_and(|id| ids.iter().any(|i| i == id))).collect();
        if goods.is_empty() {
            return;
        }
        let moogle = goods.iter().find_map(|g| db.moogle(g));
        let count: u32 = goods.iter().map(|g| g.get(2).and_then(|n| n.parse().ok()).unwrap_or(1)).sum();
        let get = |k: &str| field(row, k).unwrap_or_default();
        let (id, quest) = (get("V36ygRYs"), get("qo3PECw6"));
        if members(part(done, &quest)).iter().any(|c| c.trim_matches('"') == id) {
            return;
        }
        let mission = db.mst("MISSION", "qo3PECw6").get(&quest);
        if mission.is_empty() {
            return; // left over from a quest that the game does not have
        }
        let energy = field(&mission, "B6kyCQ9M").and_then(|e| e.parse().ok()).unwrap_or(0);
        let name = clean(&db.text("MISSION", "MST_MISSION_NAME_", &quest));
        let goal = clean(&db.text("CHALLENGE_NAME", "MST_CHALLENGE_NAME_", &id));
        let mut line = format!("x{count} {quest} {name}: {goal}; {energy}NRG");
        if let Some((_, what)) = &moogle {
            let _ = write!(line, "; {what}");
        }
        let rule = db.party_rule(&field(&mission, "Kn03YQLk").unwrap_or_default());
        if !rule.is_empty() {
            let _ = write!(line, "; {rule}");
        }
        found.push((count * moogle.map_or(1, |m| m.0), energy, line));
    });
    found.sort_by_key(|f| (std::cmp::Reverse(f.0), f.1));
    if found.is_empty() {
        return vec!["no quest objective left that gives it".into()];
    }
    let mut lines = found.into_iter().map(|f| f.2).collect();
    shorten(&mut lines, all);
    lines
}

/// The attack that a name or id stands for, as `decode` reads it from its row: an ability,
/// limit burst, magic, or the normal attack of a unit, an owned form first; with "id name".
/// "unit Lightning" is only the unit, as there is an ability of that name. "row Fira Fire damage to all enemies mp 9" is
/// the skill whose name begins this row of a menu in battle.
pub fn attack<T>(q: &str, decode: impl Fn(&str) -> Option<T>) -> Option<(String, T)> {
    attack_in(&root(), q, decode)
}

fn attack_in<T>(root: &str, q: &str, decode: impl Fn(&str) -> Option<T>) -> Option<(String, T)> {
    let (db, roster) = (Db::kept(root), owned_units(root));
    let mut found: Vec<Match> = if let Some(row) = q.strip_prefix("row ") {
        in_row(&db, row, &roster).into_iter().collect()
    } else {
        // A unit and its limit burst can have one number.
        let (tags, q): (&[&str], &str) = match q.split_once(' ') {
            Some(("unit", q)) => (&["unit"], q),
            Some(("lb", q)) => (&["lb"], q),
            _ => (&["abi", "lb", "magic", "unit"], q),
        };
        tags.iter().flat_map(|tag| search(&db, q, kind(tag), &|id| roster.contains(id))).collect()
    };
    found.sort_by_key(|m| m.rank.0); // stable: the better match first, then the kinds in this order
    found.iter().find_map(|m| decoded(&db, m, &decode))
}

fn decoded<T>(db: &Db, m: &Match, decode: impl Fn(&str) -> Option<T>) -> Option<(String, T)> {
    Some((format!("{} {} {}", m.id, m.kind.tag, m.name), decode(&db.mst(m.kind.mst.0, m.kind.mst.1).get(&m.id))?))
}

/// What `attack` tells, for the spell of just this name; some abilities have it too.
pub fn spell<T>(name: &str, decode: impl Fn(&str) -> Option<T>) -> Option<(String, T)> {
    let db = Db::kept(&root());
    search(&db, name, kind("magic"), &|_| false).iter().filter(|m| m.name.eq_ignore_ascii_case(name.trim())).find_map(|m| decoded(&db, m, &decode))
}

/// Whether the game itself tells when the unit begins with its next cast after this one of what `attack` found: a spell, or a skill of
/// a chain family (ChainGroupDetailMstList). See `chain::RECOVERY`.
pub fn paced(found: &str) -> bool {
    let mut words = found.split(' ');
    let (id, kind) = (words.next().unwrap_or(""), words.next());
    kind == Some("magic") || !Db::kept(&root()).mst("CHAIN_FAMILY_DETAIL", "ULAYukCb").get(id).is_empty()
}

/// `board STARS CP (0,1)(1,1).. / ESPER [/ GOAL]`: the ways over the board of an esper of which the game has shown so much, as
/// the save of FFBE ReVision is not here. See `esper::ways_from`.
pub fn board(q: &str) -> String {
    board_in(&root(), q)
}

pub fn board_in(root: &str, q: &str) -> String {
    let mut parts = q.splitn(3, " / ");
    let (Some(own), Some(name), goal) = (parts.next(), parts.next(), parts.next().unwrap_or_default()) else { return "!board STARS CP TAKEN / ESPER [/ GOAL]\n".into() };
    let mut own = own.split_whitespace();
    let mut number = || own.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    let (rank, cp) = (number(), number());
    let taken: HashSet<String> = own.next().unwrap_or("").split(['(', ')']).filter(|t| !t.is_empty()).map(String::from).collect();
    let db = Db::kept(root);
    let Some(best) = search(&db, name, kind("esper"), &|_| false).into_iter().min_by_key(|m| m.rank) else { return format!("!no esper '{name}'\n") };
    esper::ways_from(&db, &best.id, &goal.to_lowercase(), Some(esper::Own { rank, cp, taken: &|at, _| taken.contains(at) })).into_iter().map(|l| l + "\n").collect()
}

/// `grow LEVEL MOST / UNIT`: what the next awakening of a unit takes of what the player has: "gil 2500", "124/15 Crimson Tear".
/// `grow LEVEL MOST TO / UNIT`: the EXP to that level, "exp 589286". Its highest level tells which form it is. Several units
/// stand between " | ", and their answers between lines "--".
pub fn grow(q: &str, have: &HashMap<i32, i32>) -> String {
    all_grow_in(&root(), q, have)
}

fn all_grow_in(root: &str, q: &str, have: &HashMap<i32, i32>) -> String {
    let all: Vec<String> = q.split(" | ").map(|q| grow_in(root, q, have)).collect();
    // An error is one of its unit only.
    if let [one] = &all[..] { one.clone() } else { all.iter().map(|a| a.trim_start_matches('!')).collect::<Vec<_>>().join("--\n") }
}

fn grow_in(root: &str, q: &str, have: &HashMap<i32, i32>) -> String {
    let Some((levels, name)) = q.split_once(" / ") else { return "!grow LEVEL MOST [TO] / UNIT\n".into() };
    let levels: Vec<i64> = levels.split_whitespace().filter_map(|n| n.parse().ok()).collect();
    let [level, most, ref to @ ..] = levels[..] else { return "!grow LEVEL MOST [TO] / UNIT\n".into() };
    let db = Db::kept(root);
    let forms = search(&db, name, kind("unit"), &|_| false).into_iter().filter(|m| m.name.eq_ignore_ascii_case(name));
    let rows = forms.map(|m| (db.mst("UNIT", "3HriTp6B").get(&m.id), m.id)).filter(|r| esper::number(&r.0, "aU3o2D4t") == most);
    let rows: Vec<(String, String)> = rows.collect();
    let Some((unit, id)) = rows.first() else { return format!("!no unit '{name}' with the highest level {most}\n") };
    // One with 7 stars and with NV, or two units: "Charlotte" stands for two that take different EXP.
    let several = format!("!several units or forms of '{name}' have the highest level {most}\n");
    if let Some(to) = to.first() {
        if rows.iter().any(|r| field(&r.0, "0W7g6YXS") != field(unit, "0W7g6YXS")) {
            return several;
        }
        // Each row holds the EXP of one level, not the sum up to it.
        let steps = db.mst("UNIT_EXP_PATTERN", "0W7g6YXS").all(&field(unit, "0W7g6YXS").unwrap_or_default());
        let exp: i64 = steps.iter().filter(|l| (level + 1..=*to).contains(&esper::number(l, "7wV3QZ80"))).map(|l| esper::number(l, "93fnYUJG")).sum();
        return format!("exp {exp}\n");
    }
    if rows.len() > 1 {
        return several;
    }
    let up = db.mst("UNIT_CLASS_UP", "3HriTp6B").get(id);
    if up.is_empty() {
        return String::new();
    }
    let mut o = format!("gil {}\n", esper::number(&up, "7UR4J2SE"));
    for goods in field(&up, "KCk8u0am").unwrap_or_default().split(',') {
        if let [num, item, n, ..] = goods.split(':').collect::<Vec<_>>()[..] {
            let has = have.get(&item.parse().unwrap_or(0)).filter(|_| num == "20").unwrap_or(&0);
            o += &format!("{has}/{n} {}\n", db.goods_name(num, item));
        }
    }
    o
}

/// Where the tables are; a test has its own.
fn root() -> String {
    #[cfg(test)]
    if let Some(root) = Some(tests::ROOT.with_borrow(String::clone)).filter(|r| !r.is_empty()) {
        return root;
    }
    package_dir()
}

/// See `fx::blows`, for what `attack` found: "201420 abi Auto Crossbow". The normal attack of a unit is one time ATK²/DEF.
pub fn blows(found: &str) -> Vec<Blow> {
    match found.split(' ').collect::<Vec<_>>()[..] {
        [_, "unit", ..] => vec![Blow { atk: 1.0, mag: 0.0, elems: Vec::new(), other: false }],
        [id, ..] => crate::fx::blows(&skill(&Db::kept(&root()), id, 0, &mut Vec::new())),
        _ => Vec::new(),
    }
}

/// The number of the limit burst that a unit of this name has at this level: that of the owned form which reaches it, else of
/// the lowest one, as in FFBE ReVision, whose save is not here.
pub fn burst(name: &str, level: u32) -> Option<String> {
    burst_in(&Db::kept(&root()), &owned_units(&root()), name, level)
}

fn burst_in(db: &Db, roster: &HashSet<String>, name: &str, level: u32) -> Option<String> {
    let units = search(db, name, kind("unit"), &|_| false);
    let best = units.iter().min_by_key(|m| m.rank)?;
    let form = |m: &Match| {
        let row = db.mst(m.kind.mst.0, m.kind.mst.1).get(&m.id);
        Some((!roster.contains(&m.id), field(&row, "aU3o2D4t")?.parse::<u32>().ok().filter(|most| *most >= level)?, field(&row, "PR2HIc71")?))
    };
    units.iter().filter(|m| m.name == best.name).filter_map(form).min().map(|f| f.2)
}

/// The skill in this row of a menu in battle: "blizzard ice damage to one enemy mp 3 black 1", ".. +lb". The one with this
/// description counts, and of these the one with this cost, as there are namesakes (forms of a unit, monsters), else
/// the longest name. The forms of a unit can share a limit burst with other frames; its number is that of the form: an
/// owned one counts, else the highest, as a companion has. Without a save, as in FFBE ReVision, it is the lowest: the
/// highest forms are not out there.
fn in_row(db: &Db, row: &str, roster: &HashSet<String>) -> Option<Match> {
    let row = plain(row);
    let magic = row.rsplit_once(' ').and_then(|(rest, level)| level.parse::<u32>().ok().and(rest.rsplit(' ').next())).is_some_and(|kind| ["black", "white", "green"].contains(&kind));
    let (tag, texts, prefix) = match () {
        _ if row.ends_with("+lb") => ("lb", "LIMIT_BURST_DES", "MST_LIMITBURST_DESCRIPTION_"),
        _ if magic => ("magic", "MAGIC_EXPLAIN_SHORT", "MST_MAGIC_SHORTDESCRIPTION_"),
        _ => ("abi", "ABILITY_EXPLAIN_SHORT", "MST_ABILITY_SHORTDESCRIPTION_"),
    };
    let mut found = search_by(db, &row, kind(tag), &|_| false, begins, None);
    // How much of the row its name and its description are.
    let told = |m: &Match| {
        let name = plain(&m.name).len();
        let text = plain(&clean(&db.text(texts, prefix, &m.id))).replace(['/', ';'], " ");
        if !text.is_empty() && row.get(name..).is_some_and(|rest| rest.trim_start().starts_with(&text)) { name + text.len() } else { 0 }
    };
    let cost = row.rsplit_once(" mp ").and_then(|r| r.1.split(' ').next()).unwrap_or("").to_string();
    let form = |m: &Match| match tag {
        "lb" if roster.contains(&m.id) => (false, 0),
        "lb" if !roster.is_empty() => (false, u64::MAX - m.rank.2),
        // Of skills the one that costs as much.
        _ => (field(&db.mst(m.kind.mst.0, m.kind.mst.1).get(&m.id), "8cY9hejo").unwrap_or_default() != cost, m.rank.2),
    };
    found.sort_by_cached_key(|m| (std::cmp::Reverse(told(m)), m.rank.0, form(m)));
    found.into_iter().next()
}

/// The matches after the best one, as "id,id kind name" lines; same names share a line.
fn others(found: &[Match]) -> String {
    let mut groups: Vec<(&Match, Vec<&str>)> = Vec::new();
    let mut at: HashMap<(&str, &str), usize> = HashMap::new();
    for (i, m) in found.iter().enumerate() {
        let g = *at.entry((m.kind.tag, &m.name)).or_insert_with(|| {
            groups.push((m, Vec::new()));
            groups.len() - 1
        });
        if i > 0 {
            groups[g].1.push(&m.id);
        }
    }
    groups.retain(|g| !g.1.is_empty() && !(g.0.kind.tag == "monster" && std::ptr::eq(g.0, &found[0])));
    let mut o = String::new();
    for (m, ids) in groups.iter().take(12) {
        let more = if ids.len() > 4 { format!("(+{})", ids.len() - 4) } else { String::new() };
        let _ = writeln!(o, "{}{more} {} {}", ids[..ids.len().min(4)].join(","), m.kind.tag, m.name);
    }
    if groups.len() > 12 {
        let _ = writeln!(o, "+{} more names", groups.len() - 12);
    }
    if o.is_empty() { o } else { format!("also:\n{o}") }
}

/// `own [KIND] [NAME]`: what the save holds, one line per kind; for units one per level and gear.
pub fn own(q: &str) -> String {
    own_in(&package_dir(), q)
}

fn own_in(root: &str, q: &str) -> String {
    let Ok(save) = std::fs::read_to_string(format!("{root}/state/campaign.json")) else { return format!("!no save under {root}\n") };
    let db = Db::new(root.into());
    let q = q.trim();
    if let Some(want) = q.strip_prefix("trust").filter(|w| w.is_empty() || w.starts_with(' ')) {
        return trust(&db, &save, &want.to_lowercase());
    }
    let list = |only: Option<&str>, want: &str| owned(&db, &save, only, &want.to_lowercase());
    let Some(k) = kind(q.split_whitespace().next().unwrap_or("")) else { return list(None, q) };
    let rest = q.split_once(' ').map_or("", |x| x.1).trim();
    let of_kind = list(Some(k.tag), rest);
    // A kind word may also start a name: "Magic Choker".
    if of_kind.starts_with('!') && !rest.is_empty() { list(None, q) } else { of_kind }
}

/// `own trust TEXT`: the trust rewards of the owned units, and what each does, with all words of
/// `want` (lower case) in the line; before them the moogles that raise trust.
fn trust(db: &Db, save: &str, want: &str) -> String {
    let percent = |points: &str| points.trim_matches('"').parse::<u32>().unwrap_or(0) / 10;
    // Trust moogles by the only reward they work for ("" = any) and by what they give; the best
    // progress of each unit, with the number of them.
    let mut moogles: [BTreeMap<String, BTreeMap<u32, u32>>; 2] = Default::default();
    let mut units: BTreeMap<String, (u32, [u32; 2])> = BTreeMap::new();
    for u in members(part(save, "roster")) {
        let id = field(u, "master_id").unwrap_or_default();
        let points = members(part(u, "affinity_points"));
        let points = [0, 1].map(|i| points.get(i).map_or(0, |p| percent(p)));
        if let Some(i) = ["904", "906"].iter().position(|p| id.starts_with(p)) {
            // "70:0:0:.." or nothing: for every unit.
            let only = members(part(u, "affinity_info")).iter().find_map(|x| {
                let (num, rest) = x.trim_matches('"').split_once(':')?;
                let id = rest.split(':').next()?;
                (num != "70").then(|| db.goods_name(num, id))
            });
            *moogles[i].entry(only.unwrap_or_default()).or_default().entry(points[i]).or_default() += 1;
            continue;
        }
        let e = units.entry(id).or_default();
        *e = (e.0 + 1, [0, 1].map(|i| e.1[i].max(points[i])));
    }
    let mut o = String::new();
    for (name, m) in ["trust moogles", "super trust moogles"].iter().zip(&moogles) {
        let list = |m: &BTreeMap<u32, u32>| m.iter().rev().map(|(percent, n)| format!("{percent}% x{n}")).collect::<Vec<_>>().join(", ");
        let any = m.get("").map_or("none".into(), list);
        let only: String = m.iter().filter(|m| !m.0.is_empty()).map(|(reward, m)| format!("; only for {reward}: {}", list(m))).collect();
        let _ = writeln!(o, "{name}: {any}{only}");
    }
    // What players call an effect may also stand in a name.
    let has = |line: &str, word: &str| line.contains(word) || match word {
        "provoke" => line.contains("draw attacks+"),
        "death" => line.contains("ko immune"),
        _ => false,
    };
    let words: Vec<&str> = want.split_whitespace().collect();
    if words.is_empty() {
        o.push_str("own trust TEXT lists the rewards of your units with TEXT: evade, provoke, stop, death, chain cap, killer, a unit's name ..\n");
        return o;
    }
    let mut lines: Vec<String> = Vec::new();
    for (id, (count, progress)) in &units {
        let row = db.mst("UNIT", "3HriTp6B").get(id);
        let grown = field(&row, "9fW0TePj").is_some_and(|r| r == "7");
        for (i, (label, key)) in [("TMR", TMR), ("STMR", STMR)].into_iter().enumerate() {
            let reward = field(&row, key).unwrap_or_default();
            let mut part = reward.split(':');
            let (Some(k), Some(thing)) = (part.next().and_then(|num| KINDS.iter().find(|k| k.num == num)), part.next()) else { continue };
            // Its effects, without where it comes from.
            let end = k.fields.iter().position(|f| matches!(f, Rows(r) if matches!(r.table, "RECIPE" | "UNIT"))).unwrap_or(k.fields.len());
            let mut show = Show { db, lines: Vec::new(), seen: HashSet::new(), refs: Vec::new(), num: k.num, drops: false, new: false, filter: String::new(), currency: String::new() };
            let head = show.row(thing, &db.mst(k.mst.0, k.mst.1).get(thing), &k.fields[..end], false);
            show.unlocked();
            let many = if *count > 1 { format!(" x{count}") } else { String::new() };
            let locked = if i == 1 && !grown { " (from 7*)" } else { "" };
            let mut l = format!("{label} {}% {}{many}{locked}: {thing} {} {}", progress[i], db.name("unit", id), k.tag, db.name(k.tag, thing));
            for x in head.iter().chain(&show.lines) {
                let _ = write!(l, "{}{x}", if show.lines.contains(x) { "; " } else { " " });
            }
            let low = l.to_lowercase();
            if words.iter().all(|w| has(&low, w)) {
                lines.push(l);
            }
        }
    }
    if lines.is_empty() {
        lines.push("!no unit of yours has such a reward".into());
    }
    lines.sort();
    o + &lines.join("\n") + "\n"
}

/// What the save holds of one kind or all, with `want` (lower case) in its line.
fn owned(db: &Db, save: &str, only: Option<&str>, want: &str) -> String {
    let shown = |tag: &str| only.is_none_or(|o| o == tag);
    let matches = |s: &str| want.is_empty() || s.to_lowercase().contains(want);
    let get = |o: &str, k: &str| field(o, k).filter(|v| v != "0").unwrap_or_default();
    // Values of a `"slot": "id"` object or an id array.
    let ids = |list: &str| members(list).into_iter().filter_map(|e| e.rsplit([':', ' ']).next()).map(|v| v.trim_matches('"').to_string()).filter(|v| !matches!(v.as_str(), "" | "0")).collect::<Vec<_>>();
    let mut o = String::new();
    // (id, level) of the vision cards by user card id and of the espers by id.
    let cards: HashMap<String, (String, String)> = members(part(save, "vision_cards")).iter().map(|c| (get(c, "user_vc_id"), (get(c, "vc_id"), format!(" L{}", get(c, "level"))))).collect();
    let espers: HashMap<String, (String, String)> = members(part(save, "beasts")).iter()
        .map(|b| (get(b, "esper_id"), (get(b, "esper_id"), format!(" {}* L{} {}CP", get(b, "rarity"), get(b, "level"), field(b, "cp").unwrap_or_default())))).collect();
    // A worn thing without a row of its own has no level.
    let entry = |of: &HashMap<String, (String, String)>, key: &str, id: &str| of.get(key).cloned().unwrap_or((id.into(), String::new()));
    let mut worn: HashMap<(&str, (String, String)), i64> = HashMap::new();
    // Equal units share a line.
    let mut units: Vec<(String, u32)> = Vec::new();
    let deck = deck(save, None).unwrap_or_default();
    for u in members(part(save, "roster")) {
        let (id, outfit) = (get(u, "master_id"), wear(deck, u));
        let mut parts: Vec<String> = Vec::new();
        // A shifted form can wear its own set; the same piece in both sets counts once.
        let mut wears: HashMap<(&str, (String, String)), i64> = HashMap::new();
        for (tag, key) in [("gear", "equipment"), ("materia", "materia"), ("card", "vision_card")] {
            for shift in ["", "shift_"] {
                let set = part(outfit, &format!("{shift}{key}"));
                let list: Vec<_> = match (tag, card_ids(set)) {
                    ("card", (_, "" | "0")) => Vec::new(),
                    ("card", (id, own)) => vec![entry(&cards, own, id)],
                    _ => ids(set).into_iter().map(|x| (x, String::new())).collect(),
                };
                if !list.is_empty() {
                    let names: Vec<String> = list.iter().map(|x| db.name(tag, &x.0) + &x.1).collect();
                    parts.push(format!("{}{tag}: {}", shift.replace('_', " "), names.join(", ")));
                }
                let mut n: HashMap<_, i64> = HashMap::new();
                list.into_iter().for_each(|x| *n.entry(x).or_default() += 1);
                for (x, c) in n {
                    let w = wears.entry((tag, x)).or_default();
                    *w = c.max(*w);
                }
            }
        }
        for (x, n) in wears {
            *worn.entry(x).or_default() += n;
        }
        let row = db.mst("UNIT", "3HriTp6B").get(&id);
        let rank = match &*get(&row, "5Mgpv8hJ") { "1" => "NV".into(), "2" => "NV+".into(), _ => get(&row, "9fW0TePj") + "*" };
        let mut l = format!("{id} unit {} {rank} L{} LB{}", db.name("unit", &id), get(u, "level"), get(u, "lb_level"));
        let ex = get(u, "nv_ex_level");
        if !ex.is_empty() {
            let _ = write!(l, " EX{ex}");
        }
        if !parts.is_empty() {
            let _ = write!(l, "; {}", parts.join("; "));
        }
        if shown("unit") && matches(&l) {
            match units.iter_mut().find(|x| x.0 == l) {
                Some(x) => x.1 += 1,
                None => units.push((l, 1)),
            }
        }
    }
    for (l, n) in units {
        let _ = writeln!(o, "{l}{}", if n > 1 { format!(" x{n}") } else { String::new() });
    }
    worn.extend(ids(deck.espers).into_iter().map(|e| (("esper", entry(&espers, &e, &e)), 1)));
    let inventory = part(save, "inventory");
    let items = members(part(inventory, "items"));
    for k in KINDS.iter().filter(|k| k.tag != "unit" && shown(k.tag)) {
        // Owned and worn count by (id, level); equal cards share an entry.
        let mut have: BTreeMap<(String, String), (i64, i64)> = BTreeMap::new();
        let mut add = |x: (String, String), n: i64| have.entry(x).or_default().0 += n;
        let mut row = |i: &str| add((get(i, "item_id"), String::new()), get(i, "count").parse().unwrap_or(0));
        match k.tag {
            "gear" => members(part(inventory, "equipment")).into_iter().for_each(row),
            "card" => cards.values().for_each(|c| add(c.clone(), 1)),
            "esper" => espers.values().for_each(|e| add(e.clone(), 1)),
            "recipe" => elements(save, "books").iter().filter(|b| b.ends_with("true")).filter_map(|b| b.split('"').nth(1)).for_each(|b| add((b.into(), String::new()), 1)),
            _ => items.iter().filter(|i| !k.num.is_empty() && get(i, "item_type") == k.num).for_each(|i| row(i)),
        }
        // Worn things are owned even when the save has no row for them.
        for ((_, x), n) in worn.iter().filter(|w| w.0.0 == k.tag) {
            let h = have.entry(x.clone()).or_default();
            *h = (h.0.max(*n), *n);
        }
        let v: Vec<String> = have.into_iter().filter(|h| h.1.0 > 0).filter_map(|((id, level), (n, worn))| {
            let mut s = format!("{id} {}{level}", db.kind_name(k, &id));
            if !matches(&s) {
                return None;
            }
            if n > 1 {
                let _ = write!(s, " x{n}");
            }
            if worn > 0 {
                let _ = write!(s, " ({worn} worn)");
            }
            Some(s)
        }).collect();
        if !v.is_empty() {
            let _ = writeln!(o, "{}: {}", k.tag, v.join(", "));
        }
    }
    if o.is_empty() { "!nothing owned matches\n".into() } else { o }
}

/// Monster, unit and vision card names by id, cached after the first load.
static NAMES: std::sync::Mutex<Option<HashMap<String, String>>> = std::sync::Mutex::new(None);

/// Names of the monsters in the event battles by id, cached when the game shows the first key of a name.
static EVENT_NAMES: std::sync::Mutex<Option<HashMap<String, String>>> = std::sync::Mutex::new(None);

/// Names of the things that item, gear, materia, esper and chain family icons show ("" = several things share
/// the picture), and of exchange shops by their banners; by picture file, cached after the first load.
static ICONS: std::sync::Mutex<Option<HashMap<String, String>>> = std::sync::Mutex::new(None);

/// Name of what a picture file (without its extension) shows.
pub fn picture_name(stem: &str) -> Option<String> {
    if let Some(id) = stem.strip_prefix("vc_vignette_icon_s_") {
        return cached_name(&format!("MST_VISION_CARD_NAME_{id}"));
    }
    // Skills share their pictures: a name would mislead.
    if ["ability_", "global_ability_", "limit_"].iter().any(|p| stem.starts_with(p)) {
        return None;
    }
    let mut guard = ICONS.lock().unwrap_or_else(|e| e.into_inner());
    let icons = guard.get_or_insert_with(|| icon_names(&Db::new(package_dir())));
    icons.get(stem).filter(|n| !n.is_empty()).cloned()
}

fn icon_names(db: &Db) -> HashMap<String, String> {
    let (mut files, mut names) = (HashMap::new(), HashMap::new());
    let file = |l: &str| Some(field(l, "qtkvrS60")?.trim_end_matches(".png").to_string());
    db.mst("ICON", "0HUPxDf1").each(|l| files.extend(field(l, "0HUPxDf1").zip(file(l))));
    // The number in the picture's name is not that of the esper: Ramuh is 7, but "beast_thum41".
    db.mst("BEAST_STATUS", "Iwfx42Wo").each(|l| {
        let name = field(l, "Iwfx42Wo").map(|id| db.name("esper", &id));
        names.extend(field(l, "79YMZxpD").map(|f| f.trim_end_matches(".png").to_string()).zip(name));
    });
    db.mst("CHAIN_FAMILY", "wNqUFdyn").each(|l| {
        let family = field(l, "wNqUFdyn").map(|id| format!("chain {}", db.text("CHAIN_FAMILY_NAME", "MST_CHAIN_FAMILY_NAME_", &id)));
        names.extend(file(l).zip(family));
    });
    // The banner of an exchange shop (one is shared by two): its number and what it takes, which is
    // the same for all of its products. Up to the first dot, like the picture on the screen ("ffbeM.Edel.png").
    db.mst("GACHA_STORE", "Z20mNDvL").each(|l| {
        let Some((shop, banner)) = field(l, "Z20mNDvL").zip(field(l, "4yT7FUqj")) else { return };
        let product = field(&db.mst("STORE_ITEM", "Z20mNDvL").get(&shop), "6uIYE15X").unwrap_or_default();
        let Some(currency) = field(&db.mst("MEDAL_EXCHANGE", "S21FT3L8").get(&product), "ak2dhKm3") else { return };
        let name = format!("{shop} {}", db.goods_name("20", &currency));
        names.entry(banner.split('.').next().unwrap_or_default().to_string()).and_modify(|n: &mut String| if *n != name { *n = format!("{shop}/{n}") }).or_insert(name);
    });
    for k in KINDS.iter().filter(|k| ["item", "key", "gear", "materia"].contains(&k.tag)) {
        let mut shown: HashMap<String, &String> = HashMap::new();
        db.mst(k.mst.0, k.mst.1).each(|l| {
            if let (Some(id), Some(file)) = (field(l, k.mst.1), field(l, "0HUPxDf1").and_then(|icon| files.get(&icon))) {
                shown.insert(id, file);
            }
        });
        db.texts(k.name.0, k.name.1).each(|l| {
            let Some(file) = field(l, "key").and_then(|key| shown.get(key.strip_prefix(k.name.1)?).copied()) else { return };
            let name = clean(&field(l, "v").unwrap_or_default());
            names.entry(file.clone()).and_modify(|n: &mut String| if *n != name { n.clear() }).or_insert(name);
        });
    }
    names
}

/// Free the name caches: the tables have changed, or this agent is replaced.
pub fn clear() {
    CHANGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    *ICONS.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *NAMES.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *EVENT_NAMES.lock().unwrap_or_else(|e| e.into_inner()) = None;
    summon::clear();
    crate::route::clear();
    crate::tour::clear();
}

pub fn cached_name(key: &str) -> Option<String> {
    let mut guard = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    let names = guard.get_or_insert_with(|| {
        let (db, mut m) = (Db::new(package_dir()), HashMap::new());
        for table in ["MONSTER_NAME", "UNITS_NAME", "VISION_CARD_NAME", "AREA_NAME", "DUNGEON_NAME"] {
            db.texts(table, "MST_").each(|l| m.extend(field(l, "key").zip(field(l, "v").map(|v| v.replace("<br>", " ")))));
        }
        m
    });
    names.get(key).cloned()
}

pub fn monster_name(id: i32) -> Option<String> {
    cached_name(&format!("MST_MONSTER_NAME_{id}"))
}

/// Put the monster's name in the place of its key, which the game shows when its tables lack the name.
pub fn fill_monster_name(s: &mut String) {
    if s.starts_with(MONSTER_KEY) {
        let mut guard = EVENT_NAMES.lock().unwrap_or_else(|e| e.into_inner());
        let names = guard.get_or_insert_with(|| monster::event_names(&Db::new(package_dir())).into_iter().collect());
        *s = filled(s, names);
    }
}

const MONSTER_KEY: &str = "MST_MONSTER_NAME_";

/// "MST_MONSTER_NAME_7 B 98/130" -> "Auhlsotho B 98/130".
fn filled(s: &str, names: &HashMap<String, String>) -> String {
    let rest = s.trim_start_matches(MONSTER_KEY);
    let (id, after) = rest.split_at(rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len()));
    names.get(id).map_or(s.into(), |name| format!("{name}{after}"))
}

/// Name of a unit id as used in portrait file names.
pub fn unit_name(id: &str) -> Option<String> {
    cached_name(&format!("MST_UNIT_NAME_{id}"))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn queries_that_need_the_save_or_the_rules_are_known() {
        let why = |q| offline_only(q, |q| q == "event coin").map(|w| w == NO_SAVE);
        assert_eq!(["trust moogle /New all", "esper ifrit /board atk+"].map(why), [Some(true); 2]);
        assert_eq!(["golem /AI", "golem /hp3", "life orb /drop", "Rain /banner", "banner 9500129", "Event raid", "foe 82", "foes tower"].map(why), [Some(false); 8]);
        assert_eq!(["Rain /fire", "Rain /hp", "Rain /hp+20%", "Rain /news", "Event Coin", ""].map(why), [None; 6]);
    }

    #[test]
    fn reads_string_fields_and_first_array_item() {
        assert_eq!(field(r#"{"key": "MST_UNIT_NAME_1", "v": ["Rain ★", "x"]}"#, "v").as_deref(), Some("Rain ★"));
        assert_eq!(field(r#"{"3HriTp6B":"401013307","G4L0YIB2":"Paladin \"S\""}"#, "G4L0YIB2").as_deref(), Some("Paladin \"S\""));
        assert_eq!(field(r#"{"a":"1"}"#, "b"), None);
        assert_eq!(field(r#"{"v":["😀 x"]}"#, "v").as_deref(), Some("😀 x"));
        assert_eq!(field(r#"{"a":"n","n": 12}"#, "n").as_deref(), Some("12"));
    }

    #[test]
    fn the_key_of_a_monster_becomes_its_name() {
        let g = game("monster-key");
        g.write("rules/event_encounters.json", r#"{"m":[{"xqartN26":"77","G4L0YIB2":"Voa Wohlstok","fh31sk7B":"5"}]}"#);
        let names = monster::event_names(&Db::new(g.to_string())).into_iter().collect();
        let fill = |s: &str| filled(s, &names);
        assert_eq!(fill("MST_MONSTER_NAME_77 B 98/130 +target"), "Voa Wohlstok B 98/130 +target");
        assert_eq!(fill("MST_MONSTER_NAME_77"), "Voa Wohlstok", "the label of the target");
        assert_eq!(fill("MST_MONSTER_NAME_770 9/9"), "MST_MONSTER_NAME_770 9/9", "another monster, without a name");
    }

    #[test]
    fn splits_json_elements() {
        let s = r#"{"x":{"items": [{"a":[1,2]}, {"b":"],"}], "empty":[]}, "eq":{"1":"30","2":"0"}}"#;
        assert_eq!(elements(s, "items"), [r#"{"a":[1,2]}"#, r#"{"b":"],"}"#]);
        assert_eq!(elements(s, "eq"), [r#""1":"30""#, r#""2":"0""#]);
        assert!(elements(s, "empty").is_empty() && elements(s, "none").is_empty());
    }

    #[test]
    fn members_leave_nested_objects_out() {
        let s = r#"{"a": {"id": 1}, "id" : "x \"y\"", "n": -5, "zero": "0", "l": ["b"]}"#;
        assert_eq!((part(s, "a"), part(s, "id"), part(s, "no")), (r#"{"id": 1}"#, r#""x \"y\"""#, ""));
        assert_eq!(["id", "n", "l", "zero", "no"].map(|k| top(s, k)), [Some("x \"y\"".into()), Some("-5".into()), Some("b".into()), None, None]);
    }

    /// A small game's directory, removed at the end of the test.
    pub struct Game(String);
    impl Game {
        pub fn write(&self, file: &str, s: &str) {
            let p = std::path::Path::new(&self.0).join(file);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
            super::CHANGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
    impl std::ops::Deref for Game {
        type Target = str;
        fn deref(&self) -> &str {
            &self.0
        }
    }
    impl Drop for Game {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    thread_local!(pub static ROOT: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) });

    /// Tables and save of a small game under a temporary directory.
    pub fn game(test: &str) -> Game {
        let root = std::env::temp_dir().join(format!("ffbe-{test}-{}", std::process::id()));
        for d in ["data/static/mst_decoded", "data/static/text_decoded", "state"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let write = |f: &str, s: &str| std::fs::write(root.join(f), s).unwrap();
        let text = |f: &str, rows: &[(&str, &str)]| {
            let s: Vec<String> = rows.iter().map(|(k, v)| format!("{{\"key\":\"MST_{k}\",\"v\":[\"{v}\",\"{v}\"]}}\n")).collect();
            write(&format!("data/static/text_decoded/F_TEXT_{f}.ndjson"), &s.concat());
        };
        let mst = |f: &str, rows: &str| write(&format!("data/static/mst_decoded/F_{f}_MST.ndjson"), rows);
        text("UNITS_NAME", &[("UNIT_NAME_100000207", "Lasswell"), ("UNIT_NAME_100000202", "Lasswell")]);
        text("ITEM_EQUIP_NAME", &[("EQUIP_ITEM_NAME_302000100", "Broadsword"), ("EQUIP_ITEM_NAME_302000200", "Broadsword+")]);
        text("ITEM_NAME", &[("ITEM_NAME_202000100", "Life Orb"), ("ITEM_NAME_20200010", "Decoy")]);
        text("ABILITY_NAME", &[("ABILITY_NAME_10", "Twin Edge"), ("ABILITY_NAME_11", "Edge Mastery"), ("ABILITY_NAME_12", "Secret Edge")]);
        text("CHAIN_FAMILY_NAME", &[("CHAIN_FAMILY_NAME_4", "Quick Hit")]);
        mst("UNIT", "{\"3HriTp6B\":\"100000207\",\"woghJa61\":\"100000202\",\"9fW0TePj\":\"7\",\"em5hx4FX\":\"1,5163\",\"yY7U9TsP\":\"2,60\",\"hn42BL3Q\":\"0,30,0,0,0,0,0,0\"}\n{\"3HriTp6B\":\"100000202\",\"9fW0TePj\":\"2\"}\n");
        mst("UNIT_SERIES_LV_ACQUIRE", "{\"woghJa61\":\"100000202\",\"7wV3QZ80\":\"80\",\"1Zsh27mS\":\"11\"}\n{\"woghJa61\":\"100000202\",\"7wV3QZ80\":\"5\",\"1Zsh27mS\":\"10\"}\n");
        mst("ABILITY", concat!(
            "{\"Ga5V42LZ\":\"10\",\"8cY9hejo\":\"30\",\"KosY4a18\":\"2\",\"a4hXTIm0\":\"1@3\",\"oPD4yL58\":\"1@0\",\"Jn6BbR2P\":\"0,1,0,0,0,0,0,0\",\"Isb1GDe2\":\"1\",",
            "\"2kq0BpnD\":\"1@100\",\"Ha9G5sCS\":\"0,0,0,0,0,0,250,0@2,12,99999,3,1\",\"a9DvZ70c\":\"4:50:2:2-8:50:2:2\"}\n",
            "{\"KosY4a18\":\"1\",\"2kq0BpnD\":\"68\",\"Ha9G5sCS\":\"50\",\"Ga5V42LZ\": \"11\"}\n",
            "{\"Ga5V42LZ\":\"12\",\"KosY4a18\":\"2\",\"a4hXTIm0\":\"2\",\"oPD4yL58\":\"2\",\"2kq0BpnD\":\"16\",\"Ha9G5sCS\":\"900\"}"));
        mst("CHAIN_FAMILY_DETAIL", "{\"wNqUFdyn\":\"4\",\"ULAYukCb\":\"10\"}\n{\"wNqUFdyn\":\"4\",\"ULAYukCb\":\"110\"}\n");
        mst("EQUIP_ITEM", "{\"J1YX9kmM\":\"302000100\",\"8DZGF4Nn\":\"2\",\"9NBV1XCS\":\"12\",\"t42Xb3jV\":\"11\"}\n");
        mst("RECIPE", "{\"MpNE6gB5\":\"9\",\"gak9Gb3N\":\"21\",\"6uIYE15X\":\"302000100\",\"Qy5EvcK1\":\"1\",\"HS7V6Ww1\":\"20:202000100:3\",\"7UR4J2SE\":\"50\"}\n");
        write("state/campaign.json", r#"{"roster":[{"master_id":"100000202","level":6,"lb_level":1,"equipment":{"1":"302000100","2":"0"},"materia":["0"]}],
            "vision_cards":[],"inventory":{"items":[{"item_type":20,"item_id":202000100,"count":7},{"item_type":20,"item_id":20200010,"count":0}],"equipment":[]}}"#);
        Game(root.to_str().unwrap().into())
    }

    #[test]
    fn a_row_can_be_read_while_a_long_table_is_gone_through() {
        let g = game("long-table");
        g.write("data/static/mst_decoded/F_LONG_MST.ndjson", &(1..=9000).map(|id| format!("{{\"id\":\"{id}\",\"text\":\"more than one block of 256 KiB\"}}\n")).collect::<String>());
        let (db, mut same) = (Db::new(g.to_string()), 0);
        db.mst("LONG", "id").each(|row| same += i32::from(db.mst("LONG", "id").get(&field(row, "id").unwrap()) == row));
        assert_eq!(same, 9000);
    }

    #[test]
    fn lookups_share_their_tables_until_these_change() {
        let g = game("kept");
        // Other tests change their tables at the same time.
        assert!((0..100).any(|_| std::rc::Rc::ptr_eq(&Db::kept(&g), &Db::kept(&g))));
        let before = Db::kept(&g);
        clear();
        assert!(!std::rc::Rc::ptr_eq(&before, &Db::kept(&g)));
        assert!(Db::kept(&g).texts("LATE", "").file.is_none());
        std::fs::write(std::path::Path::new(&*g).join("data/static/text_decoded/F_TEXT_LATE.ndjson"), "").unwrap();
        assert!(Db::kept(&g).texts("LATE", "").file.is_some());
    }

    #[test]
    fn a_lookup_sees_tables_that_have_changed() {
        let g = game("changed");
        assert!(info_in(&g, "gear broadsword").contains("302000100"));
        // As the game does it: not with the helper of these tests, which tells it by itself.
        let names = r#"{"key":"MST_EQUIP_ITEM_NAME_302000100","v":["Claymore","Claymore"]}"#;
        let table = std::path::Path::new(&*g).join("data/static/text_decoded/F_TEXT_ITEM_EQUIP_NAME.ndjson");
        std::fs::write(table.with_extension("new"), names).unwrap();
        std::fs::rename(table.with_extension("new"), table).unwrap();
        clear();
        assert!(info_in(&g, "gear claymore").contains("302000100"));
    }

    #[test]
    fn unit_kit_with_unlocked_skills() {
        let g = game("unit");
        assert_eq!(info_in(&g, "100000207"), "100000207 unit Lasswell 7* hp5163 res ice+30% equip sword,accessory\n\
            L5 Twin Edge: 30MP; 1 enemy: phys x2.5 ice 2hit; self: unlock 3t: Secret Edge; chain Quick Hit\n\
            L80 Edge Mastery: LB dmg+50%\n\
            + Secret Edge: allies: HP+900\n");
        // `/TEXT` keeps matching lines; an owned form wins by name.
        assert_eq!(info_in(&g, "100000207 unit /chain").lines().count(), 2);
        assert!(info_in(&g, "lasswell").starts_with("100000202 unit Lasswell 2*\nalso:\n100000207 unit Lasswell\n"));
    }

    #[test]
    fn best_match_kinds_and_crafting() {
        let g = game("gear");
        assert_eq!(info_in(&g, "BROAD"), "302000100 gear Broadsword sword atk12\nEdge Mastery: LB dmg+50%\n\
            recipe 9: Life Orb x3 50 gil makes 1\nalso:\n302000200 gear Broadsword+\n");
        assert_eq!(info_in(&g, "item life"), "202000100 item Life Orb\nused for Broadsword\n");
        assert!(info_in(&g, "edge").starts_with("11 abi Edge Mastery"));
        assert!(info_in(&g, "sword broad").starts_with("302000100 gear Broadsword "));
        g.write("rules/event_encounters.json", r#"{"m":[{"xqartN26":"77","G4L0YIB2":"Voa Wohlstok","fh31sk7B":"5","7wV3QZ80":"9"}]}"#);
        assert!(info_in(&g, "monster voa").starts_with("77 monster Voa Wohlstok\nL9 hp5 "), "named only in its battle");
        assert!(info_in(&g, "77 monster").starts_with("77 monster Voa Wohlstok"));
        g.write("rules/event_encounters.json", r#"{"m":[{"xqartN26":"77","G4L0YIB2":"Voa","fh31sk7B":"5","7wV3QZ80":"9"},{"xqartN26":"77","G4L0YIB2":"Voa","fh31sk7B":"50","7wV3QZ80":"9","9BetM2Ds":"20:202000100:1:30"}]}"#);
        assert_eq!(info_in(&g, "monster voa /hp50").lines().map(|l| l.split(" mp").next().unwrap()).collect::<Vec<_>>(), ["77 monster Voa", "L9 hp50", "drops: Life Orb"], "only the version with this HP");
        assert_eq!(info_in(&g, "monster voa /hp7"), "77 monster Voa\n!no version with hp7\n");
        g.write("rules/event_encounters.json", r#"{"m":[{"xqartN26":"77","G4L0YIB2":"Voa","fh31sk7B":"5","7wV3QZ80":"9","8a6gAwN9":"3","A5x02C6a":"4"}]}"#);
        g.write("data/static/mst_decoded/F_AI_MST.ndjson", "{\"8a6gAwN9\":\"3\",\"w7VR6ypY\":\"1\",\"B2FW5Qjq\":\"#hp_pr_under:50@skill:0@\",\"z5hB3P01\":\"skill@-1,@-1,\"}\n");
        assert_eq!(info_in(&g, "monster voa /ai"), "77 monster Voa\nai 1: hp<50%: random skill\n", "the rules alone");
        assert!(info_in(&g, "monster voa /hp5").ends_with("spr\nai 1: hp<50%: random skill\n"), "with all about the version");
        assert!(info_in(&g, "monster voa /hp").ends_with("spr\nai: hp<50%: random skill\n"), "a text, not a version");
        assert!(info_in(&g, "bruadsword").starts_with("302000100 gear Broadsword "));
        assert_eq!(info_in(&g, "nope"), "!no match\n");
    }

    #[test]
    fn units_lead_to_their_banner_exchange_and_quest() {
        let g = game("from");
        let write = |f: &str, s: &str| g.write(f, s);
        let banner = r#"{"id": "77", "name": "Lasswell Featured Summon", "preview_units": ["100000202"], "schedule": {"window": {"from": "2020-01-01 00:00:00", "to": "2099-12-31 23:59:59"}},
            "cost": {"kind": "lapis", "amount": 500}, "draws": 1"#;
        write("rules/summon/index.json", &format!("{{\"banners\": [{banner}}}]}}"));
        write("rules/summon/full/77.json", &format!("{banner}, \"bonus_rewards\": [{{\"kind\": 20, \"id\": 20200010, \"count\": 2}}], \"pool\": [
            {{\"unit_id\": \"100000202\", \"rarity\": 5, \"rate\": 0.01}}, {{\"unit_id\": \"100000207\", \"rarity\": 5, \"rate\": 0.04}}]}}"));
        write("data/static/mst_decoded/F_MEDAL_EXCHANGE_MST.ndjson", "{\"S21FT3L8\":\"5\",\"ak2dhKm3\":\"20200010\",\"Qy5EvcK1\":\"10\",\"7iJpH5zZ\":\"10:100000202:1:100:1\",\"kR4n5DxP\":\"1\",\"x0NDnEC9\":\"1\"}\n");
        write("data/static/mst_decoded/F_STORE_ITEM_MST.ndjson", "{\"Z20mNDvL\":\"70\",\"YWF08vZS\":\"50\",\"6uIYE15X\":\"5\"}\n");
        write("data/static/mst_decoded/F_GACHA_STORE_MST.ndjson", "{\"X1IuZnj2\":\"1\",\"Z20mNDvL\":\"70\"}\n");
        assert_eq!(info_in(&g, "100000202 /from"), "100000202 unit Lasswell 2*\nfrom banner 77 Lasswell Featured Summon (500 lapis)\nfrom exchange for 10 Decoy (max 1) at shop 70\n");
        assert_eq!(info_in(&g, "item decoy"), "20200010 item Decoy\nbuys Lasswell 10 (max 1)\nfrom banner 77 Lasswell Featured Summon (500 lapis)\n");
        write("rules/content/permanent_shops.json", r#"{"shops": [{"name": "Decoy Shop", "currency": [20, "20200010"], "products": [{"price": 7, "limit": 2, "reward": "10:100000202:1"}, {"price": 3, "limit": 2147483647, "reward": "20:20200010:5:100:1"}, {"price": 9, "limit": 1, "reward": "20:20200010:1,10:100000202:1"}]},
            {"name": "Decoy Exchange", "currency": [20, "20200010"], "reset_months": 2, "products": [{"price": 8, "limit": 1, "reward": "10:100000202:1"}, {"price": 8, "limit": 1, "reward": "10:100000202:1"}]},
            {"name": "Lapis Shop", "currency": [50, "1"], "products": [{"price": 100, "limit": 5, "reset_daily": true, "reward": "20:20200010:1"}]}]}"#);
        assert_eq!(info_in(&g, "100000202 /permanent"), "100000202 unit Lasswell 2*\nfrom permanent exchange for 7 Decoy (max 2), for 9 Decoy (max 1) in a set of 2, for 8 Decoy (max 1 in 2 months)\n");
        assert!(!info_in(&g, "item decoy /drop").contains("Shop"));
        assert_eq!(info_in(&g, "item decoy /shop"), "20200010 item Decoy\nbuys at Decoy Shop: Lasswell 7 (max 2), Decoy x5 3, Decoy + Lasswell 9 (max 1)\nfrom permanent exchange x5 for 3 Decoy, for 9 Decoy (max 1) in a set of 2, for 100 lapis (max 5 a day) at Lapis Shop\n");
        // What a page takes for its goods says nothing about where that comes from: drops are looked up.
        write("data/static/text_decoded/F_TEXT_RECIPE_BOOK_NAME.ndjson", "{\"key\":\"MST_RECIPE_9\",\"v\":[\"Broadsword Recipe\"]}\n");
        write("data/static/text_decoded/F_TEXT_MISSION.ndjson", "{\"key\":\"MST_MISSION_NAME_50\",\"v\":[\"Entrance\"]}\n");
        write("rules/event_encounters.json", r#"{"missions":{"1":{"group":[{"qo3PECw6":"50","xqartN26":"7","9BetM2Ds":"20:202000100:1:30,60:9:1:30"}]}}}"#);
        write("rules/content/permanent_shops.json", r#"{"shops": [{"name": "Orb Shop", "currency": [20, "202000100"], "products": [{"price": 4, "limit": 1, "reward": "60:9:1"}]}]}"#);
        assert_eq!(info_in(&g, "item life orb /shop"), "202000100 item Life Orb\nbuys at Orb Shop: recipe Broadsword Recipe 4 (max 1)\n");
        assert_eq!(info_in(&g, "item life orb /from"), "202000100 item Life Orb\nfrom drop Entrance\n");
        assert_eq!(info_in(&g, "recipe broadsword"), "9 recipe Broadsword Recipe makes 1 Broadsword from Life Orb x3 50 gil\nfrom permanent exchange for 4 Life Orb (max 1)\n");
        write("rules/content/permanent_shops.json", "{}");
        assert!(!info_in(&g, "recipe broadsword").contains("drop"), "a recipe is searched for only on request");
        assert!(info_in(&g, "recipe broadsword /drop").ends_with("\nfrom drop Entrance\n"));
        let pages: Vec<String> = (1..=30).map(|n| format!(r#"{{"name": "Page {n}", "currency": [50, "1"], "products": [{{"price": {n}, "limit": 1, "reward": "20:20200010:1"}}]}}"#)).collect();
        write("rules/content/permanent_shops.json", &format!(r#"{{"shops": [{}]}}"#, pages.join(",")));
        assert!(info_in(&g, "item decoy").ends_with("for 6 lapis (max 1) at Page 6, +24 more\n"));
        assert!(info_in(&g, "item decoy /permanent").ends_with(", for 30 lapis (max 1) at Page 30\n"), "complete with a filter");
        assert!(info_in(&g, "item decoy /page 17").ends_with("\nfrom permanent exchange for 17 lapis (max 1) at Page 17\n"));
        assert_eq!(info_in(&g, "banner lasswell"), "77 banner Lasswell Featured Summon\n1 for 500 lapis + Decoy x2; rates A: 5* 5% (Lasswell 1%, Lasswell 4%)\nopen\n");
    }

    #[test]
    fn pictures_are_named_after_what_they_show() {
        let g = game("icons");
        let write = |f: &str, s: &str| g.write(&format!("data/static/{f}.ndjson"), s);
        write("mst_decoded/F_CHAIN_FAMILY_MST", "{\"wNqUFdyn\":\"4\",\"qtkvrS60\":\"chain_ability_4.png\"}\n");
        write("mst_decoded/F_ICON_MST", "{\"0HUPxDf1\":\"5\",\"qtkvrS60\":\"item_1.png\"}\n{\"0HUPxDf1\":\"6\",\"qtkvrS60\":\"item_2.png\"}\n");
        write("mst_decoded/F_ITEM_MST", "{\"tL6G9egd\":\"11\",\"0HUPxDf1\":\"5\"}\n{\"tL6G9egd\":\"12\",\"0HUPxDf1\":\"6\"}\n{\"tL6G9egd\":\"13\",\"0HUPxDf1\":\"6\"}\n");
        write("text_decoded/F_TEXT_ITEM_NAME", "{\"key\":\"MST_ITEM_NAME_11\",\"v\":[\"Potion\"]}\n{\"key\":\"MST_ITEM_NAME_12\",\"v\":[\"Recipe A\"]}\n{\"key\":\"MST_ITEM_NAME_13\",\"v\":[\"Recipe B\"]}\n");
        write("mst_decoded/F_GACHA_STORE_MST", "{\"Z20mNDvL\":\"70\",\"4yT7FUqj\":\"coin_top_M.Edel.png\"}\n{\"Z20mNDvL\":\"70\",\"4yT7FUqj\":\"coin_top_M.Edel.png\"}\n{\"Z20mNDvL\":\"70\",\"4yT7FUqj\":\"coin_top_b.png\"}\n{\"Z20mNDvL\":\"71\",\"4yT7FUqj\":\"coin_top_b.png\"}\n{\"Z20mNDvL\":\"72\",\"4yT7FUqj\":\"coin_top_c.png\"}\n");
        write("mst_decoded/F_STORE_ITEM_MST", "{\"Z20mNDvL\":\"70\",\"YWF08vZS\":\"50\",\"6uIYE15X\":\"5\"}\n{\"Z20mNDvL\":\"71\",\"YWF08vZS\":\"50\",\"6uIYE15X\":\"5\"}\n");
        write("mst_decoded/F_MEDAL_EXCHANGE_MST", "{\"S21FT3L8\":\"5\",\"ak2dhKm3\":\"11\"}\n");
        write("mst_decoded/F_BEAST_STATUS_MST", "{\"Iwfx42Wo\":\"4\",\"9fW0TePj\":\"1\",\"79YMZxpD\":\"beast_thum71.png\"}\n{\"Iwfx42Wo\":\"7\",\"9fW0TePj\":\"1\",\"79YMZxpD\":\"beast_thum41.png\"}\n{\"Iwfx42Wo\":\"7\",\"9fW0TePj\":\"2\",\"79YMZxpD\":\"beast_thum42.png\"}\n");
        write("text_decoded/F_TEXT_BEAST_NAME", "{\"key\":\"MST_BEAST_NAME_4\",\"v\":[\"Carbuncle\"]}\n{\"key\":\"MST_BEAST_NAME_7\",\"v\":[\"Ramuh\"]}\n");
        let names = icon_names(&Db::new(g.to_string()));
        assert_eq!(["beast_thum41", "beast_thum42", "beast_thum71"].map(|n| names[n].as_str()), ["Ramuh", "Ramuh", "Carbuncle"], "the numbers are not those of the espers");
        assert_eq!((names["item_1"].as_str(), names["item_2"].as_str()), ("Potion", ""), "a shared picture names nothing");
        assert_eq!(names["chain_ability_4"], "chain Quick Hit");
        assert_eq!((names["coin_top_M"].as_str(), names["coin_top_b"].as_str()), ("70 Potion", "71/70 Potion"), "exchange shops by what they take");
        assert_eq!(names.get("coin_top_c"), None, "a shop without products");
        assert_eq!(["ability_77", "global_ability_7", "limit_3"].map(picture_name), [None, None, None], "skills share pictures");
    }

    #[test]
    fn long_lists_are_cut_or_filtered_by_entry() {
        let db = Db::new(String::new());
        let cut = |filter: &str| {
            let show = Show { db: &db, lines: Vec::new(), seen: HashSet::new(), refs: Vec::new(), num: "", drops: false, new: false, filter: filter.into(), currency: String::new() };
            let mut v: Vec<String> = (1..=30).map(|i| format!("Potion {i}")).collect();
            show.cut(&mut v, false);
            (v.len(), v.pop().unwrap())
        };
        assert_eq!(cut(""), (21, "+10 more".into()));
        assert_eq!(cut("potion 3"), (2, "Potion 30".into()));
        assert_eq!(cut("used for"), (30, "Potion 30".into()), "the filter wants the whole line");
    }

    #[test]
    fn owned_things_with_counts() {
        let g = game("own");
        assert_eq!(own_in(&g, ""), "100000202 unit Lasswell 2* L6 LB1; gear: Broadsword\ngear: 302000100 Broadsword (1 worn)\nitem: 202000100 Life Orb x7\n");
        assert_eq!(own_in(&g, "items orb"), "item: 202000100 Life Orb x7\n");
        assert_eq!(own_in(&g, "gear broad"), "gear: 302000100 Broadsword (1 worn)\n");
        g.write("data/static/text_decoded/F_TEXT_ITEM_NAME.ndjson", "{\"key\":\"MST_ITEM_NAME_202000100\",\"v\":[\"Magic Orb\"]}\n");
        assert_eq!(own_in(&g, "magic orb"), "item: 202000100 Magic Orb x7\n", "a name that starts with a kind");
        assert_eq!(own_in(&g, "elixir"), "!nothing owned matches\n");
        assert_eq!(own_in(&g, "magic"), "!nothing owned matches\n", "a kind alone is no name");
        g.write("state/campaign.json", r#"{"roster":[{"master_id":"100000202","level":1,"lb_level":1},{"master_id":"100000202","level":6,"lb_level":1},{"master_id":"100000202","level":1,"lb_level":1}]}"#);
        assert_eq!(own_in(&g, "unit"), "100000202 unit Lasswell 2* L1 LB1 x2\n100000202 unit Lasswell 2* L6 LB1\n");
        g.write("state/campaign.json", r#"{"roster":[{"master_id":"1","level":1,"lb_level":1},{"master_id":"2","level":1,"lb_level":1}]}"#);
        g.write("data/static/text_decoded/F_TEXT_UNITS_NAME.ndjson", "{\"key\":\"MST_UNIT_NAME_1\",\"v\":[\"A\"]}\n{\"key\":\"MST_UNIT_NAME_2\",\"v\":[\"B\"]}\n");
        g.write("data/static/mst_decoded/F_UNIT_MST.ndjson", "{\"3HriTp6B\":\"1\",\"9fW0TePj\":\"7\",\"5Mgpv8hJ\":\"1\"}\n{\"3HriTp6B\":\"2\",\"9fW0TePj\":\"7\",\"5Mgpv8hJ\":\"2\"}\n");
        assert_eq!(own_in(&g, "unit"), "1 unit A NV L1 LB1\n2 unit B NV+ L1 LB1\n");
        g.write("data/static/text_decoded/F_TEXT_UNITS_NAME.ndjson", "{\"key\":\"MST_UNIT_NAME_1\",\"v\":[\"Moogle\"]}\n{\"key\":\"MST_UNIT_NAME_2\",\"v\":[\"Trust Moogle\"]}\n");
        assert_eq!(own_in(&g, "unit moogle").lines().count(), 2, "not only the name right after the kind word");
    }

    #[test]
    fn trust_rewards_are_found_by_what_they_do() {
        let g = game("trust");
        g.write("data/static/mst_decoded/F_UNIT_MST.ndjson", "{\"3HriTp6B\":\"100000202\",\"9fW0TePj\":\"5\",\"9mu4boy7\":\"21:302000100:1:1000:10:30:50\",\"C74EmZ1I\":\"21:302000100:1:1000:0:0:500\"}\n");
        g.write("state/campaign.json", r#"{"roster":[{"master_id":"100000202","affinity_points":["","0"]},{"master_id":"100000202","affinity_points":["130",""]},
            {"master_id":"904000105","affinity_points":["1000",""]},{"master_id":"904000105","affinity_points":["500",""]},{"master_id":"904000105","affinity_points":["1000",""],"affinity_info":["70:0:0:1000:0:0:0",""]},
            {"master_id":"904000103","affinity_points":["50",""],"affinity_info":["21:302000100:1:1000:10:30:50",""]}]}"#);
        let moogles = "trust moogles: 100% x2, 50% x1; only for Broadsword: 5% x1\nsuper trust moogles: none\n";
        assert_eq!(own_in(&g, "trust mastery sword"), format!("{moogles}STMR 0% Lasswell x2 (from 7*): 302000100 gear Broadsword sword atk12; Edge Mastery: LB dmg+50%\nTMR 13% Lasswell x2: 302000100 gear Broadsword sword atk12; Edge Mastery: LB dmg+50%\n"));
        g.write("data/static/mst_decoded/F_EQUIP_ITEM_MST.ndjson", "{\"J1YX9kmM\":\"302000100\",\"zPu2iUK8\":\"1\"}\n");
        assert_eq!(own_in(&g, "trust death lasswell").matches("KO immune").count(), 2);
        g.write("data/static/mst_decoded/F_EQUIP_ITEM_MST.ndjson", "{\"J1YX9kmM\":\"302000100\",\"t42Xb3jV\":\"10\"}\n");
        assert_eq!(own_in(&g, "trust + secret edge").matches("+ Secret Edge").count(), 2, "a skill that another one unlocks");
        let ability = |ty: &str| format!("{{\"Ga5V42LZ\":\"10\",\"KosY4a18\":\"1\",\"2kq0BpnD\":\"{ty}\",\"Ha9G5sCS\":\"30\"}}\n");
        g.write("data/static/mst_decoded/F_ABILITY_MST.ndjson", &ability("24"));
        assert_eq!(own_in(&g, "trust provoke").matches("draw attacks+30%").count(), 2);
        g.write("data/static/mst_decoded/F_ABILITY_MST.ndjson", &ability("25"));
        assert!(own_in(&g, "trust provoke").contains("!no unit"), "one that lowers it is no help");
        assert_eq!(own_in(&g, "trust evade"), format!("{moogles}!no unit of yours has such a reward\n"));
        assert!(own_in(&g, "trust").starts_with(&format!("{moogles}own trust TEXT")));
    }

    #[test]
    fn what_an_awakening_takes_is_counted_for_the_form_of_that_level() {
        let g = game("grow");
        let unit = |id: &str, most: u32| format!("{{\"3HriTp6B\":\"{id}\",\"aU3o2D4t\":\"{most}\",\"0W7g6YXS\":\"20\"}}\n");
        g.write("data/static/mst_decoded/F_UNIT_MST.ndjson", &(unit("100000703", 40) + &unit("100000704", 60) + &unit("100000705", 80)));
        g.write("data/static/text_decoded/F_TEXT_UNITS_NAME.ndjson", &["703", "704", "705"].map(|n| format!("{{\"key\":\"MST_UNIT_NAME_100000{n}\",\"v\":[\"Vaan\"]}}\n")).concat());
        g.write("data/static/text_decoded/F_TEXT_ITEM_NAME.ndjson", "{\"key\":\"MST_ITEM_NAME_290020200\",\"v\":[\"Seed of Life\"]}\n");
        g.write("data/static/mst_decoded/F_UNIT_CLASS_UP_MST.ndjson", "{\"3HriTp6B\":\"100000704\",\"t74crqAL\":\"100000705\",\"7UR4J2SE\":\"2500\",\"KCk8u0am\":\"20:290020200:20,20:290030400:8\"}\n");
        g.write("data/static/mst_decoded/F_UNIT_EXP_PATTERN_MST.ndjson", &(1..=4).map(|l| format!("{{\"0W7g6YXS\":\"20\",\"7wV3QZ80\":\"{l}\",\"93fnYUJG\":\"{}\"}}\n", 10 * l)).collect::<String>());
        let has = HashMap::from([(290020200, 80)]);
        assert_eq!(grow_in(&g, "60 60 / vaan", &has).lines().take(2).collect::<Vec<_>>(), ["gil 2500", "80/20 Seed of Life"]);
        assert!(grow_in(&g, "60 60 / Vaan", &has).lines().nth(2).is_some_and(|l| l.starts_with("0/8 ")));
        assert_eq!(grow_in(&g, "2 80 4 / Vaan", &has), "exp 70\n", "the levels 3 and 4");
        assert_eq!(grow_in(&g, "2 80 / Vaan", &has), "", "no further form");
        assert_eq!(all_grow_in(&g, "2 80 4 / Vaan | 1 99 / Vaan | 80 80 / Vaan", &has), "exp 70\n--\nno unit 'Vaan' with the highest level 99\n--\n");
        g.write("data/static/mst_decoded/F_UNIT_MST.ndjson", &(unit("100000704", 60) + &unit("100000705", 60)));
        assert_eq!(all_grow_in(&g, "2 60 4 / Vaan", &has), "exp 70\n", "the same for both");
        g.write("data/static/mst_decoded/F_UNIT_MST.ndjson", &(unit("100000704", 60) + &unit("100000705", 60).replace("\"20\"", "\"15\"")));
        assert!(all_grow_in(&g, "2 60 4 / Vaan", &has).starts_with("!several"));
        assert_eq!(all_grow_in(&g, "1 60 / Vaan", &has), "!several units or forms of 'Vaan' have the highest level 60\n");
        assert_eq!(all_grow_in(&g, "1 99 / Vaan", &has), "!no unit 'Vaan' with the highest level 99\n");
    }

    #[test]
    fn a_stone_says_for_which_espers_it_counts_more() {
        let g = game("stones");
        g.write("data/static/text_decoded/F_TEXT_BEAST_NAME.ndjson", "{\"key\":\"MST_BEAST_NAME_2\",\"v\":[\"Ifrit\"]}\n{\"key\":\"MST_BEAST_NAME_14\",\"v\":[\"Phoenix\"]}\n");
        let stone = |id: &str, exp: &str, cp: &str, more: &str| format!("{{\"tL6G9egd\":\"{id}\",\"B6H34Mea\":\"{exp}\",\"0A1BkNWb\":\"{cp}\",\"Mnm4UZT9\":\"{more}\"}}\n");
        g.write("data/static/mst_decoded/F_ITEM_EXT_BEAST_MST.ndjson", &(stone("202000100", "24000", "0", "2:150,14:150") + &stone("20200010", "0", "2", "")));
        assert!(info_in(&g, "life orb").contains("\ngives an esper 24000 EXP (x1.5 for Ifrit, x1.5 for Phoenix)\n"));
        assert!(info_in(&g, "decoy").contains("\ngives an esper 2 CP\n"));
        assert!(info_in(&g, "esper ifrit").contains("\nEXP and CP x1.5 from Life Orb\n"), "not those of 12 or 22");
        // The board: a stat, and behind it Edge Mastery.
        let node = |id: u32, at: &str, ty: u32, value: u32, next: &str| format!("{{\"wY0Wj9Bt\":\"{id}\",\"xFsTMd83\":\"{id}\",\"Iwfx42Wo\":\"2\",\"9fW0TePj\":\"1\",\"1XRtI2d9\":\"{at}\",\"5oQ2TBpX\":\"{ty}\",\"Hxy8VP56\":\"{value}\",\"0A1BkNWb\":\"5\",\"SVZ3fPh0\":\"{next}\"}}\n");
        g.write("data/static/mst_decoded/F_BEAST_BOARD_PIECE_MST.ndjson", &(node(1, "0:0", 0, 0, "2") + &node(2, "0:1", 12, 30, "3") + &node(3, "0:2", 21, 11, "")));
        assert_eq!(info_in(&g, "esper ifrit /Board LB Dmg"), "2 esper Ifrit\nnot owned\n10 CP, in all 10: (0,1) ATK+30 5CP, (0,2) Edge Mastery (LB dmg+50%) 5CP\n");
        assert_eq!(info_in(&g, "esper ifrit /board"), "2 esper Ifrit\nnot owned\nno node with 'killer' is left\n");
        // Twin Edge unlocks another skill, which is no part of the board.
        g.write("data/static/mst_decoded/F_BEAST_BOARD_PIECE_MST.ndjson", &(node(1, "0:0", 0, 0, "2") + &node(2, "0:1", 21, 10, "")));
        assert!(info_in(&g, "esper ifrit").contains("\n+ "), "the page of the esper has it");
        assert!(!info_in(&g, "esper ifrit /board twin").contains("\n+ "));
    }

    #[test]
    fn gear_and_materia_say_who_can_wear_them() {
        let g = game("wearers");
        g.write("data/static/text_decoded/F_TEXT_RULE_DESCRIPTION.ndjson", "{\"key\":\"MST_RULE_NAME_7111\",\"v\":[\"Mage Unit\"]}\n");
        let first = |cond: &str| {
            g.write("data/static/mst_decoded/F_EQUIP_ITEM_MST.ndjson", &format!("{{\"J1YX9kmM\":\"302000100\",\"t5Q4wZ7v\":\"{cond}\"}}\n"));
            info_in(&g, "gear broadsword").lines().next().unwrap().to_string()
        };
        assert_eq!(first(""), "302000100 gear Broadsword");
        assert_eq!(first("7@7111"), "302000100 gear Broadsword only for Mage Unit");
        g.write("data/static/mst_decoded/F_RULE_MST.ndjson", "{\"Nd1B6ioG\":\"7115\",\"Pzn5h0Ga\":\"1015:0:6\"}\n");
        assert_eq!(first("7@7115"), "302000100 gear Broadsword only for support units", "a rule without a name");
        assert_eq!(first("7@9"), "302000100 gear Broadsword only for 9");
        assert_eq!(first("1@2"), "302000100 gear Broadsword only for female units");
        g.write("data/static/text_decoded/F_TEXT_UNITS_NAME.ndjson", "{\"key\":\"MST_UNIT_NAME_71\",\"v\":[\"Rain\"]}\n{\"key\":\"MST_UNIT_NAME_72\",\"v\":[\"Lid\"]}\n{\"key\":\"MST_UNIT_NAME_73\",\"v\":[\"Rain\"]}\n");
        assert_eq!(first("3@71:72:73"), "302000100 gear Broadsword only for Rain/Lid", "two forms of one unit");
        g.write("data/static/text_decoded/F_TEXT_MATERIA_NAME.ndjson", "{\"key\":\"MST_MATERIA_NAME_500\",\"v\":[\"HP+10%\"]}\n");
        g.write("data/static/mst_decoded/F_MATERIA_MST.ndjson", "{\"H5jBL0Vf\":\"500\",\"g5bs7Y4j\":\"1\"}\n");
        assert!(info_in(&g, "materia hp").starts_with("500 materia HP+10% for the fifth slot (NV+) only\n"));
    }

    #[test]
    fn worn_things_are_owned_also_without_a_row() {
        let g = game("worn");
        let text = |f: &str, key: &str, name: &str| g.write(&format!("data/static/text_decoded/F_TEXT_{f}.ndjson"), &format!("{{\"key\":\"MST_{key}\",\"v\":[\"{name}\"]}}\n"));
        text("MATERIA_NAME", "MATERIA_NAME_500", "HP+10%");
        text("VISION_CARD_NAME", "VISION_CARD_NAME_600", "Ramuh Card");
        text("BEAST_NAME", "BEAST_NAME_1", "Siren");
        text("RECIPE_BOOK_NAME", "RECIPE_9", "Broadsword Recipe");
        // A worn card is "master-user"; the second one has no row of its own.
        g.write("state/campaign.json", r#"{"roster":[
            {"master_id":"100000202","level":6,"lb_level":1,"materia":["500","500"],"shift_materia":["500"],"vision_card":"600-71","shift_vision_card":"0-0"},
            {"master_id":"100000207","level":9,"lb_level":2,"equipment":{"1": "302000100"},"shift_equipment":{"1": "302000100"},"vision_card":"600-99"}],
            "vision_cards":[{"user_vc_id":71,"vc_id":600,"level":5},{"user_vc_id":72,"vc_id":600,"level":5},{"user_vc_id":73,"vc_id":600,"level":1}],
            "party":{"active_deck":0,"decks":[]},"beasts":[{"esper_id":1,"rarity":2,"level":30,"cp":15}],"beast_decks":{"0":[1,0]},
            "exvius_craft":{"books":{"9": true, "10": false}},"inventory":{"items":[],"equipment":[]}}"#);
        assert_eq!(own_in(&g, ""), "100000202 unit Lasswell 2* L6 LB1; materia: HP+10%, HP+10%; shift materia: HP+10%; card: Ramuh Card L5\n\
            100000207 unit Lasswell 7* L9 LB2; gear: Broadsword; shift gear: Broadsword; card: Ramuh Card\n\
            gear: 302000100 Broadsword (1 worn)\n\
            materia: 500 HP+10% x2 (2 worn)\n\
            card: 600 Ramuh Card (1 worn), 600 Ramuh Card L1, 600 Ramuh Card L5 x2 (1 worn)\n\
            esper: 1 Siren 2* L30 15CP (1 worn)\n\
            recipe: 9 Broadsword Recipe\n");
        // A party keeps its own sets: there only the first unit has a sword, whatever the rows say.
        g.write("state/campaign.json", r#"{"roster":[
            {"instance_id":"7","master_id":"100000202","level":6,"lb_level":1,"equipment":{"1":"302000100"}},
            {"instance_id":"8","master_id":"100000202","level":9,"lb_level":1,"equipment":{"1":"302000100"}}],
            "party":{"active_deck":9,"decks":[{"id":0},{"id":9,"loadouts":{"7":{"equipment":{"1":"302000100"},"vision_card":""}}}]},
            "inventory":{"items":[],"equipment":[{"item_id":302000100,"count":1}]}}"#);
        assert_eq!(own_in(&g, ""), "100000202 unit Lasswell 2* L6 LB1; gear: Broadsword\n100000202 unit Lasswell 2* L9 LB1\ngear: 302000100 Broadsword (1 worn)\n");
    }

    #[test]
    fn a_whole_name_wins_over_a_kind_word() {
        let g = game("kind");
        g.write("data/static/text_decoded/F_TEXT_ABILITY_NAME.ndjson", "{\"key\":\"MST_ABILITY_NAME_13\",\"v\":[\"Magic Break\"]}\n");
        g.write("data/static/text_decoded/F_TEXT_MAGIC_NAME.ndjson", "{\"key\":\"MST_MAGIC_NAME_14\",\"v\":[\"Break\"]}\n{\"key\":\"MST_MAGIC_NAME_15\",\"v\":[\"Fire\"]}\n");
        assert_eq!(info_in(&g, "magic break").lines().next(), Some("13 abi Magic Break"));
        assert_eq!(info_in(&g, "magic bre").lines().next(), Some("13 abi Magic Break"));
        assert_eq!(info_in(&g, "magic fire").lines().next(), Some("15 magic Fire"));
    }

    #[test]
    fn the_limit_burst_of_a_unit_is_that_of_the_form_at_its_level() {
        let g = game("burst");
        let units = [("206001705", "Kefka", 80, "5"), ("206001706", "Kefka", 100, "6"), ("206001704", "Kefka", 60, "4"), ("206002307", "Archmage Kefka", 60, "9")];
        g.write("data/static/text_decoded/F_TEXT_UNITS_NAME.ndjson", &units.map(|u| format!("{{\"key\":\"MST_UNIT_NAME_{}\",\"v\":[\"{}\"]}}\n", u.0, u.1)).concat());
        g.write("data/static/mst_decoded/F_UNIT_MST.ndjson", &units.map(|u| format!("{{\"3HriTp6B\":\"{}\",\"aU3o2D4t\":\"{}\",\"PR2HIc71\":\"{}\"}}\n", u.0, u.2, u.3)).concat());
        let burst_of = |owned: &[&str], level| burst_in(&Db::new(g.to_string()), &owned.iter().map(|o| o.to_string()).collect(), "kefka", level);
        let burst = |level| burst_of(&[], level);
        assert_eq!([1, 60, 61, 80, 100, 101].map(|l| burst(l).unwrap_or_default()), ["4", "4", "5", "5", "6", ""]);
        assert_eq!([60, 80, 100].map(|l| burst_of(&["206001705"], l).unwrap()), ["5", "5", "6"], "an owned form counts, as far as it goes");
    }

    #[test]
    fn attacks_of_a_unit_are_those_of_its_owned_form() {
        let g = game("attack");
        assert_eq!(attack_in(&g, "lasswell", |row| field(row, "9fW0TePj")), Some(("100000202 unit Lasswell".into(), "2".into())));
        g.write("data/static/text_decoded/F_TEXT_ABILITY_NAME.ndjson", "{\"key\":\"MST_ABILITY_NAME_13\",\"v\":[\"Lasswell\"]}\n");
        // A unit and its limit burst have one number: what does not strike is not looked for in the other table.
        assert_eq!(attack_in(&g, "lb 100000202", |_| Some(())), None);
        assert!(attack_in(&g, "100000202", |_| Some(())).is_some());
        let name = |q: &str| attack_in(&g, q, |row| Some(row.len())).map(|a| a.0);
        assert_eq!([name("lasswell"), name("unit lasswell")], [Some("13 abi Lasswell".into()), Some("100000202 unit Lasswell".into())]);
        let texts = |file: &str, rows: &[(&str, &str)]| g.write(&format!("data/static/text_decoded/F_TEXT_{file}.ndjson"), &rows.iter().map(|(key, v)| format!("{{\"key\":\"MST_{key}\",\"v\":[\"{v}\"]}}\n")).collect::<String>());
        texts("ABILITY_NAME", &[("ABILITY_NAME_12", "Holy"), ("ABILITY_NAME_13", "Fire"), ("ABILITY_NAME_14", "Fire Breath"), ("ABILITY_NAME_16", "Fire Breath"), ("ABILITY_NAME_21", "Steal"), ("ABILITY_NAME_22", "Steal Chance"), ("ABILITY_NAME_23", "Steal"), ("ABILITY_NAME_40", "Warp"), ("ABILITY_NAME_41", "Warp"), ("ABILITY_NAME_19", "Fool\u{2019}s Art"), ("ABILITY_NAME_20", "Fool\u{2019}s Art")]);
        texts("ABILITY_EXPLAIN_SHORT", &[("ABILITY_SHORTDESCRIPTION_14", "Burn one enemy"), ("ABILITY_SHORTDESCRIPTION_16", "Fire damage to all/most"), ("ABILITY_SHORTDESCRIPTION_20", "Art"), ("ABILITY_SHORTDESCRIPTION_21", "Chance of stealing"), ("ABILITY_SHORTDESCRIPTION_23", "Chance of stealing gil")]);
        texts("MAGIC_NAME", &[("MAGIC_NAME_17", "Holy"), ("MAGIC_NAME_18", "Fire")]);
        texts("LIMIT_BURST_NAME", &[("LIMITBURST_NAME_15", "Fire/Ice"), ("LIMITBURST_NAME_30", "Nova"), ("LIMITBURST_NAME_31", "Nova"), ("LIMITBURST_NAME_32", "Nova")]);
        let nova = |roster: &[&str]| in_row(&Db::new(g.to_string()), "nova damage to all enemies +lb", &roster.iter().map(|id| id.to_string()).collect()).unwrap().id;
        assert_eq!([nova(&["31"]), nova(&["9"]), nova(&[])], ["31", "32", "30"], "the form of the unit");
        g.write("data/static/mst_decoded/F_ABILITY_MST.ndjson", "{\"Ga5V42LZ\":\"14\"}\n{\"Ga5V42LZ\":\"16\",\"deals\":\"1\"}\n{\"Ga5V42LZ\":\"40\",\"8cY9hejo\":\"42\"}\n{\"Ga5V42LZ\":\"41\",\"8cY9hejo\":\"45\"}\n");
        let warp = |mp: u32| in_row(&Db::new(g.to_string()), &format!("warp damage mp {mp}"), &HashSet::new()).unwrap().id;
        assert_eq!([warp(42), warp(45), warp(9)], ["40", "41", "40"], "what it costs tells namesakes apart");
        let name = |q: &str| attack_in(&g, q, |_| Some(())).map(|a| a.0);
        assert_eq!(["row fire breath fire damage to all most mp 9", "row fire breath other mp 9", "row fire ice damage to one enemy +lb"].map(name), ["16 abi Fire Breath", "14 abi Fire Breath", "15 lb Fire/Ice"].map(|n| Some(n.into())));
        assert_eq!(name("row fool's art art mp 3"), Some("20 abi Fool\u{2019}s Art".into()), "the one that has a description");
        assert_eq!(["row steal chance of stealing an item mp 1", "row steal chance of stealing gil mp 1"].map(name), ["21 abi Steal", "23 abi Steal"].map(|n| Some(n.into())));
        assert_eq!(["row holy light damage mp 30 white 7", "row fire fire damage mp 3 black 1"].map(name), ["17 magic Holy", "18 magic Fire"].map(|n| Some(n.into())));
        assert_eq!(["row firebird mp 3", "row the fire mp 3", "row fire +lb"].map(name), [None, None, None]);
        assert_eq!(attack_in(&g, "row fire breath other mp 9", |row| field(row, "deals")), None, "no namesake instead of it");
        assert!(attack_in(&g, "row fire breath fire damage to all most mp 9", |row| field(row, "deals")).is_some());
    }

    #[test]
    fn an_objective_is_told_from_its_reward() {
        let g = game("objectives");
        let names = ["Use Cura", "Use magic", "Use Magic Break", "No KO\u{2019}s"];
        g.write("data/static/text_decoded/F_TEXT_CHALLENGE_NAME.ndjson", &names.map(|n| format!("{{\"key\":\"MST_CHALLENGE_NAME_1\",\"v\":[\"{n}\"]}}\n")).concat());
        let lines = "Use Cura Superior Medicine x 1|Use Magic Break Lapis x 20|Use magic Power Pot x 1|No KO's Lapis x 20|Use Curaga Lapis x 20";
        assert_eq!(objectives_in(&g, lines), "use cura\nuse magic break\nuse magic\nno ko's\n\n");
    }

    #[test]
    fn equal_missions_share_a_line_and_long_lists_are_cut() {
        let g = game("quest");
        let rows = |n: std::ops::Range<u32>, row: &dyn Fn(u32) -> String| n.map(row).collect::<String>();
        g.write("data/static/text_decoded/F_TEXT_DUNGEON_NAME.ndjson", "{\"key\":\"MST_DUNGEONS_NAME_1\",\"v\":[\"Chamber\"]}\n");
        g.write("data/static/text_decoded/F_TEXT_CHALLENGE_NAME.ndjson", "{\"key\":\"MST_CHALLENGE_NAME_7\",\"v\":[\"No items\"]}\n");
        // Missions 10 to 12 are the same; 13 to 33 differ.
        g.write("data/static/mst_decoded/F_MISSION_MST.ndjson", &rows(10..34, &|i| format!("{{\"qo3PECw6\":\"{i}\",\"U9iHsau3\":\"1\",\"B6kyCQ9M\":\"5\"}}\n")));
        g.write("data/static/text_decoded/F_TEXT_MISSION.ndjson", &rows(10..34, &|i| format!("{{\"key\":\"MST_MISSION_NAME_{i}\",\"v\":[\"Room {}\"]}}\n", i.max(12))));
        g.write("data/static/mst_decoded/F_CHALLENGE_MST.ndjson", &rows(10..13, &|i| format!("{{\"qo3PECw6\":\"{i}\",\"V36ygRYs\":\"7\",\"dX6cor8j\":\"50:1:20\"}}\n")));
        let o = info_in(&g, "quest chamber");
        assert!(o.starts_with("1 quest Chamber\nx3 Room 12: 5NRG\nobjectives: No items = lapis x20\nRoom 13: 5NRG\n"), "{o}");
        assert!(o.ends_with("Room 31: 5NRG\n+2 more\n"), "{o}");
        assert_eq!(info_in(&g, "quest 33"), o, "the number of a level shows its quest");
        assert_eq!(info_in(&g, "33"), "!no match\n", "only when asked for a quest");
        assert_eq!(info_in(&g, "quest room 13"), "1 quest Chamber\nRoom 13: 5NRG\n", "a level by its name");
        assert_eq!(info_in(&g, "room 13"), "1 quest Chamber\nRoom 13: 5NRG\n");
        g.write("data/static/text_decoded/F_TEXT_DUNGEON_NAME.ndjson", "{\"key\":\"MST_DUNGEONS_NAME_1\",\"v\":[\"Chamber\"]}\n{\"key\":\"MST_DUNGEONS_NAME_2\",\"v\":[\"Tower\"]}\n");
        let missions = |tower: u32| rows(10..34, &|i| format!("{{\"qo3PECw6\":\"{i}\",\"U9iHsau3\":\"{}\",\"B6kyCQ9M\":\"5\"}}\n", 1 + (i == tower) as u32));
        g.write("data/static/mst_decoded/F_MISSION_MST.ndjson", &missions(12));
        assert!(info_in(&g, "quest room 12").ends_with("also:\n2 quest Tower\n"), "two quests have a level of this name: {}", info_in(&g, "quest room 12"));
        g.write("data/static/mst_decoded/F_MISSION_MST.ndjson", &missions(0));
        assert_eq!(info_in(&g, "quest 13 room"), "1 quest Chamber\nRoom 13: 5NRG\n", "its words in any order");
        assert!(info_in(&g, "quest chamber /room").ends_with("Room 33: 5NRG\n"), "a filter leaves nothing out");
        assert_eq!(info_in(&g, "quest chamber /room 12"), "1 quest Chamber\nx3 Room 12: 5NRG\nobjectives: No items = lapis x20\n", "a mission stays whole");
        g.write("data/static/text_decoded/F_TEXT_MISSION.ndjson", "{\"key\":\"MST_MISSION_NAME_13\",\"v\":[\"Suzume\u{2019}s Teaching\"]}\n");
        assert_eq!(info_in(&g, "quest suzume's"), "1 quest Chamber\nSuzume\u{2019}s Teaching: 5NRG\n");
        assert_eq!(info_in(&g, "quest suzume\u{2019}s teaching"), info_in(&g, "quest suzume's"));
        assert_eq!(info_in(&g, "quest chamber /suzume\u{2019}s"), info_in(&g, "quest suzume's"));
    }

    #[test]
    fn a_quest_tells_who_may_join_and_the_hints_of_the_game() {
        let g = game("party-rule");
        g.write("data/static/text_decoded/F_TEXT_DUNGEON_NAME.ndjson", "{\"key\":\"MST_DUNGEONS_NAME_1\",\"v\":[\"Raid\"]}\n");
        g.write("data/static/text_decoded/F_TEXT_GAME_TITLE_NAME.ndjson", "{\"key\":\"MST_GAME_TITLE_NAME_10006\",\"v\":[\"FFVI\"]}\n");
        g.write("data/static/text_decoded/F_TEXT_UNIT_SUB_CATEGORY_NAME.ndjson", "{\"key\":\"MST_UNIT_SUB_CATEGORY_NAME_5\",\"v\":[\"Wind\"]}\n{\"key\":\"MST_UNIT_SUB_CATEGORY_NAME_6\",\"v\":[\"Dark\"]}\n");
        g.write("data/static/text_decoded/F_TEXT_MISSION.ndjson", "{\"key\":\"MST_MISSION_NAME_9\",\"v\":[\"Lv1\"]}\n");
        g.write("data/static/mst_decoded/F_MISSION_MST.ndjson", "{\"qo3PECw6\":\"9\",\"U9iHsau3\":\"1\",\"B6kyCQ9M\":\"5\",\"8xi6Xvyk\":\"3\",\"Kn03YQLk\":\"7\"}\n");
        for (rule, told) in [
            ("1003:0:10006", " party only of FFVI units"),
            ("1021:0:5:6", " party only of Wind/Dark units"),
            ("1021:0:7:5", " party only of category 7/Wind units"),
            ("1001:1:100000202,1001:0:100000202:100000202", " party with Lasswell, party only of Lasswell"),
            ("1014:2022", " party given by the quest"),
            ("12001:21:302000100:2", " costs Broadsword x2"),
            ("13001:167:300501:7000", ""),
        ] {
            g.write("data/static/mst_decoded/F_RULE_MST.ndjson", &format!("{{\"Nd1B6ioG\":\"7\",\"Pzn5h0Ga\":\"{rule}\"}}\n"));
            assert_eq!(info_in(&g, "quest raid"), format!("1 quest Raid\nLv1: 5NRG 3 battles{told}\n"));
        }
        // The hints of the game about the fight; an equal mission without them is counted with it.
        let capture = |id: u32, quest: u32| format!("{{\"1tA8EWxe\":\"{id}\",\"qo3PECw6\":\"{quest}\"}}\n");
        let text = |id: u32, text: &str| format!("{{\"key\":\"MST_CAPTURE_INFO_{id}\",\"v\":[\"{text}\"]}}\n");
        g.write("data/static/mst_decoded/F_CAPTURE_MST.ndjson", &(capture(91, 9) + &capture(92, 9) + &capture(93, 11) + &capture(93, 12)));
        g.write("data/static/text_decoded/F_TEXT_CAPTURE_INFO.ndjson", &(text(91, "Weakness: <color=255:0:0>Light</color><br/>Clear at 50% HP.") + &text(92, "Fast.") + &text(93, "Slow.")));
        g.write("data/static/text_decoded/F_TEXT_MISSION.ndjson", &[8, 9, 10, 11, 12].map(|id| format!("{{\"key\":\"MST_MISSION_NAME_{id}\",\"v\":[\"Lv{}\"]}}\n", id / 12 + 1)).concat());
        g.write("data/static/mst_decoded/F_MISSION_MST.ndjson", &[8, 9, 10, 11, 12].map(|id| format!("{{\"qo3PECw6\":\"{id}\",\"U9iHsau3\":\"1\",\"B6kyCQ9M\":\"5\"}}\n")).concat());
        assert_eq!(info_in(&g, "quest raid"), "1 quest Raid\nx3 Lv1: 5NRG\nhints: Weakness: Light Clear at 50% HP. Fast.\nLv1: 5NRG\nhints 1: Slow.\nLv2: 5NRG\nhints: as 1\n");
        // A filter keeps the whole of a mission.
        assert_eq!(info_in(&g, "quest raid /fast"), "1 quest Raid\nx3 Lv1: 5NRG\nhints: Weakness: Light Clear at 50% HP. Fast.\n");
        assert_eq!(info_in(&g, "quest raid /lv2"), "1 quest Raid\nLv2: 5NRG\nhints: Slow.\n");
    }

    #[test]
    fn objectives_that_are_left_are_listed_by_what_they_give() {
        let g = game("new");
        g.write("data/static/text_decoded/F_TEXT_MISSION.ndjson", "{\"key\":\"MST_MISSION_NAME_8\",\"v\":[\"Cave\"]}\n{\"key\":\"MST_MISSION_NAME_9\",\"v\":[\"Peak\"]}\n");
        g.write("data/static/text_decoded/F_TEXT_CHALLENGE_NAME.ndjson", "{\"key\":\"MST_CHALLENGE_NAME_81\",\"v\":[\"No items\"]}\n{\"key\":\"MST_CHALLENGE_NAME_91\",\"v\":[\"No KOs\"]}\n");
        g.write("data/static/mst_decoded/F_MISSION_MST.ndjson", "{\"qo3PECw6\":\"8\",\"B6kyCQ9M\":\"5\"}\n{\"qo3PECw6\":\"9\",\"B6kyCQ9M\":\"6\",\"Kn03YQLk\":\"7\"}\n");
        g.write("data/static/mst_decoded/F_RULE_MST.ndjson", "{\"Nd1B6ioG\":\"7\",\"Pzn5h0Ga\":\"1013:0:3\"}\n");
        let row = |id: u32, quest: u32, goods: &str| format!("{{\"V36ygRYs\":\"{id}\",\"qo3PECw6\":\"{quest}\",\"dX6cor8j\":\"{goods}\"}}\n");
        g.write("data/static/mst_decoded/F_CHALLENGE_MST.ndjson", &(row(81, 8, "21:302000100:2") + &row(82, 8, "21:302000100:9") + &row(91, 9, "50:1:20,\\t21:302000100 :5") + &row(71, 7, "21:302000100:9") + &row(92, 9, "21:3020001000:7")));
        g.write("state/campaign.json", r#"{"roster":[],"progress":{"cleared_challenges":{"8":["82"]}}}"#);
        let list = info_in(&g, "broadsword /new");
        assert_eq!(list.lines().skip(1).collect::<Vec<_>>(), ["x5 9 Peak: No KOs; 6NRG; party only of units that start with 3*", "x2 8 Cave: No items; 5NRG"], "{list}");
        g.write("state/campaign.json", r#"{"roster":[],"progress":{"cleared_challenges":{"8":["81","82"],"9":["91"]}}}"#);
        assert!(info_in(&g, "broadsword /new").ends_with("\nno quest objective left that gives it\n"));
        // A quest gives a unit in its lowest form; a long list is cut.
        g.write("data/static/text_decoded/F_TEXT_UNITS_NAME.ndjson", "{\"key\":\"MST_UNIT_NAME_100000202\",\"v\":[\"Lasswell\"]}\n{\"key\":\"MST_UNIT_NAME_100000203\",\"v\":[\"Lasswell\"]}\n");
        g.write("data/static/mst_decoded/F_CHALLENGE_MST.ndjson", &(row(81, 8, "10:100000202:1") + &row(91, 9, "10:100000203:1")));
        g.write("state/campaign.json", r#"{"roster":[{"master_id":"100000203"}]}"#);
        g.write("data/static/mst_decoded/F_UNIT_MST.ndjson", "{\"3HriTp6B\":\"100000203\",\"woghJa61\":\"100000202\"}\n");
        assert_eq!(["lasswell /new", "100000203 /new"].map(|q| info_in(&g, q).lines().filter(|l| l.starts_with("x1 ")).count()), [2, 2], "by name or number");
        g.write("data/static/mst_decoded/F_CHALLENGE_MST.ndjson", &(0..25).map(|i| row(100 + i, 8, "10:100000202:1")).collect::<String>());
        let count = |q: &str| info_in(&g, q).lines().filter(|l| l.starts_with("x1 ")).count();
        assert_eq!((count("lasswell /new"), count("lasswell /new all")), (20, 25));
        assert!(info_in(&g, "lasswell /new").ends_with("\n+5 more\n"));
    }

    #[test]
    fn a_trust_moogle_tells_how_much_it_gives_or_for_whom() {
        let g = game("moogle");
        let name = |id: &str, name: &str| format!("{{\"key\":\"MST_UNIT_NAME_{id}\",\"v\":[\"{name}\"]}}\n");
        g.write("data/static/text_decoded/F_TEXT_UNITS_NAME.ndjson", &(name("904000103", "Trust Moogle") + &name("100000202", "Lasswell") + &name("100000215", "Dark Lasswell") + &name("100000264", "Precis")));
        g.write("data/static/text_decoded/F_TEXT_MISSION.ndjson", "{\"key\":\"MST_MISSION_NAME_8\",\"v\":[\"Cave\"]}\n");
        g.write("data/static/text_decoded/F_TEXT_CHALLENGE_NAME.ndjson", "{\"key\":\"MST_CHALLENGE_NAME_81\",\"v\":[\"No items\"]}\n");
        g.write("data/static/mst_decoded/F_MISSION_MST.ndjson", "{\"qo3PECw6\":\"8\",\"B6kyCQ9M\":\"5\"}\n");
        // The unit may be given in a rarity without a name; numbers near each other may be different units.
        let row = |goods: &str| format!("{{\"V36ygRYs\":\"81\",\"qo3PECw6\":\"8\",\"dX6cor8j\":\"10:904000103:{goods}\"}}\n");
        for (goods, what) in [
            ("1:100:1:0:100000202", "only for Lasswell"),
            ("1:100:1:0:100000201", "only for Lasswell"),
            ("1:100:1:0:0:0:1100000201", "only for Lasswell"),
            ("1:100:1:0:100000214", "only for Dark Lasswell"),
            ("1:100:1:0:0:0:1100000264", "only for Precis"),
            ("1:100:1:0:100000005", "1%"),
            ("1:100:1:0:0:0:1100000100", "100%"),
        ] {
            g.write("data/static/mst_decoded/F_CHALLENGE_MST.ndjson", &row(goods));
            assert_eq!(info_in(&g, "trust moogle /new").lines().last(), Some(format!("x1 8 Cave: No items; 5NRG; {what}").as_str()));
            assert_eq!(Db::new(g.to_string()).goods(&format!("10:904000103:{goods}")), format!("Trust Moogle ({what})"));
        }
        assert_eq!(Db::new(g.to_string()).goods("10:904000103:2,10:100000202:1"), "Trust Moogle x2, Lasswell");
        g.write("data/static/mst_decoded/F_CHALLENGE_MST.ndjson", &(row("2:100:1:0:100000002") + &row("1:100:1:0:100000008")));
        let list = info_in(&g, "trust moogle /new");
        assert_eq!(list.lines().skip(1).collect::<Vec<_>>(), ["x1 8 Cave: No items; 5NRG; 50%", "x2 8 Cave: No items; 5NRG; 10%"], "the most trust first");
    }

    /// Manual run on real tables: `ROOT=<exvius dir> Q="i rain" cargo test real -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real() {
        let (root, q) = (std::env::var("ROOT").unwrap(), std::env::var("Q").unwrap());
        for q in q.split(';') {
            let t = std::time::Instant::now();
            let (cmd, rest) = q.trim().split_once(' ').unwrap_or((q.trim(), ""));
            let o = match cmd {
                "own" => own_in(&root, rest),
                "opt" => crate::stats::opt::optimize(&root, rest),
                "st" => crate::stats::stats_in(&root, rest),
                "board" => board_in(&root, rest),
                "grow" => grow_in(&root, rest, &HashMap::new()),
                _ => info_in(&root, rest),
            };
            println!("$ {q}   [{:?}, {} bytes]\n{o}", t.elapsed(), o.len());
        }
    }
}
