//! Monster stats and drops from the offline server's battle tables (tab separated, with the
//! field names in the first line).

use crate::data::{clean, each_line, elements, field, find, holds, shorten, Db, BAD, ELEM};
use crate::fx::{effects, percents};
use crate::files::rules;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::io::Read;

const DROPS: [&str; 3] = ["9BetM2Ds", "MZn8LC6H", "Vf5DGw07"];
const STEALS: [&str; 2] = ["3frn4ILX", "IRf10dwx"];

/// Call `f` with a getter for the fields of each row of a table that `keep`s its raw line.
pub fn rows(db: &Db, table: &str, keep: impl Fn(&[u8]) -> bool, f: impl FnMut(&dyn Fn(&str) -> String)) {
    rows_by(db, table, |_, l| keep(l), f);
}

/// `rows` whose field `key` has a value to `keep`, found without a look at the other fields.
pub fn rows_with(db: &Db, table: &str, key: &str, keep: impl Fn(&str) -> bool, f: impl FnMut(&dyn Fn(&str) -> String)) {
    let column = OnceCell::new();
    rows_by(db, table, |names, l| {
        let value = column.get_or_init(|| names.iter().position(|n| n == key)).and_then(|i| l.split(|&c| c == b'\t').nth(i));
        value.and_then(|v| std::str::from_utf8(v).ok()).is_some_and(|v| keep(v.trim_end_matches('\r')))
    }, f);
}

/// `keep`: by the names of the fields and the raw line.
fn rows_by(db: &Db, table: &str, keep: impl Fn(&[String], &[u8]) -> bool, mut f: impl FnMut(&dyn Fn(&str) -> String)) {
    let mut names: Vec<String> = Vec::new();
    each_line(rules(&db.root, &format!("content/battle/{table}.tsv")), |_, l| {
        if names.is_empty() {
            let head = String::from_utf8_lossy(l);
            names = elements(&head, "fields").iter().map(|n| n.trim_matches('"').to_string()).collect();
        } else if keep(&names, l) {
            let l = String::from_utf8_lossy(l);
            // Some tables end their lines with "\r\n".
            let v: Vec<&str> = l.trim_end_matches('\r').split('\t').collect();
            f(&|k| names.iter().position(|n| n == k).and_then(|i| v.get(i)).copied().unwrap_or("").to_string());
        }
        true
    });
}

/// First column of a raw row.
pub fn first(l: &[u8]) -> &str {
    std::str::from_utf8(&l[..l.iter().position(|&c| c == b'\t').unwrap_or(l.len())]).unwrap_or("")
}

/// What decides the actions of a monster: its AI and its set of skills, and the versions with them: HP, "id part N".
pub struct Mind {
    ai: String,
    set: String,
    of: Vec<(String, String)>,
}

impl Mind {
    pub fn has(&self, hp: &str) -> bool {
        self.of.iter().any(|v| v.0 == hp)
    }
}

/// The stats of all monsters with these ids, one line per different version, weakest first;
/// then what they drop, what can be stolen, and the quests with them. Also their minds.
pub fn stats(db: &Db, ids: &[String], all: bool) -> (Vec<String>, Vec<Mind>) {
    let ids: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let mut versions: Vec<(u64, String)> = Vec::new();
    let mut loot = [Vec::new(), Vec::new()];
    let mut minds: Vec<Mind> = Vec::new();
    let mut add = |get: &dyn Fn(&str) -> String| {
        let mut s = String::new();
        for (n, k) in [("L", "7wV3QZ80"), (" hp", "fh31sk7B"), (" mp", "PC97pWQj"), (" atk", "9NBV1XCS"), (" def", "Pn5w9dfh"), (" mag", "84FJM3PD"), (" spr", "T8xMDAZ4")] {
            s += &format!("{n}{}", get(k));
        }
        // A monster has a ninth value: against attacks without an element.
        for (csv, names) in [("hn42BL3Q", &[&ELEM[..], &["non-elemental"]].concat()[..]), ("D9Nb7jgd", &BAD[..])] {
            let r = percents(&get(csv), names);
            if !r.is_empty() {
                s += &format!(" res {r}");
            }
        }
        for (what, k) in [("phys", "f67khsQZ"), ("mag", "Q1qLbx93")] {
            if !matches!(get(k).as_str(), "" | "0") {
                s += &format!(" {what} res {}%", get(k));
            }
        }
        // Events list the drops in rows without stats.
        if let Ok(hp) = get("fh31sk7B").parse() {
            let v = (hp, s);
            if !versions.contains(&v) {
                versions.push(v);
            }
        }
        let (ai, set, hp) = (get("8a6gAwN9"), get("A5x02C6a"), get("fh31sk7B"));
        let version = (hp, format!("{} part {}", get("xqartN26"), get("6Yc4RkdM")));
        match minds.iter_mut().find(|m| m.ai == ai && m.set == set) {
            Some(m) if m.of.contains(&version) => {}
            Some(m) => m.of.push(version),
            None if matches!(set.as_str(), "" | "0") => {}
            None => minds.push(Mind { ai, set, of: vec![version] }),
        }
        for (list, keys) in loot.iter_mut().zip([&DROPS[..], &STEALS[..]]) {
            for g in keys.iter().flat_map(|k| get(k).split(',').map(String::from).collect::<Vec<_>>()) {
                let name = g.split_once(':').and_then(|(kind, rest)| Some(db.goods_name(kind, rest.split(':').next()?)));
                list.extend(name.filter(|n| !list.contains(n)));
            }
        }
    };
    rows(db, "F_MONSTER_PARTS_MST", |l| ids.contains(first(l)), |get| add(get));
    // Rebuilt events bring their own monsters and versions of them.
    let mut met = missions(db, ids.iter().map(|i| i.to_string()).collect());
    event_rows(rules(&db.root, "event_encounters.json"), "xqartN26", |id| ids.contains(id), |row| {
        add(&|k| field(row, k).unwrap_or_default());
        met.extend(field(row, "qo3PECw6"));
    });
    versions.sort();
    let more = if all { 0 } else { versions.len().saturating_sub(12) };
    let mut v: Vec<String> = versions.into_iter().map(|x| x.1).collect();
    v.truncate(v.len() - more);
    if more > 0 {
        v.push(format!("+{more} stronger versions (/hp shows all)"));
    }
    v.extend(loot.iter().zip(["drops", "steal"]).filter(|(l, _)| !l.is_empty()).map(|(l, n)| format!("{n}: {}", l.join(", "))));
    v.extend(fought(db, met, all));
    (v, minds)
}

/// Sets of skills, all those skills by their id as (name, effects), and the ones that they cast besides. In the effects `#id#`
/// stands for the name of another one.
pub struct Known {
    pub sets: Vec<Vec<String>>,
    pub skills: HashMap<String, (String, String)>,
    pub cast: Vec<String>,
}

pub fn known(db: &Db, of: &[&str]) -> Known {
    let ids: HashSet<&str> = of.iter().copied().collect();
    let mut lists: HashMap<String, String> = HashMap::new();
    rows(db, "F_MONSTER_SKILL_SET_MST", |l| ids.contains(first(l)), |get| {
        lists.insert(get("A5x02C6a"), get("7qxLC5hP"));
    });
    // The sets of some event monsters are only in the game's own table.
    let list = |set: &str| lists.get(set).cloned().or_else(|| field(&db.mst("MONSTER_SKILL_SET", "A5x02C6a").get(set), "7qxLC5hP")).unwrap_or_default();
    let sets: Vec<Vec<String>> = of.iter().map(|set| list(set).split(',').map(String::from).collect()).collect();
    let mut skills: HashMap<String, (String, String)> = HashMap::new();
    // The server's translations of skills without an English text.
    let translations: OnceCell<String> = OnceCell::new();
    let read = || {
        let mut json = String::new();
        let _ = rules(&db.root, "content/battle_skill_translations.json").read_to_string(&mut json);
        json
    };
    // Then the skills that those skills cast.
    let (mut cast, mut want): (Vec<String>, HashSet<String>) = (Vec::new(), sets.iter().flatten().filter(|i| !i.is_empty()).cloned().collect());
    while !want.is_empty() {
        let mut more = Vec::new();
        let mut learn = |id: &str, get: &dyn Fn(&str) -> String| {
            let mut name = clean(&db.text("MONSTER_SKILL_NAME", "MST_MONSTER_SKILL_NAME_", id));
            if name.is_empty() {
                let japanese = get("G4L0YIB2");
                name = field(translations.get_or_init(read), &japanese).unwrap_or(japanese);
            }
            skills.insert(id.into(), (name, effects(db, id, "monster", get, 0, &mut more)));
        };
        let mut missing = want.clone();
        rows(db, "F_MONSTER_SKILL_MST", |l| want.contains(first(l)), |get| {
            let id = get("6E5u1xrs");
            missing.remove(&id);
            learn(&id, get);
        });
        // Rebuilt events bring their own skills, the same one in several of them.
        if !missing.is_empty() {
            event_rows(rules(&db.root, "event_encounters.json"), "6E5u1xrs", |id| missing.remove(id), |row| {
                learn(&field(row, "6E5u1xrs").unwrap_or_default(), &|k| field(row, k).unwrap_or_default());
            });
        }
        want = more.iter().filter(|i| !skills.contains_key(*i)).cloned().collect();
        cast.append(&mut more);
    }
    // Different skills with the same name get numbers: "Dispel", "Dispel (2)".
    let mut alike: HashMap<String, Vec<String>> = HashMap::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for id in sets.iter().flatten().chain(&cast).filter(|id| seen.insert(id)) {
        let Some((name, effects)) = skills.get_mut(id) else { continue };
        let known = alike.entry(name.clone()).or_default();
        let at = known.iter().position(|e| e == effects).unwrap_or(known.len());
        if at == known.len() {
            known.push(effects.clone());
        }
        if at > 0 {
            *name += &format!(" ({})", at + 1);
        }
    }
    Known { sets, skills, cast }
}

/// What monsters with these minds do: each skill with its effects ("enemies" are the player's
/// units); and what they do when their HP falls, or all rules of their AI if `all`.
pub fn habits(db: &Db, minds: &[Mind], all: bool) -> (Vec<String>, Vec<String>) {
    let Known { sets, skills, cast } = known(db, &minds.iter().map(|m| m.set.as_str()).collect::<Vec<_>>());
    let mut does: Vec<String> = Vec::new();
    for (name, effects) in sets.iter().flatten().chain(&cast).filter_map(|id| skills.get(id)) {
        let mut line = if effects.is_empty() { name.clone() } else { format!("{name}: {effects}") };
        for id in &cast {
            line = line.replace(&format!("#{id}#"), skills.get(id).map_or(id, |s| &s.0));
        }
        if !does.contains(&line) {
            does.push(line);
        }
    }
    // The rules of each mind; equal ones together.
    let mut found: Vec<(Vec<(String, String)>, Vec<String>)> = Vec::new();
    let mut more = false;
    for (mind, set) in minds.iter().zip(&sets) {
        let mut own = db.mst("AI", "8a6gAwN9").all(&mind.ai);
        own.sort_by_key(|r| field(r, "w7VR6ypY").and_then(|n| n.parse::<u32>().ok()));
        more |= !all && !own.is_empty();
        let mut rules: Vec<String> = Vec::new();
        for r in &own {
            let skill = |n: usize| set.get(n).filter(|id| !id.is_empty()).map(|id| skills.get(id).map_or("?", |s| &s.0));
            let Some((when, does, sets)) = rule(r, skill) else { continue };
            // Its own HP; that of others stands behind their name.
            let falls = when.iter().any(|w| w.starts_with("hp<")) && !when.iter().any(|w| w.starts_with("hp>"));
            let when = if when.is_empty() { "else".into() } else { when.join(" ") };
            if all {
                rules.push(format!("ai {}: {when}: {does}{sets}", field(r, "w7VR6ypY").unwrap_or_default()));
            } else if falls && !["wait", "attack", "end turn"].iter().any(|w| does.starts_with(w)) {
                let fall = format!("{when}: {does}");
                rules.extend(Some(fall).filter(|f| !rules.contains(f)));
            }
        }
        match found.iter_mut().find(|f| f.1 == rules) {
            Some(same) => same.0.extend(mind.of.iter().cloned()),
            None if rules.is_empty() => {}
            None => found.push((mind.of.clone(), rules)),
        }
    }
    let mut lines: Vec<String> = Vec::new();
    for (of, rules) in &found {
        // The parts of one boss may have the same HP: those also get their id and part.
        let label = |v: &(String, String)| {
            let same = found.iter().filter(|f| f.0.iter().any(|w| w.0 == v.0)).count() > 1;
            if same { format!("hp{} monster {}", v.0, v.1) } else { format!("hp{}", v.0) }
        };
        let mut labels: Vec<String> = Vec::new();
        for l in of.iter().map(label) {
            if !labels.contains(&l) {
                labels.push(l);
            }
        }
        let whose = if minds.len() > 1 { format!("ai of {}", labels.join("/")) } else { "ai".into() };
        if !all {
            lines.push(format!("{whose}: {}", rules.join("; ")));
            continue;
        }
        lines.extend(Some(whose).filter(|_| minds.len() > 1));
        lines.extend(rules.iter().cloned());
    }
    if let Some(mind) = minds.last().filter(|_| more) {
        let one = if minds.len() > 1 { format!(", /hp{} = only that version", mind.of[0].0) } else { String::new() };
        lines.push(format!("/ai = all rules of its AI{one}"));
    }
    (does, lines)
}

/// A word of the AI tables with the names that the rest of the CLI uses.
fn plain(word: &str) -> String {
    const NAMES: [(&str, &str); 10] = [
        ("int_m", "mag_m"), ("mind_m", "spr_m"), ("rifrect_mode", "reflect"), ("refrect", "reflect"), ("stup_buff", "buffed"), ("stdown_buff", "debuffed"),
        ("physics_", "phys_"), ("_thunder", "_lightning"), ("_aero", "_wind"), ("_quake", "_earth"),
    ];
    NAMES.iter().fold(word.into(), |w, (from, to)| w.replace(from, to))
}

/// A condition of an AI; `None` if it always holds.
fn term(name: &str, value: &str) -> Option<String> {
    let (n, amount) = value.split_once(',').unwrap_or((value, ""));
    Some(match name {
        "act" => format!("turn {n}"),
        "actbetween" if n == "1" => return None,
        "actbetween" => format!("every {n}t"),
        "limited_act" if n == "1" => "once".into(),
        "limited_act" => format!("{n}x at most"),
        "hp_pr_under" => format!("hp<{n}%"),
        "hp_pr_over" => format!("hp>{n}%"),
        "alive" => if n == "0" { "dead" } else { "alive" }.into(),
        "abnormal_state" => n.parse::<usize>().ok().and_then(|n| BAD.get(n.checked_sub(1)?)).unwrap_or(&"any ailment").to_string(),
        // 1 = it is so, 0 = it is not.
        "outside_field" | "rifrect_mode" if n == "0" => format!("!{}", plain(name)),
        "outside_field" | "rifrect_mode" => plain(name),
        _ if name.starts_with("before_turn_") => if n == "0" { format!("!{name}") } else { name.into() },
        "flg_on" => format!("F{n}"),
        "flg_off" => format!("!F{n}"),
        "flg2_on" => format!("G{n}"),
        "flg2_off" => format!("!G{n}"),
        _ => {
            let counts = [("flg_cntup_", "C"), ("flg2_cntup_", "D"), ("flg_timer_", "T")].iter().find_map(|(p, c)| Some((c, name.strip_prefix(p)?)));
            match counts {
                Some((c, "act")) => format!("{c}{n}={amount}"),
                Some((c, "over")) => format!("{c}{n}>={amount}"),
                Some((c, "under")) => format!("{c}{n}<{amount}"),
                _ if value == "0" => plain(name),
                _ => format!("{} {value}", plain(name)),
            }
        }
    })
}

/// What a rule does that names no skill.
pub const ANY: &str = "random skill";

/// A rule of an AI: when it holds, what the monster does then, and the flags and counters it changes.
/// `None` if it needs a skill that the monster does not have: such a rule never holds.
pub fn rule<'a>(row: &str, skill: impl Fn(usize) -> Option<&'a str>) -> Option<(Vec<String>, String, String)> {
    let f = |k| field(row, k).unwrap_or_default();
    let terms = f("B2FW5Qjq");
    let (others, own) = terms.split_once('#').unwrap_or(("", &terms));
    let mut nth = 0;
    let mut when: Vec<String> = Vec::new();
    // "who:which:term:value"; the monster itself is 1. "0:non:non:non" and "non:0" are empty places.
    for v in others.split('@').map(|t| t.splitn(4, ':').collect::<Vec<_>>()).filter(|v| v.len() == 4 && v[2] != "non") {
        let who = match v[0] {
            "0" | "1" => String::new(),
            "2" => format!("monster {} ", v[1]),
            "3" => format!("foe {} ", v[1]),
            "4" => "foes ".into(),
            "5" => "your party ".into(),
            "7" => format!("your unit {} ", v[1]),
            "8" => format!("monster {} ", v[1].replace('&', " part ")),
            _ => format!("{}:{} ", v[0], v[1]),
        };
        when.extend(term(v[2], v[3]).map(|t| who + &t));
    }
    for (name, value) in own.split('@').filter_map(|t| t.split_once(':')).filter(|t| !matches!(t.0, "non" | "")) {
        match name {
            "skill" if nth == 0 => nth = value.parse().unwrap_or(0),
            "skill" => {}
            _ => when.extend(term(name, value)),
        }
    }
    let name = if nth == 0 { ANY } else { skill(nth - 1)? };
    let action = f("z5hB3P01");
    let (does, changes) = action.split_once('@').unwrap_or((&action, ""));
    let mut does: String = match does {
        "skill" => name.into(),
        "turn_end" => "end turn".into(),
        other => other.into(),
    };
    match f("VuUTL8v6").split(':').next() {
        None | Some("" | "random" | "non" | "disp_order") => {}
        Some(who) => does += &format!(" at {}", plain(who)),
    }
    if let Some(chance) = f("ixDq7yJ8").parse::<f64>().ok().filter(|c| *c < 100.0) {
        does += &format!(" {chance}%");
    }
    // "id,value,id,value,..@id,value,.." for the first and second kind of flags and counters.
    let mut sets = String::new();
    for (second, list) in changes.split('@').enumerate() {
        let v: Vec<&str> = list.split(',').filter(|c| !c.is_empty()).collect();
        for (n, to) in v.chunks_exact(2).filter_map(|c| Some((c[0].parse::<u32>().ok()?, c[1]))) {
            let count = |c: String| if to == "0" { format!("{c}=0") } else { format!("{c}+{to}") };
            let flag = |f: &str| if to == "0" { format!("!{f}{n}") } else { format!("{f}{n}") };
            sets += " ";
            sets += &match (second, n) {
                (0, 21..=25) => format!("T{}={to}", n - 20),
                (0, 26..=30) => count(format!("C{}", n - 25)),
                (0, _) => flag("F"),
                (_, 91..) => count(format!("D{}", n - 90)),
                _ => flag("G"),
            };
        }
    }
    Some((when, does, if sets.is_empty() { sets } else { format!(" ->{sets}") }))
}

/// Call `f` with each flat object of the event battles (one line of 26 MB, so read in pieces) whose field `key` has a value
/// to `keep`.
pub fn event_rows(source: impl Read, key: &str, mut keep: impl FnMut(&str) -> bool, mut f: impl FnMut(&str)) {
    event_rows_with(source, &format!("\"{key}\""), |rest| {
        let mut parts = rest.splitn(3, |c| *c == b'"');
        keep(parts.nth(1).and_then(|v| std::str::from_utf8(v).ok()).unwrap_or(""))
    }, |row| f(row));
}

/// `event_rows` that hold a text, by what stands behind it.
fn event_rows_with(mut source: impl Read, what: &str, mut keep: impl FnMut(&[u8]) -> bool, mut f: impl FnMut(&str)) {
    let (mut b, mut piece) = (Vec::new(), vec![0; 1 << 16]);
    while let Ok(n @ 1..) = source.read(&mut piece) {
        b.extend_from_slice(&piece[..n]);
        // Whole objects only; the rest waits for the next piece.
        let Some(end) = b.iter().rposition(|&c| c == b'}') else { continue };
        let mut at = 0;
        while let Some(i) = find(&b[at..end], what.as_bytes()).map(|i| at + i) {
            at = i + find(&b[i..], b"}").unwrap_or(0);
            if keep(&b[i + what.len()..at]) {
                let start = b[..i].iter().rposition(|&c| c == b'{').unwrap_or(0);
                f(&String::from_utf8_lossy(&b[start..=at]));
            }
        }
        b.drain(..=end);
    }
}

/// (id, name) of the monsters in the event battles; the name tables lack some of them.
pub fn event_names(db: &Db) -> Vec<(String, String)> {
    let mut v = Vec::new();
    event_rows(rules(&db.root, "event_encounters.json"), "fh31sk7B", |_| true, |row| v.extend(field(row, "xqartN26").zip(field(row, "G4L0YIB2"))));
    v
}

/// Missions in the event battles whose rows drop goods.
fn event_drops(source: impl Read, goods: &str) -> HashSet<String> {
    let mut missions = HashSet::new();
    event_rows_with(source, goods, |_| true, |row| {
        if DROPS.iter().any(|k| field(row, k).is_some_and(|f| holds(&f, goods))) {
            missions.extend(field(row, "qo3PECw6"));
        }
    });
    missions
}

/// (battle group, mission) for the fights that the map or a scene of a mission starts.
pub fn bindings(mut source: impl Read) -> Vec<(String, String)> {
    let mut json = String::new();
    let _ = source.read_to_string(&mut json);
    // {"missions": {mission: [group, ..]}, "scenario_links": {mission: [{"group": group}, ..]}, ..}
    let (mut depth, mut section, mut mission, mut last) = (0, "", "", "");
    let mut v = Vec::new();
    for (i, part) in json.split('"').enumerate() {
        if i % 2 == 0 {
            depth += part.matches(['{', '[']).count() as i32 - part.matches(['}', ']']).count() as i32;
            continue;
        }
        match depth {
            1 => section = part,
            2 => mission = part,
            _ if section == "missions" || (section.ends_with("scenario_links") && last == "group") => v.push((part.into(), mission.into())),
            _ => {}
        }
        last = part;
    }
    v
}

/// "45,000".
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    digits.char_indices().map(|(i, c)| if i > 0 && (digits.len() - i).is_multiple_of(3) { format!(",{c}") } else { c.into() }).collect()
}

/// The enemies of the fight that a script of a map begins, with their HP: "Cerberus 45,000 HP, Bomb 900 HP".
pub fn fight(db: &Db, scenario: &str) -> Option<String> {
    let mut json = String::new();
    rules(&db.root, "content/field_group_bindings.json").read_to_string(&mut json).ok()?;
    // {"scenario_links": {mission: [{"scenario": "1110804", "group": "111080430"}, ..]}, ..}
    let group = field(json.split_once(&format!("\"scenario\": \"{scenario}\""))?.1.split('}').next()?, "group")?;
    let mut ids: Vec<String> = Vec::new();
    rows(db, "F_BATTLE_GROUP_MST", |l| first(l) == group, |get| ids.push(get("xqartN26")));
    let mut hp: HashMap<String, u64> = HashMap::new();
    rows(db, "F_MONSTER_PARTS_MST", |l| ids.iter().any(|i| i == first(l)), |get| {
        let part = get("fh31sk7B").parse().unwrap_or(0);
        hp.entry(get("xqartN26")).and_modify(|hp| *hp = part.max(*hp)).or_insert(part);
    });
    let one = |id: &String| Some(format!("{} {} HP", clean(&db.text("MONSTER_NAME", "MST_MONSTER_NAME_", id)), thousands(*hp.get(id)?)));
    let all: Vec<String> = ids.iter().filter_map(one).collect();
    (!all.is_empty()).then(|| all.join(", "))
}

/// Missions with one of these monsters; those of rebuilt events are only in the event battles.
fn missions(db: &Db, monsters: HashSet<String>) -> HashSet<String> {
    // Battle group, lottery, mission: each table gives the ids to find in the next.
    let next = |table, ids: &HashSet<String>, from, to| {
        let mut next = Vec::new();
        if !ids.is_empty() {
            rows_with(db, table, from, |id| ids.contains(id), |get| next.push((get(from), get(to))));
        }
        next
    };
    let mut groups: HashSet<String> = next("F_BATTLE_GROUP_MST", &monsters, "xqartN26", "2fY1IomW").into_iter().map(|n| n.1).collect();
    let lots = next("F_BATTLE_LOTTERY_MST", &groups, "2fY1IomW", "c2gnh6Jd");
    let met = next("F_MISSION_PHASE_MST", &lots.iter().map(|l| l.1.clone()).collect(), "6uIYE15X", "qo3PECw6");
    let mut bound = bindings(rules(&db.root, "content/field_group_bindings.json"));
    bound.retain(|b| groups.contains(&b.0));
    let drawn: HashSet<&String> = met.iter().map(|m| &m.0).collect();
    for group in lots.iter().filter(|l| drawn.contains(&l.1)).map(|l| &l.0).chain(bound.iter().map(|b| &b.0)) {
        groups.remove(group);
    }
    // The id of any other group is most often the mission's and two digits.
    let guess = groups.into_iter().filter_map(|g| g.get(..g.len().saturating_sub(2)).filter(|m| m.parse().is_ok_and(story)).map(String::from));
    met.iter().chain(&bound).map(|m| m.1.clone()).chain(guess).collect()
}

/// Whether a mission belongs to the story (those of events have other numbers).
fn story(mission: u64) -> bool {
    matches!(mission, 1_000_000..2_000_000 | 11_100_000..20_000_000 | 21_010_000..21_020_000)
}

pub fn title(db: &Db, mission: &str) -> String {
    db.text("MISSION", "MST_MISSION_NAME_", mission)
}

/// Names of missions, the story first; the first 20 unless `all`.
fn quests(db: &Db, ids: HashSet<String>, all: bool) -> Vec<String> {
    let mut missions: Vec<u64> = ids.iter().filter_map(|i| i.parse().ok()).collect();
    missions.sort_by_key(|&m| (!story(m), m));
    let mut names: Vec<String> = Vec::new();
    for m in missions {
        let n = title(db, &m.to_string());
        if !n.is_empty() && !names.contains(&n) {
            names.push(n);
        }
    }
    shorten(&mut names, all);
    names
}

/// The line that tells in which missions a monster is.
fn fought(db: &Db, ids: HashSet<String>, all: bool) -> Option<String> {
    Some(quests(db, ids, all)).filter(|q| !q.is_empty()).map(|q| format!("fought in {}", q.join(", ")))
}

/// Quests whose monsters drop "kind:id:" goods.
pub fn drops(db: &Db, goods: &str, all: bool) -> Vec<String> {
    let has = |l: &[u8]| find(l, goods.as_bytes()).is_some();
    let mut monsters: HashSet<String> = HashSet::new();
    rows(db, "F_MONSTER_PARTS_MST", has, |get| {
        if DROPS.iter().any(|k| holds(&get(k), goods)) {
            monsters.insert(get("xqartN26"));
        }
    });
    let mut ids = missions(db, monsters);
    ids.extend(event_drops(rules(&db.root, "event_encounters.json"), goods));
    quests(db, ids, all)
}

/// Where one fights the esper of this name to own it: in the story, if it is there at all.
pub fn esper(db: &Db, name: &str) -> Option<String> {
    let names = db.texts("MONSTER_NAME", "MST_MONSTER_NAME_");
    let ids = names.rows("v", name).into_iter().filter(|l| field(l, "v").as_deref() == Some(name)).filter_map(|l| names.id(l.as_bytes()).map(|i| i.to_string()));
    let mut met = missions(db, ids.collect());
    let told = |m: &String| m.parse().is_ok_and(story) && !title(db, m).is_empty();
    if met.iter().any(told) {
        met.retain(told);
    }
    fought(db, met, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::tests::{game, Game};

    /// A game with three rows of one monster, and one battle that leads to a mission.
    fn battles(test: &str) -> Game {
        let g = game(test);
        let write = |table: &str, fields: &str, rows: &str| {
            let fields = fields.split(' ').map(|f| format!("\"{f}\"")).collect::<Vec<_>>().join(",");
            g.write(&format!("rules/content/battle/{table}.tsv"), &format!("{{\"fields\":[{fields}]}}\n{}", rows.replace(' ', "\t")));
        };
        write("F_MONSTER_PARTS_MST", "xqartN26 7wV3QZ80 fh31sk7B PC97pWQj 9NBV1XCS Pn5w9dfh 84FJM3PD T8xMDAZ4 hn42BL3Q D9Nb7jgd f67khsQZ Q1qLbx93 9BetM2Ds MZn8LC6H Vf5DGw07 3frn4ILX IRf10dwx",
            "8 20 900 30 4 5 6 7 50,-50,0,0,0,0,0,0,95 100,0,0,0,0,0,0,0 0 25 20:202000100:1:30 - - 20:20200010:1:10 -\n\
             8 9 100 3 4 5 6 7 0,0,0,0,0,0,0,0 0,0,0,0,0,0,0,0 0 0 20:202000100:1:30 - - - -\n\
             8 9 100 3 4 5 6 7 0,0,0,0,0,0,0,0 0,0,0,0,0,0,0,0 0 0 - - - - -\n\
             9 1 1 1 1 1 1 1 0,0,0,0,0,0,0,0 0,0,0,0,0,0,0,0 0 0 20:20200010:1:30 - - - -\n");
        write("F_BATTLE_GROUP_MST", "2fY1IomW xqartN26", "70 8\n71 9\n111250512 10\n9001 11\n9002 11\n111250612 10\n");
        write("F_BATTLE_LOTTERY_MST", "c2gnh6Jd 2fY1IomW", "60 70\r\n61 71\r\n62 111250612\r\n111250512 111250512\r\n");
        write("F_MISSION_PHASE_MST", "qo3PECw6 6uIYE15X", "50 60\n51 61\n40302 62\n");
        g.write("data/static/text_decoded/F_TEXT_MISSION.ndjson", "{\"key\":\"MST_MISSION_NAME_50\",\"v\":[\"Entrance\"]}\n{\"key\":\"MST_MISSION_NAME_51\",\"v\":[\"Exit\"]}\n{\"key\":\"MST_MISSION_NAME_1112505\",\"v\":[\"Sealed Zone\"]}\n{\"key\":\"MST_MISSION_NAME_40302\",\"v\":[\"Carnival\"]}\n{\"key\":\"MST_MISSION_NAME_1112601\",\"v\":[\"Demon's Den\"]}\n{\"key\":\"MST_MISSION_NAME_1112602\",\"v\":[\"Trial\"]}\n{\"key\":\"MST_MISSION_NAME_1112506\",\"v\":[\"Elsewhere\"]}\n");
        g.write("data/static/text_decoded/F_TEXT_MONSTER_NAME.ndjson", "{\"key\":\"MST_MONSTER_NAME_10\",\"v\":[\"Golem\"]}\n{\"key\":\"MST_MONSTER_NAME_9\",\"v\":[\"Gold Golem\"]}\n");
        g
    }

    #[test]
    fn monster_versions_weakest_first_with_their_loot() {
        let g = battles("monster");
        assert_eq!(stats(&Db::new(g.to_string()), &["8".into()], false).0, [
            "L9 hp100 mp3 atk4 def5 mag6 spr7",
            "L20 hp900 mp30 atk4 def5 mag6 spr7 res fire+50% ice-50% non-elemental+95% res poison+100% mag res 25%",
            "drops: Life Orb",
            "steal: Decoy",
            "fought in Entrance",
        ]);
    }

    #[test]
    fn an_event_monster_has_its_stats_in_the_battles() {
        let g = battles("event-monster");
        g.write("rules/event_encounters.json", r#"{"missions":{"1":{"parts":[{"xqartN26":"7","6Yc4RkdM":"1","fh31sk7B":"500","PC97pWQj":"9","9NBV1XCS":"1","Pn5w9dfh":"2","84FJM3PD":"3","T8xMDAZ4":"4","hn42BL3Q":"0,0,0,0,0,0,0,0","D9Nb7jgd":"0,0,0,0,0,0,0,0","7wV3QZ80":"30","f67khsQZ":"0","Q1qLbx93":"0","A5x02C6a":"70","3frn4ILX":"20:20200010:1:100"}],"group":[{"qo3PECw6":"50","xqartN26":"7","9BetM2Ds":"20:202000100:1:30"}]}}}"#);
        let (lines, minds) = stats(&Db::new(g.to_string()), &["7".into()], false);
        assert_eq!(lines, ["L30 hp500 mp9 atk1 def2 mag3 spr4", "drops: Life Orb", "steal: Decoy", "fought in Entrance"]);
        assert_eq!(minds.iter().map(|m| m.set.as_str()).collect::<Vec<_>>(), ["70"]);
        assert_eq!(minds[0].of, [("500".into(), "7 part 1".into())]);
    }

    #[test]
    fn a_boss_tells_what_it_does_and_when() {
        let g = battles("habits");
        let head = "#{\"fields\":[\"6E5u1xrs\",\"G4L0YIB2\",\"a4hXTIm0\",\"oPD4yL58\",\"Isb1GDe2\",\"2kq0BpnD\",\"Ha9G5sCS\"]}\n";
        g.write("rules/content/battle/F_MONSTER_SKILL_MST.tsv", &format!("{head}1\t王座\t1\t2\t4\t6\t0,0,0,0,100,0,0,0,1\n2\tBe done!\t3\t0\t4\t101\t100,1,1\n3\tUnused\t3\t0\t4\t101\t50,1,1\n4\tGlow\t3\t0\t4\t136\t6,1,0,100,3\n5\tChoice\t1\t1\t4\t100\t1,1&6,1,1\n6\tSpores\t1\t1\t4\t6\t0,0,0,0,0,0,0,100\n7\tCome!\t3\t0\t4\t87\t1,2,none,100,0\n9\tBe done!\t3\t0\t4\t101\t50,1,1\n"));
        g.write("rules/content/battle_skill_translations.json", r#"{"names": {"玉座": "Throne", "王座": "No place!"}}"#);
        g.write("data/static/text_decoded/F_TEXT_MONSTER_SKILL_NAME.ndjson", "{\"key\":\"MST_MONSTER_SKILL_NAME_6\",\"v\":[\"Spores\"]}\n");
        g.write("rules/content/battle/F_MONSTER_SKILL_SET_MST.tsv", "#{\"fields\":[\"A5x02C6a\",\"7qxLC5hP\"]}\n70\t1,2,4,5,7,,9,\n");
        let rule = |n, terms, act, who, chance| format!("{{\"8a6gAwN9\":\"5\",\"w7VR6ypY\":\"{n}\",\"B2FW5Qjq\":\"0:non:non:non@{terms}@non:0@\",\"VuUTL8v6\":\"{who}:0\",\"z5hB3P01\":\"{act}\",\"ixDq7yJ8\":\"{chance}\"}}\n");
        g.write("data/static/mst_decoded/F_AI_MST.ndjson", &[
            rule("10", "1:0:hp_pr_under:30@8:77&2:alive:0@5:0:before_turn_lb:1@7:2:abnormal_state:8@1:0:before_turn_guard:0@#magic_fire:0@skill:2", "skill@27,1,-1,-1,@-1,", "random", "100.00"),
            rule("1", "#flg_on:11@flg2_off:31@flg_cntup_over:2,8", "turn_end@27,0,11,0,-1,@31,1,30,0,91,1,-1,", "random", "100.00"),
            rule("2", "#hp_pr_under:50@limited_act:1@skill:2", "skill@11,1,26,1,-1,@-1,", "random", "100.00"),
            rule("5", "3:2:physics_thunder:0@#hp_pr_under:80@hp_pr_over:60@skill:2", "skill@-1,@-1,", "mind_max", "100.00"),
            rule("6", "#hp_pr_under:20", "turn_end@-1,@-1,", "random", "100.00"),
            rule("7", "4:0:hp_pr_under:90@#skill:2", "skill@-1,@-1,", "random", "100.00"),
            rule("8", "#skill:6", "skill@-1,@-1,", "random", "100.00"),
            rule("9", "#skill:7", "skill@-1,@-1,", "random", "100.00"),
            rule("4", "#:@skill:0", "skill@-1,@-1,", "random", "30.00"),
            rule("3", "#actbetween:3@flg_timer_act:1,2@skill:1", "skill@-1,-1,@-1,", "atk_max", "60.00"),
        ].concat());
        let mind = || Mind { ai: "5".into(), set: "70".into(), of: vec![("9".into(), "1".into())] };
        let of = |minds: &[Mind], all| habits(&Db::new(g.to_string()), minds, all);
        let (skills, falls) = of(&[mind()], false);
        assert_eq!(skills, [
            "No place!: enemies: inflict paralysis+100%",
            "Be done!: self: dmg taken-100% 1t*",
            "Glow: self: mod+x1 3t for Spores",
            "Choice: 1 enemy: unlock 1t 1x: No place!, Spores",
            "Come!: self: calls allies",
            "Be done! (2): self: dmg taken-50% 1t*",
            "Spores: 1 enemy: inflict petrify+100%",
        ]);
        assert_eq!(falls, ["ai: hp<50% once: Be done!; hp<30% monster 77 part 2 dead your party before_turn_lb your unit 2 petrify !before_turn_guard magic_fire: Be done!", "/ai = all rules of its AI"]);
        let rules = [
            "ai 1: F11 !G31 C2>=8: end turn -> C2=0 !F11 G31 !G30 D1+1",
            "ai 2: hp<50% once: Be done! -> F11 C1+1",
            "ai 3: every 3t T1=2: No place! at atk_max 60%",
            "ai 4: else: random skill 30%",
            "ai 5: foe 2 phys_lightning hp<80% hp>60%: Be done! at spr_max",
            "ai 6: hp<20%: end turn",
            "ai 7: foes hp<90%: Be done!",
            "ai 9: else: Be done! (2)",
            "ai 10: hp<30% monster 77 part 2 dead your party before_turn_lb your unit 2 petrify !before_turn_guard magic_fire: Be done! -> C2+1",
        ];
        assert_eq!(of(&[mind()], true).1, rules);
        // Other versions with the same rules, and one with other skills.
        let more = [mind(), Mind { of: vec![("8".into(), "2".into()), ("8".into(), "4".into())], ..mind() }, Mind { set: "71".into(), of: vec![("9".into(), "3".into())], ..mind() }];
        assert_eq!(of(&more, true).1[..11], [&["ai of hp9 monster 1/hp8"], &rules[..], &["ai of hp9 monster 3"]].concat());
        assert_eq!(of(&more, false).1.last().unwrap(), "/ai = all rules of its AI, /hp9 = only that version");
        g.write("data/static/mst_decoded/F_MONSTER_SKILL_SET_MST.ndjson", "{\"A5x02C6a\":\"70\",\"7qxLC5hP\":\"3\"}\n{\"A5x02C6a\":\"72\",\"7qxLC5hP\":\"6\"}\n");
        assert_eq!(of(&[Mind { set: "72".into(), ..mind() }], false).0, ["Spores: 1 enemy: inflict petrify+100%"]);
        assert_eq!(of(&[mind()], false).0, skills, "the server's table first");
        g.write("rules/event_encounters.json", r#"{"m":[{"6E5u1xrs":"8","G4L0YIB2":"Drill","a4hXTIm0":"3","oPD4yL58":"0","Isb1GDe2":"4","2kq0BpnD":"101","Ha9G5sCS":"100,1,1"}]}"#);
        g.write("data/static/mst_decoded/F_MONSTER_SKILL_SET_MST.ndjson", "{\"A5x02C6a\":\"73\",\"7qxLC5hP\":\"6,8\"}\n");
        assert_eq!(of(&[Mind { set: "73".into(), ..mind() }], false), (
            vec!["Spores: 1 enemy: inflict petrify+100%".into(), "Drill: self: dmg taken-100% 1t*".into()],
            vec!["ai: hp<50% once: Drill; hp<30% monster 77 part 2 dead your party before_turn_lb your unit 2 petrify !before_turn_guard magic_fire: Drill".into(), "/ai = all rules of its AI".into()],
        ), "a skill of a rebuilt event");
        assert_eq!(of(&[], false), (vec![], vec![]));
    }

    #[test]
    fn drops_lead_to_missions() {
        let g = battles("drops");
        let of = |goods: &str| drops(&Db::new(g.to_string()), goods, false);
        assert_eq!(of("20:202000100:"), ["Entrance"]);
        assert_eq!(of("20:20200010:"), ["Exit"], "a stolen thing is no drop");
        assert!(of("20:1:").is_empty());
    }

    #[test]
    fn an_esper_is_fought_where_the_story_starts_the_fight() {
        let g = battles("esper");
        let db = Db::new(g.to_string());
        assert_eq!(esper(&db, "Golem").as_deref(), Some("fought in Sealed Zone"));
        assert_eq!(esper(&db, "Gold Golem").as_deref(), Some("fought in Exit"), "no story quest");
        assert_eq!(stats(&db, &["10".into()], false).0, ["fought in Sealed Zone, Carnival"], "the story first, and no quest from the id of a group that a phase draws");
    }

    #[test]
    fn fights_of_a_map_or_a_scene_are_bound_to_their_mission() {
        let g = battles("bindings");
        g.write("rules/content/field_group_bindings.json", r#"{"note": "Existing groups", "scenario_links": {"1112601": [{"scenario": "9002", "group": "9001"}]}, "missions": {"1112602": ["1", "9002"]}, "encounter_fields": {"1112505": ["9001"]}}"#);
        g.write("data/static/text_decoded/F_TEXT_MONSTER_NAME.ndjson", "{\"key\":\"MST_MONSTER_NAME_11\",\"v\":[\"Shiva\"]}\n");
        assert_eq!(esper(&Db::new(g.to_string()), "Shiva").as_deref(), Some("fought in Demon's Den, Trial"));
    }

    #[test]
    fn the_enemies_of_a_scripted_fight_have_their_most_hp() {
        let g = battles("fight");
        g.write("rules/content/field_group_bindings.json", r#"{"scenario_links": {"1112601": [{"scenario": "9002", "group": "71"}, {"scenario": "9003", "group": "72"}]}}"#);
        g.write("rules/content/battle/F_BATTLE_GROUP_MST.tsv", "{\"fields\":[\"2fY1IomW\",\"xqartN26\"]}\n71\t9\n72\t8\n72\t9\n");
        g.write("data/static/text_decoded/F_TEXT_MONSTER_NAME.ndjson", "{\"key\":\"MST_MONSTER_NAME_8\",\"v\":[\"Shiva\"]}\n{\"key\":\"MST_MONSTER_NAME_9\",\"v\":[\"Gold Golem\"]}\n");
        let of = |id| fight(&Db::new(g.to_string()), id);
        assert_eq!(of("9002").as_deref(), Some("Gold Golem 1 HP"));
        assert_eq!(of("9003").as_deref(), Some("Shiva 900 HP, Gold Golem 1 HP"));
        assert_eq!(of("9001"), None);
        assert_eq!([7, 900, 45_000, 1_234_567].map(thousands), ["7", "900", "45,000", "1,234,567"]);
    }

    #[test]
    fn event_rows_split_between_reads() {
        /// Gives 7 bytes per read.
        struct Slow(&'static [u8]);
        impl std::io::Read for Slow {
            fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
                let n = self.0.len().min(7);
                b[..n].copy_from_slice(&self.0[..n]);
                self.0 = &self.0[n..];
                Ok(n)
            }
        }
        let json = br#"{"a":[{"qo3PECw6":"11","9BetM2Ds":"20:5:1:30,20:7:2:9"},{"qo3PECw6":"12","9BetM2Ds":"20:77:1:30"},{"qo3PECw6":"13","3frn4ILX":"20:7:1:1"}]}"#;
        assert_eq!(event_drops(Slow(json), "20:7:"), ["11".to_string()].into());
    }
}
