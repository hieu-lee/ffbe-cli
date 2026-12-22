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
            let v: Vec<&str> = l.split('\t').collect();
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
/// then what they drop and what can be stolen. Also the ids of their skill sets.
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
    event_rows(rules(&db.root, "event_encounters.json"), "\"xqartN26\"", |row| {
        if field(row, "xqartN26").is_some_and(|id| ids.contains(id.as_str())) {
            add(&|k| field(row, k).unwrap_or_default());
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

/// Missions whose monsters drop "kind:id:" goods; the first 20 unless `all`.
pub fn drops(db: &Db, goods: &str, all: bool) -> Vec<String> {
    let has = |l: &[u8]| find(l, goods.as_bytes()).is_some();
    // Monster, battle group, lottery, mission: each table gives the ids to find in the next.
    let mut ids: HashSet<String> = HashSet::new();
    rows(db, "F_MONSTER_PARTS_MST", has, |get| {
        if DROPS.iter().any(|k| holds(&get(k), goods)) {
            ids.insert(get("xqartN26"));
        }
    });
    for (table, from, to) in [("F_BATTLE_GROUP_MST", "xqartN26", "2fY1IomW"), ("F_BATTLE_LOTTERY_MST", "2fY1IomW", "c2gnh6Jd"), ("F_MISSION_PHASE_MST", "6uIYE15X", "qo3PECw6")] {
        let mut next = HashSet::new();
        if !ids.is_empty() {
            rows(db, table, |_| true, |get| {
                if ids.contains(&get(from)) {
                    next.insert(get(to));
                }
            });
        }
        ids = next;
    }
    ids.extend(event_drops(rules(&db.root, "event_encounters.json"), goods));
    let mut missions: Vec<u64> = ids.iter().filter_map(|i| i.parse().ok()).collect();
    missions.sort();
    let mut names: Vec<String> = Vec::new();
    for m in missions {
        let n = db.text("MISSION", "MST_MISSION_NAME_", &m.to_string());
        if !n.is_empty() && !names.contains(&n) {
            names.push(n);
        }
    }
    shorten(&mut names, all);
    names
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
        write("F_BATTLE_GROUP_MST", "2fY1IomW xqartN26", "70 8\n71 9\n");
        write("F_BATTLE_LOTTERY_MST", "c2gnh6Jd 2fY1IomW", "60 70\n61 71\n");
        write("F_MISSION_PHASE_MST", "qo3PECw6 6uIYE15X", "50 60\n51 61\n");
        g.write("data/static/text_decoded/F_TEXT_MISSION.ndjson", "{\"key\":\"MST_MISSION_NAME_50\",\"v\":[\"Entrance\"]}\n{\"key\":\"MST_MISSION_NAME_51\",\"v\":[\"Exit\"]}\n");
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
        ]);
    }

    #[test]
    fn an_event_monster_has_its_stats_in_the_battles() {
        let g = battles("event-monster");
        g.write("rules/event_encounters.json", r#"{"missions":{"1":{"parts":[{"xqartN26":"7","6Yc4RkdM":"1","fh31sk7B":"500","PC97pWQj":"9","9NBV1XCS":"1","Pn5w9dfh":"2","84FJM3PD":"3","T8xMDAZ4":"4","hn42BL3Q":"0,0,0,0,0,0,0,0","D9Nb7jgd":"0,0,0,0,0,0,0,0","7wV3QZ80":"30","f67khsQZ":"0","Q1qLbx93":"0","A5x02C6a":"70","3frn4ILX":"20:20200010:1:100"}],"group":[{"xqartN26":"7","9BetM2Ds":"20:202000100:1:30"}]}}}"#);
        let (lines, sets) = stats(&Db::new(g.to_string()), &["7".into()], false);
        assert_eq!(lines, ["L30 hp500 mp9 atk1 def2 mag3 spr4", "drops: Life Orb", "steal: Decoy"]);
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
