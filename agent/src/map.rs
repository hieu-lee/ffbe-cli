//! Exploration maps (towns, dungeons): the live collision grid, the player's tile and the
//! map events, read from the game's MapManager.

use crate::{game_base, p, rd};
use std::collections::VecDeque;

const MAP_MANAGER: u64 = 0x3a6ebf0; // MapManager::shared() instance
const MM_DATA: u64 = 0x2540; // MapData*
const MM_PLAYER: u64 = 0x2720; // MapCharacter*
pub const TILE: f32 = 58.0; // map pixels per tile

pub struct Map {
    /// Identity of the loaded map (its MapData object); changes when an exit is taken.
    pub id: u64,
    pub w: i32,
    pub h: i32,
    /// Collision grid, read only when asked for (it costs w*h memory reads).
    blocked: Vec<bool>,
    pub player: (i32, i32),
    pub moving: bool,
    pub events: Vec<Event>,
    /// Tiles that block without being in `blocked`: opened chests, barriers that the story clears
    /// later, and all tiles of a solid event that is larger than one (it is in `events` too).
    shut: Vec<(i32, i32)>,
}

/// Something on the map: a person, a door, a shop ..
pub struct Event {
    /// "npc", "chest", "goal" .. (see `kind`).
    kind: &'static str,
    /// A name that tells more: what the minimap's sign beside it says ("item shop", "side quest"),
    /// or "locked chest".
    what: Option<&'static str>,
    pub at: (i32, i32),
    /// Blocks movement.
    solid: bool,
}

impl Event {
    pub fn name(&self) -> &'static str {
        self.what.unwrap_or(self.kind)
    }
}

/// Path -> runs of one direction for `mv`: [(1,0),(2,0),(2,1)] from (0,0) -> ["r2", "d1"].
pub fn runs(from: (i32, i32), path: &[(i32, i32)]) -> Vec<String> {
    let mut runs: Vec<(char, i32)> = Vec::new();
    let mut prev = from;
    for t in path {
        let d = match (t.0 - prev.0, t.1 - prev.1) {
            (0, -1) => 'u',
            (0, 1) => 'd',
            (-1, 0) => 'l',
            _ => 'r',
        };
        match runs.last_mut() {
            Some(r) if r.0 == d => r.1 += 1,
            _ => runs.push((d, 1)),
        }
        prev = *t;
    }
    runs.into_iter().map(|(d, n)| format!("{d}{n}")).collect()
}

/// Event type (F_MAP_OBJECT_MST) -> what it is to the player; story triggers and hidden scripts
/// are skipped, and so is 16: a hidden path, which the collision grid shows, or, when solid, an
/// invisible barrier, which only `shut` shows.
fn kind(t: i32) -> Option<&'static str> {
    match t {
        0 => Some("obj"),
        1 => Some("npc"),
        2 => Some("chest"),
        3 => Some("stairs"),
        14 => Some("harvest"),
        15 => Some("exit"),
        19 => Some("goal"),
        30 => Some("spot"),
        _ => None,
    }
}

/// The current exploration map, if one is loaded; `grid` also reads the collision grid
/// (needed for `path` and `ascii`).
pub fn read(grid: bool) -> Option<Map> {
    let mm = game_base()? + MAP_MANAGER;
    let (data, pl) = (p(mm + MM_DATA), p(mm + MM_PLAYER));
    if data == 0 || pl == 0 {
        return None;
    }
    let (w, h) = (rd::<i32>(data + 0x2c)?, rd::<i32>(data + 0x30)?);
    if !(1..=400).contains(&w) || !(1..=400).contains(&h) {
        return None;
    }
    // MapData::getMapChipList(): __Array -> ccArray -> MapChipData*[]; chip+0x7c = hit flag.
    let chips = p(p(p(data + 0x38) + 0x30) + 0x10);
    let blocked = if grid { (0..w * h).map(|i| rd::<u8>(p(chips + 8 * i as u64) + 0x7c) != Some(0)).collect() } else { Vec::new() };
    let pos: [f32; 2] = rd(pl + 0xb0)?;
    let (mut events, mut signs, mut shut) = (Vec::new(), Vec::new(), Vec::new());
    let list = p(p(data + 0x48) + 0x30);
    let (n, arr) = (p(list).min(2000), p(list + 0x10));
    for i in 0..n {
        let e = p(arr + 8 * i);
        let (Some(t), Some([x, y])) = (rd::<i32>(e + 0xc8), rd::<[f32; 2]>(e + 0x24)) else { continue };
        if rd::<u8>(e + 0xf4) != Some(1) || (x == 0.0 && y == 0.0) {
            continue; // disabled, or not placed on the map
        }
        // The tile is under the center of the collision box (offset from the sprite's
        // position; NPC sprites are drawn off their tile).
        let [ox, oy, cw, ch]: [i32; 4] = rd(e + 0xe0).unwrap_or([0, 0, TILE as i32, TILE as i32]);
        let tile = |v: f32, o: i32, s: i32| ((v + o as f32 + s as f32 / 2.0) / TILE).floor() as i32;
        let at = (tile(x, ox, cw), tile(y, oy, ch));
        let solid = rd::<u8>(e + 0x7c) == Some(1);
        if solid && (kind(t).is_none() || cw.max(ch) > TILE as i32) {
            shut.extend(covered([x + ox as f32, y + oy as f32], [cw, ch]));
        }
        // An opened chest shows its open picture (x offset in the texture); one that was opened
        // on an earlier visit for good has no picture at all and does not block.
        if t == 2 && rd::<i32>(e + 0x84) == Some(406) {
            shut.push(at);
        } else if t == 2 && rd::<i32>(e + 0x68) == Some(0) {
            continue;
        } else if let Some(kind) = kind(t) {
            // The picture of a chest that needs a key is in the third row of the texture.
            let what = (t == 2 && rd::<i32>(e + 0x88) == Some(116)).then_some("locked chest");
            events.push(Event { kind, what, at, solid });
        }
        signs.extend(sign(t).map(|what| (what, at)));
    }
    name(&mut events, &signs);
    let player = (pos[0] as i32, pos[1] as i32);
    harvest(&mut USED.lock().unwrap_or_else(|e| e.into_inner()), data, player, &mut events);
    Some(Map { id: data, w, h, blocked, player, moving: rd::<u8>(pl + 0x3c).is_some_and(|b| b & 2 != 0), events, shut })
}

/// The tiles under a collision box: its corner and size in map pixels.
fn covered(corner: [f32; 2], size: [i32; 2]) -> impl Iterator<Item = (i32, i32)> {
    let [x, y] = corner.map(|v| (v / TILE).round() as i32);
    let [w, h] = size.map(|v| ((v as f32 / TILE).round() as i32).clamp(1, 20));
    (0..w * h).map(move |i| (x + i % w, y + i / w))
}

/// Harvested points stay in the map's data. The player harvests by stepping on one, so those
/// where the player was seen on this visit are left out: (map, tile).
pub static USED: std::sync::Mutex<Used> = std::sync::Mutex::new(Vec::new());
type Used = Vec<(u64, (i32, i32))>;

/// The visit is over: the next one may get its data at the same address.
pub fn leave() {
    USED.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

fn harvest(used: &mut Used, map: u64, player: (i32, i32), events: &mut Vec<Event>) {
    if events.iter().any(|e| e.kind == "harvest" && e.at == player) && !used.contains(&(map, player)) {
        used.push((map, player));
    }
    events.retain(|e| e.kind != "harvest" || !used.contains(&(map, e.at)));
}

/// A sign names the door or person next to it.
fn name(events: &mut [Event], signs: &[(&'static str, (i32, i32))]) {
    for (what, at) in signs {
        let away = |e: &Event| (e.at.0 - at.0).abs() + (e.at.1 - at.1).abs();
        let near = events.iter_mut().filter(|e| away(e) <= 3 && matches!(e.kind, "exit" | "npc" | "obj"));
        if let Some(e) = near.min_by_key(|e| (away(e), e.kind)) {
            e.what = Some(what);
        }
    }
}

/// Event type of a sign (F_MAP_OBJECT_MST names them by their minimap icons) -> what it says.
fn sign(t: i32) -> Option<&'static str> {
    Some(match t {
        4 => "weapon shop",
        5 => "armor shop",
        6 => "accessory shop",
        7 => "item shop",
        8 => "material shop",
        9 => "recipe shop",
        10 => "alchemist",
        11 => "smith",
        12 => "ability maker",
        13 => "medal exchange",
        17 => "crystal shop",
        20 => "main quest",
        21 | 29 => "side quest",
        22 => "inn",
        23 => "colosseum",
        24 => "chocobo farm",
        27 => "side quest (done)",
        28 => "side quest (running)",
        _ => return None,
    })
}

impl Map {
    fn wall(&self, x: i32, y: i32) -> bool {
        x < 0 || y < 0 || x >= self.w || y >= self.h || self.shut.contains(&(x, y)) || self.blocked.get((y * self.w + x) as usize).copied().unwrap_or(true)
    }
    /// Walkable on the way: not a wall, not a blocking event, and not an exit, goal or spot
    /// (stepping on those starts something).
    fn free(&self, x: i32, y: i32) -> bool {
        !self.wall(x, y) && !self.events.iter().any(|e| e.at == (x, y) && (e.solid || matches!(e.kind, "exit" | "goal" | "spot")))
    }

    pub fn chest(&self, at: (i32, i32)) -> bool {
        self.events.iter().any(|e| e.at == at && e.kind == "chest")
    }

    /// One line for the screen: size, player tile, all events with a name and the nearest others.
    pub fn summary(&self) -> String {
        let (px, py) = self.player;
        let mut ev: Vec<_> = self.events.iter().collect();
        ev.sort_by_key(|e| (e.at.0 - px).abs() + (e.at.1 - py).abs());
        let mut plain = 0;
        ev.retain(|e| {
            let named = e.what.is_some() || matches!(e.kind, "chest" | "stairs" | "harvest" | "goal");
            plain += i32::from(!named);
            named || plain <= 8
        });
        let near: Vec<String> = ev.iter().map(|e| format!("{} {},{}", e.name(), e.at.0, e.at.1)).collect();
        if near.is_empty() {
            return format!("map {}x{} at {px},{py}", self.w, self.h);
        }
        format!("map {}x{} at {px},{py}: {}", self.w, self.h, near.join("; "))
    }

    /// ASCII window around the player: '@' you, '#' blocked, '.' walkable, letters events (the
    /// first line explains those that show).
    pub fn ascii(&self, r: i32) -> String {
        let (px, py) = self.player;
        let (x0, x1, y0, y1) = ((px - r).max(0), (px + r).min(self.w - 1), (py - r).max(0), (py + r).min(self.h - 1));
        let (mut tiles, mut legend) = (String::new(), vec!["@ you".to_string()]);
        for y in y0..=y1 {
            for x in x0..=x1 {
                tiles.push(if (x, y) == (px, py) {
                    '@'
                } else if let Some(e) = self.events.iter().find(|e| e.at == (x, y)) {
                    let c = match e.kind {
                        "exit" => 'x',
                        "stairs" => 't',
                        kind => kind.chars().next().unwrap_or('?'),
                    };
                    let what = format!("{c} {}", e.kind);
                    if !legend.contains(&what) {
                        legend.push(what);
                    }
                    c
                } else if self.wall(x, y) {
                    '#'
                } else {
                    '.'
                });
            }
            tiles.push('\n');
        }
        format!("map {}x{} rows {y0}..{y1} cols {x0}..{x1} ({})\n{tiles}", self.w, self.h, legend.join(", "))
    }

    /// The event with a name like this that is the shortest walk away; the exact name wins, and
    /// one that can only be neared (behind a fence) comes last.
    pub fn find(&self, name: &str) -> Option<(i32, i32)> {
        let like = self.events.iter().filter(|e| e.name().contains(name));
        like.filter_map(|e| Some((e.name() != name, self.bfs(e.at, 1).is_none(), self.path(e.at)?.len(), e.at))).min().map(|e| e.3)
    }

    /// Shortest walkable path from the player to `to` (or, when `to` itself is blocked, e.g.
    /// an NPC, to a free tile next to it, else within 2 tiles), as tiles after the start.
    pub fn path(&self, to: (i32, i32)) -> Option<Vec<(i32, i32)>> {
        let enterable = !self.wall(to.0, to.1) && !self.events.iter().any(|e| e.solid && e.at == to);
        if enterable {
            return self.bfs(to, 0);
        }
        self.bfs(to, 1).or_else(|| self.bfs(to, 2))
    }

    fn bfs(&self, to: (i32, i32), near: i32) -> Option<Vec<(i32, i32)>> {
        let idx = |x: i32, y: i32| (y * self.w + x) as usize;
        let goal = |x: i32, y: i32| (x - to.0).abs() + (y - to.1).abs() <= near;
        let step = |x: i32, y: i32| self.free(x, y) || (near == 0 && (x, y) == to);
        if self.blocked.len() != (self.w * self.h) as usize {
            return None; // read without the grid
        }
        let mut prev = vec![usize::MAX; (self.w * self.h) as usize];
        let start = self.player;
        let mut q = VecDeque::from([start]);
        prev[idx(start.0, start.1)] = idx(start.0, start.1);
        while let Some((x, y)) = q.pop_front() {
            if goal(x, y) {
                let mut path = vec![(x, y)];
                let mut i = idx(x, y);
                while prev[i] != i {
                    i = prev[i];
                    path.push(((i as i32) % self.w, (i as i32) / self.w));
                }
                path.pop();
                path.reverse();
                return Some(path);
            }
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (nx, ny) = (x + dx, y + dy);
                if step(nx, ny) && prev[idx(nx, ny)] == usize::MAX {
                    prev[idx(nx, ny)] = idx(x, y);
                    q.push_back((nx, ny));
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(rows: &[&str], player: (i32, i32), events: Vec<(&'static str, i32, i32, bool)>) -> Map {
        let events = events.into_iter().map(|(kind, x, y, solid)| Event { kind, what: None, at: (x, y), solid }).collect();
        let blocked = rows.iter().flat_map(|r| r.chars().map(|c| c == '#')).collect();
        Map { id: 1, w: rows[0].len() as i32, h: rows.len() as i32, blocked, player, moving: false, events, shut: Vec::new() }
    }

    #[test]
    fn shortest_path_goes_around_walls() {
        let m = map(&["....", ".##.", "...."], (0, 1), vec![]);
        let p = m.path((3, 1)).unwrap();
        assert_eq!((p.len(), p.last()), (5, Some(&(3, 1))));
        assert!(p.iter().all(|t| t.1 != 1 || t.0 == 3), "never through the wall row");
    }

    #[test]
    fn a_chest_comes_before_a_nearer_locked_one() {
        let mut m = map(&["....."], (1, 0), vec![("chest", 0, 0, false), ("chest", 4, 0, false)]);
        m.events[0].what = Some("locked chest");
        assert_eq!((m.find("chest"), m.find("locked")), (Some((4, 0)), Some((0, 0))));
    }

    #[test]
    fn a_harvested_point_is_gone_on_its_map() {
        let mut used = Vec::new();
        let mut left = |id: u64, player| {
            let mut m = map(&["....."], player, vec![("harvest", 1, 0, false), ("harvest", 4, 0, false)]);
            harvest(&mut used, id, player, &mut m.events);
            m.events.iter().map(|e| e.at.0).collect::<Vec<_>>()
        };
        assert_eq!([left(7, (0, 0)), left(7, (1, 0)), left(7, (2, 0)), left(7, (4, 0))], [vec![1, 4], vec![4], vec![4], vec![]]);
        assert_eq!([left(8, (2, 0)), left(7, (2, 0))], [vec![1, 4], vec![]], "another area, and back");
    }

    #[test]
    fn routes_avoid_exits_that_are_not_the_target() {
        for kind in ["exit", "goal", "spot"] {
            let m = map(&["...", "...", "..."], (0, 1), vec![(kind, 1, 1, false)]);
            let p = m.path((2, 1)).unwrap();
            assert_eq!(p.len(), 4);
            assert!(!p.contains(&(1, 1)));
            assert_eq!(m.path((1, 1)), Some(vec![(1, 1)]), "it can be the target");
        }
    }

    #[test]
    fn blocked_targets_are_reached_from_nearby() {
        let m = map(&["#####", "#...#", "#####"], (1, 1), vec![("npc", 3, 1, true)]);
        assert_eq!(m.path((3, 1)), Some(vec![(2, 1)]), "stops next to the NPC");
        let counter = map(&["#####", "#.#.#", "#####"], (1, 1), vec![("npc", 3, 1, true)]);
        assert_eq!(counter.path((3, 1)), Some(vec![]), "within 2 tiles when no neighbour is reachable");
        let walled = map(&["###", "#.#", "###"], (1, 1), vec![]);
        assert_eq!(walled.path((5, 5)), None);
    }

    #[test]
    fn paths_become_direction_runs() {
        assert_eq!(runs((0, 0), &[(1, 0), (2, 0), (2, 1), (2, 2), (1, 2)]), ["r2", "d2", "l1"]);
        assert!(runs((0, 0), &[]).is_empty());
    }

    #[test]
    fn the_way_leads_around_an_opened_chest() {
        let mut m = map(&["...", "..."], (0, 0), vec![]);
        assert_eq!(m.path((2, 0)).unwrap(), [(1, 0), (2, 0)]);
        m.shut.push((1, 0));
        assert_eq!(m.path((2, 0)).unwrap(), [(0, 1), (1, 1), (2, 1), (2, 0)]);
    }

    #[test]
    fn a_box_covers_its_tiles() {
        let tiles = |corner, size| covered(corner, size).collect::<Vec<_>>();
        assert_eq!(tiles([2320.0, 1334.0], [116, 174]), [(40, 23), (41, 23), (40, 24), (41, 24), (40, 25), (41, 25)]);
        assert_eq!(tiles([255.0, 168.0], [58, 58]), [(4, 3)], "a person stands between tiles");
    }

    #[test]
    fn signs_name_what_is_beside_them() {
        let mut m = map(&["......", "......", "......"], (0, 2), vec![("exit", 4, 1, false), ("npc", 1, 1, true), ("chest", 5, 2, true)]);
        name(&mut m.events, &[("item shop", (4, 0)), ("side quest", (1, 0))]);
        assert_eq!(m.summary(), "map 6x3 at 0,2: side quest 1,1; item shop 4,1; chest 5,2");
        m.events[1].what = Some("side quest (done)");
        m.events[0].what = Some("side quest");
        assert_eq!(m.find("side quest"), Some((4, 1)), "not the nearer one that is done");
        m.events[0].what = Some("item shop");
        assert_eq!([m.find("shop"), m.find("chest"), m.find("inn")], [Some((4, 1)), Some((5, 2)), None]);
    }

    #[test]
    fn far_harvest_points_and_the_goal_are_listed_like_chests() {
        let mut events = vec![("obj", 0, 0, false); 9];
        events.extend([("harvest", 3, 0, false), ("goal", 4, 0, false)]);
        let line = map(&["....."], (0, 0), events).summary();
        assert_eq!((line.matches("obj").count(), line.ends_with("; harvest 3,0; goal 4,0")), (8, true));
    }

    #[test]
    fn ascii_marks_player_events_and_edges() {
        let m = map(&["...", ".#.", "..."], (0, 0), vec![("exit", 2, 2, false), ("npc", 2, 0, true)]);
        assert_eq!(m.ascii(1), "map 3x3 rows 0..1 cols 0..1 (@ you)\n@.\n.#\n");
        assert_eq!(m.ascii(2), "map 3x3 rows 0..2 cols 0..2 (@ you, n npc, x exit)\n@.n\n.#.\n..x\n");
        assert_eq!(m.summary(), "map 3x3 at 0,0: npc 2,0; exit 2,2");
    }
}
