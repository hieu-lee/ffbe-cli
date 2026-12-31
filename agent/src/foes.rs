//! `i foe` and `i foes`: one version of a monster by its id, in few lines, and the bosses in the stages of a dungeon. From the
//! battle tables of the offline server (`monster.rs`).

use crate::data::{clean, field, fit, plain, shorten, tribes, Db, BAD, ELEM};
use crate::files::rules;
use crate::fx::percents;
use crate::monster::{bindings, event_names, event_rows, first, known, rows, rows_with, rule, thousands, title, Known, ANY};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::rc::Rc;

const ONCE: &str = "1x a turn";
/// What a boss has at least.
const BOSS: u64 = 30_000;
/// Versions of one monster id that are told in full.
const VERSIONS: usize = 3;
/// Fights that a wide name lists at most.
const FIGHTS: usize = 40;
/// Rules that are told without `/ai`.
const RULES: usize = 12;
/// What lowers a stat or ends a fight, besides the ailments: MonsterPartsMst::getDebuffResists() in the order of its values.
const BREAKS: [&str; 7] = ["ATK break", "DEF break", "MAG break", "SPR break", "stop", "charm", "berserk"];
const FIELDS: [&str; 19] = [
    "xqartN26", "6Yc4RkdM", "fh31sk7B", "PC97pWQj", "9NBV1XCS", "Pn5w9dfh", "84FJM3PD", "T8xMDAZ4", "7wV3QZ80", "hn42BL3Q", "D9Nb7jgd", "f67khsQZ", "Q1qLbx93", "Rcqa1Zt7", "4Y2DGP7m",
    "a9qg8vnP", "8a6gAwN9", "A5x02C6a", "G4L0YIB2",
];

/// A monster, or a part of one, by the names of the fields.
struct Foe(HashMap<&'static str, String>);

impl Foe {
    fn get(&self, key: &str) -> &str {
        self.0.get(key).map_or("", |v| v)
    }

    /// The same but for its Japanese name.
    fn like(&self, other: &Foe) -> bool {
        FIELDS.iter().all(|k| *k == "G4L0YIB2" || self.get(k) == other.get(k))
    }

    fn id(&self) -> &str {
        self.get("xqartN26")
    }

    fn hp(&self) -> u64 {
        self.get("fh31sk7B").parse().unwrap_or(0)
    }

    /// Some have only their Japanese name.
    fn name(&self, db: &Db) -> String {
        Some(name(db, self.id())).filter(|n| !n.is_empty()).unwrap_or_else(|| self.get("G4L0YIB2").into())
    }

    /// "weak lightning-50%, resists water+100% phys+25%", without what is 0.
    fn elements(&self) -> String {
        let side = |weak: bool| {
            let only = |csv: &str| csv.split(',').map(|v| if v.starts_with('-') == weak { v } else { "0" }).collect::<Vec<_>>().join(",");
            let all = short(&percents(&only(self.get("hn42BL3Q")), &[&ELEM[..], &["non-elemental"]].concat()));
            format!("{all} {}", percents(&only(&format!("{},{}", self.get("f67khsQZ"), self.get("Q1qLbx93"))), &["phys", "mag"])).trim().to_string()
        };
        [("weak", side(true)), ("resists", side(false))].iter().filter(|(_, l)| !l.is_empty()).map(|(what, l)| format!("{what} {l}")).collect::<Vec<_>>().join(", ")
    }

    /// What can be done to it, where a list with all of a kind is short: "works: poison sleep; partly: blind+30%; immune: petrify stop".
    fn states(&self) -> String {
        let mut all: [Vec<String>; 3] = Default::default();
        for (csv, names) in [(self.get("D9Nb7jgd"), &BAD[..8]), (self.get("Rcqa1Zt7"), &BREAKS)] {
            // Of some monsters of events it is not known.
            for (value, name) in csv.split(',').filter(|v| !v.is_empty()).zip(names) {
                match value.parse().unwrap_or(0) {
                    ..=0 => all[0].push(name.to_string()),
                    n @ 1..=99 => all[1].push(format!("{name}+{n}%")),
                    100.. => all[2].push(name.to_string()),
                }
            }
        }
        // Not "all ailments" for those that work: the CLI looks for the poison among them.
        for (list, kind, name) in [(2, &BAD[..8], "all ailments"), (0, &BREAKS[..4], "all breaks"), (2, &BREAKS[..4], "all breaks")] {
            if let Some(at) = all[list].windows(kind.len()).position(|w| w == kind) {
                all[list].splice(at..at + kind.len(), [name.into()]);
            }
        }
        ["works", "partly", "immune"].iter().zip(&all).filter(|(_, l)| !l.is_empty()).map(|(what, l)| format!("{what}: {}", l.join(" "))).collect::<Vec<_>>().join("; ")
    }

    fn actions(&self) -> String {
        match self.get("4Y2DGP7m").split_once(',') {
            Some((least, most)) if least != most => format!(", {least} to {most} actions a turn"),
            Some(("1", _)) => ", 1 action a turn".into(),
            Some((n, _)) => format!(", {n} actions a turn"),
            None => String::new(),
        }
    }

    /// "L65 hp250,000 mp320 atk285 def25 mag220 spr25".
    fn stats(&self) -> String {
        let of = |k| self.get(k);
        format!("L{} hp{} mp{} atk{} def{} mag{} spr{}", of("7wV3QZ80"), thousands(self.hp()), of("PC97pWQj"), of("9NBV1XCS"), of("Pn5w9dfh"), of("84FJM3PD"), of("T8xMDAZ4"))
    }
}

/// "all elements+50%" for the eight of them with the same value. Not in `percents`, whose names others read again.
fn short(text: &str) -> String {
    let mut out = text.to_string();
    for (at, _) in text.match_indices(&format!("{}+", ELEM[0])).chain(text.match_indices(&format!("{}-", ELEM[0]))) {
        let value = text[at + ELEM[0].len()..].split(|c: char| c == ' ' || c == ';' || c == ')').next().unwrap_or("");
        out = out.replace(&ELEM.map(|e| format!("{e}{value}")).join(" "), &format!("all elements{value}"));
    }
    out
}

fn name(db: &Db, id: &str) -> String {
    clean(&db.text("MONSTER_NAME", "MST_MONSTER_NAME_", id))
}

fn foe(get: &dyn Fn(&str) -> String) -> Foe {
    Foe(FIELDS.iter().map(|k| (*k, get(k))).collect())
}

/// These monsters with their parts, as the tables have them.
fn in_tables(db: &Db, ids: &HashSet<String>) -> Vec<Foe> {
    let mut found = Vec::new();
    rows(db, "F_MONSTER_PARTS_MST", |l| ids.contains(first(l)), |get| found.push(foe(get)));
    found
}

/// The different versions of these monsters in rebuilt events.
fn in_events(db: &Db, ids: &HashSet<String>) -> Vec<Foe> {
    let mut found: Vec<Foe> = Vec::new();
    event_rows(rules(&db.root, "event_encounters.json"), "xqartN26", |id| ids.contains(id), |row| {
        // Other rows with an id tell in which fights it is.
        if row.contains("\"fh31sk7B\"") {
            let one = foe(&|k| field(row, k).unwrap_or_default());
            if !found.iter().any(|f| f.like(&one)) {
                found.push(one);
            }
        }
    });
    found
}

/// Monsters by their ids: each with its parts.
type Book = Rc<HashMap<String, Vec<Foe>>>;

fn book(foes: Vec<Foe>) -> Book {
    let mut book: HashMap<String, Vec<Foe>> = HashMap::new();
    foes.into_iter().for_each(|f| book.entry(f.id().into()).or_default().push(f));
    book.into()
}

/// The fights that rebuilt events have for these stages: stage, monsters, and what those are there.
fn rebuilt(db: &Db, is: impl Fn(&str) -> bool) -> Vec<(u64, Vec<String>, Book)> {
    let mut json = Vec::new();
    let _ = rules(&db.root, "event_encounters.json").read_to_end(&mut json);
    let json = String::from_utf8_lossy(&json);
    let mut fights = Vec::new();
    // {"missions": {ID: {"source": .., "bundle": {TABLE: [ROW, ..], ..}}, ..}}
    for bundle in json.split("\"bundle\"").skip(1) {
        let Some(mission) = field(bundle, "qo3PECw6").filter(|m| is(m)).and_then(|m| m.parse().ok()) else { continue };
        let (mut groups, mut foes): (BTreeMap<String, Vec<String>>, Vec<Foe>) = Default::default();
        for row in bundle.split('}').filter_map(|r| Some(&r[r.rfind('{')?..])) {
            if row.contains("\"fh31sk7B\"") {
                foes.push(foe(&|k| field(row, k).unwrap_or_default()));
            } else if let (Some(group), Some(id), None) = (field(row, "2fY1IomW"), field(row, "xqartN26"), field(row, "qo3PECw6")) {
                groups.entry(group).or_default().push(id);
            }
        }
        let foes = book(foes);
        fights.extend(groups.into_values().map(|ids| (mission, ids, foes.clone())));
    }
    fights
}

/// The rules of an AI in few lines: rules with the same condition together, each skill with its effects where it comes first.
fn habits(db: &Db, ai: &str, Known { sets, skills, .. }: &Known) -> Vec<String> {
    let set = &sets[0];
    let mut own = db.mst("AI", "8a6gAwN9").all(ai);
    own.sort_by_key(|r| field(r, "w7VR6ypY").and_then(|n| n.parse::<u32>().ok()));
    // A skill stands as "\u{1}ID\u{1}" until its turn comes.
    let marks: Vec<String> = set.iter().map(|id| format!("\u{1}{id}\u{1}")).collect();
    let mut rules: Vec<(Vec<String>, String, Vec<String>)> = Vec::new();
    for r in &own {
        if let Some((when, does, changes)) = rule(r, |n| marks.get(n).filter(|m| m.len() > 2).map(String::as_str)) {
            rules.push((when, does, changes.trim_start_matches(" ->").split_whitespace().map(String::from).collect()));
        }
    }
    // A mark of one rule alone: F11 to F20 last until the turn ends (BattleUnit::initTurn).
    let marks_of = |r: &(Vec<String>, String, Vec<String>)| r.0.iter().chain(&r.2).map(|w| w.trim_start_matches('!').to_string()).collect::<HashSet<_>>();
    let all: Vec<HashSet<String>> = rules.iter().map(marks_of).collect();
    for (i, (when, _, changes)) in rules.iter_mut().enumerate() {
        let of_turn = |c: &str| c.strip_prefix('F').and_then(|n| n.parse().ok()).is_some_and(|n: u8| (11..=20).contains(&n));
        let own = |c: &&String| of_turn(c) && when.contains(&format!("!{c}")) && !all.iter().enumerate().any(|(j, a)| j != i && a.contains(*c));
        if let Some(own) = changes.iter().find(own).cloned() {
            changes.retain(|c| *c != own);
            when.iter_mut().filter(|w| **w == format!("!{own}")).for_each(|w| *w = ONCE.into());
        }
    }
    let mut lines: Vec<(Vec<String>, Vec<String>)> = Vec::new();
    for (when, does, changes) in rules {
        let does = if changes.is_empty() { does } else { format!("{does} -> {}", changes.join(" ")) };
        match lines.last_mut().filter(|l| l.0 == when) {
            Some(same) => same.1.push(does),
            None => lines.push((when, vec![does])),
        }
    }
    let (mut told, mut any) = (HashSet::new(), set.iter().zip(&marks).filter(|m| skills.contains_key(m.0)).map(|m| m.1.as_str()).collect::<Vec<_>>().join(", "));
    lines.iter().map(|(when, does)| {
        // A limit is of each rule, not of all in the line.
        let limit = |w: &str| does.len() > 1 && (["once", ONCE].contains(&w) || w.ends_with("x at most"));
        let when = if when.is_empty() { "else".into() } else { when.iter().map(|w| if limit(w) { format!("each {w}") } else { w.clone() }).collect::<Vec<_>>().join(" ") };
        let mut does = counted(does).join(", ");
        if does.contains(ANY) {
            // It says once which ones these are.
            does = does.replacen(ANY, &format!("{ANY} (one of {})", std::mem::take(&mut any)), 1).replace(" (one of )", "");
        }
        short(&format!("{when}: {}", with_skills(&does, skills, &mut told)))
    }).collect()
}

/// The names of the skills in place of their marks: with the effects the first time, also of those that they cast.
fn with_skills(text: &str, skills: &HashMap<String, (String, String)>, told: &mut HashSet<String>) -> String {
    let mut out = String::new();
    for (i, part) in text.split('\u{1}').enumerate() {
        if i % 2 == 0 {
            out += part;
            continue;
        }
        let Some((name, effects)) = skills.get(part) else { out.push('?'); continue };
        out += name;
        if !effects.is_empty() && told.insert(part.into()) {
            // Ids of skills that it casts: "#77#".
            let inner = effects.split('#').enumerate().map(|(i, p)| if i % 2 == 1 && skills.contains_key(p) { format!("\u{1}{p}\u{1}") } else { p.into() }).collect::<String>();
            out += &format!(" ({})", with_skills(&inner, skills, told));
        }
    }
    out
}

/// `i foe ID|NAME[,..] [/ai]`: a version of a monster by its id. Of a name with several versions one line each, the 20 strongest or
/// with `/ai` all.
pub fn one(db: &Db, q: &str) -> String {
    let (q, whole) = q.strip_suffix("/ai").map_or((q, false), |q| (q, true));
    let mut out = String::new();
    for q in q.split(',').map(str::trim).filter(|q| !q.is_empty()) {
        let by_id = q.bytes().all(|c| c.is_ascii_digit());
        let ids: HashSet<String> = if by_id { HashSet::from([q.into()]) } else { named(db, q) };
        let mut found = in_tables(db, &ids);
        for f in in_events(db, &ids) {
            if !found.iter().any(|have| have.like(&f)) {
                found.push(f);
            }
        }
        if found.is_empty() {
            out += &format!("!no monster '{q}'\n");
        } else if found.iter().any(|f| f.id() != found[0].id()) {
            found.sort_by_key(|f| (std::cmp::Reverse(f.hp()), f.id().to_string()));
            let mut lines: Vec<String> = found.iter().map(|f| format!("{} {}{} {}", f.id(), f.name(db), part(f), brief(f))).collect();
            lines.dedup();
            shorten(&mut lines, whole);
            out += &format!("{}\n", lines.join("\n"));
        } else {
            // Of one part: a version of the tables, then those of rebuilt events.
            let nth = |i: usize| found[..i].iter().filter(|f| f.get("6Yc4RkdM") == found[i].get("6Yc4RkdM")).count();
            for (i, f) in found.iter().enumerate().filter(|(i, _)| nth(*i) < VERSIONS) {
                out += if nth(i) > 0 { "or in another event: " } else { "" };
                out += &whole_of(db, f, whole);
            }
            let more = (0..found.len()).filter(|i| nth(*i) >= VERSIONS).count();
            if more > 0 {
                out += &format!("+{more} versions in other events: monster {}\n", found[0].name(db));
            }
        }
    }
    if out.is_empty() { "!foe: an id or a name is missing, as in foe 307006002,305013001\n".into() } else { out }
}

/// " part 2", as only some have more than one.
fn part(f: &Foe) -> String {
    Some(f.get("6Yc4RkdM")).filter(|p| !matches!(*p, "" | "1")).map_or(String::new(), |p| format!(" part {p}"))
}

/// All monsters of this name, or, without one, those whose names begin so, else hold it. Some of rebuilt events have their names
/// only there.
fn named(db: &Db, name: &str) -> HashSet<String> {
    let table = db.texts("MONSTER_NAME", "MST_MONSTER_NAME_");
    let (want, mut all) = (plain(name), BTreeMap::<u8, HashSet<String>>::new());
    table.each(|l| {
        if let Some((level, id)) = field(l, "v").and_then(|v| fit(&plain(&clean(&v)), &want)).zip(table.id(l.as_bytes())) {
            all.entry(level).or_default().insert(id.to_string());
        }
    });
    if !all.contains_key(&0) {
        for (id, name) in event_names(db) {
            if let Some(level) = fit(&plain(&name), &want) {
                all.entry(level).or_default().insert(id);
            }
        }
    }
    all.into_values().next().unwrap_or_default()
}

/// "hp220,000 def30 spr30 weak ice-50%".
fn brief(f: &Foe) -> String {
    let elements = f.elements();
    format!("hp{} def{} spr{}{}{elements}", thousands(f.hp()), f.get("Pn5w9dfh"), f.get("T8xMDAZ4"), if elements.is_empty() { "" } else { " " })
}

fn whole_of(db: &Db, f: &Foe, whole: bool) -> String {
    let mut lines = vec![format!("{} {}{}: {} {}{}", f.id(), f.name(db), part(f), tribes(f.get("a9qg8vnP")), f.stats(), f.actions())];
    lines.extend([f.elements(), f.states()].into_iter().filter(|l| !l.is_empty()));
    let mut ai = habits(db, f.get("8a6gAwN9"), &known(db, &[f.get("A5x02C6a")]));
    let more = if whole { 0 } else { ai.len().saturating_sub(RULES) };
    ai.truncate(ai.len() - more);
    lines.extend(ai.iter().enumerate().map(|(i, l)| format!("{} {l}", i + 1)));
    lines.extend((more > 0).then(|| format!("+{more} rules: foe {} /ai", f.id())));
    lines.join("\n") + "\n"
}

/// The stage with this id, else those of the dungeon with it, else those whose ids begin so. Of a name the stages and dungeons that
/// fit it best: by the whole name, else its start, else a part.
fn stages_of(db: &Db, what: &str) -> Vec<u64> {
    let stages = db.texts("MISSION", "MST_MISSION_NAME_");
    let of_dungeon = |id: &str| -> Vec<u64> {
        db.mst("MISSION", "qo3PECw6").rows("U9iHsau3", id).iter().filter(|r| field(r, "U9iHsau3").as_deref() == Some(id)).filter_map(|r| field(r, "qo3PECw6")?.parse().ok()).collect()
    };
    if what.bytes().all(|c| c.is_ascii_digit()) {
        let mut found: Vec<u64> = Vec::new();
        stages.each(|l| found.extend(stages.id(l.as_bytes()).filter(|id| id.to_string().starts_with(what))));
        if let Some(one) = found.iter().find(|id| id.to_string() == what) {
            return vec![*one];
        }
        let own = of_dungeon(what);
        return if own.is_empty() { found } else { own };
    }
    let (want, dungeons) = (plain(what), db.texts("DUNGEON_NAME", "MST_DUNGEONS_NAME_"));
    // By how well they fit: (whether it is a dungeon, id).
    let mut all: BTreeMap<u8, Vec<(bool, u64)>> = BTreeMap::new();
    for (table, dungeon) in [(stages, false), (dungeons, true)] {
        table.each(|l| {
            if let Some((level, id)) = field(l, "v").and_then(|v| fit(&plain(&clean(&v)), &want)).zip(table.id(l.as_bytes())) {
                all.entry(level).or_default().push((dungeon, id));
            }
        });
    }
    all.into_values().next().unwrap_or_default().into_iter().flat_map(|(dungeon, id)| if dungeon { of_dungeon(&id.to_string()) } else { vec![id] }).collect()
}

/// `i foes STAGE|DUNGEON[,..] [min=HP]`: the fights of these stages, with the monsters that have so much HP.
pub fn stages(db: &Db, q: &str) -> String {
    let (mut least, mut words) = (BOSS, Vec::new());
    for w in q.split_whitespace() {
        match w.strip_prefix("min=").map(|n| n.replace(',', "").parse()) {
            Some(Ok(n)) => least = n,
            Some(Err(_)) => return format!("!foes: '{w}' is no HP, as in min=5000\n"),
            None => words.push(w),
        }
    }
    let words = words.join(" ");
    let wanted: Vec<&str> = words.split(',').map(str::trim).filter(|w| !w.is_empty()).collect();
    if wanted.is_empty() {
        return "!foes: the id or name of a stage or dungeon is missing, as in foes 1320805\n".into();
    }
    let mut missions: BTreeSet<u64> = BTreeSet::new();
    let mut out = String::new();
    for w in &wanted {
        let found = stages_of(db, w);
        if found.is_empty() {
            out += &format!("!no stage '{w}'\n");
        }
        missions.extend(found);
    }
    if missions.is_empty() {
        return out;
    }
    let is = |mission: &str| mission.parse().is_ok_and(|m| missions.contains(&m));
    // The fights that a stage draws, and those that its map or a scene starts.
    let mut drawn: BTreeSet<(u64, String)> = BTreeSet::new();
    let mut add = |mission: &str, group: &str| drawn.extend(mission.parse().ok().map(|m| (m, group.to_string())));
    let mut lots: HashMap<String, Vec<String>> = HashMap::new();
    rows(db, "F_MISSION_PHASE_MST", |l| is(first(l)), |get| lots.entry(get("6uIYE15X")).or_default().push(get("qo3PECw6")));
    rows(db, "F_BATTLE_LOTTERY_MST", |l| lots.contains_key(first(l)), |get| lots[&get("c2gnh6Jd")].iter().for_each(|m| add(m, &get("2fY1IomW"))));
    let bound = bindings(rules(&db.root, "content/field_group_bindings.json"));
    bound.iter().filter(|b| is(&b.1)).for_each(|b| add(&b.1, &b.0));
    // Any other group whose id is that of the stage and two digits, unless another stage has it.
    let stage = |group: &str| group.get(..group.len().saturating_sub(2)).filter(|m| is(m)).and_then(|m| m.parse().ok());
    let mut groups: HashMap<String, Vec<String>> = HashMap::new();
    let ours: HashSet<String> = drawn.iter().map(|f| f.1.clone()).collect();
    rows(db, "F_BATTLE_GROUP_MST", |l| ours.contains(first(l)) || stage(first(l)).is_some(), |get| groups.entry(get("2fY1IomW")).or_default().push(get("xqartN26")));
    let taken = drawn_by_others(db, groups.keys().filter(|g| !ours.contains(*g)).cloned().collect(), &bound);
    drawn.extend(groups.keys().filter(|g| !ours.contains(*g) && !taken.contains(*g)).filter_map(|g| Some((stage(g)?, g.clone()))));
    let table = book(in_tables(db, &groups.values().flatten().cloned().collect()));
    let mut fights: Vec<(u64, Vec<String>, Book)> = drawn.into_iter().filter_map(|(m, g)| Some((m, groups.get(&g)?.clone(), table.clone()))).collect();
    fights.extend(rebuilt(db, is));
    fights.sort_by_key(|f| f.0);
    // Fights with the same monsters are one, that with the most of them.
    let mut lines: Vec<(u64, BTreeSet<&String>, usize, String)> = Vec::new();
    for (mission, ids, foes) in &fights {
        let (mut big, mut small) = (Vec::new(), Vec::<String>::new());
        for id in ids {
            let parts = foes.get(id).map_or(&[][..], |p| p);
            if !parts.iter().any(|f| f.hp() >= least) {
                small.push(parts.first().map_or_else(|| name(db, id), |f| f.name(db)));
                continue;
            }
            // All of its parts, as a weak one acts too.
            big.extend(parts.iter().map(|f| format!("{} {}{} {}", f.id(), f.name(db), part(f), brief(f))));
        }
        if !big.is_empty() {
            let with = if small.is_empty() { String::new() } else { format!("; with {}", counted(&small).join(", ")) };
            let line = format!("{mission} {}: {}{with}", clean(&title(db, &mission.to_string())), counted(&big).join("; "));
            let who: BTreeSet<&String> = ids.iter().collect();
            match lines.iter_mut().find(|l| l.0 == *mission && l.1 == who) {
                Some(same) if same.2 < ids.len() => (same.2, same.3) = (ids.len(), line),
                Some(_) => {}
                None => lines.push((*mission, who, ids.len(), line)),
            }
        }
    }
    let (known, unknown): (Vec<u64>, Vec<u64>) = missions.iter().partition(|m| fights.iter().any(|f| f.0 == **m));
    if lines.is_empty() && !known.is_empty() {
        out += &format!("nobody with {} HP or more in {} stages (min=HP asks for others)\n", thousands(least), known.len());
    }
    if !unknown.is_empty() {
        let mut names: Vec<String> = unknown.iter().map(|m| format!("{m} {}", clean(&title(db, &m.to_string())))).collect();
        shorten(&mut names, false);
        out += &format!("the tables tell no fight in: {}\n", names.join(", "));
    }
    if lines.len() > FIGHTS {
        out += &format!("+{} more fights: ask for fewer stages, or min= for more HP\n", lines.len() - FIGHTS);
    }
    lines.iter().take(FIGHTS).map(|l| format!("{}\n", l.3)).collect::<String>() + &out
}

/// Which of these battle groups a stage draws or binds.
fn drawn_by_others(db: &Db, groups: HashSet<String>, bound: &[(String, String)]) -> HashSet<String> {
    let mut lots: HashMap<String, Vec<String>> = HashMap::new();
    if !groups.is_empty() {
        rows_with(db, "F_BATTLE_LOTTERY_MST", "2fY1IomW", |g| groups.contains(g), |get| lots.entry(get("c2gnh6Jd")).or_default().push(get("2fY1IomW")));
    }
    let mut taken: HashSet<String> = bound.iter().map(|b| &b.0).filter(|g| groups.contains(*g)).cloned().collect();
    if !lots.is_empty() {
        rows_with(db, "F_MISSION_PHASE_MST", "6uIYE15X", |lot| lots.contains_key(lot), |get| taken.extend(lots[&get("6uIYE15X")].iter().cloned()));
    }
    taken
}

/// Equal ones once: "Bomb x3".
fn counted(all: &[String]) -> Vec<String> {
    let mut seen: Vec<(&String, usize)> = Vec::new();
    for one in all {
        match seen.iter_mut().find(|s| s.0 == one) {
            Some(s) => s.1 += 1,
            None => seen.push((one, 1)),
        }
    }
    seen.into_iter().map(|(s, n)| if n > 1 { format!("{s} x{n}") } else { s.clone() }).collect()
}

#[cfg(test)]
mod tests {
    use crate::data::{info_of, tests::{game, Game}};

    /// Two versions of a boss and one of its helpers, and a dungeon with two stages.
    fn battles(test: &str) -> Game {
        let g = game(test);
        let write = |table: &str, fields: &str, rows: &str| {
            let fields = fields.split(' ').map(|f| format!("\"{f}\"")).collect::<Vec<_>>().join(",");
            g.write(&format!("rules/content/battle/{table}.tsv"), &format!("#{{\"fields\":[{fields}]}}\n{}", rows.replace(' ', "\t")));
        };
        write("F_MONSTER_PARTS_MST", "xqartN26 6Yc4RkdM 7wV3QZ80 fh31sk7B PC97pWQj 9NBV1XCS Pn5w9dfh 84FJM3PD T8xMDAZ4 hn42BL3Q D9Nb7jgd f67khsQZ Q1qLbx93 Rcqa1Zt7 4Y2DGP7m a9qg8vnP 8a6gAwN9 A5x02C6a",
            "81 1 20 900 30 4 5 6 7 0,0,0,0,0,0,0,0 0,0,0,0,0,0,0,0 0 0 0,0,0,0,0,0,0 1,1 1 1 0\n\
             82 1 59 220000 300 185 30 190 25 -50,0,0,100,0,0,0,0,0 0,30,100,100,100,100,100,100 0 25 0,0,0,0,100,100,0 3,3 7 5 70\n\
             82 2 59 40000 300 185 30 190 25 50,50,50,50,50,50,50,50,0 100,100,100,100,100,100,100,100 0 0 100,100,100,100,0,0,0 1,2 7 6 0\n\
             91 1 9 500 3 4 5 6 7 0,0,0,0,0,0,0,0 0,0,0,0,0,0,0,0 0 0 0,0,0,0,0,0,0 1,1 1 1 0\n");
        write("F_MONSTER_SKILL_SET_MST", "A5x02C6a 7qxLC5hP", "70 1,2,3,4\n");
        write("F_MONSTER_SKILL_MST", "6E5u1xrs G4L0YIB2 a4hXTIm0 oPD4yL58 Isb1GDe2 2kq0BpnD Ha9G5sCS",
            "1 Quake 3 0 4 101 100,1,1\n2 Bite 1 1 4 6 0,0,0,0,100,0,0,0,1\n3 Choice 1 1 4 100 2,2&1,1,1\n4 Unused 3 0 4 101 50,1,1\n");
        let rule = |n, terms, act, chance| format!("{{\"8a6gAwN9\":\"5\",\"w7VR6ypY\":\"{n}\",\"B2FW5Qjq\":\"0:non:non:non@#{terms}@non:0@\",\"VuUTL8v6\":\"random:0\",\"z5hB3P01\":\"{act}\",\"ixDq7yJ8\":\"{chance}\"}}\n");
        g.write("data/static/mst_decoded/F_AI_MST.ndjson", &[
            rule("1", "hp_pr_under:50@limited_act:1@flg_off:11@skill:1", "skill@11,1,1,1,-1,@-1,", "100.00"),
            rule("2", "hp_pr_under:80@limited_act:1@flg_off:11@skill:1", "skill@11,1,-1,@-1,", "100.00"),
            rule("3", "flg_on:1@flg_off:12@skill:2", "skill@12,1,14,1,-1,@-1,", "30.00"),
            rule("4", "skill:3", "skill@-1,@-1,", "30.00"),
            rule("5", "skill:2", "skill@-1,@-1,", "40.00"),
            rule("6", "non:0", "attack@-1,@-1,", "100.00"),
        ].concat());
        write("F_BATTLE_GROUP_MST", "2fY1IomW xqartN26", "600 81\n600 82\n600 81\n601 81\n602 81\n602 82\n132080201 82\n132080202 91\n132080203 81\n132080203 82\n");
        write("F_BATTLE_LOTTERY_MST", "c2gnh6Jd 2fY1IomW", "60 600\r\n60 602\r\n60 601\r\n62 132080203\r\n");
        write("F_MISSION_PHASE_MST", "qo3PECw6 6uIYE15X", "1320801 60\n8000 62\n");
        let names = |table: &str, key: &str, rows: &[(&str, &str)]| g.write(&format!("data/static/text_decoded/F_TEXT_{table}.ndjson"), &rows.iter().map(|(id, n)| format!("{{\"key\":\"{key}{id}\",\"v\":[\"{n}\"]}}\n")).collect::<String>());
        names("MONSTER_NAME", "MST_MONSTER_NAME_", &[("81", "Apatosaurus"), ("82", "Apatosaurus"), ("91", "Bomb")]);
        names("MISSION", "MST_MISSION_NAME_", &[("1320801", "Falls - Entrance"), ("1320802", "Falls - Den"), ("7000", "Tower")]);
        g.write("data/static/mst_decoded/F_MISSION_MST.ndjson", "{\"qo3PECw6\":\"7000\",\"U9iHsau3\":\"13\"}\n{\"qo3PECw6\":\"1320802\",\"U9iHsau3\":\"99\"}\n");
        g
    }

    #[test]
    fn one_version_has_its_rules_with_the_effects_in_them() {
        let g = battles("foe");
        let i = |q: &str| info_of(&g, false, q);
        let boss = "82 Apatosaurus: dragon L59 hp220,000 mp300 atk185 def30 mag190 spr25, 3 actions a turn\n\
            weak fire-50%, resists water+100% mag+25%\n\
            works: poison all breaks berserk; partly: blind+30%; immune: sleep silence paralysis confusion disease petrify stop charm\n\
            1 hp<50% once !F11: Quake (self: dmg taken-100% 1t*) -> F11 F1\n\
            2 hp<80% once !F11: Quake -> F11\n\
            3 F1 1x a turn: Bite (1 enemy: inflict paralysis+100%) 30% -> F14\n\
            4 else: Choice (1 enemy: unlock 1t 1x: Bite, Quake) 30%, Bite 40%, attack\n\
            82 Apatosaurus part 2: dragon L59 hp40,000 mp300 atk185 def30 mag190 spr25, 1 to 2 actions a turn\n\
            resists all elements+50%\n\
            works: stop charm berserk; immune: all ailments all breaks\n";
        assert_eq!(i("foe 82"), boss);
        let helper = "91 Bomb: beast L9 hp500 mp3 atk4 def5 mag6 spr7, 1 action a turn\nworks: poison blind sleep silence paralysis confusion disease petrify all breaks stop charm berserk\n";
        assert_eq!(i("foe bomb,7,91"), format!("{helper}!no monster '7'\n{helper}"));
        assert_eq!(i("foe apatosaurus"), "82 Apatosaurus hp220,000 def30 spr25 weak fire-50%, resists water+100% mag+25%\n82 Apatosaurus part 2 hp40,000 def30 spr25 resists all elements+50%\n81 Apatosaurus hp900 def5 spr7\n");
        let rules = i("apatosaurus /hp220000 /ai");
        assert_eq!(rules, i("apatosaurus /ai /hp220000"));
        assert!(rules.starts_with("81 monster Apatosaurus\nai 1: hp<50% once !F11: Quake") && !rules.contains("hp220000"), "{rules}");
        assert_eq!(i("apatosaurus /hp5 /ai"), "81 monster Apatosaurus\n!no version with hp5\n");
        assert!(i("foe ,").starts_with("!foe: an id or a name is missing"));
    }

    #[test]
    fn marks_that_other_rules_know_stay_and_a_random_skill_is_explained() {
        let g = battles("foe-marks");
        g.write("rules/content/battle/F_MONSTER_SKILL_MST.tsv", "#{\"fields\":[\"6E5u1xrs\",\"G4L0YIB2\",\"a4hXTIm0\",\"oPD4yL58\",\"Isb1GDe2\",\"2kq0BpnD\",\"Ha9G5sCS\"]}\n1\tWard\t3\t0\t4\t100001\t\n2\tBite\t1\t1\t4\t6\t0,0,0,0,100,0,0,0,1\n");
        let rule = |n, terms, act| format!("{{\"8a6gAwN9\":\"5\",\"w7VR6ypY\":\"{n}\",\"B2FW5Qjq\":\"#{terms}@\",\"z5hB3P01\":\"{act}@-1,\",\"ixDq7yJ8\":\"100\"}}\n");
        g.write("data/static/mst_decoded/F_AI_MST.ndjson", &[
            rule("1", "flg_off:12@skill:2", "skill@12,1,"), rule("2", "hp_pr_under:50@skill:2", "skill@12,1,"),
            rule("3", "flg_off:13@skill:2", "skill@13,1,"), rule("4", "flg_off:14", "attack@14,1,"), rule("5", "skill:0", "skill"), rule("6", "hp_pr_over:9@skill:0", "skill"),
        ].concat());
        let told = info_of(&g, false, "foe 82");
        assert!(told.contains("\n1 !F12: Bite (1 enemy: inflict paralysis+100%) -> F12\n2 hp<50%: Bite -> F12\n3 each 1x a turn: Bite, attack\n4 else: random skill (one of Ward (self: ?), Bite)\n5 hp>9%: random skill\n"), "{told}");
    }

    #[test]
    fn eight_equal_elements_are_said_once() {
        let all = |v: &str| super::ELEM.map(|e| format!("{e}{v}")).join(" ");
        assert_eq!(super::short(&format!("Ward (self: {} res 5t); {}, fire+30%", all("+50%"), all("-20%"))), "Ward (self: all elements+50% res 5t); all elements-20%, fire+30%");
    }

    #[test]
    fn a_long_ai_is_cut_unless_all_of_it_is_asked_for() {
        let g = battles("foe-long");
        let rules: String = (1..=15).map(|n| format!("{{\"8a6gAwN9\":\"5\",\"w7VR6ypY\":\"{n}\",\"B2FW5Qjq\":\"#hp_pr_under:{n}@\",\"z5hB3P01\":\"attack@\",\"ixDq7yJ8\":\"100\"}}\n")).collect();
        g.write("data/static/mst_decoded/F_AI_MST.ndjson", &rules);
        let i = |q: &str| info_of(&g, false, q);
        assert!(i("foe 82").contains("\n12 hp<12%: attack\n+3 rules: foe 82 /ai\n"));
        assert!(i("foe 82 /ai").contains("\n15 hp<15%: attack\n") && !i("foe 82 /ai").contains("+3 rules"));
    }

    #[test]
    fn the_stages_of_a_dungeon_tell_their_bosses() {
        let g = battles("foes");
        let i = |q: &str| info_of(&g, false, q);
        let part = "82 Apatosaurus part 2 hp40,000 def30 spr25 resists all elements+50%";
        let boss = format!("82 Apatosaurus hp220,000 def30 spr25 weak fire-50%, resists water+100% mag+25%; {part}");
        let both = format!("1320801 Falls - Entrance: {boss}; with Apatosaurus x2\n1320802 Falls - Den: {boss}\n");
        assert_eq!(["foes 13208", "foes falls", "foes 1320802,1320801"].map(i), [&both[..]; 3]);
        assert_eq!(i("foes 1320802"), format!("1320802 Falls - Den: {boss}\n"));
        assert_eq!(i("foes 99"), format!("1320802 Falls - Den: {boss}\n"), "the id of a dungeon");
        g.write("data/static/text_decoded/F_TEXT_DUNGEON_NAME.ndjson", "{\"key\":\"MST_DUNGEONS_NAME_99\",\"v\":[\"Waterway\"]}\n");
        assert_eq!(i("foes waterway"), i("foes 99"));
        assert_eq!(i("foes 1320801 min=900").lines().last(), Some("1320801 Falls - Entrance: 81 Apatosaurus hp900 def5 spr7"));
        assert_eq!(i("foes tower"), "the tables tell no fight in: 7000 Tower\n");
        assert_eq!(i("foes 1320801 min=300000"), "nobody with 300,000 HP or more in 1 stages (min=HP asks for others)\n");
        // A scene of the tower starts a fight whose id is that of another stage.
        g.write("rules/content/field_group_bindings.json", r#"{"scenario_links":{"7000":[{"scenario":"3","group":"132080204"}]}}"#);
        let groups = std::fs::read_to_string(format!("{}/rules/content/battle/F_BATTLE_GROUP_MST.tsv", &*g)).unwrap();
        g.write("rules/content/battle/F_BATTLE_GROUP_MST.tsv", &(groups + "132080204\t82\n132080204\t91\n"));
        assert_eq!(i("foes tower"), format!("7000 Tower: {boss}; with Bomb\n"));
        assert_eq!(i("foes 1320802"), format!("1320802 Falls - Den: {boss}\n"));
        g.write("rules/content/field_group_bindings.json", "{}");
        g.write("rules/content/battle/F_BATTLE_GROUP_MST.tsv", "#{\"fields\":[\"2fY1IomW\",\"xqartN26\"]}\n132080201\t82\n");
        // Rebuilt events: each stage has its own version of a monster.
        let stage = |id: u32, hp: u32| format!(r#""{id}":{{"source":"s","bundle":{{"an6TB4WS":[{{"qo3PECw6":"{id}","2fY1IomW":"5"}}],"Bi6hVv34":[{{"2fY1IomW":"5","xqartN26":"95"}},{{"2fY1IomW":"5","xqartN26":"95"}},{{"2fY1IomW":"5","xqartN26":"96"}}],"bV34YIJQ":[{{"xqartN26":"95","G4L0YIB2":"Golem","6Yc4RkdM":"1","fh31sk7B":"{hp}","Pn5w9dfh":"2","T8xMDAZ4":"4"}},{{"xqartN26":"96","G4L0YIB2":"Rock","6Yc4RkdM":"1","fh31sk7B":"5"}}]}}}}"#);
        g.write("rules/event_encounters.json", &format!(r#"{{"missions":{{{},{}}}}}"#, stage(7001, 90_000), stage(7000, 31_000)));
        assert_eq!(i("foes tower"), "7000 Tower: 95 Golem hp31,000 def2 spr4 x2; with Rock\n");
        assert_eq!(i("foe golem"), "95 Golem:  L hp90,000 mp atk def2 mag spr4\nor in another event: 95 Golem:  L hp31,000 mp atk def2 mag spr4\n");
        assert_eq!(["foes nowhere", "foes 5"].map(i), ["!no stage 'nowhere'\n", "!no stage '5'\n"]);
        assert_eq!(i("foes 5,1320802"), format!("1320802 Falls - Den: {boss}\n!no stage '5'\n"));
        assert!(i("foes min=5").starts_with("!foes: the id or name") && i("foes 7000 min=x").starts_with("!foes: 'min=x' is no HP"));
    }
}
