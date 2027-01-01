//! What opens a place that `to` finds shut. The tables of the game tell of each switch of the story what turns it on (a quest,
//! a scene, a side quest) and what has to be on before that.

use crate::data::{field, Db};
use crate::route::{hidden, name, row, Step};
use std::collections::{HashMap, HashSet};

/// The switches that a scene or a talk turns on to which the player has to walk, by their number, with one that has to be on
/// before it (0: none). From the scripts of the maps, like `route::HIDDEN`: doors are named in order from the entrance.
const SCENES: [(i32, i32, &str); 11] = [
    (10013004, 0, "the talk with the crewman at the pier (8,68) in Port City Lodin, whose ferry goes there"),
    (10051003, 10050500, "the scene at 28,45 in Village of Ambel, door (0,36), a fight with Veritas of the Heavens"),
    (10063006, 10069500, "the talk with the sailor (3,12) in Aquapolis Olderion, door (1,54)"),
    (10178004, 0, "the talk about the cry of a chocobo (14,6) in Dragon's Village, doors (10,5), (11,5), (11,7), (15,7)"),
    (10200002, 10199400, "the talk (15,12) in Nature Capital Naturia, after the scene on arriving there"),
    (10208002, 10207400, "the talk (22,13) in Tooke Town"),
    (10233003, 0, "the talk with the mountain expert (19,6) in Ilteah Town, doors (17,5), (18,9), (17,12)"),
    (10234001, 10233003, "the scene at 9,23 in Madam's Manor"),
    (10249003, 0, "the talk with the man who looks for Mama Chocobo (6,14) in City of Trials Dendalio, doors (28,14), (8,16), (19,20)"),
    (10287004, 0, "the talk about a white chocobo (8,7) in The Yuraisha, doors (12,22), (17,13), (12,24), (18,13)"),
    (20600001, 0, "the talk with the envoy (6,21) in Special Forces Training Grounds"),
];

/// The switches that a row turns on, and those that it waits for: "1,2" both, "1|2" one of them.
const SETS: &str = "dIPkNn61";
const NEEDS: &str = "juA0Z4m7";

/// What turns a switch on.
enum Cause { Scene(&'static str), Arrival(String), Quest(String), At(String), Side { quest: String, kind: &'static str, place: String } }

impl Cause {
    fn text(&self, db: &Db) -> String {
        match self {
            Cause::Scene(what) => what.to_string(),
            Cause::Arrival(town) => format!("the scene on arriving in {}", name(db, "town", town)),
            Cause::Quest(quest) => format!("the quest {}", name(db, "quest", quest)),
            Cause::At(dungeon) => format!("the story in {}", name(db, "dungeon", dungeon)),
            Cause::Side { quest, kind, place } => {
                let place = name(db, kind, place);
                format!("the side quest {}{}{place}", db.text("QUEST", "MST_QUEST_NAME_", quest), if place.is_empty() { "" } else { " in " })
            }
        }
    }
}

/// By switch: what turns it on, and what that waits for.
type Causes = HashMap<i32, (Cause, String)>;

fn switches(list: &str) -> impl Iterator<Item = i32> + '_ {
    list.split(',').filter_map(|s| s.trim().parse().ok()).filter(|s| *s != 0)
}

/// The switches that a row turns on.
pub fn sets(row: &str) -> Vec<i32> {
    field(row, SETS).map_or(Vec::new(), |s| switches(&s).collect())
}

/// The switches of the story, one after the other.
pub fn story(db: &Db) -> HashSet<i32> {
    let mut all = HashSet::new();
    db.mst("STORY_SUB", "6uIYE15X").each(|l| all.extend(sets(l)));
    all
}

fn causes(db: &Db) -> Causes {
    let mut all: Causes = SCENES.iter().map(|(switch, needs, what)| (*switch, (Cause::Scene(what), needs.to_string()))).collect();
    // The first cause of a switch stays: the tables come in the order of how well they tell where to go.
    let mut read = |table: &str, id: &str, cause: &dyn Fn(&str, String) -> Option<Cause>| {
        db.mst(table, id).each(|l| {
            for switch in sets(l) {
                if let Some(cause) = field(l, id).filter(|_| !all.contains_key(&switch)).and_then(|id| cause(l, id)) {
                    all.insert(switch, (cause, field(l, NEEDS).unwrap_or_default()));
                }
            }
        });
    };
    // Where a scene plays: 1 a quest, 2 a town, 3 a dungeon.
    let place = |l: &str| field(l, "Lxj5u3WB").unwrap_or_default();
    read("STORY_SUB", "6uIYE15X", &|l, id| (place(l) == "2").then_some(Cause::Arrival(id)));
    read("MISSION", "qo3PECw6", &|_, id| Some(Cause::Quest(id)));
    read("MAP_EVENT", "6uIYE15X", &|l, id| match place(l).as_str() {
        "1" => Some(Cause::Quest(id)),
        "2" => Some(Cause::Arrival(id)),
        "3" => Some(Cause::At(id)),
        _ => None,
    });
    read("QUEST", "Z34jU7ue", &|l, id| {
        let kind = match place(l).as_str() {
            "1" => "quest",
            "2" => "town",
            _ => "",
        };
        Some(Cause::Side { quest: id, kind, place: field(l, "6uIYE15X").unwrap_or_default() })
    });
    read("STORY_SUB", "6uIYE15X", &|_, id| Some(Cause::At(id)));
    all
}

/// The side quest that has this switch among its own.
pub fn side_quest(db: &Db, switch: i32) -> Option<String> {
    let mut found = None;
    db.mst("QUEST", "Z34jU7ue").each(|l| {
        if found.is_none() && sets(l).contains(&switch) {
            found = field(l, "Z34jU7ue").map(|id| format!("a step of the side quest {}", db.text("QUEST", "MST_QUEST_NAME_", &id)));
        }
    });
    found
}

/// What turns a switch on.
pub fn cause(db: &Db) -> impl Fn(i32) -> Option<String> + '_ {
    let causes = causes(db);
    move |switch| causes.get(&switch).map(|c| c.0.text(db))
}

/// The switches that keep such a condition from being met, those of its first way before those of the others.
fn missing(on: &HashSet<i32>, needs: &str) -> Vec<i32> {
    let lacks = |all: &str| switches(all).filter(|s| !on.contains(s)).collect::<Vec<_>>();
    let ways: Vec<Vec<i32>> = needs.split('|').map(lacks).collect();
    if ways.iter().any(Vec::is_empty) { Vec::new() } else { ways.concat() }
}

/// What a place waits for.
fn needs(db: &Db, kind: &str, id: &str) -> String {
    field(&row(db, kind, id), NEEDS).unwrap_or_default()
}

/// What a dungeon or town and all around it waits for.
fn around(db: &Db, kind: &str, id: &str) -> Vec<String> {
    let place = row(db, kind, id);
    let above = [("world", "9Pb24aSy"), ("land", "Esxe71j3"), ("area", "uv60hgDW")].into_iter().filter_map(|(kind, key)| Some(needs(db, kind, &field(&place, key)?)));
    above.chain(field(&place, NEEDS)).collect()
}

/// Whether the way to a dungeon or town is open.
pub fn is_open(db: &Db, on: &HashSet<i32>, kind: &str, id: &str) -> bool {
    around(db, kind, id).iter().all(|needs| missing(on, needs).is_empty())
}

/// What the player can do now on the way to a switch. None when it waits for something that the tables do not tell.
fn next<'a>(db: &Db, causes: &'a Causes, on: &HashSet<i32>, mut switch: i32) -> Option<&'a Cause> {
    let mut seen = HashSet::new();
    loop {
        seen.insert(switch);
        let (cause, own) = causes.get(&switch)?;
        // The place where it plays has to be open too.
        let places = match cause {
            Cause::Quest(id) => {
                let mut all = field(&row(db, "quest", id), "U9iHsau3").map_or(Vec::new(), |d| around(db, "dungeon", &d));
                all.push(needs(db, "quest", id));
                all
            }
            Cause::At(id) => around(db, "dungeon", id),
            Cause::Arrival(id) => around(db, "town", id),
            Cause::Scene(_) | Cause::Side { .. } => Vec::new(),
        };
        let before: Vec<i32> = std::iter::once(own).chain(&places).flat_map(|n| missing(on, n)).collect();
        if before.is_empty() {
            return Some(cause);
        }
        switch = before.into_iter().find(|s| causes.contains_key(s) && !seen.contains(s))?;
    }
}

/// What to add to a line that says that this way is not open: what opens the first place that is shut, and what comes next in
/// the story for that. `on`: the switches that are on, when they are known.
pub fn told(db: &Db, on: Option<&HashSet<i32>>, way: &[Step]) -> String {
    // A folder has the number of a place in it: that may be shut while the folder is not.
    let shut = on.and_then(|on| way.iter().filter(|s| !s.folder).map(|s| (s, missing(on, &needs(db, s.kind, &s.id)))).find(|s| !s.1.is_empty()));
    let further = || hidden(&way.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(" > "));
    let (Some(on), Some((step, switches))) = (on, shut) else { return further() };
    let quest = step.kind == "quest"; // its name has that of its dungeon in it, which is open
    let own = if quest { String::new() } else { hidden(&step.name) };
    if !own.is_empty() {
        return own;
    }
    let causes = causes(db);
    let Some(switch) = switches.into_iter().find(|s| causes.contains_key(s)) else { return if quest { String::new() } else { further() } };
    let (opens, next) = (causes[&switch].0.text(db), next(db, &causes, on, switch).map(|c| c.text(db)));
    format!("; it opens after {opens}{}", next.filter(|n| *n != opens).map_or(String::new(), |n| format!("; next in the story for that: {n}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shut_place_tells_what_opens_it_and_what_comes_next_for_that() {
        let g = crate::data::tests::game("opens");
        let mst = |f: &str, rows: &str| g.write(&format!("data/static/mst_decoded/F_{f}_MST.ndjson"), &rows.replace('\'', "\""));
        let text = |f: &str, rows: &[(&str, &str)]| g.write(&format!("data/static/text_decoded/F_TEXT_{f}.ndjson"), &rows.iter().map(|(k, v)| format!("{{\"key\":\"MST_{k}\",\"v\":[\"{v}\"]}}\n")).collect::<String>());
        text("DUNGEON_NAME", &[("DUNGEONS_NAME_1", "Pass"), ("DUNGEONS_NAME_2", "Heights"), ("DUNGEONS_NAME_3", "Tower"), ("DUNGEONS_NAME_11", "Shut Cave")]);
        text("TOWN_NAME", &[("TOWN_NAME_2101", "Old Town"), ("TOWN_NAME_2102", "New Town"), ("TOWN_NAME_2103", "Far Town")]);
        text("MISSION", &[("MISSION_NAME_11", "Pass - Foot"), ("MISSION_NAME_12", "Pass - Top"), ("MISSION_NAME_31", "Tower - Gate")]);
        text("QUEST", &[("QUEST_NAME_7", "Lost Cat"), ("QUEST_NAME_8", "Lost Dog"), ("QUEST_NAME_9", "Lost Bird")]);
        mst("DUNGEON", "{'U9iHsau3':'1','juA0Z4m7':'0'}\n{'U9iHsau3':'2','juA0Z4m7':'52'}\n{'U9iHsau3':'3','juA0Z4m7':'60|61,62'}\n{'U9iHsau3':'4','juA0Z4m7':'99'}\n{'U9iHsau3':'5','juA0Z4m7':'70'}\n{'U9iHsau3':'6','juA0Z4m7':'10051003'}\n{'U9iHsau3':'7','juA0Z4m7':'80'}\n{'U9iHsau3':'8','juA0Z4m7':'99,50'}\n{'U9iHsau3':'9','juA0Z4m7':'91'}\n{'U9iHsau3':'10','juA0Z4m7':'92'}\n{'U9iHsau3':'11','juA0Z4m7':'99'}\n{'U9iHsau3':'12','juA0Z4m7':'94'}\n{'U9iHsau3':'13','juA0Z4m7':'95'}\n{'U9iHsau3':'14','juA0Z4m7':'96'}\n{'U9iHsau3':'15','juA0Z4m7':'98'}\n");
        mst("TOWN", "{'Gh92V3Tx':'2101','juA0Z4m7':'0'}\n{'Gh92V3Tx':'2102','juA0Z4m7':'50'}\n{'Gh92V3Tx':'2103','Esxe71j3':'7','juA0Z4m7':'0'}\n");
        mst("MISSION", "{'qo3PECw6':'11','U9iHsau3':'1','juA0Z4m7':'0','dIPkNn61':'50'}\n{'qo3PECw6':'12','U9iHsau3':'1','juA0Z4m7':'50','dIPkNn61':'51,59'}\n{'qo3PECw6':'31','U9iHsau3':'2','juA0Z4m7':'0','dIPkNn61':'80'}\n");
        mst("STORY_SUB", "{'Lxj5u3WB':'3','6uIYE15X':'1','juA0Z4m7':'0','dIPkNn61':'51'}\n{'Lxj5u3WB':'2','6uIYE15X':'2101','juA0Z4m7':'51','dIPkNn61':'52'}\n{'Lxj5u3WB':'3','6uIYE15X':'1','juA0Z4m7':'0','dIPkNn61':'95'}\n{'Lxj5u3WB':'2','6uIYE15X':'2101','juA0Z4m7':'97','dIPkNn61':'96'}\n{'Lxj5u3WB':'2','6uIYE15X':'2101','juA0Z4m7':'96','dIPkNn61':'97'}\n{'Lxj5u3WB':'2','6uIYE15X':'2103','juA0Z4m7':'0','dIPkNn61':'98'}\n");
        mst("LAND", "{'Esxe71j3':'7','juA0Z4m7':'50'}\n");
        mst("MAP_EVENT", "{'Lxj5u3WB':'3','6uIYE15X':'2','juA0Z4m7':'52','dIPkNn61':'60'}\n{'Lxj5u3WB':'3','6uIYE15X':'11','juA0Z4m7':'0','dIPkNn61':'91'}\n{'Lxj5u3WB':'2','6uIYE15X':'2102','juA0Z4m7':'0','dIPkNn61':'92'}\n{'Lxj5u3WB':'1','6uIYE15X':'12','juA0Z4m7':'0','dIPkNn61':'94'}\n");
        mst("QUEST", "{'Z34jU7ue':'7','dIPkNn61':'70'}\n{'Z34jU7ue':'8','Lxj5u3WB':'2','6uIYE15X':'2102','dIPkNn61':'71'}\n{'Z34jU7ue':'9','Lxj5u3WB':'1','6uIYE15X':'31','dIPkNn61':'72'}\n");
        let db = Db::new(g.to_string());
        let told = |id: &str, on: &[i32]| super::told(&db, Some(&on.iter().copied().collect()), &[Step { kind: "dungeon", id: id.into(), name: String::new(), folder: false }]);
        assert_eq!(told("2", &[]), "; it opens after the scene on arriving in Old Town; next in the story for that: the quest Pass - Foot");
        assert_eq!(told("2", &[50]), "; it opens after the scene on arriving in Old Town; next in the story for that: the quest Pass - Top");
        assert_eq!(told("2", &[50, 51]), "; it opens after the scene on arriving in Old Town");
        assert_eq!(told("3", &[50, 51, 52, 61]), "; it opens after the story in Heights");
        assert_eq!([told("2", &[52]), told("3", &[60]), told("3", &[61, 62]), told("1", &[]), told("4", &[])], [const { String::new() }; 5], "open, or nobody knows");
        assert_eq!(told("5", &[]), "; it opens after the side quest Lost Cat");
        assert_eq!(told("6", &[10050500]), "; it opens after the scene at 28,45 in Village of Ambel, door (0,36), a fight with Veritas of the Heavens");
        assert_eq!(told("7", &[50, 51]), "; it opens after the quest Tower - Gate; next in the story for that: the scene on arriving in Old Town", "its dungeon is shut too");
        assert_eq!(told("8", &[]), "; it opens after the quest Pass - Foot", "its other switch is told nowhere");
        assert_eq!(told("9", &[52]), "; it opens after the story in Shut Cave", "nobody knows what opens that");
        assert_eq!(told("10", &[]), "; it opens after the scene on arriving in New Town; next in the story for that: the quest Pass - Foot", "the town is shut too");
        assert_eq!(told("12", &[]), "; it opens after the quest Pass - Top; next in the story for that: the quest Pass - Foot", "a scene of a quest");
        assert_eq!(told("13", &[]), "; it opens after the story in Pass", "a step of the story that nothing else tells");
        assert_eq!(told("15", &[]), "; it opens after the scene on arriving in Far Town; next in the story for that: the quest Pass - Foot", "the land around the town is shut");
        assert_eq!(told("14", &[]), "; it opens after the scene on arriving in Old Town", "two scenes that wait for each other");
        let folder = [("5", true), ("2", false)].map(|(id, folder)| Step { kind: "dungeon", id: id.into(), name: String::new(), folder });
        assert_eq!(super::told(&db, Some(&[50, 51].into()), &folder), "; it opens after the scene on arriving in Old Town", "not what opens a place in the folder");
        // A place that a person opens has a line of its own, but only while it is that place which is shut.
        let hidden = |id: &str, on: Option<&[i32]>| {
            let way = [("dungeon", id, "Wicked Peaks"), ("quest", "12", "Wicked Peaks - Top")].map(|(kind, id, name)| Step { kind, id: id.into(), name: name.into(), folder: false });
            super::told(&db, on.map(|on| on.iter().copied().collect()).as_ref(), &way)
        };
        assert!([hidden("4", Some(&[])), hidden("4", None)].iter().all(|h| h.starts_with("; Wicked Peaks is hidden, to open it: ")));
        assert_eq!(hidden("1", Some(&[])), "; it opens after the quest Pass - Foot");
        // Or while nobody knows what opens the land around it.
        let land = |id: &str| {
            let way = [(id, "Shut Land"), ("1", "Wicked Peaks")].map(|(id, name)| Step { kind: "dungeon", id: id.into(), name: name.into(), folder: false });
            super::told(&db, Some(&[].into()), &way)
        };
        assert!(land("4").starts_with("; Wicked Peaks is hidden, to open it: "));
        assert_eq!(land("5"), "; it opens after the side quest Lost Cat");
        assert_eq!([70, 71, 72, 99].map(cause(&db)), [Some("the side quest Lost Cat".into()), Some("the side quest Lost Dog in New Town".into()), Some("the side quest Lost Bird in Tower - Gate".into()), None]);
        assert_eq!(story(&db), [51, 52, 95, 96, 97, 98].into());
    }
}
