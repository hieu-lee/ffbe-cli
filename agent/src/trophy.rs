//! The trophies of the player: how far each one is, from what the game counts in its memory. Nobody has to open their pages.

use crate::data::{clean, field, Db};
use crate::tour::{array, long, switches};
use crate::{bag, game_base, host, rd};
use std::collections::{HashMap, HashSet};

const COUNTS: u64 = 0x3a2e930; // UserArchiveInfoList::shared()
const COUNT_NAME: u64 = 0x28;
const COUNT: u64 = 0x40;

const GRADES: [&str; 4] = ["bronze", "silver", "gold", "platinum"];

/// One grade of a trophy that is still to get.
struct Goal { award: String, grade: usize, needs: i64, has: i64, gives: String }

/// `trophies [TEXT]`: the next grade of each trophy, those to claim first, then the nearest ones, and how many have all grades.
pub fn trophies(q: &str) -> String {
    let Some(base) = game_base() else { return "!nogame\n".into() };
    let db = Db::new(host::package_dir());
    let text = |at| String::from_utf8(long(at)).ok();
    let counts: HashMap<String, i64> = array(base + COUNTS).into_iter().filter_map(|c| Some((text(c + COUNT_NAME)?, rd(c + COUNT)?))).collect();
    match switches(&db) {
        Some(on) if !counts.is_empty() => told(&db, &counts, &on, q),
        _ => bag::NOTHING.into(),
    }
}

fn told(db: &Db, counts: &HashMap<String, i64>, on: &HashSet<i32>, q: &str) -> String {
    let (mut next, mut whole): (Vec<Goal>, HashSet<String>) = (Vec::new(), HashSet::new());
    db.mst("TROPHY", "t86L4JR3").each(|l| {
        let get = |key| field(l, key).unwrap_or_default();
        let number = |key| get(key).parse::<i64>().unwrap_or(0);
        let award = get("ds08vefa");
        whole.insert(award.clone());
        // Its switch is on once the reward was taken.
        if on.contains(&(number("dIPkNn61") as i32)) {
            return;
        }
        let goal = Goal { grade: number("XYG0uFv5") as usize, needs: number("nw2FXyo8"), has: counts.get(&get("NYb0Cri6")).copied().unwrap_or(0), gives: db.goods(&get("dX6cor8j")), award };
        // The lowest grade that is open.
        match next.iter_mut().find(|n| n.award == goal.award) {
            Some(known) if known.grade > goal.grade => *known = goal,
            Some(_) => {}
            None => next.push(goal),
        }
    });
    next.iter().for_each(|n| { whole.remove(&n.award); });
    let part = |g: &Goal| g.has as f64 / g.needs.max(1) as f64;
    next.sort_by(|a, b| part(b).min(1.0).total_cmp(&part(a).min(1.0)));
    let line = |g: &Goal| {
        let name = clean(&db.text("AWARD_NAME", "MST_AWARD_NAME_", &g.award));
        let what = clean(&db.text("AWARD_EXPLAIN", "MST_AWARD_DESCRIPTION_", &g.award));
        // "The mark of a wealth-minded warrior. Awarded for gil obtained."
        let what = what.rsplit_once("Awarded ").map_or(what.as_str(), |w| w.1).trim_end_matches('.');
        let state = if g.has >= g.needs { "claim it".into() } else { format!("{} to go", g.needs - g.has) };
        format!("{name}: {} of {} {what}, {state}: {} = {}\n", g.has, g.needs, GRADES.get(g.grade.wrapping_sub(1)).unwrap_or(&"?"), g.gives)
    };
    let lines: Vec<String> = next.iter().map(line).filter(|l| l.to_lowercase().contains(&q.to_lowercase())).collect();
    if lines.is_empty() && !q.is_empty() {
        return format!("!no open trophy '{q}'\n");
    }
    format!("{}all grades done: {} of {}\n", lines.concat(), whole.len(), whole.len() + next.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_grade_of_each_trophy_is_told_the_nearest_first() {
        let g = crate::data::tests::game("trophy");
        let row = |id: u32, award: u32, grade: u32, counts: &str, needs: u32, gives: &str| format!("{{\"t86L4JR3\":\"{id}\",\"ds08vefa\":\"{award}\",\"XYG0uFv5\":\"{grade}\",\"NYb0Cri6\":\"{counts}\",\"nw2FXyo8\":\"{needs}\",\"dX6cor8j\":\"{gives}\",\"dIPkNn61\":\"{}\"}}\n", 100 + id);
        g.write("data/static/mst_decoded/F_TROPHY_MST.ndjson", &[
            row(3, 1, 3, "GIL", 1000, "50:1:500"), row(1, 1, 1, "GIL", 10, "30:1:500"), row(2, 1, 2, "GIL", 100, "30:1:500"),
            row(4, 2, 1, "STEAL", 10, "26:7:1"), row(5, 3, 1, "QUEST", 70, "50:1:500"), row(6, 4, 1, "MAGIC", 5, "30:1:5"),
        ].concat());
        let text = |f: &str, rows: &[(&str, &str)]| g.write(&format!("data/static/text_decoded/F_TEXT_{f}.ndjson"), &rows.iter().map(|(k, v)| format!("{{\"key\":\"MST_AWARD_{k}\",\"v\":[\"{v}\"]}}\n")).collect::<String>());
        text("AWARD_NAME", &[("NAME_1", "Fortune"), ("NAME_2", "Thief"), ("NAME_3", "Champion"), ("NAME_4", "Mage")]);
        text("AWARD_EXPLAIN", &[("DESCRIPTION_1", "The mark of gil. Awarded for gil obtained."), ("DESCRIPTION_2", "Awarded for items stolen."), ("DESCRIPTION_3", "Awarded for quests completed.")]);
        let counts = [("GIL", 60), ("QUEST", 71), ("MAGIC", 9)].map(|(name, n)| (name.to_string(), n)).into();
        let told = |q: &str| told(&Db::new(g.to_string()), &counts, &[101, 106].into(), q);
        assert_eq!(told("").lines().collect::<Vec<_>>(), [
            "Champion: 71 of 70 for quests completed, claim it: bronze = lapis x500",
            "Fortune: 60 of 100 for gil obtained, 40 to go: silver = gil x500",
            "Thief: 0 of 10 for items stolen, 10 to go: bronze = emblem",
            "all grades done: 1 of 4",
        ]);
        assert_eq!(told("LAPIS").lines().count(), 2);
        assert_eq!(told("nothing"), "!no open trophy 'nothing'\n");
    }
}
