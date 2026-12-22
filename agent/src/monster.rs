//! Monster stats and drops from the offline server's battle tables (tab separated, with the
//! field names in the first line).

use crate::data::{each_line, elements, field, find, holds, shorten, Db, BAD, ELEM};
use crate::fx::percents;
use crate::summon::rules;
use std::collections::HashSet;
use std::io::Read;

const DROPS: [&str; 3] = ["9BetM2Ds", "MZn8LC6H", "Vf5DGw07"];
const STEALS: [&str; 2] = ["3frn4ILX", "IRf10dwx"];

/// Call `f` with a getter for the fields of each row of a table that `keep`s its raw line.
fn rows(db: &Db, table: &str, keep: impl Fn(&[u8]) -> bool, mut f: impl FnMut(&dyn Fn(&str) -> String)) {
    let mut names: Vec<String> = Vec::new();
    each_line(rules(&db.root, &format!("content/battle/{table}.tsv")), |_, l| {
        if names.is_empty() {
            let head = String::from_utf8_lossy(l);
            names = elements(&head, "fields").iter().map(|n| n.trim_matches('"').to_string()).collect();
        } else if keep(l) {
            let l = String::from_utf8_lossy(l);
            // Some tables end their lines with "\r\n".
            let v: Vec<&str> = l.trim_end_matches('\r').split('\t').collect();
            f(&|k| names.iter().position(|n| n == k).and_then(|i| v.get(i)).copied().unwrap_or("").to_string());
        }
        true
    });
}

/// First column of a raw row.
fn first(l: &[u8]) -> &str {
    std::str::from_utf8(&l[..l.iter().position(|&c| c == b'\t').unwrap_or(l.len())]).unwrap_or("")
}

/// The stats of all monsters with these ids, one line per different version, weakest first;
/// then what they drop, what can be stolen, and the quests with them. Also the ids of their skill sets.
pub fn stats(db: &Db, ids: &[String], all: bool) -> (Vec<String>, Vec<String>) {
    let ids: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let mut versions: Vec<(u64, String)> = Vec::new();
    let mut loot = [Vec::new(), Vec::new()];
    let mut sets: Vec<String> = Vec::new();
    let mut add = |get: &dyn Fn(&str) -> String| {
        let mut s = String::new();
        for (n, k) in [("L", "7wV3QZ80"), (" hp", "fh31sk7B"), (" mp", "PC97pWQj"), (" atk", "9NBV1XCS"), (" def", "Pn5w9dfh"), (" mag", "84FJM3PD"), (" spr", "T8xMDAZ4")] {
            s += &format!("{n}{}", get(k));
        }
        for (what, csv, names) in [(" res ", "hn42BL3Q", &ELEM[..]), (" res ", "D9Nb7jgd", &BAD[..])] {
            let r = percents(&get(csv), names);
            if !r.is_empty() {
                s += &format!("{what}{r}");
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
        sets.extend(Some(get("A5x02C6a")).filter(|s| !matches!(s.as_str(), "" | "0") && !sets.contains(s)));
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
    event_rows(rules(&db.root, "event_encounters.json"), "\"xqartN26\"", |row| {
        if field(row, "xqartN26").is_some_and(|id| ids.contains(id.as_str())) {
            add(&|k| field(row, k).unwrap_or_default());
            met.extend(field(row, "qo3PECw6"));
        }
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
    (v, sets)
}

/// Call `f` with each flat object that holds `what` in the event battles (one line of 26 MB,
/// so read in pieces).
fn event_rows(mut source: impl Read, what: &str, mut f: impl FnMut(&str)) {
    let (mut b, mut piece) = (Vec::new(), vec![0; 1 << 16]);
    while let Ok(n @ 1..) = source.read(&mut piece) {
        b.extend_from_slice(&piece[..n]);
        // Whole objects only; the rest waits for the next piece.
        let Some(end) = b.iter().rposition(|&c| c == b'}') else { continue };
        let mut at = 0;
        while let Some(i) = find(&b[at..end], what.as_bytes()).map(|i| at + i) {
            let start = b[..i].iter().rposition(|&c| c == b'{').unwrap_or(0);
            at = i + b[i..].iter().position(|&c| c == b'}').unwrap_or(0);
            f(&String::from_utf8_lossy(&b[start..=at]));
        }
        b.drain(..=end);
    }
}

/// (id, name) of the monsters in the event battles; the name tables lack some of them.
pub fn event_names(db: &Db) -> Vec<(String, String)> {
    let mut v = Vec::new();
    event_rows(rules(&db.root, "event_encounters.json"), "\"fh31sk7B\"", |row| v.extend(field(row, "xqartN26").zip(field(row, "G4L0YIB2"))));
    v
}

/// Missions in the event battles whose rows drop goods.
fn event_drops(source: impl Read, goods: &str) -> HashSet<String> {
    let mut missions = HashSet::new();
    event_rows(source, goods, |row| {
        if DROPS.iter().any(|k| field(row, k).is_some_and(|f| holds(&f, goods))) {
            missions.extend(field(row, "qo3PECw6"));
        }
    });
    missions
}

/// (battle group, mission) for the fights that the map or a scene of a mission starts.
fn bindings(mut source: impl Read) -> Vec<(String, String)> {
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

/// Missions with one of these monsters; those of rebuilt events are only in the event battles.
fn missions(db: &Db, monsters: HashSet<String>) -> HashSet<String> {
    // Battle group, lottery, mission: each table gives the ids to find in the next.
    let next = |table, ids: &HashSet<String>, from, to| {
        let mut next = Vec::new();
        if !ids.is_empty() {
            rows(db, table, |_| true, |get| next.extend(ids.contains(&get(from)).then(|| (get(from), get(to)))));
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

fn title(db: &Db, mission: &str) -> String {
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
            "8 20 900 30 4 5 6 7 50,-50,0,0,0,0,0,0 100,0,0,0,0,0,0,0 0 25 20:202000100:1:30 - - 20:20200010:1:10 -\n\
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
            "L20 hp900 mp30 atk4 def5 mag6 spr7 res fire+50% ice-50% res poison+100% mag res 25%",
            "drops: Life Orb",
            "steal: Decoy",
            "fought in Entrance",
        ]);
    }

    #[test]
    fn an_event_monster_has_its_stats_in_the_battles() {
        let g = battles("event-monster");
        g.write("rules/event_encounters.json", r#"{"missions":{"1":{"parts":[{"xqartN26":"7","6Yc4RkdM":"1","fh31sk7B":"500","PC97pWQj":"9","9NBV1XCS":"1","Pn5w9dfh":"2","84FJM3PD":"3","T8xMDAZ4":"4","hn42BL3Q":"0,0,0,0,0,0,0,0","D9Nb7jgd":"0,0,0,0,0,0,0,0","7wV3QZ80":"30","f67khsQZ":"0","Q1qLbx93":"0","A5x02C6a":"70","3frn4ILX":"20:20200010:1:100"}],"group":[{"qo3PECw6":"50","xqartN26":"7","9BetM2Ds":"20:202000100:1:30"}]}}}"#);
        let (lines, sets) = stats(&Db::new(g.to_string()), &["7".into()], false);
        assert_eq!(lines, ["L30 hp500 mp9 atk1 def2 mag3 spr4", "drops: Life Orb", "steal: Decoy", "fought in Entrance"]);
        assert_eq!(sets, ["70"]);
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
