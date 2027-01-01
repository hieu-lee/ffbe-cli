//! Where a place is (world > land > area > dungeon or town > quest; events lie in folders of the
//! vortex) and the way there: `to NAME` taps, scrolls and goes back until it is reached.

use crate::host::{package_dir, Finger};
use crate::data::{cached_name, elements, field, fit, members, part, plain, top, Db};
use crate::summon::{self, rule_text};
use crate::{class, game_base, opens, p, rd, scan, scene, tour, El, Kind, View};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// (kind, master table and its key, name table and its key prefix), equal matches in the order
/// in which they are preferred.
const PLACES: [(&str, &str, &str, &str, &str); 6] = [
    ("world", "WORLD", "9Pb24aSy", "WORLD_NAME", "MST_DUNGEONS_NAME_"),
    ("dungeon", "DUNGEON", "U9iHsau3", "DUNGEON_NAME", "MST_DUNGEONS_NAME_"),
    ("town", "TOWN", "Gh92V3Tx", "TOWN_NAME", "MST_TOWN_NAME_"),
    ("area", "AREA", "uv60hgDW", "AREA_NAME", "MST_AREA_NAME_"),
    ("land", "LAND", "Esxe71j3", "LAND_NAME", "MST_LAND_NAME_"),
    ("quest", "MISSION", "qo3PECw6", "MISSION", "MST_MISSION_NAME_"),
];
/// The world whose areas are the vortex's event tiles: many copies of story places.
const VORTEX: &str = "2";
/// A town that its row puts far off the map of its area: a button of the vortex leads there.
const FARPLANE: (&str, &str) = ("9001", "another");

/// Dungeons that no story quest opens, and what does (the game's texts do not tell). Several names
/// of one place are split by `|`. The steps and tiles are those of the game's own map scripts: the
/// event that sets the switch of the dungeon (`juA0Z4m7` in F_DUNGEON_MST). Doors are named in order
/// from the entrance of the town: each lies on the map behind the one before.
const HIDDEN: [(&str, &str); 20] = [
    ("Inferno Hollow", "in Port City Lodin talk to the street seller (38,57), then to the crewman at the pier (8,68) and take his free ferry; in Ordol Port talk to the boy below the item shop (31,47)"),
    ("Zadehl Southersands", "in Zadehl Westersands - Exploration talk to the young boy who lies in the sand (67,99), scoop up water at the oasis (43,60), and give it to him"),
    ("Lanzelt Mountains", "in Wolfsfang Peak - Exploration beat the Frost Dragon in the western cave, which makes a tree fall over the gap in the east; cross it, go on through the caves behind it, and end the exploration at the goal there, not at the western one"),
    ("Thunder Summit", "in Felicitas Town talk to the woman at the ability shop (32,57), the one at the item shop (56,38), and the old man in the chocobo ranch (door (15,38), he stands at (20,19)), then give him a Turbo Ether (item shop)"),
    ("Wicked Peaks", "in Industrial City Dilmagia take the door (18,0) and talk to the man (25,7); then the doors (26,4), (49,2) and the woman at the airship landing site (13,19); it takes both"),
    ("Carbuncle Grove", "clear Water Shrine - Will of the Ferocious; in Town of Amore talk to the villager (23,32) about the food cave, win the fight in that cave (doors (41,8), (12,13)), and talk to the villager again"),
    ("Eroded Castle", "in Downtown Zoldaad take the doors (20,1), (22,1) and talk to the man (24,26) or the gentleman (26,26) about the old castle"),
    ("Cave of the Titan", "enter Mysidia Tower Top once; in Sorcerer's Hideaway take the doors (33,50), (29,22) and talk to the mage (14,12)"),
    ("Lordless Castle Interior|The Isolated Goddess", "in Duggle Village talk to the man (22,31); then in Underworld Gaberada take the door (28,31) of the tavern and talk to the man (21,12)"),
    ("Raven Falls Basin", "in Town of Sian talk to the sake brewer's guest (8,25), who tells of the great falls"),
    ("Sylph's Cavern", "in City of Illusion watch the talk about the Tetra Sylphid (15,14), and only after it play Clouds of Lasting Light - Exploration, again if it is cleared already, and end it at its goal (26,17)"),
    ("Realm of the Dragon King|Eternal Summit", "in Downtown Zoldaad take the doors (20,1), (22,1), (14,12) and talk to Evan (13,22); its regions open one after the other, the Eternal Summit last: walk through them from its exploration (a tent at the camp of a region opens its Base, a shorter start)"),
    ("Howling Mountains", "clear Inside Labor Camp - Galas of the Omicron Star; do the side quest A Future Dragoon, which opens the hidden way to the priest: in Dragon's Village take the doors (10,5), (4,38) and talk to the boy (8,10), find his sharpened wood in Vesta Ruins - Exploration (doors (25,16), (6,25), then (25,9)), and bring it to him; then take the doors (10,5), (11,5), (20,9) and talk to the priest Olif (13,6)"),
    ("Ruins of the Water God", "in Nature Capital Naturia take the doors (11,5), (0,11) at the left edge, again (0,11), (5,24), (20,8), the teleport (7,12), (22,16), (15,11) and talk to the villager (14,11)"),
    ("Cave of Rebirth", "in Kappa Village talk to the kappa (16,11) about Phoenix"),
    ("Sacred Valley", "in City of Trials Dendalio take the doors (28,14), (26,16) and talk to the teller of scary stories (29,17)"),
    ("Pit of Chains", "in Town of Desolation Visectrum take the doors (15,6), (23,2), (11,18), (14,6), (14,8) and talk to the person (12,10) about the cursed cave"),
    ("Asura's Palace", "in The Six Realms win the fight at the shrine gate of each realm: Deva door (61,41), gate (87,16); Asura any door on the left edge ((0,4), (0,13), (0,20), (0,25), (0,34), (0,39)), gate (10,5); Manusya doors (6,3), (7,8), gate (31,7); Preta door (31,39), gate (16,38); Tiryagyoni door (6,27), gate (8,15); Naraka doors (34,30), (34,20), gate (32,11); with all six lanterns alight go through the gate and step on the blue glyph in the Garden of Lanterns (5,11)"),
    ("The Raptor's Skydais", "clear Road to the Base 2 in Levonia, which opens after the finale of Season 3; in Special Forces Training Grounds talk to the envoy (6,21), do his first task in The Sealed Tower, report to him, and take his second task"),
    ("Underwater Pavilion", "nobody has to be asked; its world, Lapis - Season 5, opens together with Levonia after the finale of Season 3"),
];

/// What to add to a line that names a hidden dungeon: how to open it.
pub fn hidden(line: &str) -> String {
    let found = HIDDEN.iter().find(|h| h.0.split('|').any(|name| line.contains(name)));
    found.map_or(String::new(), |(names, how)| format!("; {} is hidden, to open it: {how}", names.split('|').next().unwrap_or(names)))
}

/// The vortex's tabs.
const TABS: [&str; 5] = ["event", "training", "special", "enemy", "trial"];
/// The tiles of Home's carousel (and the small one above it).
pub const TILES: [&str; 7] = ["world", "craft", "espers", "vortex", "expedition", "arena", "equipment"];
/// The tabs of the bar at the bottom of Home and of the pages next to it.
const FOOTER: [&str; 6] = ["home", "unit", "item", "shop", "gacha", "friend"];
/// What leads out of a page, best first.
const UP: [&str; 11] = ["return", "close", "Close", "back", "cancel", "no", "home", "menu", "ok", "OK", "Next"];
/// The scenes that list the quests of a dungeon.
const QUESTS: [&str; 3] = ["DungeonScene", "GateMissionScene", "ParadeDungeonScene"];
/// SpDungeonCondMstList::shared(): type and dates of each event.
const EVENT_CONDITIONS: u64 = 0x3a111e0;
/// AreaMapManager::shared(): the stages of the area map, also of Dark Visions.
const AREA_MAP: u64 = 0x3a99310;
/// cocos2d::Node tag.
const N_TAG: u64 = 0x1a0;

/// The tile that a picture of Home belongs to: "world-base", "december-espers-left".
pub fn tile(stem: &str) -> Option<&'static str> {
    stem.split('-').find_map(|part| TILES.into_iter().find(|t| *t == part))
}

/// The tile that a picture of the Home of 2016 belongs to. The blank artwork is also drawn
/// behind orb counts when Arena and the Vortex are open. Only the locked tiles are tinted.
pub fn old_tile(stem: &str, dimmed: bool) -> Option<String> {
    let tiles = [("homeBanner_01", "arena"), ("homeBanner_02", "world"), ("homeBanner_03", "vortex"), ("duel-home", "duel")];
    let (picture, name) = tiles.into_iter().find(|t| stem.starts_with(t.0))?;
    Some(if dimmed && stem[picture.len()..].starts_with("_blank") { format!("{name} (locked)") } else { name.into() })
}

/// A place on the way to another.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub kind: &'static str,
    pub id: String,
    pub name: String,
    /// A folder of the vortex: its tile has the number of a dungeon or area in it.
    pub folder: bool,
}

/// A tile in a folder of the vortex: a dungeon, or a further folder.
struct Tile {
    area: String,
    dungeon: String,
    label: Option<String>,
    opens: Option<String>,
}

/// The vortex's folders: event tiles that open a list of further tiles.
#[derive(Default)]
struct Folders {
    /// The area of each tile on the vortex's own tabs that opens a folder: folder, number of
    /// the tab.
    roots: HashMap<String, (String, usize)>,
    folders: HashMap<String, (String, Vec<Tile>)>,
    /// The areas that the server opens: some have an older copy of the same name that it does not.
    served: HashSet<String>,
}

impl Folders {
    fn new(db: &Db) -> Folders {
        let text = rule_text(db, "event_banner_tree.json");
        let tile = |c: &&str| Some(Tile { area: top(c, "area_id")?, dungeon: top(c, "dungeon_id")?, label: top(c, "label"), opens: top(c, "parent_id") });
        Folders {
            served: summon::events(db).into_iter().map(|e| e.0).collect(),
            roots: elements(&text, "roots").into_iter().filter_map(|r| Some((top(r, "area_id")?, (top(r, "parent_id")?, part(r, "tab").parse().ok()?)))).collect(),
            folders: members(part(&text, "parents"))
                .into_iter()
                .filter_map(|p| {
                    let (id, p) = p.trim_start().strip_prefix('"')?.split_once('"')?;
                    let p = p.trim_start().strip_prefix(':')?;
                    Some((id.to_string(), (top(p, "label")?, elements(p, "children").iter().filter_map(tile).collect())))
                })
                .collect(),
        }
    }

    /// The tiles to tap one after the other to open a folder.
    fn way(&self, folder: &str, depth: u8) -> Option<Vec<Step>> {
        let name = &self.folders.get(folder)?.0;
        if let Some((area, _)) = self.roots.iter().find(|r| r.1 .0 == folder) {
            return Some(vec![Step { kind: "area", id: area.clone(), name: name.clone(), folder: true }]);
        }
        self.tiles(|t| t.opens.as_deref() == Some(folder)).filter(|_| depth < 8).find_map(|(holder, t)| {
            let mut way = self.way(holder, depth + 1)?;
            way.push(Step { kind: "dungeon", id: t.dungeon.clone(), name: name.clone(), folder: true });
            Some(way)
        })
    }

    fn tiles<'a>(&'a self, want: impl Fn(&Tile) -> bool + 'a) -> impl Iterator<Item = (&'a String, &'a Tile)> + 'a {
        self.folders.iter().flat_map(|(id, f)| f.1.iter().map(move |t| (id, t))).filter(move |(_, t)| want(t))
    }

    /// The shortest way to see the tile of a dungeon, or of the first folder about an area.
    fn holding(&self, want: impl Fn(&Tile) -> bool) -> Option<Vec<Step>> {
        self.tiles(want).filter_map(|(folder, _)| self.way(folder, 0)).min_by_key(|w| (w.len(), w[0].id.clone()))
    }

    /// The way to the map of an area that the tile of another dungeon opens (Dark Visions); its
    /// dungeons stand in a list that no tile opens.
    fn mapped(&self, area: &str, dungeon: &str) -> Option<Vec<Step>> {
        self.tiles(|t| t.dungeon == dungeon && t.opens.is_none()).next()?;
        let tiles = self.tiles(|t| t.area == area && t.opens.is_none());
        let ways = tiles.filter_map(|(folder, t)| {
            let mut way = self.way(folder, 0)?;
            way.push(Step { kind: "dungeon", id: t.dungeon.clone(), name: t.label.clone().unwrap_or_default(), folder: true });
            Some(way)
        });
        ways.min_by_key(|w| (w.len(), w[w.len() - 1].id.clone()))
    }

    /// The folder whose tiles are listed on the screen.
    fn open(&self, dungeons: &[i32]) -> Option<&String> {
        let has = |f: &[Tile]| dungeons.iter().all(|d| f.iter().any(|t| t.dungeon.parse() == Ok(*d)));
        self.folders.iter().filter(|f| !dungeons.is_empty() && has(&f.1 .1)).min_by_key(|f| (f.1 .1.len(), f.0)).map(|f| f.0)
    }

    /// What the pictures of the listed tiles of one kind say, where that is not their own name.
    fn labels(&self, kind: &str, ids: &[i32]) -> Vec<Option<String>> {
        let tiles = self.open(ids).filter(|_| kind == "dungeon").map(|id| &self.folders[id].1);
        let label = |id: String| match kind {
            "area" => Some(self.folders.get(&self.roots.get(&id)?.0)?.0.clone()),
            _ => tiles?.iter().find(|t| t.dungeon == id)?.label.clone(),
        };
        ids.iter().map(|id| label(id.to_string())).collect()
    }
}

static FOLDERS: std::sync::Mutex<Option<Folders>> = std::sync::Mutex::new(None);

/// Use the folders, read once because unpacking the file takes long.
fn folders<T>(db: &Db, f: impl FnOnce(&Folders) -> T) -> T {
    let mut g = FOLDERS.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(|| Folders::new(db)))
}

pub fn clear() {
    *FOLDERS.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub fn name(db: &Db, kind: &str, id: &str) -> String {
    PLACES.iter().find(|p| p.0 == kind).map_or(String::new(), |p| db.text(p.3, p.4, id))
}

/// The row of a place in its table.
pub fn row(db: &Db, kind: &str, id: &str) -> String {
    PLACES.iter().find(|p| p.0 == kind).map_or(String::new(), |p| db.mst(p.1, p.2).get(id))
}

/// The way to the best match of "[KIND] NAME|ID", from the world down.
fn route(db: &Db, q: &str) -> Vec<Step> {
    let q = match plain(q.trim()) {
        q if q == "vortex" => format!("world {VORTEX}"),
        q => q,
    };
    let (level, whole) = find(db, None, &q);
    // A kind word may also start a name: "Land of Darkness".
    match q.split_once(' ').filter(|(k, _)| level > 1 && PLACES.iter().any(|p| p.0 == *k)) {
        // The list of a quest's levels, which `i quest` shows, is a dungeon here.
        Some((kind, name)) => [Some(kind), (kind == "quest").then_some("dungeon")].into_iter().flatten().map(|k| find(db, Some(k), name).1).find(|w| !w.is_empty()).unwrap_or(whole),
        None => whole,
    }
}

/// How well the best match fits (see `fit`), and the way to it.
fn find(db: &Db, only: Option<&str>, want: &str) -> (u8, Vec<Step>) {
    let level = |id: &str, name: &str| if id == want { Some(0) } else { fit(&plain(name), want) };
    folders(db, |f| {
        let mut best = None;
        for (rank, (_, table, key, names, prefix)) in PLACES.iter().enumerate().filter(|p| only.is_none_or(|k| k == p.1 .0)) {
            db.texts(names, prefix).each(|l| {
                let Some((id, name)) = field(l, "key").and_then(|k| Some((k.strip_prefix(prefix)?.to_string(), field(l, "v")?))) else { return };
                let Some(level) = level(&id, &name) else { return };
                let row = db.mst(table, key).get(&id);
                // Story places before their copies in the vortex, unless only a copy has that very name.
                let vortex = field(&row, "9Pb24aSy").as_deref() == Some(VORTEX);
                let closed = vortex && field(&row, "uv60hgDW").is_some_and(|area| !f.served.contains(&area));
                let score = (level != 0, vortex, level, closed, rank, id.parse::<u64>().unwrap_or(u64::MAX));
                if !row.is_empty() && best.as_ref().is_none_or(|(s, _)| score < *s) {
                    best = Some((score, row));
                }
            });
        }
        // A row names the places above it by their keys.
        let mut way: Vec<Step> = Vec::new();
        for kind in ["world", "land", "area", "dungeon", "town", "quest"] {
            let id = PLACES.iter().find(|p| p.0 == kind).and_then(|p| field(&best.as_ref()?.1, p.2)).filter(|id| !matches!(id.as_str(), "" | "0"));
            way.extend(id.map(|id| Step { kind, name: name(db, kind, &id), id, folder: false }));
        }
        // A folder is named only there.
        let named = f.folders.iter().filter(|_| only.is_none()).filter_map(|(id, (label, _))| Some((level("", label)?, f.way(id, 0)?)));
        let named = named.min_by_key(|(level, way)| (*level, way.len(), way[0].id.clone()));
        let vortex = |mut steps: Vec<Step>| {
            steps.insert(0, Step { kind: "world", id: VORTEX.into(), name: name(db, "world", VORTEX), folder: false });
            steps
        };
        if let Some((level, folder)) = named {
            if best.as_ref().is_none_or(|(s, _)| (level != 0, true, level) < (s.0, s.1, s.2)) {
                return (level, vortex(folder));
            }
        }
        let level = best.as_ref().map_or(u8::MAX, |b| b.0 .2);
        if way.last().is_some_and(farplane) {
            return (level, vortex(way.split_off(way.len() - 1)));
        }
        if way.first().is_none_or(|w| w.id != VORTEX) {
            return (level, way);
        }
        let of = |kind: &str| way.iter().find(|s| s.kind == kind).map_or("", |s| s.id.as_str());
        let (area, dungeon) = (of("area"), of("dungeon"));
        let into = match dungeon {
            "" if f.roots.contains_key(area) => None,
            "" => f.tiles(|t| t.area == area && t.opens.is_some()).find_map(|t| f.way(t.1.opens.as_ref()?, 0)).or_else(|| f.holding(|t| t.area == area)),
            _ => f.holding(|t| t.dungeon == dungeon && t.opens.is_none()).or_else(|| f.mapped(area, dungeon)),
        };
        way.retain(|s| s.kind != "world" && s.kind != "land" && (into.is_none() || s.kind != "area"));
        (level, vortex(into.unwrap_or_default().into_iter().chain(way).collect()))
    })
}

fn farplane(place: &Step) -> bool {
    place.kind == "town" && place.id == FARPLANE.0
}

/// The tiles of the running map or list as the game tells them apart: the node tag of the first
/// one, the distance to the next, what they are, and their numbers.
fn tiles() -> Vec<(i32, i32, &'static str, Vec<i32>)> {
    let s = scene();
    let Some(base) = game_base() else { return Vec::new() };
    match &*class(s) {
        "10WorldScene" => vec![(10000, 100, "land", column(p(s + 0x5d8), 0x40))],
        "9LandScene" => vec![(10000, 100, "area", column(p(s + 0x5e0), 0x88))],
        "9AreaScene" | "15ParadeAreaScene" => vec![(10000, 1, "dungeon", column(p(base + AREA_MAP + 0x30), 0x24)), (20000, 1, "town", column(p(base + AREA_MAP + 0x38), 0x24))],
        "12DungeonScene" => vec![(rd::<i32>(s + 0x470).unwrap_or(0) + 10, 1, "quest", column(p(s + 0x5e8), 0x24))],
        "9GateScene" => vec![(0x6f, 1, "area", column(p(s + 0x658), 0x88))],
        "16GateDungeonScene" => vec![(0x6c, 1, "dungeon", column(p(s + 0x5e8), 0x24))],
        "16GateMissionScene" => vec![(0x7b, 1, "quest", column(p(s + 0x610), 0x24))],
        _ => Vec::new(),
    }
}

/// One number field of each object in a cocos2d::__Array.
fn column(array: u64, field: u64) -> Vec<i32> {
    let a = p(array + 0x30); // ccArray {count, capacity, items}
    let (n, items) = (rd::<i64>(a).unwrap_or(0).clamp(0, 50_000) as u64, p(a + 0x10)); // the events: 11,557
    (0..n).map(|i| rd(p(items + 8 * i) + field).unwrap_or(0)).collect()
}

/// The vortex's tab that shows an area, by the event's type or the folder's tab; not known for
/// every event.
fn tab(area: i32) -> Option<&'static str> {
    let conditions = game_base()? + EVENT_CONDITIONS;
    let event = column(conditions, 0x28).iter().position(|a| *a == area);
    let kind = event.and_then(|i| [0, 0, 1, 3, 2, 4].get(usize::try_from(*column(conditions, 0x24).get(i)?).ok()?).copied());
    let tab = kind.or_else(|| folders(&Db::new(package_dir()), |f| Some(f.roots.get(&area.to_string())?.1)))?;
    TABS.get(tab).copied()
}

/// The page of the vortex lists an open folder without quests of its own (Awakening Quest) only
/// while it is new: a tap on a tab, and every minute the page itself, lists the rest again without
/// it. For such a first step of the way: its tab, and the other folders of that tab, as each way
/// out of a folder makes the page anew.
fn dropped(way: &[Step], areas: &[i32]) -> Option<(&'static str, Vec<i32>)> {
    let step = way.get(1).filter(|s| s.kind == "area")?;
    let area = step.id.parse().ok().filter(|a| !areas.contains(a))?;
    let (own, doors) = folders(&Db::new(package_dir()), |f| {
        let own = f.roots.get(&step.id)?.1;
        Some((own, f.roots.iter().filter(|r| r.1 .1 == own).filter_map(|r| r.0.parse().ok()).filter(|a| areas.contains(a)).collect()))
    })?;
    column(game_base()? + EVENT_CONDITIONS, 0x28).contains(&area).then_some((*TABS.get(own)?, doors))
}

/// Whether a list of dungeons is not that of a folder on a tab of the vortex.
fn foreign(folder: &Step, dungeons: &[i32]) -> bool {
    folder.kind == "area" && folders(&Db::new(package_dir()), |f| {
        let Some((_, own)) = f.roots.get(&folder.id).and_then(|r| f.folders.get(&r.0)) else { return false };
        dungeons.iter().any(|d| !own.iter().any(|t| t.dungeon.parse() == Ok(*d)))
    })
}

/// The place that a drawn element stands for.
fn place(tiles: &[(i32, i32, &'static str, Vec<i32>)], e: &El) -> Option<(&'static str, i32)> {
    let node = if &*class(e.node) == "12SpriteButton" { p(e.node + crate::BTN_TOUCH) } else { e.node };
    let tag = rd::<i32>(node + N_TAG).filter(|_| matches!(e.k, Kind::Touch | Kind::Stage))?;
    tiles.iter().find_map(|(first, step, kind, ids)| Some((*kind, *ids.get(usize::try_from(tag.checked_sub(*first)?).ok()? / *step as usize)?)))
}

/// The banner whose page, or whose question before the summon, is open.
fn open_banner() -> Option<i32> {
    let s = scene();
    match &*class(s) {
        "16GachaDetailScene" => rd(s + 0x5e4),
        "17GachaConfirmScene" => rd(p(s + 0x638) + 0x30),
        _ => None,
    }
}

/// Write "ID name" once on a banner's page, in place of its picture and of its title, which
/// scrolls by without end.
fn title(els: &mut Vec<El>, id: i32, name: &str, [w, h]: [f32; 2]) {
    els.retain(|e| e.s != name && !e.s.starts_with('['));
    els.push(El { k: Kind::Text, r: [0.2 * w, 0.15 * h, 0.7 * w, 0.18 * h], s: format!("{id} {name}"), node: 0 });
}

/// Give the tiles that are only pictures their names as captions: the vortex's events, the
/// summon banners, and the worlds in the window that changes the world.
pub fn caption(els: &mut Vec<El>) {
    if let Some((id, size)) = open_banner().zip(crate::frame_size()) {
        if let Some(name) = summon::name(&Db::kept(&package_dir()), &id.to_string()) {
            title(els, id, &name, size);
        }
        return;
    }
    if &*class(scene()) == "13GachaTopScene" {
        let banners = banners();
        return write_captions(els, |e| Some(banners.iter().find(|b| b.0 == e.node)?.1.clone()));
    }
    if &*class(scene()) == "10WorldScene" {
        let db = Db::new(package_dir());
        for (id, picture) in worlds(&db) {
            els.iter_mut().filter(|e| e.s == picture).for_each(|e| e.s = name(&db, "world", &id));
        }
        return;
    }
    let tiles = tiles();
    let Some((.., kind, ids)) = tiles.first().filter(|t| t.2 != "quest" && class(scene()).contains("Gate")) else { return };
    let labels = folders(&Db::new(package_dir()), |f| f.labels(kind, ids));
    let prefix = PLACES.iter().find(|p| p.0 == *kind).map_or("", |p| p.4);
    let name = |e: &El| {
        let (_, id) = place(&tiles, e)?;
        labels[ids.iter().position(|i| *i == id)?].clone().or_else(|| cached_name(&format!("{prefix}{id}")))
    };
    write_captions(els, name);
}

/// The number of each world, and its picture in the window of the world map that changes the world.
fn worlds(db: &Db) -> Vec<(String, String)> {
    let rows = db.mst("WORLD", "9Pb24aSy");
    (1..10).filter_map(|id| Some((id.to_string(), format!("[{}_off]", field(&rows.get(&id.to_string()), "6RowZDu0").filter(|p| !p.is_empty())?)))).collect()
}

/// The world whose lands the world map shows; the game itself takes note of it only when one is entered.
fn shown_world(lands: &[i32]) -> Option<i32> {
    field(&Db::new(package_dir()).mst("LAND", "Esxe71j3").get(&lands.first()?.to_string()), "9Pb24aSy")?.parse().ok()
}

/// "ID name" of each summon banner on the open tab, by its button.
fn banners() -> Vec<(u64, String)> {
    let list = p(p(scene() + 0x5e0) + 0x30); // ActiveGachaData[]: +0x28 GachaMst (id +0x30), +0x40 its button
    let db = Db::kept(&package_dir());
    let one = |i: u64| {
        let data = p(p(list + 0x10) + 8 * i);
        let button = Some(p(data + 0x40)).filter(|b| *b != 0)?;
        let id: i32 = rd(p(data + 0x28) + 0x30)?;
        Some((button, format!("{id} {}", summon::name(&db, &id.to_string())?)))
    };
    (0..p(list).min(2000)).filter_map(one).collect()
}

fn write_captions(els: &mut Vec<El>, name: impl Fn(&El) -> Option<String>) {
    // In place of its picture (which may come later than its button), so that a window over the
    // tile hides both.
    for i in (0..els.len()).rev() {
        if let Some(s) = name(&els[i]) {
            let r = els[i].r;
            let picture = els.iter().rposition(|e| e.r.iter().zip(&r).all(|(a, b)| (a - b).abs() < 8.0)).unwrap_or(i);
            let caption = El { k: Kind::Text, r, s, node: els[i].node };
            if els[picture].s.starts_with('[') { els[picture] = caption } else { els.insert(picture + 1, caption) }
        }
    }
}

/// A button of the bar at the bottom of a page. One with a number on it ("7" free summons) shows that in place of its name:
/// then its place follows from two others.
fn button(screen: &str, id: &str, height: f32) -> Option<(f32, f32)> {
    let known: Vec<(f32, (f32, f32))> = FOOTER.iter().enumerate().filter_map(|(n, tab)| Some((n as f32, item(screen, &[tab]).filter(|p| p.1 > 0.9 * height)?))).collect();
    let n = FOOTER.iter().position(|tab| *tab == id)? as f32;
    if let Some(own) = known.iter().find(|k| k.0 == n) {
        return Some(own.1);
    }
    let (first, last) = (known.first()?, known.last().filter(|_| known.len() > 1)?);
    Some((first.1 .0 + (n - first.0) * (last.1 .0 - first.1 .0) / (last.0 - first.0), first.1 .1))
}

/// `to [KIND] NAME|ID`, or Home or a page behind it: go there from any menu or map. `to start`: to Home as the game starts.
pub fn to(finger: &mut Option<Finger>, q: &str) -> String {
    // Whether the game has not been at Home since its title.
    let mut starts = q.trim() == "start";
    let q = if starts { "home" } else { q };
    if let Some(name) = q.trim().strip_prefix("banner ") {
        return to_banner(finger, name);
    }
    // The Home of FFBE ReVision has no tiles for these: they are on the page of the items.
    if let Some(tab) = ["craft", "equipment"].into_iter().find(|t| crate::host::online() && t.eq_ignore_ascii_case(q.trim())) {
        return to_item_page(finger, tab);
    }
    // Home's tiles and tabs; world and vortex are places.
    let menu = TILES.iter().chain(&FOOTER).find(|t| t.eq_ignore_ascii_case(q.trim()) && !["world", "vortex"].contains(t));
    let way = menu.map_or_else(|| route(&Db::new(package_dir()), q), |t| vec![Step { kind: "menu", id: t.to_string(), name: t.to_string(), folder: false }]);
    let (menu, footer) = (menu.is_some(), menu.is_some_and(|t| FOOTER.contains(t)));
    let Some(goal) = way.last() else { return format!("!no place '{}'\n", q.trim()) };
    let locked = || {
        let names = way.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(" > ");
        let db = Db::new(package_dir());
        let opens = opens::told(&db, tour::switches(&db).as_ref(), &way);
        // One line: the rest of the answer is the screen.
        format!("!{} is not open (way: {names}){opens}\n", goal.name)
    };
    let vortex = way[0].id == VORTEX;
    let old_home = crate::host::online();
    let home_tile = if menu { &goal.id } else if old_home && vortex { "vortex" } else { "world" };
    let home_tile_suffix = format!("* {home_tile}");
    let locked_home_tile = format!("{home_tile} (locked)");
    // Its list has two halves with a button between them.
    let halves = way.iter().any(|s| s.name == "Chamber of the Fallen");
    // The places from which the way did not go on; the tile tapped last and where it was.
    let (mut left, mut tapped, mut waits) = (HashSet::new(), None, 0);
    // The place of the last tap, and how many before it left that place as it was.
    let mut before: Option<(_, u32)> = None;
    // The last dialog tapped: one that stays is no story ("Welcome!" of a shop).
    let mut told = String::new();
    // How often a folder was opened only to make the vortex's page anew, or by mistake, and whether
    // it is open.
    let (mut renewed, mut aside) = (0, false);
    // How often the button of the bar was tapped, and whether what lay over it was closed.
    let (mut pressed, mut cleared) = (0, false);
    let mut screen = crate::stable(250, 6000, 1500);
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(110) {
        if crate::frozen() {
            return "!frozen\n".into();
        }
        let (tiles, scene) = (tiles(), class(scene()).trim_start_matches(|c: char| c.is_ascii_digit()).to_string());
        starts &= scene != "HomeScene";
        let mut at: [i32; 4] = crate::location();
        if let Some(world) = tiles.first().filter(|_| scene == "WorldScene").and_then(|t| shown_world(&t.3)) {
            at[3] = world;
        }
        let here = (scene.clone(), at, tiles.iter().flat_map(|t| t.3.clone()).collect::<Vec<_>>());
        // The page of the vortex may sort its list again under the drawn tiles: then another folder opens.
        if scene == "GateDungeonScene" && renewed < 5 && tapped.as_ref().is_some_and(|(i, _)| tiles.first().is_some_and(|t| foreign(&way[*i], &t.3))) {
            (aside, tapped) = (true, None);
            renewed += 1;
        }
        let opened = tapped.as_ref().is_some_and(|(step, from)| {
            here != *from
                && match goal.kind {
                    "menu" if footer => false, // `arrived` knows its page
                    // The only dungeon of an event opens without a list of its own.
                    "dungeon" if !goal.folder => step + 2 >= way.len() && QUESTS.contains(&&*scene),
                    "town" => step + 1 == way.len() && entered(&from.0, &scene),
                    _ => step + 1 == way.len(),
                }
        });
        // The map moves to a town that was tapped before it asks whether to enter.
        if goal.kind == "town" && waits < 8 && tapped.as_ref().is_some_and(|(step, from)| step + 1 == way.len() && here != *from && scene == from.0) {
            waits += 1;
            screen = crate::stable(500, 3000, 0);
            continue;
        }
        if opened || arrived(goal, &scene, at) {
            return String::new();
        }
        // A page of the bar that does not come is not looked for in a circle.
        let bar = footer.then(|| bar(pressed, item(&screen, &["close", "Close", "return", "back", "cancel", "no"]).filter(|_| !cleared)));
        if let Some(Bar::Fail) = bar {
            if waits < 2 {
                waits += 1; // it may load
                screen = crate::stable(500, 3000, 0);
                continue;
            }
            return format!("!{} did not open: this page is {scene}\n", goal.id);
        }
        // The last tap changed nothing: it got lost, unless this goes on.
        let taps = before.as_ref().filter(|b| b.0 == here).map_or(0, |b| b.1 + 1);
        let lost = (1..=3).contains(&taps);
        let spot = here.clone();
        // What lies behind Home's tiles; the bar below them leads to the other pages.
        let carousel = scene == "HomeScene" && !footer;
        let item = |want: &[&str]| item(&screen, want);
        let home_point = || {
            if old_home {
                return item(&[home_tile, &home_tile_suffix]);
            }
            let [w, h] = crate::frame_size()?;
            item(&[home_tile]).filter(|p| crate::is_wide(w, h) || p.1 < 0.5 * h || (p.0 - 0.5 * w).abs() < 0.2 * w)
        };
        // A tile of the vortex may have the number of a dungeon on the map that it opens: there it is
        // another place than the one wanted. The map of an area lists the Farplane without showing it.
        let next = way.iter().enumerate().rev().find(|(_, s)| !(s.folder && scene == "ParadeAreaScene") && !farplane(s) && s.id.parse().is_ok_and(|id| tiles.iter().any(|t| t.2 == s.kind && t.3.contains(&id))));
        let half = item(&[crate::SCORN]).filter(|_| halves && (lost || !left.contains(crate::SCORN)));
        // A map with "skip" is only a scene of the story, which any tap here may start; the button
        // comes after a while. Any other map outside of towns is a quest that is on.
        let map = scene == "MapScene" && item(&["townmenu", "skip"]).is_none();
        let tap = if map && before.is_some() && waits < 4 {
            waits += 1;
            screen = crate::stable(500, 3000, 0);
            continue;
        } else if map || scene.contains("Battle") {
            return "!finish or leave this quest first\n".into();
        } else if let Some(p) = item(&["skip", "»*", "tuto_close*"]).filter(|_| told != screen) {
            told = screen.clone();
            p
        } else if let Some(p) = item(&["yes"]).filter(|_| match &*scene {
            "TownConfirmScene" => goal.kind == "town" && tapped.is_some(),
            _ => screen.contains("Return to the Home screen?"), // out of a town
        }) {
            p
        } else if ["StartupScene", "PostStartupScene", "LoginScene", "DownloadScene", "DownloadSequencePopup", "TitleDownloadScene"].contains(&&*scene) {
            starts = true;
            screen = crate::stable(500, 3000, 0);
            continue; // the game starts
        } else if for_player(&scene, &screen, tapped.is_some(), starts) {
            return String::new();
        } else if let Some(p) = item(&["ok", "yes"]).filter(|_| scene == "DlcConfirmScene") {
            p // a download, which the game needs to go on
        } else if let Some([w, h]) = crate::frame_size().filter(|_| scene == "TitleScene") {
            starts = true;
            (0.5 * w, 0.65 * h) // clear of its buttons
        } else if let Some(p) = item(&["return"]).filter(|_| aside && scene != "GateScene") {
            aside = false;
            p
        } else if waits < 8 && !tiles.is_empty() && !scan(View::All).is_ok_and(|(_, cx)| cx.out.iter().any(|e| place(&tiles, e).is_some())) {
            // The list or map is still being drawn.
            waits += 1;
            screen = crate::stable(500, 3000, 0);
            continue;
        } else if let Some(p) = item(&["close"]).filter(|_| scene == "WorldScene" && way[0].id == at[3].to_string()) {
            p // the window that changes the world lies over the lands
        } else if scene == "GateScene" && farplane(goal) {
            match item(&[FARPLANE.1]).filter(|_| taps < 4) {
                Some(p) => {
                    tapped = Some((way.len() - 1, here));
                    p
                }
                None if waits < 4 && taps < 4 => {
                    waits += 1;
                    screen = crate::stable(500, 3000, 0);
                    continue;
                }
                None => return locked(),
            }
        } else if let Some(p) = unfilter(&screen, next.is_some()).filter(|_| vortex && way.len() > 1 && scene.starts_with("Gate") && taps < 4) {
            p
        } else if let Some((i, step)) = next {
            let goal = step.id.parse().ok().map(|id| (step.kind, id));
            match reach(finger, &|e| place(&tiles, e).map(|p| Some(p) == goal)) {
                Some(_) if self::tiles() != tiles => {
                    // The page made or sorted its list anew meanwhile: that tile is another one now.
                    screen = crate::stable(250, 3000, 0);
                    continue;
                }
                Some(p) => {
                    tapped = Some((i, here));
                    p
                }
                None if half.is_some() => {
                    left.insert(crate::SCORN.into());
                    half.unwrap_or_default()
                }
                None => {
                    // Its own tab of the vortex first.
                    let own = tab(step.id.parse().unwrap_or(0)).filter(|t| scene == "GateScene" && (lost || !left.contains(*t)));
                    if own.is_none() && waits < 3 {
                        // The tiles of the last tab may still be sliding out.
                        waits += 1;
                        screen = crate::stable(400, 3000, 0);
                        continue;
                    }
                    let tab = own.or_else(|| TABS.into_iter().find(|t| !left.contains(*t))).filter(|_| scene == "GateScene");
                    let Some((tab, p)) = tab.and_then(|t| Some((t, item(&[t])?))) else { return locked() };
                    left.insert(tab.to_string());
                    p
                }
            }
        } else if scene == "ParadeDungeonScene" && goal.kind == "quest" && tapped.as_ref().is_some_and(|t| t.0 + 2 >= way.len()) {
            // Dark Visions: a stage is known by its name only.
            let label = scan(View::All).ok().and_then(|(_, cx)| label(&cx.out, &goal.name, crate::parent));
            match reach(finger, &|e| (e.k == Kind::Text && Some(e.node) == label).then_some(true)).filter(|_| taps < 4) {
                Some(p) => {
                    tapped = Some((way.len() - 1, here));
                    p
                }
                None if waits < 4 => {
                    waits += 1;
                    screen = crate::stable(500, 3000, 0);
                    continue;
                }
                None => return locked(),
            }
        } else if scene == "WorldScene" && way[0].kind == "world" && !vortex && way[0].id != at[3].to_string() {
            let picture = worlds(&Db::new(package_dir())).into_iter().find(|w| w.0 == way[0].id).map(|w| w.1);
            // The picture lies on its button; that of a closed world is not one to tap.
            let tile = |e: &El| if Some(&e.s) == picture.as_ref() { Some(true) } else { (e.k == Kind::Touch).then_some(false) };
            match item(&["worldchoice"]).or_else(|| reach(finger, &tile)).filter(|_| taps < 4) {
                Some(p) => p,
                None if waits < 8 && taps < 4 => {
                    // Clouds and an airship pass over a world that was just entered.
                    waits += 1;
                    screen = crate::stable(500, 3000, 0);
                    continue;
                }
                None => return locked(),
            }
        } else if let Some((tab, doors)) = tiles.first().filter(|_| scene == "GateScene" && renewed < 5).and_then(|t| dropped(&way, &t.3)) {
            let door = |e: &El| place(&tiles, e).map(|(_, id)| doors.contains(&id));
            let on = screen.lines().any(|l| l.ends_with(&format!(" {tab} +selected")));
            let Some(p) = (if on { reach(finger, &door) } else { item(&[tab]) }).filter(|_| taps < 4 && self::tiles() == tiles) else {
                if waits < 3 {
                    // The tiles of the last tab may still be sliding out, or the list is a new one.
                    waits += 1;
                    screen = crate::stable(400, 3000, 0);
                    continue;
                }
                return locked();
            };
            (aside, tapped) = (on, None);
            renewed += u32::from(on);
            p
        } else if let Some(p) = item(&["sp_dungeon"]).filter(|_| vortex) {
            p
        } else if let Some(p) = half {
            left.insert(crate::SCORN.into());
            p
        } else if let Some(Bar::Clear(p)) = bar {
            (cleared, pressed) = (true, 1);
            p
        } else if let Some(p) = crate::frame_size().filter(|_| footer).and_then(|[_, h]| button(&screen, &goal.id, h)).or_else(|| item(&["home"]).filter(|_| goal.id == "home" && footer)) {
            pressed += 1;
            tapped = Some((0, here));
            p
        } else if let Some(p) = carousel.then(home_point).flatten() {
            if !left.insert(scene.clone()) && !lost {
                return locked();
            }
            tapped = menu.then_some((0, here));
            p
        } else if carousel && (item(&[&locked_home_tile]).is_some() || waits >= 12 && TILES.iter().any(|t| item(&[t]).is_some())) {
            return locked(); // or all around the carousel: other locked tiles have no name
        } else if carousel && waits < 12 {
            // The carousel appears seconds after the rest; only its middle tile opens. (The wide
            // picture has all tiles in a row, and each opens.)
            waits += 1;
            if let Some([w, h]) = crate::frame_size().filter(|[w, h]| !crate::is_wide(*w, *h) && TILES.iter().any(|t| item(&[t]).is_some())) {
                crate::mark();
                crate::gesture(finger, (0.7 * w, 0.68 * h), (0.3 * w, 0.68 * h), 300);
                screen = crate::stable(250, 6000, 1500);
            } else {
                screen = crate::stable(500, 6000, 0);
            }
            continue;
        } else if let Some([w, h]) = crate::frame_size().filter(|_| ["Result", "WaveResult", "RaidResult", "MissionResult", "Sublimation", "UnitExClassUp", "UnitGet"].iter().any(|s| scene.starts_with(s))) {
            // The results of a quest: several pages of one scene, some without a button; also the
            // show of an awakening.
            item(&UP).unwrap_or((0.5 * w, 0.8 * h))
        } else if waits < if scene == "HomeScene" { 12 } else { 4 } && item(&UP).is_none() {
            // The way out may still have to appear, like "Next" after a summon, or all of Home
            // after the start of the game.
            waits += 1;
            screen = crate::stable(500, 3000, 0);
            continue;
        } else {
            // Up; a second time from the same map means that the way does not exist, from
            // another screen that it leads in a circle.
            let ways: &[&str] = match left.insert(format!("{here:?}")) || lost {
                true => &UP,
                false if tiles.is_empty() => &["home", "menu"],
                false => return locked(),
            };
            let Some(p) = item(ways) else { return format!("!no way out of {scene}\n") };
            p
        };
        waits = 0;
        before = Some((spot, taps));
        crate::mark();
        let r = crate::gesture(finger, tap, tap, 60);
        if r.starts_with('!') {
            return r;
        }
        screen = crate::stable(250, 6000, 1500);
    }
    "!the way took too long\n".into()
}

/// Whether a question is open that only the player can answer: after the tap on a place, or as the game `starts`, like the
/// one whether to go on with a quest that was broken off.
fn for_player(scene: &str, screen: &str, tapped: bool, starts: bool) -> bool {
    scene == "ConfirmScene" && tapped || starts && scene != "DlcConfirmScene" && crate::asks(screen)
}

/// What to do for a page of the bar.
#[derive(Debug, PartialEq)]
enum Bar { Press, Clear((f32, f32)), Fail }

/// `pressed`: how often its button was tapped and the page did not come; `close`: the way out of what may lie
/// over the bar. That is closed once, for one more tap.
fn bar(pressed: u32, close: Option<(f32, f32)>) -> Bar {
    match close {
        _ if pressed < 2 => Bar::Press,
        Some(p) => Bar::Clear(p),
        None => Bar::Fail,
    }
}

/// Where to tap for the first of the wanted items on a screen. "text*" matches a label containing
/// the text and "* text" matches an enabled item ending in that word or phrase.
fn item(screen: &str, want: &[&str]) -> Option<(f32, f32)> {
    want.iter().find_map(|w| screen.lines().skip(1).filter_map(|l| {
        let v: Vec<&str> = l.trim_end_matches(" +selected").splitn(4, ' ').collect();
        let text = *v.get(3)?;
        (text == *w
            || w.strip_suffix('*').is_some_and(|part| text.contains(part))
            || w.strip_prefix('*').is_some_and(|end| !text.starts_with('~') && text.ends_with(end)))
            .then(|| Some((v[1].parse().ok()?, v[2].parse().ok()?)))?
    }).next())
}

/// Where to tap to choose a season in the menu of the vortex or of the summons, which stays as the
/// player left it: its entry in the open menu, else the menu's button unless that names it already.
fn choose(screen: &str, season: &str) -> Option<(f32, f32)> {
    let menu = || item(screen, &["\u{25bc}*"]).filter(|_| item(screen, &[&format!("{season} \u{25bc}")]).is_none());
    item(screen, &[&format!("{season} (*")]).or_else(menu)
}

/// Where to tap so that the vortex lists every event. `listed`: a tile of the way is there already.
fn unfilter(screen: &str, listed: bool) -> Option<(f32, f32)> {
    // The open menu lies over the tiles.
    choose(screen, "All Events").filter(|_| !listed || item(screen, &["All Events (*"]).is_some())
}

/// Open the page of the items, and from there this one.
fn to_item_page(finger: &mut Option<Finger>, tab: &str) -> String {
    // The list of equipment has no page of its own: it is the one of all lists of items.
    if class(scene()).to_ascii_lowercase().ends_with(&format!("{tab}topscene")) {
        return String::new();
    }
    let there = || class(scene()).ends_with("ItemTopScene");
    let r = if there() { String::new() } else { to(finger, "item") };
    if !r.is_empty() {
        return r;
    }
    const TAPS: u32 = 4;
    for n in 0..=TAPS {
        let screen = crate::stable(250, 6000, 1500);
        if !there() {
            return String::new();
        }
        if let Some(at) = tab_at(&screen, tab).filter(|_| n < TAPS) {
            crate::mark();
            let r = crate::gesture(finger, at, at, 60);
            if r.starts_with('!') {
                return r;
            }
        }
    }
    format!("!the page of the items does not open {tab}\n")
}

/// Where the button is whose name begins like this, whatever its case.
fn tab_at(screen: &str, tab: &str) -> Option<(f32, f32)> {
    let mut rows = screen.lines().skip(1).map(|l| l.splitn(4, ' ').collect::<Vec<_>>());
    let row = rows.find(|r| r.get(3).is_some_and(|l| l.to_lowercase().starts_with(tab)))?;
    Some((row[1].parse().ok()?, row[2].parse().ok()?))
}

/// `to banner NAME|ID`: open the page of a summon banner.
fn to_banner(finger: &mut Option<Finger>, q: &str) -> String {
    if crate::host::online() {
        return format!("!{}\n", crate::data::NO_RULES);
    }
    let Some([id, name, season, tab]) = summon::listed(&Db::new(package_dir()), q) else { return format!("!no banner '{}'\n", q.trim()) };
    if class(scene()).ends_with("GachaDetailScene") && open_banner().is_some_and(|b| b.to_string() == id) {
        return String::new();
    }
    let r = if class(scene()).ends_with("GachaTopScene") { String::new() } else { to(finger, "gacha") };
    if !r.is_empty() {
        return r;
    }
    let mut tabs = [&*tab, "pay", "free", "limited"].into_iter();
    let mut missed = 0;
    for _ in 0..8 {
        let screen = crate::stable(250, 6000, 1500);
        let banners = banners();
        let is = |b: &(u64, String)| b.1.split(' ').next() == Some(&id);
        let tile = |e: &El| banners.iter().find(|b| b.0 == e.node && e.k == Kind::Touch).map(is);
        let tap = if let Some(p) = reach(finger, &tile) {
            crate::mark();
            return crate::gesture(finger, p, p, 60);
        } else if banners.iter().any(is) {
            // Its button is disabled, or a window lies over it.
            let off = scan(View::All).is_ok_and(|(_, cx)| cx.out.iter().any(|e| e.k == Kind::Off && banners.iter().any(|b| b.0 == e.node && is(b))));
            missed += 1;
            if !off && missed < 3 {
                continue; // drags get lost when the machine is busy
            }
            return format!("!{id} {name} {}\n", if off { "is used up" } else { "is covered: close the window first" });
        } else if let Some(p) = choose(&screen, &season) {
            p
        } else if let Some(p) = tabs.find_map(|t| item(&screen, &[t])) {
            p
        } else {
            break;
        };
        crate::mark();
        let r = crate::gesture(finger, tap, tap, 60);
        if r.starts_with('!') {
            return r;
        }
    }
    format!("!{id} {name} is not listed (menu: {season})\n")
}

/// Whether a town is open after the tap on it: not the page from which it was tapped, nor the question before it.
fn entered(from: &str, scene: &str) -> bool {
    ![from, "TownConfirmScene"].contains(&scene)
}

/// Whether the game is at the end of the way already.
fn arrived(goal: &Step, scene: &str, at: [i32; 4]) -> bool {
    let id = goal.id.parse().unwrap_or(-1);
    match goal.kind {
        "world" if goal.id == VORTEX => scene == "GateScene",
        "world" => scene == "WorldScene" && at[3] == id,
        "land" => scene == "LandScene" && at[2] == id,
        "area" => scene == "AreaScene" && at[1] == id,
        "dungeon" => QUESTS.contains(&scene) && at[0] == id,
        "menu" if goal.id == "arena" && scene == "RbRankingScene" => true,
        "menu" => scene.eq_ignore_ascii_case(&format!("{}{}", goal.id, if goal.id == "home" { "Scene" } else { "TopScene" })),
        _ => false,
    }
}

/// The first line of a label with this text. Each line of a long text is a node of its own; they
/// follow each other under one parent.
fn label(els: &[El], text: &str, parent: impl Fn(&El) -> u64) -> Option<u64> {
    let texts: Vec<_> = els.iter().filter(|e| e.k == Kind::Text).collect();
    let lines = texts.chunk_by(|a, b| parent(a) == parent(b));
    lines.filter(|l| l.iter().map(|e| e.s.as_str()).collect::<Vec<_>>().join(" ") == text).map(|l| l[0].node).next()
}

/// The point to tap for a tile, scrolled into view; None when it is not on this screen. `tile`
/// tells whether a drawn element is the wanted tile; None: no tile.
fn reach(finger: &mut Option<Finger>, tile: &dyn Fn(&El) -> Option<bool>) -> Option<(f32, f32)> {
    // A drag may be lost while the list still moves: try again when nothing moved.
    let (mut last, mut lost) = (None, 0);
    for _ in 0..40 {
        let find = |view| {
            let (_, cx) = scan(view).ok()?;
            let i = cx.out.iter().position(|e| tile(e) == Some(true))?;
            let at = crate::tap_point(&cx.out[i]);
            // A smaller button drawn over it would take the tap.
            let covered = cx.out[i + 1..].iter().any(|b| matches!(b.k, Kind::Touch | Kind::Off) && tile(b).is_none() && crate::contains(&b.r, at) && crate::area(&b.r) < 0.25 * crate::page(cx.fw, cx.fh));
            Some((at, !covered && crate::contains(&[0.0, 0.0, cx.fw, cx.fh], at)))
        };
        let (at, _) = find(View::All)?;
        lost += i32::from(last == Some(at));
        last = Some(at);
        if lost < 3 && crate::pan(finger, at) {
            crate::stable(200, 3000, 0);
            continue;
        }
        return find(View::Screen).filter(|f| f.1).map(|f| f.0);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_behind_the_items_is_found_by_its_name() {
        let screen = "ItemTopScene 900 1600\n0 90 90 return\n1 450 300 Equipment 45\n2 450 500 ~craft\n3 450 700 Crafting\n";
        assert_eq!([tab_at(screen, "equipment"), tab_at(screen, "craft"), tab_at(screen, "espers")], [Some((450.0, 300.0)), Some((450.0, 700.0)), None]);
    }

    #[test]
    fn a_question_as_the_game_starts_is_left_to_the_player() {
        let page = |scene: &str, button: &str| format!("{scene} 900 1600\n0 450 700 Resume the quest?\n1 250 900 {button}\n");
        let left = |scene: &str, button: &str, starts| for_player(scene, &page(scene, button), false, starts);
        assert_eq!([left("ConfirmScene", "no", true), left("NoticeScene", "ok", true), left("DlcConfirmScene", "cancel", true), left("ConfirmScene", "no", false)], [true, false, false, false]);
    }

    #[test]
    fn a_town_is_open_when_its_map_is() {
        assert_eq!(["AreaScene", "TownConfirmScene", "MapScene"].map(|scene| entered("AreaScene", scene)), [false, false, true]);
        assert_eq!(["GateScene", "MapScene"].map(|scene| entered("GateScene", scene)), [false, true]);
    }

    #[test]
    fn the_page_of_a_banner_has_one_title() {
        let el = |s: &str| El { k: Kind::Text, r: [0.0; 4], s: s.into(), node: 0 };
        let mut els = vec![el("[11f9a39d]"), el("Weekly Free Summon"), el("free"), el("Weekly Free Summon")];
        title(&mut els, 9200009, "Weekly Free Summon", [900.0, 1552.0]);
        assert_eq!(els.iter().map(|e| e.s.as_str()).collect::<Vec<_>>(), ["free", "9200009 Weekly Free Summon"]);
    }

    #[test]
    fn a_label_with_two_lines_is_found_by_its_whole_text() {
        // The parent is the node without its last digit.
        let el = |node, k, s: &str| El { k, r: [0.0; 4], s: s.into(), node };
        let els = [
            el(10, Kind::Text, "Domain of Water and Darkness"),
            el(20, Kind::Text, "Domain of Water and"),
            el(21, Kind::Text, "Darkness 12"),
            el(35, Kind::Img, "[dungeon_plate1]"),
            el(30, Kind::Text, "Domain of Water and"),
            el(31, Kind::Text, "Darkness 1"),
            el(40, Kind::Text, "Quest 1-1"),
        ];
        let find = |text| label(&els, text, |e| e.node / 10);
        assert_eq!(find("Domain of Water and Darkness 1"), Some(30));
        assert_eq!(find("Domain of Water and Darkness"), Some(10));
        assert_eq!(find("Quest 1-1"), Some(40));
        assert_eq!(find("Darkness 1"), None, "only a part of a label");
    }

    #[test]
    fn a_caption_takes_the_place_of_the_picture() {
        let el = |k, s: &str| El { k, r: [0.0, 400.0, 900.0, 700.0], s: s.into(), node: 5 };
        let mut els = vec![el(Kind::Touch, ""), el(Kind::Cover, ""), el(Kind::Img, "[event_1]")];
        write_captions(&mut els, |e| (e.k == Kind::Touch).then(|| "1 Raid Summon".into()));
        assert_eq!(els.iter().map(|e| e.s.as_str()).collect::<Vec<_>>(), ["", "", "1 Raid Summon"]);
    }

    #[test]
    fn a_season_of_the_vortex_gives_way_to_all_events() {
        let season = "GateDungeonScene\n0 40 40 return\n1 700 250 Permanent \u{25bc}\n2 450 700 Monthly Fortune Hunt\n";
        assert_eq!(unfilter(season, false), Some((700.0, 250.0)));
        assert_eq!(unfilter(season, true), None, "the season has the wanted event");
        let open = "GateDungeonScene\n0 700 250 Permanent \u{25bc}\n1 700 330 All Events (177)\n2 700 390 Permanent (3)\n";
        assert_eq!(unfilter(open, false), Some((700.0, 330.0)));
        assert_eq!(unfilter(open, true), Some((700.0, 330.0)), "the open menu lies over the events");
        assert_eq!(unfilter(&season.replace("Permanent", "All Events"), false), None);
    }

    #[test]
    fn a_page_of_the_bar_is_known_by_its_scene() {
        let at = |id: &str, scene: &str| arrived(&Step { kind: "menu", id: id.into(), name: String::new(), folder: false }, scene, [0; 4]);
        assert!(at("home", "HomeScene") && at("unit", "UnitTopScene") && at("gacha", "GachaTopScene"));
        assert!(!at("unit", "HomeScene") && !at("gacha", "GachaDetailScene"));
        assert!(at("arena", "RbRankingScene"));
    }

    #[test]
    fn a_page_of_the_bar_that_does_not_come_is_given_up() {
        assert_eq!([0, 1, 2].map(|n| bar(n, None)), [Bar::Press, Bar::Press, Bar::Fail]);
        let (mut pressed, mut cleared, mut taps) = (0, false, Vec::new());
        loop {
            match bar(pressed, (!cleared).then_some((1.0, 2.0))) {
                Bar::Press => (pressed, taps) = (pressed + 1, [taps, vec!["gacha"]].concat()),
                Bar::Clear(_) => (pressed, cleared, taps) = (1, true, [taps, vec!["close"]].concat()),
                Bar::Fail => break,
            }
        }
        assert_eq!(taps, ["gacha", "gacha", "close", "gacha"]);
    }

    #[test]
    fn a_button_of_the_bar_with_a_number_on_it_is_found_beside_the_others() {
        // Home on 2026-12-31, with seven free summons.
        let home = "HomeScene 900 1600\n9 819 1150 mail\n10 239 1521 unit\n11 379 1521 item\n12 520 1521 shop\n13 660 1521 7\n14 801 1521 friend\n15 98 1521 home\n";
        let at = |screen: &str, id: &str| button(screen, id, 1600.0).map(|p| (p.0.round(), p.1));
        assert_eq!(at(home, "gacha"), Some((660.0, 1521.0)));
        assert_eq!(at(home, "shop"), Some((520.0, 1521.0)));
        assert_eq!(at(&home.replace("14 801 1521 friend", "14 801 1521 2"), "friend").map(|p| p.0 > 790.0 && p.0 < 812.0), Some(true));
        assert_eq!(at("ShopScene 900 1600\n0 520 300 shop\n1 90 1521 home\n", "gacha"), None, "one alone tells no distance");
        assert_eq!(at("MapScene 900 1600\n", "gacha"), None);
    }

    #[test]
    fn home_tiles_can_be_labeled_with_orb_counts() {
        let screen = "HomeScene 900 1600\n0 120 1310 ~0/10 arena\n1 109 1310 remaining 52:32 0/10 arena\n2 320 1327 10/10 vortex\n3 582 1327 world\n";
        assert_eq!(item(screen, &["arena", "* arena"]), Some((109.0, 1310.0)));
        assert_eq!(item(screen, &["vortex", "* vortex"]), Some((320.0, 1327.0)));
        assert_eq!(item(screen, &["world", "* world"]), Some((582.0, 1327.0)));
    }

    #[test]
    fn a_hidden_dungeon_tells_how_it_opens() {
        let told = hidden("fought in Lanzelt Mountains - Demon's Den, Trial of the Ice Demon");
        assert!(told.starts_with("; Lanzelt Mountains is hidden, to open it: in Wolfsfang Peak"), "{told}");
        assert!(!HIDDEN.iter().any(|h| h.1.contains('\n')), "one line, the next would count as the screen");
        let goddess = hidden("fought in The Isolated Goddess, Trial of the Goddess");
        assert!(goddess.starts_with("; Lordless Castle Interior is hidden, to open it: in Duggle Village"), "{goddess}");
        assert_eq!(hidden("fought in Siren's Tower - Top Floor, Bewitcher's Trial"), "");
    }

    #[test]
    fn pictures_of_home_name_their_tile_in_every_season() {
        assert_eq!(["december-espers-left", "world-base", "december-world", "christmas", "home-bg"].map(tile), [Some("espers"), Some("world"), Some("world"), None, None]);
    }

    #[test]
    fn the_way_to_a_place_names_every_step() {
        let g = crate::data::tests::game("route");
        let text = |f: &str, rows: &[(&str, &str)]| {
            let s: String = rows.iter().map(|(k, v)| format!("{{\"key\":\"MST_{k}\",\"v\":[\"{v}\"]}}\n")).collect();
            g.write(&format!("data/static/text_decoded/F_TEXT_{f}.ndjson"), &s);
        };
        let mst = |f: &str, s: &str| g.write(&format!("data/static/mst_decoded/F_{f}_MST.ndjson"), s);
        text("WORLD_NAME", &[("DUNGEONS_NAME_1", "Lapis"), ("DUNGEONS_NAME_2", "Dimensional Vortex")]);
        text("LAND_NAME", &[("LAND_NAME_11", "Grandshelt")]);
        text("AREA_NAME", &[("AREA_NAME_111", "Grandshelt Isles"), ("AREA_NAME_725", "The Gathering"), ("AREA_NAME_729", "A Promise Beyond Time"), ("AREA_NAME_218", "Cactuar Dunes"), ("AREA_NAME_950", "Daily Challenge"), ("AREA_NAME_1044", "Daily Challenge")]);
        text("DUNGEON_NAME", &[("DUNGEONS_NAME_72902", "Earth Shrine"), ("DUNGEONS_NAME_11101", "Earth Shrine"), ("DUNGEONS_NAME_21801", "Desert"), ("DUNGEONS_NAME_21802", "Quest of Doom"), ("DUNGEONS_NAME_21803", "Vortex Dungeon 1"), ("DUNGEONS_NAME_95301", "Domain of Fire"), ("DUNGEONS_NAME_95302", "Phantom Domain"), ("DUNGEONS_NAME_96001", "Cruel Creations")]);
        text("TOWN_NAME", &[("TOWN_NAME_1101", "Town of Mitra"), ("TOWN_NAME_9001", "Farplane")]);
        text("MISSION", &[("MISSION_NAME_1110102", "Earth Shrine - Exit"), ("MISSION_NAME_7290201", "Mitra Under Siege")]);
        mst("WORLD", "{\"9Pb24aSy\":\"1\"}\n{\"9Pb24aSy\":\"2\"}\n");
        mst("LAND", "{\"Esxe71j3\":\"11\",\"9Pb24aSy\":\"1\"}\n");
        mst("AREA", "{\"uv60hgDW\":\"111\",\"9Pb24aSy\":\"1\",\"Esxe71j3\":\"11\"}\n{\"uv60hgDW\":\"729\",\"9Pb24aSy\":\"2\",\"Esxe71j3\":\"21\"}\n{\"uv60hgDW\":\"218\",\"9Pb24aSy\":\"2\",\"Esxe71j3\":\"21\"}\n{\"uv60hgDW\":\"950\",\"9Pb24aSy\":\"2\"}\n{\"uv60hgDW\":\"1044\",\"9Pb24aSy\":\"2\"}\n");
        g.write("rules/event_archive.json", r#"{"events": [{"area": "1044", "name": "Daily Challenge"}]}"#);
        mst(
            "DUNGEON",
            "{\"U9iHsau3\":\"96001\",\"9Pb24aSy\":\"2\",\"uv60hgDW\":\"960\"}\n{\"U9iHsau3\":\"95301\",\"9Pb24aSy\":\"2\",\"uv60hgDW\":\"953\"}\n{\"U9iHsau3\":\"95302\",\"9Pb24aSy\":\"2\",\"uv60hgDW\":\"953\"}\n{\"U9iHsau3\":\"72902\",\"9Pb24aSy\":\"2\",\"uv60hgDW\":\"729\"}\n{\"U9iHsau3\":\"11101\",\"9Pb24aSy\":\"1\",\"Esxe71j3\":\"11\",\"uv60hgDW\":\"111\"}\n{\"U9iHsau3\":\"21801\",\"9Pb24aSy\":\"2\",\"uv60hgDW\":\"218\"}\n{\"U9iHsau3\":\"21802\",\"9Pb24aSy\":\"2\",\"uv60hgDW\":\"218\"}\n{\"U9iHsau3\":\"21803\",\"9Pb24aSy\":\"2\",\"uv60hgDW\":\"218\"}\n",
        );
        mst("TOWN", "{\"Gh92V3Tx\":\"1101\",\"9Pb24aSy\":\"1\",\"Esxe71j3\":\"11\",\"uv60hgDW\":\"111\"}\n{\"Gh92V3Tx\":\"9001\",\"9Pb24aSy\":\"1\",\"Esxe71j3\":\"11\",\"uv60hgDW\":\"111\"}\n");
        mst(
            "MISSION",
            "{\"qo3PECw6\":\"1110102\",\"9Pb24aSy\":\"1\",\"Esxe71j3\":\"11\",\"uv60hgDW\":\"111\",\"U9iHsau3\":\"11101\"}\n{\"qo3PECw6\":\"7290201\",\"9Pb24aSy\":\"2\",\"uv60hgDW\":\"729\",\"U9iHsau3\":\"72902\"}\n",
        );
        g.write(
            "rules/event_banner_tree.json",
            r#"{"roots": [{"area_id": "725", "parent_id": "story", "tab": 0}, {"area_id": "726", "parent_id": "family", "tab": 0}], "parents": {
                "story": {"area_id": "725", "label": "Story Events", "children": [{"area_id": "729", "dungeon_id": "72901", "parent_id": "campaign_729", "label": "A Promise Beyond Time"}]},
                "family": {"area_id": "726", "label": "Dark Visions", "children": [{"area_id": "953", "dungeon_id": "95301", "label": "Dark Visions"}, {"area_id": "960", "dungeon_id": "96001", "parent_id": "campaign_960"}]},
                "campaign_960": {"area_id": "960", "label": "Creations", "children": [{"area_id": "960", "dungeon_id": "96002"}]},
                "campaign_953": {"area_id": "953", "label": "Visions", "children": [{"area_id": "953", "dungeon_id": "95301"}, {"area_id": "953", "dungeon_id": "95302"}]},
                "campaign_729": {"area_id": "729", "label": "A Promise Beyond Time", "children": [{"area_id": "729", "dungeon_id": "72901"}, {"area_id": "729", "dungeon_id": "72902"}]}}}"#,
        );
        let db = Db::new(g.to_string());
        let way = |q: &str| route(&db, q).iter().map(|s| format!("{} {} {}", s.kind, s.id, s.name)).collect::<Vec<_>>().join(" > ");
        let up = "world 1 Lapis > land 11 Grandshelt > area 111 Grandshelt Isles";
        assert_eq!(way("earth shrine"), format!("{up} > dungeon 11101 Earth Shrine"), "the story place before its vortex copy");
        assert_eq!(way("mitra"), format!("{up} > town 1101 Town of Mitra"), "a story place that fits less well before a vortex one");
        assert_eq!(way("Earth Shrine - Exit"), format!("{up} > dungeon 11101 Earth Shrine > quest 1110102 Earth Shrine - Exit"));
        assert_eq!(way("land grandshelt"), "world 1 Lapis > land 11 Grandshelt");
        assert_eq!(way("town of mitra"), way("town mitra"), "a name that starts with a kind");
        assert_eq!(way("quest of doom"), "world 2 Dimensional Vortex > area 218 Cactuar Dunes > dungeon 21802 Quest of Doom");
        assert_eq!(way("quest 21802"), way("quest of doom"), "a quest by the number that `i quest` shows");
        assert_eq!(way("nowhere"), "");
        let vortex = "world 2 Dimensional Vortex";
        assert_eq!(way("Vortex"), vortex);
        assert_eq!(way("farplane"), format!("{vortex} > town 9001 Farplane"), "not on the map of the area that its row names");
        assert_eq!(way("daily challenge"), format!("{vortex} > area 1044 Daily Challenge"), "the copy that is open");
        assert_eq!(way("cactuar dunes"), format!("{vortex} > area 218 Cactuar Dunes"), "a tile of the vortex itself");
        assert_eq!(way("story events"), format!("{vortex} > area 725 Story Events"));
        assert_eq!(way("promise beyond"), format!("{vortex} > area 725 Story Events > dungeon 72901 A Promise Beyond Time"));
        let visions = format!("{vortex} > area 726 Dark Visions");
        assert_eq!(way("phantom domain"), format!("{visions} > dungeon 95301 Dark Visions > dungeon 95302 Phantom Domain"), "a tile that opens a map");
        assert_eq!(way("domain of fire"), format!("{visions} > dungeon 95301 Domain of Fire"));
        assert!(!way("dungeon 96001").contains("96002"), "a tile that opens a folder is no dungeon of a map");
        folders(&db, |f| {
            assert_eq!(f.labels("area", &[725, 218]), [Some("Story Events".into()), None]);
            assert_eq!(f.labels("dungeon", &[72901]), [Some("A Promise Beyond Time".into())], "the folder's tile");
            assert_eq!(f.labels("dungeon", &[72901, 72902]), [None, None], "the dungeons in it");
        });
        assert_eq!(way("mitra under siege"), format!("{vortex} > area 725 Story Events > dungeon 72901 A Promise Beyond Time > dungeon 72902 Earth Shrine > quest 7290201 Mitra Under Siege"));
    }
}
