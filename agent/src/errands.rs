//! `quest route`: where the side quests that are begun can go on, land by land, so that the player does not travel to and fro.

use crate::data::{field, Db};
use crate::opens;
use crate::route::{name, row};
use crate::tour::{task, Goods, World};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

/// From the scripts of all maps, see `tour::tests::spots`: what is there (e: the quest step with this number ends, p: the switch with this
/// number, which a step waits for, is turned on), in which place, the size of its room, the tile, and the doors from the entrance on
/// ("?": not known, as it depends on more than the story).
const SPOTS: &str = include_str!("spots.tsv");

#[derive(Clone, Copy)]
struct Spot { kind: &'static str, place: &'static str, room: &'static str, tile: &'static str, doors: &'static str }

/// The best known tile for this: one with a known way before one without, then the one behind the fewest doors.
fn spot(what: &str, number: i32) -> Option<Spot> {
    let number = number.to_string();
    let one = |l: &'static str| match l.split('\t').collect::<Vec<_>>()[..] {
        [w, n, kind, place, room, tile, doors] if w == what && n == number => Some(Spot { kind, place, room, tile, doors }),
        _ => None,
    };
    SPOTS.lines().filter_map(one).min_by_key(|s| (s.doors == "?", s.doors.len()))
}

impl Spot {
    fn way(&self) -> String {
        let doors = match self.doors {
            "" => String::new(),
            "?" => ", `tour plan` there tells the way".into(),
            doors => format!(", doors {doors}"),
        };
        format!("{} in {}{doors}", self.tile, self.room)
    }
    /// World, land, area, and whether it is open now.
    fn lies(&self, db: &Db, world: &World) -> ([i32; 3], bool) {
        let row = row(db, self.kind, self.place);
        (["9Pb24aSy", "Esxe71j3", "uv60hgDW"].map(|key| field(&row, key).and_then(|id| id.parse().ok()).unwrap_or(0)), opens::is_open(db, &world.on, self.kind, self.place))
    }
}

/// `here`: dungeon, area, land and world of the player, as the game keeps them.
pub fn route(db: &Db, world: &World, here: [i32; 4]) -> String {
    let (mut stops, mut rest): (Vec<(Spot, String)>, Vec<String>) = (Vec::new(), Vec::new());
    // What can be reported only after a part of it, and whether that part is at a place which comes later in the land.
    let mut later: Vec<(Spot, String, bool)> = Vec::new();
    // The places of a land: those that are open first, explorations before towns, as most parts are there, and by area.
    let order = |at: &Spot| {
        let ([_, _, a], open) = at.lies(db, world);
        (!open, at.kind == "town", a != here[1], a, at.place)
    };
    let mut begun: Vec<_> = world.quests.iter().filter(|q| q.1 .0 == 1).collect();
    begun.sort();
    for (&step, (_, felled)) in begun {
        let task = task(db, step);
        let (report, lacks) = (spot("e", step), task.lacks(db, world, felled, &[]));
        let goods = task.goods();
        let enough = !goods.is_empty() && goods.iter().all(|g: &Goods| world.items.get(&g.id).is_some_and(|n| *n >= g.count));
        if lacks.is_none() || enough {
            let gives = if goods.is_empty() { String::new() } else { format!(" (takes {})", goods.iter().map(|g| format!("{} {}", g.count, db.goods_name(&g.kind.to_string(), &g.id.to_string()))).collect::<Vec<_>>().join(", ")) };
            match report {
                Some(at) => stops.push((at, format!("report \"{}\"{gives}", task.name))),
                None => rest.push(format!("\"{}\": ready, where to report it is not known{gives}", task.name)),
            }
            continue;
        }
        let missing: Vec<i32> = task.switches().filter(|s| !world.on.contains(s)).collect();
        let mut parts: Vec<Spot> = missing.iter().filter_map(|s| spot("p", *s)).collect();
        let unknown = missing.len() - parts.len();
        // One talk can turn on several.
        let mut had = HashSet::new();
        parts.retain(|p| had.insert((p.place, p.room, p.tile)));
        if parts.is_empty() {
            rest.push(format!("\"{}\": {}{}", task.name, lacks.unwrap_or_default(), report.map_or(String::new(), |at| format!("; then report it in {}", name(db, at.kind, at.place)))));
            continue;
        }
        // In the same land its report is a stop of its own, as the towns come after the dungeons.
        let same_land = |at: &Spot| parts.iter().all(|p| p.lies(db, world).1 && p.lies(db, world).0[..2] == at.lies(db, world).0[..2]);
        let then = match report {
            Some(at) if unknown == 0 && same_land(&at) => {
                let again = parts.iter().any(|p| order(p) > order(&at));
                later.push((at, format!("then report \"{}\"", task.name), again));
                String::new()
            }
            Some(at) => format!(", then report it in {}", name(db, at.kind, at.place)),
            None => String::new(),
        } + &if unknown > 0 { format!("; {unknown} more: nobody knows here where") } else { String::new() };
        stops.extend(parts.into_iter().map(|at| (at, format!("a part of \"{}\"{then}", task.name))));
    }
    // The world, land and area where the player is come first, all others by their number.
    let mut lands: BTreeMap<_, BTreeMap<_, Vec<String>>> = BTreeMap::new();
    for (at, what, again) in stops.into_iter().map(|(at, what)| (at, what, false)).chain(later) {
        let [w, l, _] = at.lies(db, world).0;
        lands.entry(((w != here[3], w), (l != here[2], l))).or_default().entry((again, order(&at))).or_default().push(format!("  {}: {what}\n", at.way()));
    }
    let mut out = String::new();
    for (((_, w), (away, l)), places) in &lands {
        let _ = writeln!(out, "{} > {}{}", name(db, "world", &w.to_string()), name(db, "land", &l.to_string()), if *away { "" } else { " (you are here)" });
        for ((again, (shut, town, _, _, id)), lines) in places {
            let kind = if *town { "town" } else { "dungeon" };
            let _ = write!(out, " to {kind} \"{}\"{}{}\n{}", name(db, kind, id), if *town { "" } else { ", its exploration" }, if *again { ", after the others" } else if *shut { ": not open yet" } else { "" }, lines.concat());
        }
    }
    if !rest.is_empty() {
        let _ = write!(out, "elsewhere, or not now:\n{}", rest.iter().map(|l| format!("  {l}\n")).collect::<String>());
    }
    if out.is_empty() { "!no side quest is begun\n".into() } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_land_is_named_once_and_that_of_the_player_first() {
        let g = crate::data::tests::game("errands");
        let mst = |f: &str, rows: &str| g.write(&format!("data/static/mst_decoded/F_{f}_MST.ndjson"), &rows.replace('\'', "\""));
        let text = |f: &str, rows: &[(&str, &str)]| g.write(&format!("data/static/text_decoded/F_TEXT_{f}.ndjson"), &rows.iter().map(|(k, v)| format!("{{\"key\":\"MST_{k}\",\"v\":[\"{v}\"]}}\n")).collect::<String>());
        let step = |id: i32, kind: i32, wants: &str| format!("{{'7Svg2kdT':'{id}','siLGXq94':'{kind}','25oxcKwN':'{wants}'}}\n");
        mst("QUEST_SUB", &[step(100100201, 3, "20004013"), step(100200301, 3, "20011024"), step(100700101, 1, "20:5:3:100"), step(100300501, 2, "2010210:5"), step(7, 1, "20:5:2:100"), step(101000101, 3, "20039004,99"), step(104300202, 3, "20520008"), step(100201101, 3, "20011104,20011105,20011106")].concat());
        mst("ITEM", "{'tL6G9egd':'5','52KBR9qV':'5'}\n");
        mst("TOWN", "{'Gh92V3Tx':'1101','9Pb24aSy':'1','Esxe71j3':'11','uv60hgDW':'111'}\n{'Gh92V3Tx':'1102','9Pb24aSy':'1','Esxe71j3':'11','uv60hgDW':'111'}\n{'Gh92V3Tx':'12103','9Pb24aSy':'1','Esxe71j3':'11','uv60hgDW':'111'}\n{'Gh92V3Tx':'12104','9Pb24aSy':'1','Esxe71j3':'11','uv60hgDW':'111'}\n{'Gh92V3Tx':'1203','9Pb24aSy':'1','Esxe71j3':'12','uv60hgDW':'112'}\n");
        mst("DUNGEON", "{'U9iHsau3':'11108','9Pb24aSy':'1','Esxe71j3':'11','uv60hgDW':'111'}\n{'U9iHsau3':'11202','9Pb24aSy':'1','Esxe71j3':'12','uv60hgDW':'112','juA0Z4m7':'50'}\n");
        text("QUEST_SUB_NAME", &[("QUESTSUB_NAME_100100201", "Secrets"), ("QUESTSUB_NAME_100200301", "Return Flight"), ("QUESTSUB_NAME_100700101", "Ore"), ("QUESTSUB_NAME_100300501", "Knight"), ("QUESTSUB_NAME_7", "Nowhere"), ("QUESTSUB_NAME_101000101", "Location"), ("QUESTSUB_NAME_104300202", "Letter"), ("QUESTSUB_NAME_100201101", "Trial")]);
        text("TOWN_NAME", &[("TOWN_NAME_1101", "Mitra"), ("TOWN_NAME_1102", "Grandshelt"), ("TOWN_NAME_1103", "Lodin"), ("TOWN_NAME_1203", "Grandport"), ("TOWN_NAME_1302", "Felicitas"), ("TOWN_NAME_12103", "Early"), ("TOWN_NAME_12104", "Late")]);
        text("DUNGEON_NAME", &[("DUNGEONS_NAME_11108", "Fulan Pass"), ("DUNGEONS_NAME_11202", "Phantom Forest")]);
        text("WORLD_NAME", &[("DUNGEONS_NAME_1", "Lapis")]);
        text("LAND_NAME", &[("LAND_NAME_11", "Grandshelt Isles"), ("LAND_NAME_12", "Lanzelt")]);
        text("ITEM_NAME", &[("ITEM_NAME_5", "Ore")]);
        let begun = |ids: &[i32]| ids.iter().map(|id| (*id, (1, String::new()))).collect();
        let mut world = World::default();
        (world.on, world.items) = ([20004013].into(), [(5, 3)].into());
        world.quests = begun(&[100100201, 100200301, 100700101, 100300501, 7, 101000101, 104300202, 100201101]);
        let told = route(&Db::new(g.to_string()), &world, [0, 112, 12, 1]);
        assert_eq!(told.lines().collect::<Vec<_>>(), [
            "Lapis > Lanzelt (you are here)",
            " to town \"Grandport\"",
            "  5,11 in 19x25, doors 99,46 4,14: report \"Ore\" (takes 3 Ore)",
            " to dungeon \"Phantom Forest\", its exploration: not open yet",
            "  41,43 in 85x75: a part of \"Location\", then report it in Felicitas; 1 more: nobody knows here where",
            "Lapis > Grandshelt Isles",
            " to dungeon \"Fulan Pass\", its exploration",
            "  50,75 in 80x120: a part of \"Return Flight\"",
            " to town \"Mitra\"",
            "  33,23 in 84x80: report \"Secrets\"",
            " to town \"Grandshelt\"",
            "  25,26 in 43x44, doors 16,58 16,18: a part of \"Trial\"",
            "  9,73 in 101x115: then report \"Return Flight\"",
            "  25,26 in 43x44, doors 16,58 16,18: then report \"Trial\"",
            " to town \"Late\"",
            "  13,38 in 22x49: a part of \"Letter\"",
            " to town \"Early\", after the others",
            "  2,10 in 11x32: then report \"Letter\"",
            "elsewhere, or not now:",
            "  \"Nowhere\": ready, where to report it is not known (takes 2 Ore)",
            "  \"Knight\": 0 of 5 enemies felled; then report it in Lodin",
        ]);
        world.quests.clear();
        assert_eq!(route(&Db::new(g.to_string()), &world, [0; 4]), "!no side quest is begun\n");
    }
}
