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
    /// (kind, tile x, tile y, blocks movement)
    pub events: Vec<(&'static str, i32, i32, bool)>,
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

/// Event type -> what the player sees; story triggers and hidden scripts are skipped.
fn kind(t: i32) -> Option<&'static str> {
    match t {
        0 => Some("obj"),
        1 => Some("npc"),
        15 => Some("exit"),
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
    let mut events = Vec::new();
    let list = p(p(data + 0x48) + 0x30);
    let (n, arr) = (p(list).min(2000), p(list + 0x10));
    for i in 0..n {
        let e = p(arr + 8 * i);
        let (Some(k), Some([x, y])) = (rd::<i32>(e + 0xc8).and_then(kind), rd::<[f32; 2]>(e + 0x24)) else { continue };
        if rd::<u8>(e + 0xf4) != Some(1) || (x == 0.0 && y == 0.0) {
            continue; // disabled, or not placed on the map
        }
        // The tile is under the center of the collision box (offset from the sprite's
        // position; NPC sprites are drawn off their tile).
        let [ox, oy, cw, ch]: [i32; 4] = rd(e + 0xe0).unwrap_or([0, 0, TILE as i32, TILE as i32]);
        let tile = |v: f32, o: i32, s: i32| ((v + o as f32 + s as f32 / 2.0) / TILE).floor() as i32;
        events.push((k, tile(x, ox, cw), tile(y, oy, ch), rd::<u8>(e + 0x7c) == Some(1)));
    }
    Some(Map { id: data, w, h, blocked, player: (pos[0] as i32, pos[1] as i32), moving: rd::<u8>(pl + 0x3c).is_some_and(|b| b & 2 != 0), events })
}

impl Map {
    fn wall(&self, x: i32, y: i32) -> bool {
        x < 0 || y < 0 || x >= self.w || y >= self.h || self.blocked.get((y * self.w + x) as usize).copied().unwrap_or(true)
    }
    /// Walkable on the way: not a wall, not a blocking event, and not an exit or spot
    /// (stepping on those starts something).
    fn free(&self, x: i32, y: i32) -> bool {
        !self.wall(x, y) && !self.events.iter().any(|e| (e.1, e.2) == (x, y) && (e.3 || matches!(e.0, "exit" | "spot")))
    }

    /// One line for the screen: size, player tile and the nearest (listed) events.
    pub fn summary(&self) -> String {
        let (px, py) = self.player;
        let mut ev: Vec<_> = self.events.iter().collect();
        ev.sort_by_key(|e| (e.1 - px).abs() + (e.2 - py).abs());
        let near: Vec<String> = ev.iter().take(10).map(|e| format!("{} {},{}", e.0, e.1, e.2)).collect();
        if near.is_empty() {
            return format!("map {}x{} at {px},{py}", self.w, self.h);
        }
        format!("map {}x{} at {px},{py}: {}", self.w, self.h, near.join("; "))
    }

    /// ASCII window around the player: '@' you, '#' blocked, '.' walkable, letters events.
    pub fn ascii(&self, r: i32) -> String {
        let (px, py) = self.player;
        let (x0, x1, y0, y1) = ((px - r).max(0), (px + r).min(self.w - 1), (py - r).max(0), (py + r).min(self.h - 1));
        let mut o = format!("map {}x{} rows {y0}..{y1} cols {x0}..{x1} (@ you, n npc, x exit, o obj, s spot)\n", self.w, self.h);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let ev = self.events.iter().find(|e| (e.1, e.2) == (x, y)).map(|e| e.0.chars().next().unwrap_or('?'));
                let c = if (x, y) == (px, py) {
                    '@'
                } else if let Some(c) = ev {
                    if c == 'e' { 'x' } else { c }
                } else if self.wall(x, y) {
                    '#'
                } else {
                    '.'
                };
                o.push(c);
            }
            o.push('\n');
        }
        o
    }

    /// Shortest walkable path from the player to `to` (or, when `to` itself is blocked, e.g.
    /// an NPC, to a free tile next to it, else within 2 tiles), as tiles after the start.
    pub fn path(&self, to: (i32, i32)) -> Option<Vec<(i32, i32)>> {
        let enterable = !self.wall(to.0, to.1) && !self.events.iter().any(|e| e.3 && (e.1, e.2) == to);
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
        let blocked = rows.iter().flat_map(|r| r.chars().map(|c| c == '#')).collect();
        Map { id: 1, w: rows[0].len() as i32, h: rows.len() as i32, blocked, player, moving: false, events }
    }

    #[test]
    fn shortest_path_goes_around_walls() {
        let m = map(&["....", ".##.", "...."], (0, 1), vec![]);
        let p = m.path((3, 1)).unwrap();
        assert_eq!((p.len(), p.last()), (5, Some(&(3, 1))));
        assert!(p.iter().all(|t| t.1 != 1 || t.0 == 3), "never through the wall row");
    }

    #[test]
    fn routes_avoid_exits_that_are_not_the_target() {
        let m = map(&["...", "...", "..."], (0, 1), vec![("exit", 1, 1, false)]);
        let p = m.path((2, 1)).unwrap();
        assert_eq!(p.len(), 4);
        assert!(!p.contains(&(1, 1)));
        assert_eq!(m.path((1, 1)), Some(vec![(1, 1)]), "an exit can be the target");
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
    fn ascii_marks_player_events_and_edges() {
        let m = map(&["...", ".#.", "..."], (0, 0), vec![("exit", 2, 2, false), ("npc", 2, 0, true)]);
        assert_eq!(m.ascii(1), "map 3x3 rows 0..1 cols 0..1 (@ you, n npc, x exit, o obj, s spot)\n@.\n.#\n");
        assert_eq!(m.summary(), "map 3x3 at 0,0: npc 2,0; exit 2,2");
    }
}
