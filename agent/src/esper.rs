//! Espers: what their levels take, and the way over their boards.

use crate::data::{field, members, part, Db, ELEM};
use crate::fx;
use std::collections::{HashMap, HashSet};

pub fn number(row: &str, key: &str) -> i64 {
    field(row, key).and_then(|v| v.parse().ok()).unwrap_or(0)
}

/// "180356 EXP to L30, gives 81 CP": the levels of one star rank (a row of BEAST_STATUS).
pub fn levels(db: &Db, status: &str) -> String {
    let get = |k: &str| field(status, k).unwrap_or_default();
    let max = number(status, "aU3o2D4t");
    // Each row holds the EXP of one level, not the sum up to it.
    let up_to_max = |l: &&String| number(l, "7wV3QZ80") <= max;
    let exp: i64 = db.mst("BEAST_EXP_PATTERN", "0W7g6YXS").all(&get("0W7g6YXS")).iter().filter(up_to_max).map(|l| number(l, "93fnYUJG")).sum();
    let cp = field(&db.mst("BEAST_CP", "5hqFc4ey").get(&get("5hqFc4ey")), "hbm8t3uK").unwrap_or_default();
    let cp: i64 = cp.split(',').take(max as usize).filter_map(|c| c.parse::<i64>().ok()).sum();
    if exp == 0 { String::new() } else { format!("{exp} EXP to L{max}, gives {cp} CP") }
}

/// Bit `n` of the board mask in the save: hex digits, most significant bit first.
pub fn board_bit(mask: &str, n: i32) -> bool {
    usize::try_from(n).is_ok_and(|n| mask.as_bytes().get(n / 4).and_then(|c| (*c as char).to_digit(16)).is_some_and(|d| d >> (3 - n % 4) & 1 == 1))
}

/// Board mask of an esper in the save. An empty one means "all open" to the server.
pub fn board_mask(esper: &str) -> &str {
    Some(part(esper, "board").trim_matches('"')).filter(|b| !b.is_empty()).unwrap_or("7ffffffffffffff8")
}

struct Node { id: String, at: String, rank: i64, cost: i64, name: String, effect: String, next: Vec<String> }

/// What a board node gives: "ATK+30", the id of a skill, or "fire+10% res".
pub enum Gives { Stat(String), Skill(String), Res(String), Nothing }

pub fn gives(row: &str) -> Gives {
    let (ty, value) = (number(row, "5oQ2TBpX") as usize, field(row, "Hxy8VP56").unwrap_or_default());
    match ty {
        10..=15 => Gives::Stat(format!("{}+{value}", ["HP", "MP", "ATK", "DEF", "MAG", "SPR"][ty - 10])),
        20 | 21 => Gives::Skill(value),
        100..=107 => Gives::Res(format!("{}+{value}% res", ELEM[ty - 100])),
        _ => Gives::Nothing,
    }
}

/// Name and effect of a board node; a stat has only a name.
fn named(db: &Db, row: &str) -> (String, String) {
    match gives(row) {
        Gives::Stat(s) | Gives::Res(s) => (s, String::new()),
        Gives::Skill(id) => (db.skill_name(&id), fx::skill(db, &id, 0, &mut Vec::new())),
        Gives::Nothing => Default::default(),
    }
}

/// The cheapest way to each node that is not taken: its cost and its nodes. A node opens from a
/// taken one that leads to it.
fn ways<'a>(nodes: &'a [Node], taken: &HashSet<&'a str>) -> HashMap<&'a str, (i64, Vec<&'a Node>)> {
    let mut best: HashMap<&str, (i64, Vec<&Node>)> = HashMap::new();
    loop {
        let mut better = false;
        for from in nodes {
            let way = if taken.contains(from.id.as_str()) { (0, Vec::new()) } else if let Some(w) = best.get(from.id.as_str()) { w.clone() } else { continue };
            for to in nodes.iter().filter(|n| from.next.contains(&n.id) && !taken.contains(n.id.as_str())) {
                let cost = way.0 + to.cost;
                if best.get(to.id.as_str()).is_none_or(|b| cost < b.0) {
                    best.insert(&to.id, (cost, way.1.iter().copied().chain([to]).collect()));
                    better = true;
                }
            }
        }
        if !better {
            return best;
        }
    }
}

/// An esper of the player: its stars, its CP, and whether a node is taken, by its place and its bit in the save.
pub struct Own<'a> { pub rank: i64, pub cp: i64, pub taken: &'a dyn Fn(&str, i32) -> bool }

/// `ways_from` for the esper in the save.
pub fn board(db: &Db, id: &str, goal: &str) -> Vec<String> {
    let save = std::fs::read_to_string(format!("{}/state/campaign.json", db.root)).unwrap_or_default();
    let own = members(part(&save, "beasts")).into_iter().find(|b| field(b, "esper_id").as_deref() == Some(id));
    let taken = |_: &str, bit| own.is_some_and(|b| board_bit(board_mask(b), bit));
    ways_from(db, id, goal, own.map(|b| Own { rank: number(b, "rarity"), cp: number(b, "cp"), taken: &taken }))
}

/// What is taken on the board of an esper, and the way to all nodes with `goal` in their text, always to the cheapest one that is
/// left. "=fire": only nodes of this whole name, or at this place, as "=(0,1)".
pub fn ways_from(db: &Db, id: &str, goal: &str, own: Option<Own>) -> Vec<String> {
    let rank = own.as_ref().map_or(1, |o| o.rank);
    let mut taken: HashSet<&str> = HashSet::new();
    let rows = db.mst("BEAST_BOARD_PIECE", "Iwfx42Wo").all(id);
    let nodes: Vec<Node> = rows.iter().map(|l| (l, named(db, l))).map(|(l, (name, effect))| Node {
        id: field(l, "wY0Wj9Bt").unwrap_or_default(),
        at: field(l, "1XRtI2d9").unwrap_or_default().replace(':', ","),
        rank: number(l, "9fW0TePj"),
        cost: number(l, "0A1BkNWb"),
        name,
        effect,
        next: field(l, "SVZ3fPh0").unwrap_or_default().split(',').map(String::from).collect(),
    }).collect();
    for (n, l) in nodes.iter().zip(&rows) {
        // The esper itself in the middle is free.
        if n.at == "0,0" || own.as_ref().is_some_and(|o| (o.taken)(&n.at, number(l, "xFsTMd83") as i32)) {
            taken.insert(&n.id);
        }
    }
    let wanted = |n: &Node| match goal.strip_prefix('=') {
        Some(whole) => n.name.to_lowercase() == whole || format!("({})", n.at) == whole,
        None => n.name.to_lowercase().contains(goal) || n.effect.to_lowercase().contains(goal),
    };
    let list = |l: &[&Node]| l.iter().map(|n| {
        let star = if n.rank > rank { format!(" from {}*", n.rank) } else { String::new() };
        let effect = if wanted(n) && !n.effect.is_empty() { format!(" ({})", n.effect) } else { String::new() };
        format!("({}) {}{effect} {}CP{star}", n.at, n.name, n.cost)
    }).collect::<Vec<_>>().join(", ");
    let have: Vec<&Node> = nodes.iter().filter(|n| taken.contains(n.id.as_str()) && n.cost > 0).collect();
    let mut o = vec![match own {
        Some(b) => format!("{}* with {} CP left; taken: {}", rank, b.cp, if have.is_empty() { "nothing".into() } else { list(&have) }),
        None => "not owned".into(),
    }];
    let mut sum = 0;
    loop {
        let ways = ways(&nodes, &taken);
        // The dear ones that only raise the highest value of a killer come last.
        let goals = nodes.iter().filter(|n| wanted(n)).filter_map(|n| Some((n.name.contains("[Stat Break"), ways.get(n.id.as_str())?)));
        let Some((_, (cost, way))) = goals.min_by_key(|(last, w)| (*last, w.0)) else { break };
        sum += cost;
        o.push(format!("{cost} CP, in all {sum}: {}", list(way)));
        taken.extend(way.iter().map(|n| n.id.as_str()));
    }
    if sum == 0 {
        o.push(format!("no node with '{goal}' is left"));
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::tests::game;

    #[test]
    fn levels_cost_the_sum_of_their_rows() {
        let g = game("esper-levels");
        g.write("data/static/mst_decoded/F_BEAST_EXP_PATTERN_MST.ndjson", &(1..=4).map(|l| format!("{{\"0W7g6YXS\":\"30\",\"7wV3QZ80\":\"{l}\",\"93fnYUJG\":\"{}\"}}\n", (l - 1) * 21)).collect::<String>());
        g.write("data/static/mst_decoded/F_BEAST_CP_MST.ndjson", "{\"5hqFc4ey\":\"21\",\"hbm8t3uK\":\"0,4,3,9,,\"}\n");
        let row = "{\"aU3o2D4t\":\"3\",\"0W7g6YXS\":\"30\",\"5hqFc4ey\":\"21\"}";
        assert_eq!(levels(&Db::new(g.to_string()), row), "63 EXP to L3, gives 7 CP");
        assert_eq!(levels(&Db::new(g.to_string()), "{\"aU3o2D4t\":\"3\",\"0W7g6YXS\":\"99\"}"), "");
    }

    #[test]
    fn the_way_over_the_board_goes_to_the_cheapest_goal_first() {
        let g = game("esper-board");
        // Middle 1; 2 leads to 4 and 5, the dear 3 to 5 too; 5 to 6, which only a higher rank opens.
        let node = |id: u32, rank: u32, at: &str, ty: u32, value: u32, cost: u32, next: &str| format!("{{\"wY0Wj9Bt\":\"{id}\",\"xFsTMd83\":\"{}\",\"Iwfx42Wo\":\"2\",\"9fW0TePj\":\"{rank}\",\"1XRtI2d9\":\"{at}\",\"5oQ2TBpX\":\"{ty}\",\"Hxy8VP56\":\"{value}\",\"0A1BkNWb\":\"{cost}\",\"SVZ3fPh0\":\"{next}\"}}\n", id - 1);
        g.write("data/static/mst_decoded/F_BEAST_BOARD_PIECE_MST.ndjson", &[
            node(1, 1, "0:0", 0, 2, 0, "2,3"), node(2, 1, "-1:0", 12, 30, 5, "4,5"), node(3, 1, "1:0", 13, 20, 40, "5"),
            node(4, 1, "-2:0", 12, 40, 10, ""), node(5, 1, "0:1", 14, 15, 10, "6"), node(6, 2, "0:2", 12, 60, 30, ""),
        ].concat());
        g.write("data/static/text_decoded/F_TEXT_BEAST_NAME.ndjson", "{\"key\":\"MST_BEAST_NAME_2\",\"v\":[\"Shiva\"]}\n");
        let lines = |save: &str, goal: &str| {
            g.write("state/campaign.json", save);
            board(&Db::new(g.to_string()), "2", goal)
        };
        assert_eq!(lines(r#"{"beasts":[{"esper_id":"2","rarity":1,"cp":7,"board":"4"}]}"#, "atk+"), [
            "1* with 7 CP left; taken: (-1,0) ATK+30 5CP", "10 CP, in all 10: (-2,0) ATK+40 10CP", "40 CP, in all 50: (0,1) MAG+15 10CP, (0,2) ATK+60 30CP from 2*",
        ]);
        // As the page shows it, for a save that is not here.
        let shown = |taken: &str, goal: &str| crate::data::board_in(&g, &format!("1 7 {taken} / shiva / {goal}")).lines().map(String::from).collect::<Vec<_>>();
        assert_eq!(shown("(-1,0)", "=atk+40"), ["1* with 7 CP left; taken: (-1,0) ATK+30 5CP", "10 CP, in all 10: (-2,0) ATK+40 10CP"]);
        assert_eq!(shown("(-1,0)", "=(0,1)"), ["1* with 7 CP left; taken: (-1,0) ATK+30 5CP", "10 CP, in all 10: (0,1) MAG+15 10CP"], "from its parent, not from a neighbour");
        assert_eq!(crate::data::board_in(&g, "1 7  / shiva").lines().count(), 6, "without a goal: a way to every node");
        assert_eq!(shown("", "=atk")[1], "no node with '=atk' is left");
        assert_eq!(lines("{}", "mag"), ["not owned", "15 CP, in all 15: (-1,0) ATK+30 5CP, (0,1) MAG+15 10CP"]);
        assert_eq!(lines("{}", "killer"), ["not owned", "no node with 'killer' is left"]);
    }

    #[test]
    fn what_only_raises_the_cap_of_a_killer_comes_last() {
        let g = game("esper-break");
        g.write("data/static/text_decoded/F_TEXT_ABILITY_NAME.ndjson", "{\"key\":\"MST_ABILITY_NAME_7\",\"v\":[\"Bug Killer [Stat Break I]\"]}\n{\"key\":\"MST_ABILITY_NAME_8\",\"v\":[\"Bug Killer\"]}\n");
        let node = |id: u32, at: &str, value: u32, cost: u32, next: &str| format!("{{\"wY0Wj9Bt\":\"{id}\",\"xFsTMd83\":\"{id}\",\"Iwfx42Wo\":\"2\",\"9fW0TePj\":\"1\",\"1XRtI2d9\":\"{at}\",\"5oQ2TBpX\":\"21\",\"Hxy8VP56\":\"{value}\",\"0A1BkNWb\":\"{cost}\",\"SVZ3fPh0\":\"{next}\"}}\n");
        g.write("data/static/mst_decoded/F_BEAST_BOARD_PIECE_MST.ndjson", &(node(1, "0:0", 0, 0, "2,3") + &node(2, "0:1", 7, 5, "") + &node(3, "1:0", 8, 90, "")));
        let l = board(&Db::new(g.to_string()), "2", "killer");
        assert!(l.len() == 3 && l[1].starts_with("90 CP, in all 90: (1,0) Bug Killer") && l[2].starts_with("5 CP, in all 95: (0,1) Bug Killer [Stat Break I]"), "{l:?}");
    }
}
