//! Exploration maps (towns, dungeons): the live collision grid, the player's tile and the
//! map events, read from the game's MapManager.

use crate::data::Db;
use crate::{game_base, p, rd, tour};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

const MAP_MANAGER: u64 = 0x3a6ebf0; // MapManager::shared() instance
const MM_DATA: u64 = 0x2540; // MapData*
const MM_EVENT: u64 = 0x2578; // the script that runs now (MapDrawManager::isStartEvent)
const MM_PLAYER: u64 = 0x2720; // MapCharacter*
pub const TILE: f32 = 58.0; // map pixels per tile

pub struct Map {
    /// Which map is loaded: the address of its MapData, which the map behind an exit can get too, and its number.
    pub id: (u64, i32),
    pub w: i32,
    pub h: i32,
    /// Collision grid, read only when asked for (it costs w*h memory reads).
    ground: Vec<Ground>,
    pub player: (i32, i32),
    /// The tile to which a step is under way.
    pub next: Option<(i32, i32)>,
    /// A talk or another scene of the map's scripts runs: the player cannot walk.
    pub scripted: bool,
    pub events: Vec<Event>,
    /// Tiles that block without being so in `ground`: opened chests, barriers that the story clears
    /// later, and all tiles of a solid event that is larger than one (it is in `events` too).
    shut: Vec<(i32, i32)>,
    /// The tiles of each door to step on, also of hidden ones; a wide exit has several.
    doors: Vec<Vec<(i32, i32)>>,
    /// The tiles where a boss asks for a fight, or the story begins one.
    bosses: Vec<Vec<(i32, i32)>>,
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

/// How a tile is walked on (`MapManager::checkMoveStart*`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ground {
    Wall,
    Flat,
    /// Stairs seen from the side: a step to the side also leads down or up. The number is what a
    /// step to the right adds to y.
    Stairs(i32),
    /// Only up and down.
    Ladder,
}

impl Ground {
    /// By the hit flag and the type of a tile.
    pub fn new(hit: bool, kind: i32) -> Ground {
        match kind {
            _ if hit => Ground::Wall,
            1 => Ground::Stairs(1),
            2 => Ground::Stairs(-1),
            3 => Ground::Ladder,
            _ => Ground::Flat,
        }
    }
}

/// The stick's directions.
const WAYS: [(i32, i32); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)];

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

/// The MapManager.
pub fn manager() -> Option<u64> {
    Some(game_base()? + MAP_MANAGER)
}

/// Whether a script (a scene, a door, a harvest) runs on the map.
pub fn scripted() -> bool {
    manager().is_some_and(|m| p(m + MM_EVENT) != 0)
}

/// The current exploration map, if one is loaded; `grid` also reads the collision grid
/// (needed for `path` and `ascii`).
pub fn read(grid: bool) -> Option<Map> {
    let mm = manager()?;
    let (data, pl) = (p(mm + MM_DATA), p(mm + MM_PLAYER));
    if data == 0 || pl == 0 {
        return None;
    }
    let (number, w, h) = (rd::<i32>(data + 0x24)?, rd::<i32>(data + 0x2c)?, rd::<i32>(data + 0x30)?);
    if !(1..=400).contains(&w) || !(1..=400).contains(&h) {
        return None;
    }
    // MapData::getMapChipList(): __Array -> ccArray -> MapChipData*[]; chip+0x7c = hit flag,
    // chip+0x90 = its type.
    let chips = p(p(p(data + 0x38) + 0x30) + 0x10);
    let ground = |i: i32| match rd::<[i32; 6]>(p(chips + 8 * i as u64) + 0x7c) {
        Some([hit, .., kind]) => Ground::new(hit & 0xff != 0, kind),
        None => Ground::Wall,
    };
    let ground = if grid { (0..w * h).map(ground).collect() } else { Vec::new() };
    let (player, next) = player(pl)?;
    let (mut events, mut signs, mut shut, mut doors, mut bosses) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    // Read only for a script that depends on them.
    let switches = std::cell::OnceCell::new();
    let on = |s: i32| switches.get_or_init(|| tour::switches(&Db::new(crate::host::package_dir())).unwrap_or_default()).contains(&s);
    let list = p(p(data + 0x48) + 0x30);
    let (n, arr) = (p(list).min(2000), p(list + 0x10));
    for i in 0..n {
        let e = p(arr + 8 * i);
        let (Some(t), Some([x, y])) = (rd::<i32>(e + 0xc8), rd::<[f32; 2]>(e + 0x24)) else { continue };
        if rd::<u8>(e + 0xf4) != Some(1) || (x == 0.0 && y == 0.0) {
            continue; // disabled, or not placed on the map
        }
        // MapEventData::checkPage gives a harvest point its sparkle (MapEffectHarvest) only if the
        // server sent items for it; without them stepping on it does nothing.
        if t == 14 && p(e + 0x120) == 0 {
            continue;
        }
        // The tile is under the center of the collision box (offset from the sprite's
        // position; NPC sprites are drawn off their tile).
        let hits @ [ox, oy, cw, ch]: [i32; 4] = rd(e + 0xe0).unwrap_or([0, 0, TILE as i32, TILE as i32]);
        let at = under([x, y], hits);
        let term = rd::<i32>(p(e + 0x140) + 0x74).unwrap_or(0);
        // The player starts it by stepping on it, or by tapping it or walking against it: as `tour::Page`.
        let stepped = matches!(term, 1 | 2);
        if grid && (stepped || matches!(term, 3 | 6 | 7)) {
            let (script, labels) = tour::page(p(e + 0x140)).unwrap_or_default();
            let now = tour::now(&script, &labels, &on);
            // One that is stepped on takes the whole event, one that is walked against its box.
            let (corner, size) = if stepped { ([x, y], rd(e + 0xd8).unwrap_or([0; 2])) } else { ([x + ox as f32, y + oy as f32], [cw, ch]) };
            if stepped && (t == 15 || tour::leads(&now).is_some()) {
                doors.push(covered(corner, size).collect());
            } else if tour::fights(&now) {
                bosses.push(covered(corner, size).collect());
            }
        }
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
    harvest(&mut USED.lock().unwrap_or_else(|e| e.into_inner()), number, player, &mut events);
    Some(Map { id: (data, number), w, h, ground, player, next, scripted: scripted(), events, shut, doors, bosses })
}

/// The tile under the middle of a collision box, given by its offset from a point and its size.
pub fn under([x, y]: [f32; 2], [ox, oy, w, h]: [i32; 4]) -> (i32, i32) {
    let tile = |v: f32, o: i32, s: i32| ((v + o as f32 + s as f32 / 2.0) / TILE).floor() as i32;
    (tile(x, ox, w), tile(y, oy, h))
}

/// The tile of the player (a MapCharacter) and the one to which a step is under way.
fn player(pl: u64) -> Option<((i32, i32), Option<(i32, i32)>)> {
    let tile = || rd::<[f32; 2]>(pl + 0xb0).map(|[x, y]| (x as i32, y as i32));
    loop {
        let at = tile()?;
        let (state, to) = (rd::<i32>(pl + 0x3c)?, rd::<i32>(pl + 0x2c)?);
        // A step that ends right now changes them one after the other.
        if tile()? == at {
            return Some((at, (state & 2 != 0).then(|| toward(at, to))));
        }
    }
}

/// The tile next to `at` in a direction of the game: 1 up, 2 right, 4 down, 8 left, or two of them.
fn toward(at: (i32, i32), to: i32) -> (i32, i32) {
    let has = |bit: i32| i32::from(to & bit != 0);
    (at.0 + has(2) - has(8), at.1 + has(4) - has(1))
}

/// The tiles under a collision box: its corner and size in map pixels.
pub fn covered(corner: [f32; 2], size: [i32; 2]) -> impl Iterator<Item = (i32, i32)> {
    let [x, y] = corner.map(|v| (v / TILE).round() as i32);
    let [w, h] = size.map(|v| ((v as f32 / TILE).round() as i32).clamp(1, 20));
    (0..w * h).map(move |i| (x + i % w, y + i / w))
}

/// Harvested points stay in the map's data. The player harvests by stepping on one, so those
/// where the player was seen on this visit are left out: (map, tile).
pub static USED: std::sync::Mutex<Used> = std::sync::Mutex::new(Vec::new());
type Used = Vec<(i32, (i32, i32))>;

/// The visit is over: the next one has all points again.
pub fn leave() {
    USED.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

fn harvest(used: &mut Used, map: i32, player: (i32, i32), events: &mut Vec<Event>) {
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
    /// A map that is not open: its ground, the tiles that block, and its doors.
    pub fn away(w: i32, h: i32, mut ground: Vec<Ground>, shut: &[(i32, i32)], doors: Vec<Vec<(i32, i32)>>) -> Map {
        for (x, y) in shut.iter().filter(|(x, y)| (0..w).contains(x) && (0..h).contains(y)) {
            ground[(y * w + x) as usize] = Ground::Wall;
        }
        Map { id: (0, 0), w, h, ground, player: (0, 0), next: None, scripted: false, events: Vec::new(), shut: Vec::new(), doors, bosses: Vec::new() }
    }

    fn ground(&self, (x, y): (i32, i32)) -> Ground {
        let outside = x < 0 || y < 0 || x >= self.w || y >= self.h || self.shut.contains(&(x, y));
        if outside { Ground::Wall } else { self.ground.get((y * self.w + x) as usize).copied().unwrap_or(Ground::Wall) }
    }

    /// Whether nobody can stand there: a wall, or a blocking event.
    fn solid(&self, at: (i32, i32)) -> bool {
        self.ground(at) == Ground::Wall || self.events.iter().any(|e| e.solid && e.at == at)
    }

    /// Whether stepping there starts something.
    fn starts(&self, at: (i32, i32)) -> bool {
        self.doors.iter().any(|d| d.contains(&at)) || self.events.iter().any(|e| e.at == at && matches!(e.kind, "exit" | "goal" | "spot"))
    }

    /// The tiles from which a thing is taken: its own, or when it is blocked those beside it.
    pub fn beside(&self, at: (i32, i32)) -> Vec<(i32, i32)> {
        if !self.solid(at) {
            return vec![at];
        }
        let around = |near: i32| self.around(at, near).filter(|t| !self.solid(*t)).collect::<Vec<_>>();
        let next = around(1);
        if next.is_empty() { around(2) } else { next }
    }

    /// The edge of the field of which this tile is a part, as that of a monster that waits on several tiles: to step on one of them starts
    /// it, so those in its middle are never reached. None for somebody who stands there: the tiles beside them count.
    pub fn edge(&self, at: (i32, i32)) -> Option<Vec<(i32, i32)>> {
        let field = self.doors.iter().find(|d| d.contains(&at)).filter(|_| !self.solid(at))?;
        let outside = |t: &(i32, i32)| !self.solid(*t) && self.around(*t, 1).any(|next| !self.solid(next));
        Some(field.iter().copied().filter(outside).collect()).filter(|edge: &Vec<_>| !edge.is_empty())
    }

    /// Whether the player stands on a tile that starts the same as this one, be it a fight: that of a wide field can be far from it.
    pub fn in_field(mut self, at: (i32, i32)) -> bool {
        self.calm();
        self.same_door(self.player, at)
    }

    /// The tiles within `near` steps where nothing starts.
    fn around(&self, at: (i32, i32), near: i32) -> impl Iterator<Item = (i32, i32)> + '_ {
        let all = (-near..=near).flat_map(move |x| (-near..=near).map(move |y| (x, y))).filter(move |(x, y)| x.abs() + y.abs() <= near);
        all.map(move |(x, y)| (at.0 + x, at.1 + y)).filter(|t| !self.starts(*t))
    }

    /// Whether both are tiles of one door.
    pub fn same_door(&self, a: (i32, i32), b: (i32, i32)) -> bool {
        self.doors.iter().any(|d| d.contains(&a) && d.contains(&b))
    }

    /// Whether the stick held in direction `d` leads from `from` to the tile there.
    fn step(&self, from: (i32, i32), d: (i32, i32)) -> bool {
        let next = |d: (i32, i32)| (from.0 + d.0, from.1 + d.1);
        let to = next(d);
        match self.ground(from) {
            Ground::Stairs(down) if d.0 != 0 => {
                let along = (d.0, d.0 * down);
                if self.ground(next(along)) == Ground::Stairs(down) {
                    return d == along && !self.solid(to);
                }
            }
            Ground::Ladder if d.0 != 0 => return false,
            _ => {}
        }
        // Between two corners there is no way, past one there is.
        let slips = || self.ground(to) != Ground::Ladder && !(self.solid(next((d.0, 0))) && self.solid(next((0, d.1))));
        !self.solid(to) && (d.0 == 0 || d.1 == 0 || slips())
    }

    /// A tile next to the player to step to, where nothing starts.
    pub fn aside(&self) -> Option<(i32, i32)> {
        let (x, y) = self.player;
        WAYS.into_iter().filter(|d| self.step(self.player, *d)).map(|d| (x + d.0, y + d.1)).find(|to| !self.starts(*to))
    }

    /// Lead around the tiles where a fight waits, as around doors.
    pub fn calm(&mut self) {
        self.doors.append(&mut self.bosses);
    }

    /// Take a tile for a wall that turned out to be one.
    pub fn block(&mut self, at: (i32, i32)) {
        self.shut.push(at);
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
                } else if self.ground((x, y)) == Ground::Wall {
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
        let ways = self.ways();
        let neared = |e: &Event| !self.same_door(e.at, e.at) && ways.near(e.at, 1).is_none();
        let like = self.events.iter().filter(|e| e.name().contains(name));
        like.filter_map(|e| Some((e.name() != name, neared(e), ways.end(e.at)?.0, e.at))).min().map(|e| e.3)
    }

    /// Quickest way of the player to `to` (or, when `to` itself is blocked, e.g. an NPC, to a free
    /// tile next to it, else within 2 tiles), as tiles after the start. It leads around exits,
    /// goals and spots, unless one is the target.
    pub fn path(&self, to: (i32, i32)) -> Option<Vec<(i32, i32)>> {
        let ways = self.ways();
        Some(ways.path(ways.end(to)?.1))
    }

    /// The quickest ways from the player to everywhere. A step takes 8 frames, a slanted one 10,
    /// and a turn counts as one more, so that the way does not zigzag.
    fn ways(&self) -> Ways<'_> {
        let tiles = self.ground.len();
        let mut ways = Ways { map: self, cost: vec![u32::MAX; tiles * WAYS.len()], prev: vec![usize::MAX; tiles * WAYS.len()] };
        // A state is a tile and the direction in which it was entered.
        let mut open = BinaryHeap::from([Reverse((0, usize::MAX))]);
        while let Some(Reverse((cost, state))) = open.pop() {
            let (at, came) = if state == usize::MAX { (self.player, None) } else { (ways.tile(state), Some(state % WAYS.len())) };
            if came.is_some() && (cost > ways.cost[state] || self.starts(at)) {
                continue;
            }
            for (i, d) in WAYS.into_iter().enumerate() {
                if !self.step(at, d) {
                    continue;
                }
                let next = ((at.1 + d.1) * self.w + at.0 + d.0) as usize * WAYS.len() + i;
                let cost = cost + if d.0 == 0 || d.1 == 0 { 8 } else { 10 } + u32::from(came.is_some_and(|c| c != i));
                if cost < ways.cost[next] {
                    (ways.cost[next], ways.prev[next]) = (cost, state);
                    open.push(Reverse((cost, next)));
                }
            }
        }
        ways
    }

    /// How many frames it takes from a tile to each other one, by row; `u32::MAX`: no way. Turns are not
    /// counted, which makes it much quicker than `ways`.
    pub fn frames(&self, from: (i32, i32)) -> Frames {
        let index = |(x, y): (i32, i32)| (y * self.w + x) as usize;
        let mut frames = Frames { w: self.w, of: vec![u32::MAX; self.ground.len()] };
        if !(0..self.w).contains(&from.0) || !(0..self.h).contains(&from.1) {
            return frames;
        }
        frames.of[index(from)] = 0;
        let mut open = BinaryHeap::from([Reverse((0, from))]);
        while let Some(Reverse((cost, at))) = open.pop() {
            if cost > frames.of[index(at)] || at != from && self.starts(at) {
                continue;
            }
            for d in WAYS.into_iter().filter(|d| self.step(at, *d)) {
                let (next, cost) = ((at.0 + d.0, at.1 + d.1), cost + if d.0 == 0 || d.1 == 0 { 8 } else { 10 });
                if cost < frames.of[index(next)] {
                    frames.of[index(next)] = cost;
                    open.push(Reverse((cost, next)));
                }
            }
        }
        frames
    }
}

/// See `Map::frames`.
pub struct Frames { w: i32, of: Vec<u32> }

impl Frames {
    pub fn to(&self, (x, y): (i32, i32)) -> Option<u32> {
        let i = (0..self.w).contains(&x).then_some((y * self.w + x) as usize)?;
        self.of.get(i).copied().filter(|f| *f != u32::MAX)
    }
}

/// A way that is being walked: its tiles, and which of them was reached.
pub struct Route(Vec<(i32, i32)>, usize);

impl Route {
    pub fn new(from: (i32, i32), path: Vec<(i32, i32)>) -> Route {
        Route([vec![from], path].concat(), 0)
    }

    /// The tile after `at`; None when the way ends there or does not lead over it.
    pub fn after(&mut self, at: (i32, i32)) -> Option<(i32, i32)> {
        self.1 += self.0[self.1..].iter().position(|t| *t == at)?;
        self.0.get(self.1 + 1).copied()
    }

    pub fn end(&self) -> (i32, i32) {
        self.0[self.0.len() - 1]
    }
}

struct Ways<'a> {
    map: &'a Map,
    /// By state: the frames it takes to get there, and the state before.
    cost: Vec<u32>,
    prev: Vec<usize>,
}

impl Ways<'_> {
    fn tile(&self, state: usize) -> (i32, i32) {
        let i = (state / WAYS.len()) as i32;
        (i % self.map.w, i / self.map.w)
    }

    /// The quickest arrival at a tile: its cost and state (`usize::MAX`: the player is there).
    fn at(&self, (x, y): (i32, i32)) -> Option<(u32, usize)> {
        if (x, y) == self.map.player {
            return Some((0, usize::MAX));
        }
        if x < 0 || y < 0 || x >= self.map.w || y >= self.map.h {
            return None;
        }
        let first = (y * self.map.w + x) as usize * WAYS.len();
        (first..first + WAYS.len()).filter_map(|s| Some((*self.cost.get(s)?, s))).min().filter(|a| a.0 != u32::MAX)
    }

    /// The quickest arrival within `near` tiles of `to`, where nothing starts.
    fn near(&self, to: (i32, i32), near: i32) -> Option<(u32, usize)> {
        let around = (-near..=near).flat_map(|x| (-near..=near).map(move |y| (x, y))).filter(|(x, y)| x.abs() + y.abs() <= near);
        around.map(|(x, y)| (to.0 + x, to.1 + y)).filter(|t| *t == self.map.player || !self.map.starts(*t)).filter_map(|t| self.at(t)).min()
    }

    /// Where the way to `to` ends: of a wide door, at the tile that is the nearest.
    fn end(&self, to: (i32, i32)) -> Option<(u32, usize)> {
        let door = self.map.doors.iter().filter(|d| d.contains(&to) && to != self.map.player).flatten();
        let step = door.filter(|t| **t != self.map.player).filter_map(|t| self.at(*t)).min();
        step.or_else(|| if self.map.solid(to) { self.near(to, 1).or_else(|| self.near(to, 2)) } else { self.at(to) })
    }

    fn path(&self, mut state: usize) -> Vec<(i32, i32)> {
        let mut path = Vec::new();
        while state != usize::MAX {
            path.push(self.tile(state));
            state = self.prev[state];
        }
        path.reverse();
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// '#' wall, '\\' stairs that lead down to the right, '/' up to the right, 'H' ladder.
    fn map(rows: &[&str], player: (i32, i32), events: Vec<(&'static str, i32, i32, bool)>) -> Map {
        let events = events.into_iter().map(|(kind, x, y, solid)| Event { kind, what: None, at: (x, y), solid }).collect();
        let ground = |c| match c {
            '#' => Ground::Wall,
            '\\' => Ground::Stairs(1),
            '/' => Ground::Stairs(-1),
            'H' => Ground::Ladder,
            _ => Ground::Flat,
        };
        let ground = rows.iter().flat_map(|r| r.chars().map(ground)).collect();
        Map { id: (1, 1), w: rows[0].len() as i32, h: rows.len() as i32, ground, player, next: None, scripted: false, events, shut: Vec::new(), doors: Vec::new(), bosses: Vec::new() }
    }

    #[test]
    fn shortest_path_goes_around_walls() {
        let m = map(&["....", ".##.", "...."], (0, 1), vec![]);
        let p = m.path((3, 1)).unwrap();
        assert_eq!((p.len(), p.last()), (3, Some(&(3, 1))));
        assert!(p.iter().all(|t| t.1 != 1 || t.0 == 3), "never through the wall row");
    }

    #[test]
    fn a_slanted_step_passes_one_corner_but_not_between_two() {
        assert_eq!(map(&[".#", ".."], (0, 0), vec![]).path((1, 1)), Some(vec![(1, 1)]));
        assert_eq!(map(&[".#", "#."], (0, 0), vec![]).path((1, 1)), None);
        let person = map(&["..", "#."], (0, 0), vec![("npc", 1, 0, true)]);
        assert_eq!(person.path((1, 1)), None, "somebody in the corner is one too");
    }

    #[test]
    fn of_equal_ways_the_one_with_fewest_turns_is_taken() {
        let p = map(&["......."; 4], (0, 0), vec![]).path((6, 3)).unwrap();
        let steps: Vec<_> = [(0, 0)].iter().chain(&p).zip(&p).map(|(a, b)| (b.0 - a.0, b.1 - a.1)).collect();
        assert_eq!((steps.len(), steps.windows(2).filter(|s| s[0] != s[1]).count()), (6, 1));
    }

    #[test]
    fn stairs_lead_on_along_themselves() {
        let m = map(&[r".\....", r"##\###", r"###\..", "######"], (1, 0), vec![]);
        assert_eq!(m.path((5, 2)).unwrap(), [(2, 1), (3, 2), (4, 2), (5, 2)]);
        assert!(!m.step((1, 0), (1, 0)), "a step to the right goes down the stairs");
        assert!(m.step((2, 1), (-1, -1)) && !m.step((2, 1), (0, 1)));
        let up = map(&["#./", "#/.", "/.."], (0, 2), vec![]);
        assert_eq!(up.path((2, 0)).unwrap(), [(1, 1), (2, 0)]);
        assert!(up.step((2, 0), (0, 1)), "off them to the side");
    }

    #[test]
    fn a_ladder_is_entered_and_left_up_and_down() {
        let m = map(&["...", "#H#", "..."], (0, 0), vec![]);
        assert_eq!(m.path((2, 2)).unwrap(), [(1, 0), (1, 1), (1, 2), (2, 2)]);
    }

    #[test]
    fn a_route_is_followed_from_any_of_its_tiles_onward() {
        let mut r = Route::new((0, 0), vec![(1, 0), (2, 1), (3, 1)]);
        assert_eq!([(0, 0), (0, 0), (2, 1), (1, 0), (3, 1), (5, 5)].map(|t| r.after(t)), [Some((1, 0)), Some((1, 0)), Some((3, 1)), None, None, None]);
        assert_eq!(r.end(), (3, 1));
    }

    #[test]
    fn a_step_leads_where_the_game_says() {
        assert_eq!([1, 2, 4, 8, 6, 9].map(|d| toward((5, 5), d)), [(5, 4), (6, 5), (5, 6), (4, 5), (6, 6), (4, 4)]);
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
        let mut left = |id: i32, player| {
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
            assert!(!p.contains(&(1, 1)));
            assert_eq!(m.path((1, 1)), Some(vec![(1, 1)]), "it can be the target");
        }
    }

    #[test]
    fn a_calm_way_leads_around_a_boss() {
        let mut m = map(&["...", "..."], (0, 0), vec![]);
        m.bosses.push(vec![(1, 0)]);
        assert_eq!(m.path((2, 0)).unwrap(), [(1, 0), (2, 0)]);
        m.calm();
        assert_eq!(m.path((2, 0)).unwrap(), [(1, 1), (2, 0)]);
        assert_eq!(m.path((1, 0)).unwrap(), [(1, 0)], "it can be the target");
        assert_eq!(m.aside(), Some((0, 1)));
        assert_eq!(map(&[".#"], (0, 0), vec![]).aside(), None);
    }

    #[test]
    fn a_hidden_door_is_walked_around() {
        let mut m = map(&["...", "..."], (0, 0), vec![]);
        m.doors.push(vec![(1, 0)]);
        assert_eq!(m.path((2, 0)).unwrap(), [(1, 1), (2, 0)]);
        assert_eq!(m.path((1, 0)), Some(vec![(1, 0)]), "it can be the target");
    }

    #[test]
    fn a_wide_exit_is_entered_from_any_side() {
        let mut m = map(&["#.#", "#.#", "...", "..."], (0, 3), vec![("exit", 1, 0, false)]);
        m.doors.push(vec![(1, 0), (1, 1)]);
        assert_eq!(m.path((1, 0)).unwrap().last(), Some(&(1, 1)), "its listed tile lies behind the other one");
        assert_eq!(m.find("exit"), Some((1, 0)));
        let mut two = map(&["#.#.....", "#.#.....", "........", "........"], (0, 3), vec![("exit", 1, 0, false), ("exit", 7, 0, false)]);
        two.doors.push(vec![(1, 0), (1, 1)]);
        assert_eq!(two.find("exit"), Some((1, 0)), "the nearer one");
        m.shut.extend([(1, 0), (1, 1)]);
        assert_eq!(m.path((1, 0)).unwrap().last(), Some(&(1, 2)), "a blocked one is neared");
        assert!(m.same_door((1, 0), (1, 1)) && !m.same_door((1, 0), (1, 2)));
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
    fn the_way_leads_around_an_opened_chest() {
        let mut m = map(&["...", "..."], (0, 0), vec![]);
        assert_eq!(m.path((2, 0)).unwrap(), [(1, 0), (2, 0)]);
        m.shut.push((1, 0));
        assert_eq!(m.path((2, 0)).unwrap(), [(1, 1), (2, 0)]);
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

    #[test]
    fn the_far_end_of_a_line_of_a_fight_is_arrived_too() {
        let stands = |player| {
            let mut m = Map::away(9, 1, vec![Ground::Flat; 9], &[], vec![]);
            (m.player, m.bosses) = (player, vec![(4..8).map(|x| (x, 0)).collect()]);
            m.in_field((4, 0))
        };
        assert_eq!([stands((7, 0)), stands((8, 0))], [true, false]);
    }
}
