//! `tour`: the shortest way over everything that the open town or exploration has to take. The game
//! keeps the scripts of all rooms of the place in memory (`map.bin`, and those that quests add), so
//! doors, chests and people are known before the first step.

use crate::data::{clean, field, monster_name, Db};
use crate::map::{self, covered, under, Ground, Map};
use crate::{bag, errands, game_base, host, opens, p, rd, sstr};
use std::cell::{LazyCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;

/// In the MapManager: the script of the place, and a list of those that quests add.
const SCRIPT: u64 = 0x25f8;
const ADDED: u64 = 0x2618;
/// UserSwitchInfo: a pointer to a dictionary, by type, of texts with a bit for each switch.
const SWITCHES: u64 = 0x3a2bbe8;
/// UserQuestSubInfoList: a dictionary of the steps of each quest.
const QUESTS: u64 = 0x3a2f760;
const ITEMS: u64 = 0x3a2cbc0; // UserItemInfoList
const HARVESTS: u64 = 0x3a46e28; // HarvestDetailInfoList: the points that the server filled
const HARVESTED: u64 = 0x3a72350; // HarvestLogList

/// What opening a door and loading what is behind it takes, in frames, and what taking a thing takes.
const DOOR: u32 = 90;
const TAKE: u32 = 120;
/// A talk that opens a way.
const TALK: u32 = 480;
/// Tiles beside a thing that are so near each other (in frames) count as one place to stand.
const NEAR: u32 = 60;

/// Commands of the map scripts.
mod cmd {
    /// Ends a group of commands, not the script: it also stands between the conditions of a door.
    pub const END: u8 = 1;
    /// A jump to a label.
    pub const JUMP: u8 = 4;
    pub const GOTO: u8 = 5;
    pub const SAY: u8 = 8;
    pub const SWITCH: u8 = 10;
    pub const CHOICE: u8 = 21;
    /// A jump that depends on a switch, on an item, on the state of a quest.
    pub const IF_SWITCH: u8 = 24;
    pub const IF_ITEM: u8 = 25;
    pub const IF_QUEST: u8 = 38;
    /// Two more: on what a script counted, on the level of the player.
    pub const IF_OTHER: [u8; 2] = [23, 33];
    /// A fight of the story.
    pub const FIGHT: u8 = 71;
    pub const TREASURE: [u8; 2] = [72, 77];
    pub const QUEST_START: u8 = 74;
    pub const QUEST_END: u8 = 75;
    pub const HARVEST: u8 = 80;
    /// A quest that begins at once, after a byte.
    pub const QUEST: u8 = 89;
}

/// Reads the numbers of a script, which stand with their highest byte first.
struct Reader<'a> { b: &'a [u8], at: usize }

impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Reader<'a> {
        Reader { b, at: 0 }
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }
    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn short(&mut self) -> Option<i32> {
        self.take(2).map(|b| i32::from(i16::from_be_bytes([b[0], b[1]])))
    }
    fn int(&mut self) -> Option<i32> {
        self.take(4).map(|b| i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn count(&mut self) -> Option<usize> {
        self.short().map(|n| n.max(0) as usize)
    }
}

/// A command of a script and its arguments.
type Command<'a> = (u8, &'a [u8]);

fn commands(script: &[u8]) -> Vec<Command<'_>> {
    let mut r = Reader::new(script);
    let mut all = Vec::new();
    while let (Some(c), Some(n)) = (r.byte(), r.count()) {
        let Some(args) = r.take(n) else { break };
        if c != cmd::END {
            all.push((c, args));
        }
    }
    all
}

/// The number at a place in the arguments.
fn arg(args: &[u8], at: usize) -> Option<i32> {
    Reader { b: args, at }.int()
}

/// What a script does now. `on` tells which switches are on, `labels` are the places in the script to which it can jump.
/// Behind something else on which it depends, all that it could do.
pub fn now<'a>(script: &'a [u8], labels: &[usize], on: &dyn Fn(i32) -> bool) -> Vec<Command<'a>> {
    let mut r = Reader::new(script);
    let (mut all, mut sure) = (Vec::new(), true);
    let mut one = || {
        let (command, n) = (r.byte()?, r.count()?);
        let args = r.take(n)?;
        match command {
            cmd::END => {}
            cmd::JUMP if sure => r.at = *labels.get(Reader::new(args).count()?)?,
            cmd::IF_SWITCH if sure => {
                // Whether one is enough, the switches with how they have to stand, and the label for then.
                let mut a = Reader::new(args);
                let (any, n) = (a.byte()? != 0, a.byte()?);
                let fits = (0..n).map(|_| Some(on(a.int()?) == (a.byte()? != 0))).collect::<Option<Vec<_>>>()?;
                let label = *labels.get(usize::from(a.byte()?))?;
                if if any { fits.contains(&true) } else { !fits.contains(&false) } {
                    r.at = label;
                }
            }
            _ => {
                sure &= ![cmd::CHOICE, cmd::IF_ITEM, cmd::IF_QUEST, cmd::IF_OTHER[0], cmd::IF_OTHER[1]].contains(&command);
                all.push((command, args));
            }
        }
        Some(())
    };
    // One that jumps in a circle ends too.
    for _ in 0..10_000 {
        if one().is_none() {
            break;
        }
    }
    all
}

/// Where it brings the player at once: a door. Not when it depends on a thing or a quest, nor after a scene with words, which
/// the story may want. One that a count sends to several rooms (`IF_OTHER`) is taken for a door to the first: the plan is made
/// anew behind it.
pub fn leads(now: &[Command]) -> Option<Spot> {
    let first = now.iter().find(|c| [cmd::GOTO, cmd::SAY, cmd::CHOICE, cmd::IF_ITEM, cmd::IF_QUEST].contains(&c.0))?;
    if first.0 == cmd::GOTO { Some((arg(first.1, 0)?, (arg(first.1, 4)?, arg(first.1, 8)?))) } else { None }
}

/// The script and the labels of a MapEventPage of the open map.
pub fn page(page: u64) -> Option<(Vec<u8>, Vec<usize>)> {
    // The labels are a std::vector<int>. (MapEventData::jumpLabel)
    let (first, end) = (p(page + 0x90), p(page + 0x98));
    let labels = block(first, end.saturating_sub(first).min(4 * 255) as usize).unwrap_or_default();
    Some((bytes(p(page + 0x80))?, labels.as_chunks().0.iter().map(|n| i32::from_ne_bytes(*n) as usize).collect()))
}

/// Whether each question of a script has two answers. `visit` can say yes or no, but not choose a floor.
fn yes_or_no(script: &[Command]) -> bool {
    script.iter().filter(|c| c.0 == cmd::CHOICE).all(|c| c.1.first() == Some(&2))
}

/// Where somebody brings the player who talks to them and says yes. Not when that depends on something or on what is
/// chosen, starts a fight, or is a part of a quest.
fn brings(script: &[u8]) -> Option<Spot> {
    let all = commands(script);
    let mut ways = all.iter().filter(|c| c.0 == cmd::GOTO).map(|c| Some((arg(c.1, 0)?, (arg(c.1, 4)?, arg(c.1, 8)?))));
    let to = ways.next()??;
    let depends = all.iter().any(|c| [cmd::IF_SWITCH, cmd::IF_ITEM, cmd::IF_QUEST, cmd::IF_OTHER[0], cmd::IF_OTHER[1], cmd::FIGHT, cmd::QUEST, cmd::QUEST_START, cmd::QUEST_END].contains(&c.0));
    (!depends && yes_or_no(&all) && ways.all(|w| w == Some(to))).then_some(to)
}

/// The number of the fight that a script begins after a question that can be answered with no, as the boss of an
/// exploration asks. Not one of a quest.
fn boss(all: &[Command]) -> Option<i32> {
    let fight = all.iter().position(|c| c.0 == cmd::FIGHT)?;
    let asks = all[..fight].iter().any(|c| c.0 == cmd::CHOICE) && yes_or_no(all);
    let other = [cmd::QUEST_START, cmd::QUEST_END, cmd::IF_ITEM];
    arg(all[fight].1, 0).filter(|_| asks && !all.iter().any(|c| other.contains(&c.0)))
}

/// Whether a script begins a fight now, as a boss or the story does: a way to something else leads around it.
pub fn fights(now: &[Command]) -> bool {
    boss(now).is_some() || now.iter().any(|c| c.0 == cmd::QUEST)
}

/// What an event is while its switches stand like this.
struct Page { solid: bool, term: u8, switches: Vec<(i32, bool)>, labels: Vec<usize>, script: Vec<u8> }

impl Page {
    /// Whether the player starts it by stepping on it, or by tapping it or walking against it.
    fn stepped(&self) -> bool {
        matches!(self.term, 1 | 2)
    }
    fn touched(&self) -> bool {
        matches!(self.term, 3 | 6 | 7)
    }
    fn now(&self, world: &World) -> Vec<Command<'_>> {
        now(&self.script, &self.labels, &|s| world.on.contains(&s))
    }
    /// The switches that keep it from beginning this step of a quest, of which each one would be enough: empty when it takes several. None:
    /// it begins it, or something else than switches decides that.
    fn waits(&self, step: i32, world: &World) -> Option<Vec<i32>> {
        let begins = |on: &dyn Fn(i32) -> bool| now(&self.script, &self.labels, on).iter().any(|c| c.0 == cmd::QUEST_START && arg(c.1, 4) == Some(step));
        let off = RefCell::new(Vec::new());
        let asked = |s| {
            let on = world.on.contains(&s);
            if !on {
                off.borrow_mut().push(s);
            }
            on
        };
        if begins(&asked) {
            return None;
        }
        let mut enough = off.take();
        enough.retain(|one| begins(&|s| s == *one || world.on.contains(&s)));
        (!enough.is_empty() || begins(&|_| true)).then_some(enough)
    }
    /// Where it leads as a door, by what it does now.
    fn leads(&self, now: &[Command]) -> Option<Spot> {
        leads(now).filter(|_| self.stepped() || self.touched())
    }
}

struct Event { kind: u8, at: (i32, i32), hits: Vec<(i32, i32)>, area: Vec<(i32, i32)>, pages: Vec<Page> }

struct Room { w: i32, h: i32, ground: Vec<Ground>, events: Vec<Event> }

type Rooms = BTreeMap<i32, Room>;

/// The head of a script file, up to its rooms; an added one (`base` false) has no list of fields.
/// Gives the version of the format. (MapDrawManager::initMapData and initAppendData)
fn head(r: &mut Reader, base: bool) -> Option<i32> {
    r.int()?;
    let version = r.int()?;
    r.take(if version >= 0x3fe { 16 } else { 12 })?;
    if base {
        r.int()?;
    }
    for _ in 0..r.int()? {
        r.short()?;
        let name = r.count()?;
        r.take(name)?;
    }
    if base && version >= 0x3f7 {
        let fields = r.count()?;
        r.take(4 * fields)?;
    }
    Some(version)
}

/// The rooms of a place. (MapDrawManager::loadMapData)
fn rooms(script: &[u8]) -> Option<Rooms> {
    let mut r = Reader::new(script);
    let version = head(&mut r, true)?;
    let mut all = Rooms::new();
    for _ in 0..r.count()? {
        // The file of Grandport ends one room before its count.
        if r.at == r.b.len() && !all.is_empty() {
            break;
        }
        let size = r.int()? as usize;
        let room = r.take(size.checked_sub(4)?)?;
        let mut r = Reader::new(room);
        all.insert(r.short()?, self::room(&mut r, version)?);
    }
    Some(all)
}

fn room(r: &mut Reader, version: i32) -> Option<Room> {
    r.int()?; // its name
    let (w, h) = (r.short()?, r.short()?);
    if !(1..=400).contains(&w) || !(1..=400).contains(&h) {
        return None;
    }
    let tiles = (w * h) as usize;
    r.byte()?;
    for _ in 0..4 {
        let drawn = r.byte()? != 0;
        r.take(if drawn { 4 * tiles } else { 0 })?;
    }
    if version >= 0x409 {
        r.take(4 * tiles)?;
    }
    let walls = r.take(tiles)?;
    if version >= 0x3f7 {
        r.take(tiles)?;
    }
    let mut kinds = HashMap::new();
    if version >= 0x3fb {
        for _ in 0..r.int()? {
            kinds.insert((r.int()?, r.int()?), i32::from(r.byte()?));
        }
        if version >= 0x410 {
            let steps = r.int()?.max(0) as usize;
            r.take(9 * steps)?;
        }
    }
    let ground = (0..w * h).map(|i| Ground::new(walls[i as usize] != 0, kinds.get(&(i % w, i / w)).copied().unwrap_or(0))).collect();
    for _ in 0..r.count()? {
        r.take(12)?;
        let (blocks, drawn) = (r.byte()? != 0, r.byte()? != 0);
        if drawn {
            r.take(if blocks { 21 } else { 13 })?;
        }
    }
    Some(Room { w, h, ground, events: events(r, version)? })
}

/// (MapEventData::read, MapEventPage::MapEventPage)
fn events(r: &mut Reader, version: i32) -> Option<Vec<Event>> {
    let mut all = Vec::new();
    for _ in 0..r.count()? {
        r.take(if version >= 0x400 { 4 } else { 2 })?;
        let kind = r.byte()?;
        let corner = [r.int()? as f32, r.int()? as f32];
        let size = [r.short()?, r.short()?];
        let hits = [r.short()?, r.short()?, r.short()?, r.short()?];
        r.short()?;
        if version >= 0x416 {
            r.take(2)?;
        }
        let mut pages = Vec::new();
        for _ in 0..r.byte()? {
            if r.byte()? != 0 {
                match kind {
                    1 => { r.int()?; }
                    31 => {
                        r.int()?;
                        let name = r.count()?;
                        r.take(name + 1)?;
                    }
                    _ => { r.short()?; }
                }
                r.take(11 + usize::from(version >= 0x40a) + usize::from(version >= 0x415))?;
            }
            let (solid, term) = (r.byte()? != 0, r.byte()?);
            r.take(2)?;
            let mut switches = Vec::new();
            for _ in 0..r.byte()? {
                switches.push((r.int()?, r.byte()? != 0));
            }
            let labels = (0..r.byte()?).map(|_| r.count()).collect::<Option<_>>()?;
            let script = r.int()?.max(0) as usize;
            pages.push(Page { solid, term, switches, labels, script: r.take(script)?.to_vec() });
        }
        let hit = [corner[0] + hits[0] as f32, corner[1] + hits[1] as f32];
        all.push(Event { kind, at: under(corner, hits), hits: covered(hit, [hits[2], hits[3]]).collect(), area: covered(corner, size).collect(), pages });
    }
    Some(all)
}

/// Put the events of an added script into the rooms. (MapDrawManager::loadAppendData)
fn add(script: &[u8], rooms: &mut Rooms) -> Option<()> {
    let mut r = Reader::new(script);
    let version = head(&mut r, false)?;
    for _ in 0..r.count()? {
        r.int()?;
        let id = r.short()?;
        if version >= 0x3f7 {
            let (w, h) = (r.int()?.max(0) as usize, r.int()?.max(0) as usize);
            r.take(w.checked_mul(h)?)?;
        }
        let new = events(&mut r, version)?;
        if let Some(room) = rooms.get_mut(&id) {
            room.events.extend(new);
        }
    }
    Some(())
}

/// What the player has and did, as far as the scripts ask for it.
#[derive(Clone, Default)]
pub(crate) struct World {
    /// The switches that are on.
    pub on: HashSet<i32>,
    /// Harvest points that have something.
    harvest: HashSet<i32>,
    /// By step of a quest: its state (1 begun, 2 done), and the enemies felled for it: "1040120:3,..".
    pub quests: HashMap<i32, (i32, String)>,
    /// Items, gear and materia, which have different numbers.
    pub items: HashMap<i32, i32>,
}

impl Event {
    /// The last page whose switches fit counts. (MapEventData::checkPage)
    fn page(&self, world: &World) -> Option<&Page> {
        self.pages.iter().rfind(|p| p.switches.iter().all(|(s, on)| world.on.contains(s) == *on))
    }
}

/// Something to take.
#[derive(Clone, Debug)]
struct Stop { id: String, what: String, room: i32, at: (i32, i32), yes: bool, goal: bool }

/// Something that is not taken, and why not.
#[derive(Debug)]
struct Left { id: String, what: String, room: i32, at: (i32, i32), why: String }

/// What was asked for: also locked chests; the goal at the end, as for an exploration that is played, which
/// begins and ends no quests on the way; when nothing else is left a boss, and the goal after the last one, or what the story
/// waits for; and what to leave out.
#[derive(Default)]
struct Order { keys: bool, goal: bool, boss: bool, story: bool, skip: HashSet<String> }

/// What a quest wants. (F_QUEST_SUB_MST)
pub(crate) struct Task { pub name: String, kind: String, wants: String }

/// What a quest takes: 20 items, 21 gear, 22 materia.
pub(crate) struct Goods { pub kind: i32, pub id: i32, pub count: i32 }

/// "20:290030200:5:100" -> its numbers.
fn numbers(part: &str) -> Vec<i32> {
    part.split(':').map(|v| v.trim().parse().unwrap_or(0)).collect()
}

pub(crate) fn task(db: &Db, step: i32) -> Task {
    let row = db.mst("QUEST_SUB", "7Svg2kdT").get(&step.to_string());
    let get = |key| field(&row, key).unwrap_or_default();
    Task { name: clean(&db.text("QUEST_SUB_NAME", "MST_QUESTSUB_NAME_", &step.to_string())), kind: get("siLGXq94"), wants: get("25oxcKwN") }
}

impl Task {
    pub fn switches(&self) -> impl Iterator<Item = i32> + '_ {
        self.wants.split(',').filter(|_| self.kind == "3").filter_map(|s| s.trim().parse().ok())
    }

    /// What it takes, empty when it asks for something else.
    pub fn goods(&self) -> Vec<Goods> {
        let one = |part: &str| if let [kind, id, count, ..] = numbers(part)[..] { Some(Goods { kind, id, count }) } else { None };
        self.wants.split(',').filter(|_| self.kind == "1").filter_map(one).collect()
    }

    /// What keeps this quest from being finished now: None when nothing does. Rare things and gear are
    /// not given away. `sets`: the switches that the talk itself turns on. (UserQuestSubInfo::isComplete)
    pub fn lacks(&self, db: &Db, world: &World, felled: &str, sets: &[i32]) -> Option<String> {
        let wants: Vec<Vec<i32>> = self.wants.split(',').map(numbers).collect();
        let get = |v: &[i32], i: usize| v.get(i).copied().unwrap_or(0);
        let one = |(n, v): (usize, &Vec<i32>)| match self.kind.as_str() {
            "1" => {
                let (kind, item, count) = (get(v, 0), get(v, 1), get(v, 2));
                let rarity: i32 = field(&db.mst("ITEM", "tL6G9egd").get(&item.to_string()), "52KBR9qV").and_then(|r| r.parse().ok()).unwrap_or(9);
                let has = world.items.get(&item).copied().unwrap_or(0);
                let wants = format!("wants {count} {}, you have {has}", db.goods_name(&kind.to_string(), &item.to_string()));
                let given = kind == 20 && rarity < 4 && item / 1_000_000 != 290;
                if has < count { Some(wants) } else { (!given).then(|| format!("{wants}: give it by hand")) }
            }
            "2" => {
                let done = felled.split(',').nth(n).map(numbers).map_or(0, |v| get(&v, 1));
                (done < get(v, 1)).then(|| format!("{done} of {} {} felled", get(v, 1), monster_name(get(v, 0)).unwrap_or_else(|| "enemies".into())))
            }
            "3" => (!world.on.contains(&get(v, 0)) && !sets.contains(&get(v, 0))).then(|| "not found yet what it asks for".to_string()),
            _ => None,
        };
        let lacks: Vec<String> = wants.iter().enumerate().filter_map(one).collect();
        (!lacks.is_empty()).then(|| lacks.join("; "))
    }
}

/// Everything in the rooms that can be taken, and what has to be left.
fn stops(rooms: &Rooms, world: &World, order: &Order, db: &Db) -> (Vec<Stop>, Vec<Left>) {
    let (mut stops, mut left): (Vec<Stop>, Vec<Left>) = (Vec::new(), Vec::new());
    // The switches that quests wait for which are begun: whoever or whatever sets one is a part of them.
    let mut steps: HashMap<i32, String> = HashMap::new();
    for (step, _) in world.quests.iter().filter(|q| q.1 .0 == 1) {
        let task = task(db, *step);
        steps.extend(task.switches().filter(|s| !world.on.contains(s)).map(|s| (s, task.name.clone())));
    }
    let story = opens::story(db);
    let cause = LazyCell::new(|| opens::cause(db)); // reads large tables
    for (&room, r, event, page) in rooms.iter().flat_map(|(id, r)| r.events.iter().filter_map(move |e| Some((id, r, e, e.page(world)?)))) {
        let (script, now) = (commands(&page.script), page.now(world));
        // A line of tiles can begin in a wall: the tiles beside that one may all lie behind the line.
        let free = |(x, y): &(i32, i32)| (0..r.w).contains(x) && (0..r.h).contains(y) && r.ground[(y * r.w + x) as usize] != Ground::Wall;
        let line = Some(&event.area).filter(|_| page.stepped() && !page.solid && event.kind != 19 && !free(&event.at));
        let at = line.and_then(|l| l.iter().copied().find(free)).unwrap_or(event.at);
        let sets: Vec<i32> = turns(&script).into_iter().filter(|t| t.1).map(|t| t.0).collect();
        let started = page.stepped() || page.touched();
        let has = |c: u8| script.iter().find(|s| s.0 == c).map(|s| s.1);
        let begun = |c: u8| script.iter().filter(move |s| s.0 == c).filter_map(|s| arg(s.1, 4)).map(|step| (step, world.quests.get(&step).map_or(0, |q| q.0)));
        let mut stop = |id: String, what: String, yes: bool| {
            // Two events can stand in one place, for example a person and what is said there.
            if !stops.iter().any(|s| s.id == id && s.room == room) {
                stops.push(Stop { id, what, room, at, yes, goal: false });
            }
        };
        let treasure = cmd::TREASURE.iter().find_map(|c| arg(has(*c)?, 0));
        // 25: something that glitters on the ground.
        if let Some(treasure) = treasure.filter(|_| [2, 25].contains(&event.kind) && started) {
            let id = format!("c{treasure}");
            let key = has(cmd::IF_ITEM).and_then(|a| arg(a, 4));
            let keys = key.and_then(|k| world.items.get(&k)).copied().unwrap_or(0);
            if key.is_some() && !(order.keys && keys > 0) {
                left.push(Left { id, what: "locked chest".into(), room, at, why: format!("{keys} keys{}", if keys > 0 { ", opened by tour keys" } else { "" }) });
            } else {
                stop(id, if key.is_some() { "locked chest" } else if event.kind == 25 { "treasure" } else { "chest" }.into(), key.is_some());
            }
        } else if let Some(point) = has(cmd::HARVEST).filter(|_| event.kind == 14 && page.stepped()).and_then(|a| arg(a, 0)) {
            if world.harvest.contains(&point) {
                stop(format!("h{point}"), "harvest".into(), false);
            }
        } else if let Some((step, _)) = begun(cmd::QUEST_END).find(|s| s.1 == 1 && !order.goal) {
            let task = task(db, step);
            match task.lacks(db, world, &world.quests[&step].1, &sets) {
                Some(why) => left.push(Left { id: format!("e{step}"), what: format!("quest \"{}\"", task.name), room, at, why }),
                None => stop(format!("e{step}"), format!("quest \"{}\" done", task.name), true),
            }
        } else if let Some((step, _)) = begun(cmd::QUEST_START).find(|s| s.1 == 0 && page.waits(s.0, world).is_none()).filter(|_| started && !order.goal) {
            stop(format!("s{step}"), format!("quest \"{}\" begun", task(db, step).name), true);
        } else if let Some(name) = sets.iter().find_map(|s| steps.get(s)).filter(|_| started) {
            stop(format!("p{room}:{},{}", at.0, at.1), format!("a part of quest \"{name}\""), !order.goal);
        } else if let Some(fight) = boss(&now).filter(|_| started && !order.goal) {
            // It can wait on each tile of a line.
            stops.push(Stop { id: format!("b{fight}"), what: "boss".into(), room, at, yes: true, goal: false });
        } else if let Some(switch) = goes_on(&now, &story, world, db).filter(|_| started && !order.goal) {
            let (id, what) = (format!("m{switch}"), "the next scene of the story".to_string());
            if has(cmd::IF_ITEM).is_some() || !yes_or_no(&script) {
                left.push(Left { id, what, room, at, why: "it wants a thing or a choice: go there by hand".into() });
            } else {
                // It can wait on each tile of a line too.
                stops.push(Stop { id, what, room, at, yes: true, goal: false });
            }
        } else if event.kind == 19 && (order.goal || order.boss) {
            stops.push(Stop { id: format!("g{room}:{},{}", at.0, at.1), what: "goal".into(), room, at, yes: false, goal: true });
        } else if let Some((step, switches)) = begun(cmd::QUEST_START).filter(|s| s.1 == 0).find_map(|s| Some((s.0, page.waits(s.0, world)?))).filter(|_| started && !order.goal) {
            let first = switches.into_iter().find_map(|s| cause(s));
            let why = first.map_or("it cannot be begun yet".into(), |what| format!("it needs {what} first"));
            left.push(Left { id: format!("s{step}"), what: format!("quest \"{}\"", task(db, step).name), room, at, why });
        } else if let Some((switch, _)) = turns(&now).into_iter().find(|t| t.1 && !world.on.contains(&t.0)).filter(|_| page.touched() && has(cmd::SAY).is_some() && brings(&page.script).is_none() && !order.goal) {
            left.push(Left { id: format!("t{switch}"), what: "talk".into(), room, at, why: format!("it turns on {}: go there by hand", opens::side_quest(db, switch).unwrap_or("something".into())) });
        }
    }
    (stops, left)
}

/// The switch of the story that is still off and that a script turns on, by itself or by the quest that it begins.
fn goes_on(now: &[Command], story: &HashSet<i32>, world: &World, db: &Db) -> Option<i32> {
    let quest = now.iter().find(|c| c.0 == cmd::QUEST).and_then(|c| arg(c.1, 1));
    let more = quest.map_or(Vec::new(), |q| opens::sets(&db.mst("MISSION", "qo3PECw6").get(&q.to_string())));
    turns(now).into_iter().filter(|t| t.1).map(|t| t.0).chain(more).find(|s| story.contains(s) && !world.on.contains(s))
}

/// A room as it stands now, with its doors: the tile to go to and where that leads.
struct Open { map: Map, doors: Vec<Door> }

/// `talk`: somebody who brings the player there after a talk. `then`: how the lifts stand behind it.
struct Door { at: (i32, i32), to: Spot, talk: bool, then: usize, beside: Vec<(i32, i32)> }

/// The rooms, once for each way in which the lifts of the place can stand; the first one is that of now. A lift is a door that
/// turns a switch: only then its door on the other floor is there.
type Places = Vec<BTreeMap<i32, Open>>;

/// The switches that a script turns.
fn turns(script: &[Command]) -> Vec<(i32, bool)> {
    script.iter().filter(|c| c.0 == cmd::SWITCH).filter_map(|c| Some((arg(c.1, 0)?, *c.1.get(4)? == 1))).collect()
}

/// How the lifts can stand: which of their switches are on, and what each door turns of them.
struct Lifts { switches: HashSet<i32>, states: Vec<BTreeSet<i32>> }

impl Lifts {
    /// More ways than any place has: then they stand as they do now.
    const MOST: usize = 64;

    fn new(rooms: &Rooms, world: &World) -> Lifts {
        let doors = rooms.values().flat_map(|r| &r.events).flat_map(|e| &e.pages).filter(|p| p.leads(&p.now(world)).is_some());
        let turned: Vec<Vec<(i32, bool)>> = doors.map(|p| turns(&commands(&p.script))).collect();
        // Doors turn it on and off again; what stays on is a step of the story.
        let is = |on: bool| turned.iter().flatten().filter(|t| t.1 == on).map(|t| t.0).collect::<HashSet<i32>>();
        let switches: HashSet<i32> = is(true).intersection(&is(false)).copied().collect();
        let mut lifts = Lifts { states: vec![switches.iter().filter(|s| world.on.contains(s)).copied().collect()], switches };
        let mut n = 0;
        while n < lifts.states.len() && lifts.states.len() <= Lifts::MOST {
            for turns in &turned {
                let next = lifts.after(n, turns);
                if !lifts.states.contains(&next) {
                    lifts.states.push(next);
                }
            }
            n += 1;
        }
        if lifts.states.len() > Lifts::MOST {
            lifts.states.truncate(1);
        }
        lifts
    }

    /// How they stand after these turns.
    fn after(&self, state: usize, turns: &[(i32, bool)]) -> BTreeSet<i32> {
        let mut next = self.states[state].clone();
        for (switch, on) in turns.iter().filter(|t| self.switches.contains(&t.0)) {
            if *on { next.insert(*switch) } else { next.remove(switch) };
        }
        next
    }
}

/// A tile of a room.
type Spot = (i32, (i32, i32));

/// `calm`: around the tiles where a boss or a fight of the story waits, and with the people who bring the player somewhere after a talk.
fn open(rooms: &Rooms, world: &World, calm: bool) -> Places {
    let lifts = Lifts::new(rooms, world);
    let stands = |state: usize| {
        let mut world = world.clone();
        world.on.retain(|s| !lifts.switches.contains(s));
        world.on.extend(&lifts.states[state]);
        world
    };
    (0..lifts.states.len()).map(|n| open_now(rooms, &stands(n), calm, &|turns| lifts.states.iter().position(|s| *s == lifts.after(n, turns)).unwrap_or(0))).collect()
}

/// `then`: how the lifts stand after these turns.
fn open_now(rooms: &Rooms, world: &World, calm: bool, then: &dyn Fn(&[(i32, bool)]) -> usize) -> BTreeMap<i32, Open> {
    let one = |r: &Room| {
        let (mut shut, mut carry, mut doors) = (Vec::new(), Vec::new(), Vec::new());
        for (e, page) in r.events.iter().filter_map(|e| Some((e, e.page(world)?))) {
            if page.solid {
                shut.extend(&e.hits);
            }
            let tiles = if page.solid || page.touched() { &e.hits } else { &e.area };
            let now = page.now(world);
            let to = page.leads(&now);
            // An exit without a way of its own leaves the place. The picture of a goal is larger than its tile.
            match e.kind {
                19 | 30 => carry.push(vec![e.at]),
                _ if page.stepped() && (to.is_some() || e.kind == 15) => carry.push(tiles.clone()),
                _ if calm && (page.stepped() || page.touched()) && fights(&now) => carry.push(tiles.clone()),
                _ => {}
            }
            if let Some(to) = to.filter(|to| rooms.contains_key(&to.0)) {
                let then = then(&turns(&now));
                doors.extend(tiles.iter().map(|t| (*t, to, false, then)));
            } else if let Some(to) = brings(&page.script).filter(|to| calm && page.touched() && rooms.contains_key(&to.0)) {
                doors.push((e.at, to, true, then(&[])));
            }
        }
        let map = Map::away(r.w, r.h, r.ground.clone(), &shut, carry);
        let doors = doors.into_iter().map(|(at, to, talk, then)| Door { at, to, talk, then, beside: map.beside(at) }).collect();
        Open { map, doors }
    };
    rooms.iter().map(|(id, r)| (*id, one(r))).collect()
}

/// A stand of a stop, and how the lifts stand on arriving there.
type Stand = (usize, usize, usize);

/// The quickest ways from one place to each stand of each stop: how long, and through which doors.
type Trips = HashMap<Stand, (u32, Vec<Leg>)>;

/// A door that is gone through, where it leads, and whether it takes a talk.
type Leg = ((i32, i32), Spot, bool);

struct Planner<'a> {
    places: &'a Places,
    stops: &'a [Stop],
    /// The places from which each stop can be taken: tiles beside it, those near each other together.
    stands: Vec<Vec<Vec<(i32, i32)>>>,
    /// By how the lifts stand, and tile: what can be reached from there in the same room.
    seen: HashMap<(usize, Spot), Reach>,
}

/// In one room: the frames to each stand of each stop, and to each door.
#[derive(Clone, Default)]
struct Reach { stands: Vec<((usize, usize), u32)>, doors: Vec<(Leg, usize, u32)> }

impl<'a> Planner<'a> {
    fn new(places: &'a Places, stops: &'a [Stop]) -> Planner<'a> {
        let stands = stops.iter().map(|s| {
            let map = &places[0][&s.room].map;
            stands(map, map.edge(s.at).unwrap_or_else(|| map.beside(s.at)))
        }).collect();
        Planner { places, stops, stands, seen: HashMap::new() }
    }

    fn reach(&mut self, lifts: usize, from: Spot) -> &Reach {
        let (places, stops, stands) = (self.places, self.stops, &self.stands);
        self.seen.entry((lifts, from)).or_insert_with(|| {
            let Some(room) = places[lifts].get(&from.0) else { return Reach::default() };
            let ways = room.map.frames(from.1);
            let near = |tiles: &[(i32, i32)]| tiles.iter().filter_map(|t| ways.to(*t)).min();
            let here = stops.iter().enumerate().filter(|s| s.1.room == from.0);
            let stands = here.flat_map(|(i, _)| stands[i].iter().enumerate().filter_map(move |(k, tiles)| Some(((i, k), near(tiles)?)))).collect();
            let doors = room.doors.iter().filter_map(|d| Some(((d.at, d.to, d.talk), d.then, near(&d.beside)?))).collect();
            Reach { stands, doors }
        })
    }

    /// (Dijkstra over the tiles where doors lead)
    fn trips(&mut self, lifts: usize, from: Spot) -> Trips {
        let mut trips = Trips::default();
        let mut open: Vec<(u32, (usize, Spot), Vec<Leg>)> = vec![(0, (lifts, from), Vec::new())];
        let mut done = HashSet::new();
        while let Some(next) = (0..open.len()).min_by_key(|i| (open[*i].0, open[*i].2.len())) {
            let (cost, at, legs) = open.swap_remove(next);
            if !done.insert(at) {
                continue;
            }
            let reach = self.reach(at.0, at.1).clone();
            for ((stop, side), frames) in reach.stands {
                let stand = (stop, side, at.0);
                let known = trips.get(&stand).map_or(u32::MAX, |t| t.0);
                if cost + frames < known {
                    trips.insert(stand, (cost + frames, legs.clone()));
                }
            }
            for (leg, then, frames) in reach.doors {
                if !done.contains(&(then, leg.1)) {
                    open.push((cost + frames + DOOR + if leg.2 { TALK } else { 0 }, (then, leg.1), [&legs[..], &[leg]].concat()));
                }
            }
        }
        trips
    }
}

/// The tiles from which a thing can be taken, in groups: those that are a longer walk apart, as on two sides of
/// a wall, are different places.
fn stands(map: &Map, mut tiles: Vec<(i32, i32)>) -> Vec<Vec<(i32, i32)>> {
    let mut all = Vec::new();
    while !tiles.is_empty() {
        let first = tiles.remove(0);
        let ways = map.frames(first);
        let (near, far): (Vec<_>, Vec<_>) = tiles.into_iter().partition(|t| ways.to(*t).is_some_and(|f| f <= NEAR));
        all.push([vec![first], near].concat());
        tiles = far;
    }
    all
}

/// A stop of the finished plan: when it is reached, and through which doors.
#[derive(Debug)]
struct Planned { stop: usize, frames: u32, legs: Vec<Leg> }

/// Too long: there is no way.
const NEVER: u32 = u32::MAX / 4;

/// The time that each way takes, between the stands of the stops; the first one is the start.
struct Times { stands: Vec<Stand>, of: HashMap<usize, Vec<usize>>, cost: Vec<Vec<u32>> }

impl Times {
    /// The least time for an order of stops, and the stands on that way.
    fn walk(&self, order: &[usize]) -> (u32, Vec<usize>) {
        let mut ends: Vec<Vec<(u32, usize)>> = vec![vec![(0, 0)]];
        for stop in order {
            let before: Vec<(u32, usize)> = ends[ends.len() - 1].clone();
            let old = |n: usize| if ends.len() == 1 { 0 } else { self.of[&order[ends.len() - 2]][n] };
            let to = |stand: &usize| before.iter().enumerate().map(|(n, b)| ((b.0 + self.cost[old(n)][*stand] + TAKE).min(NEVER), n)).min().unwrap_or((NEVER, 0));
            let next = self.of[stop].iter().map(to).collect();
            ends.push(next);
        }
        let last = &ends[ends.len() - 1];
        let mut at = (0..last.len()).min_by_key(|n| last[*n].0).unwrap_or(0);
        let total = last[at].0;
        let mut way = Vec::new();
        for (n, stop) in order.iter().enumerate().rev() {
            way.push(self.of[stop][at]);
            at = ends[n + 1][at].1;
        }
        way.reverse();
        (total, way)
    }

    fn time(&self, order: &[usize]) -> u32 {
        let (mut now, mut next) = (vec![(0, 0)], Vec::new());
        for stop in order {
            next.clear();
            next.extend(self.of[stop].iter().map(|to| (now.iter().map(|(c, from)| (c + self.cost[*from][*to] + TAKE).min(NEVER)).min().unwrap_or(NEVER), *to)));
            std::mem::swap(&mut now, &mut next);
        }
        now.iter().map(|n| n.0).min().unwrap_or(NEVER)
    }
}

/// The order in which all stops that can be reached take the least time, goals at the end, and the rooms
/// that can be reached.
fn plan(places: &Places, stops: &[Stop], start: Spot) -> (Vec<Planned>, HashSet<i32>) {
    let mut planner = Planner::new(places, stops);
    // From the start and each stand that can be reached at all, the ways to the others.
    let mut trips = vec![planner.trips(0, start)];
    let mut stands = vec![(usize::MAX, 0, 0)];
    let mut n = 0;
    while n < trips.len() {
        let new: Vec<Stand> = trips[n].keys().filter(|s| !stands.contains(s)).copied().collect();
        for (stop, side, lifts) in new {
            trips.push(planner.trips(lifts, (stops[stop].room, planner.stands[stop][side][0])));
            stands.push((stop, side, lifts));
        }
        n += 1;
    }
    let mut of: HashMap<usize, Vec<usize>> = HashMap::new();
    stands.iter().enumerate().skip(1).for_each(|(n, s)| of.entry(s.0).or_default().push(n));
    let cost = trips.iter().map(|t| stands.iter().map(|s| t.get(s).map_or(NEVER, |t| t.0)).collect()).collect();
    let times = Times { stands, of, cost };
    let (goals, mut open): (Vec<usize>, Vec<usize>) = (0..stops.len()).filter(|i| times.of.contains_key(i)).partition(|i| stops[*i].goal);
    // The way to the goal counts too. Without one from there, a thing is better than the goal.
    let time = |order: &[usize]| match (times.time(order), times.time(&[order, &goals].concat())) {
        (NEVER, _) => NEVER,
        (alone, NEVER) => alone + NEVER / 2,
        (_, all) => all,
    };
    // Put in what lengthens the way least, then turn round and move pieces as long as that shortens it.
    let mut order: Vec<usize> = Vec::new();
    while !open.is_empty() {
        let options = open.iter().enumerate().flat_map(|(i, s)| (0..=order.len()).map(move |at| (i, *s, at)));
        let best = options.map(|(i, s, at)| (time(&[&order[..at], &[s], &order[at..]].concat()), i, at)).min();
        let Some((cost, i, at)) = best else { break };
        let stop = open.swap_remove(i);
        // Two things can lie behind different ways of no return: then only one can be had.
        if cost < NEVER {
            order.insert(at, stop);
        }
    }
    let mut now = time(&order);
    loop {
        let n = order.len();
        let turned = (0..n).flat_map(|a| (a + 1..n).map(move |b| (a, b))).map(|(a, b)| {
            let mut new = order.clone();
            new[a..=b].reverse();
            new
        });
        let moved = (0..n).flat_map(|a| (1..=3.min(n - a)).flat_map(move |len| (0..=n - len).map(move |to| (a, len, to)))).filter(|(a, _, to)| a != to).map(|(a, len, to)| {
            let mut new = order.clone();
            let piece: Vec<usize> = new.drain(a..a + len).collect();
            new.splice(to..to, piece);
            new
        });
        let Some((cost, best)) = turned.chain(moved).map(|o| (time(&o), o)).min().filter(|b| b.0 < now) else { break };
        (now, order) = (cost, best);
    }
    for goal in goals {
        if times.time(&[&order[..], &[goal]].concat()) < NEVER {
            order.push(goal);
        }
    }
    let (_, way) = times.walk(&order);
    let (mut frames, mut at) = (0, 0);
    let plan = way.into_iter().map(|stand| {
        let (cost, legs) = trips[at][&times.stands[stand]].clone();
        (frames, at) = (frames + cost + TAKE, stand);
        Planned { stop: times.stands[stand].0, frames, legs }
    }).collect();
    (plan, planner.seen.keys().map(|s| s.1 .0).collect())
}

/// People who turn a switch in a talk that opens the way to something which cannot be reached now. Not those who
/// want a thing for it, nor those with a quest, which `stops` knows.
fn openers(rooms: &Rooms, world: &World, now: &Places, stops: &[Stop], start: Spot) -> Vec<Stop> {
    let reached = |places: &Places, stops: &[Stop]| -> HashSet<usize> { Planner::new(places, stops).trips(0, start).into_keys().map(|s| s.0).collect() };
    let near = reached(now, stops);
    // A room can have a copy with the same things.
    let had: HashSet<&str> = near.iter().map(|i| stops[*i].id.as_str()).collect();
    let far: Vec<Stop> = stops.iter().filter(|s| !had.contains(s.id.as_str())).cloned().collect();
    if far.is_empty() {
        return Vec::new();
    }
    let (mut people, mut news) = (Vec::new(), Vec::new());
    for (&room, event, page) in rooms.iter().flat_map(|(id, r)| r.events.iter().filter_map(move |e| Some((id, e, e.page(world)?)))) {
        let script = commands(&page.script);
        let has = |all: &[u8]| script.iter().any(|s| all.contains(&s.0));
        if !page.touched() || !has(&[cmd::SAY, cmd::CHOICE]) || has(&[cmd::FIGHT, cmd::QUEST, cmd::IF_ITEM, cmd::QUEST_START, cmd::QUEST_END]) || has(&cmd::TREASURE) || !yes_or_no(&script) {
            continue;
        }
        let new: Vec<(i32, bool)> = turns(&script).into_iter().filter(|(s, on)| world.on.contains(s) != *on).collect();
        if !new.is_empty() {
            people.push(Stop { id: format!("o{room}:{},{}", event.at.0, event.at.1), what: String::new(), room, at: event.at, yes: true, goal: false });
            news.push(new);
        }
    }
    let near = reached(now, &people);
    let mut tried = HashSet::new();
    let mut all = Vec::new();
    for (i, mut person) in people.into_iter().enumerate().filter(|p| near.contains(&p.0)) {
        if !tried.insert(&news[i]) {
            continue;
        }
        let mut then = world.clone();
        for (switch, on) in &news[i] {
            if *on { then.on.insert(*switch) } else { then.on.remove(switch) };
        }
        if let Some(n) = reached(&open(rooms, &then, true), &far).into_iter().min() {
            person.what = format!("talk that opens the way to a thing out of reach ({})", far[n].what);
            all.push(person);
        }
    }
    all
}

/// The one of these that is the shortest way off.
fn nearest(places: &Places, mut stops: Vec<Stop>, start: Spot) -> Option<Stop> {
    let near = Planner::new(places, &stops).trips(0, start).into_iter().min_by_key(|(stand, trip)| (trip.0, *stand))?.0 .0;
    Some(stops.swap_remove(near))
}

/// The plan as text. For each stop a line "stop ID yes|no SECONDS WAY | what": the way is each door with the
/// room and the tile behind it ("62,48>74:16,31", with "?" before ">" when it takes a talk), then the tile
/// (`visit` takes it like that); yes: the thing's own question is answered with yes. Then "left ID what: why". Before them
/// "still ID" for each thing that is to be left out and is still there.
fn text(rooms: &Rooms, start: Spot, world: &World, order: &Order, db: &Db) -> String {
    let (stops, mut left) = stops(rooms, world, order, db);
    let named = |s: &Stop| order.skip.contains(&format!("{},{}", s.at.0, s.at.1));
    // A boss and a scene are left out on all their tiles.
    let lines: HashSet<String> = stops.iter().filter(|s| s.id.starts_with(['b', 'm']) && named(s)).map(|s| s.id.clone()).collect();
    let (away, stops): (Vec<Stop>, Vec<Stop>) = stops.into_iter().partition(|s| named(s) || lines.contains(&s.id));
    left.extend(away.into_iter().map(|s| Left { id: s.id, what: s.what, room: s.room, at: s.at, why: "left out, as you said".into() }));
    let (mut skipped, mut stops): (Vec<Stop>, Vec<Stop>) = stops.into_iter().partition(|s| order.skip.contains(&s.id));
    // `play` leaves talks to the player.
    let open = open(rooms, world, !order.goal);
    let bosses: Vec<Stop>;
    (bosses, stops) = stops.into_iter().partition(|s| s.id.starts_with('b'));
    let scenes: Vec<Stop>;
    (scenes, stops) = stops.into_iter().partition(|s| s.id.starts_with('m'));
    let goals: Vec<Stop>;
    (goals, stops) = stops.into_iter().partition(|s| s.goal && order.boss);
    if !order.goal {
        let mut openers = openers(rooms, world, &open, &stops, start);
        openers.retain(|o| !order.skip.contains(&format!("{},{}", o.at.0, o.at.1)) && !stops.iter().chain(&scenes).any(|s| (s.room, s.at) == (o.room, o.at)));
        let (tried, new): (Vec<Stop>, Vec<Stop>) = openers.into_iter().partition(|o| order.skip.contains(&o.id));
        skipped.extend(tried);
        // What a talk of the plan turns on is not left, also not where a copy of the room has the same person.
        let pages = new.iter().flat_map(|o| rooms[&o.room].events.iter().filter(|e| e.at == o.at)).filter_map(|e| e.page(world));
        let turned: HashSet<String> = pages.flat_map(|p| turns(&commands(&p.script))).map(|t| format!("t{}", t.0)).collect();
        left.retain(|l| !turned.contains(&l.id));
        stops.extend(new);
    }
    let (mut way, mut reached) = plan(&open, &stops, start);
    if order.story && way.is_empty() {
        stops.extend(nearest(&open, scenes.clone(), start));
        (way, reached) = plan(&open, &stops, start);
    }
    if order.boss && way.is_empty() {
        // One that was fought and is still there, that is to be left out, or that cannot be reached, keeps the player here. So
        // does a scene of the story that was asked for.
        let holds = |id: &String| id.starts_with('b') || order.story && id.starts_with('m');
        let stays = !scenes.is_empty() && order.story || skipped.iter().map(|s| &s.id).chain(left.iter().map(|l| &l.id)).any(holds);
        let last = if bosses.is_empty() && !stays { goals } else { bosses.clone() };
        match nearest(&open, last.clone(), start) {
            Some(stop) => stops.push(stop),
            None => stops.extend(last.into_iter().filter(|s| s.goal)), // told as left
        }
        (way, reached) = plan(&open, &stops, start);
    }
    let place = |room: i32, (x, y): (i32, i32)| if room == start.0 { format!("{x},{y}") } else { format!("{x},{y} in {}x{}", rooms[&room].w, rooms[&room].h) };
    let mut out: String = skipped.iter().map(|s| format!("still {}\n", s.id)).collect();
    for p in &way {
        let s = &stops[p.stop];
        let legs: String = p.legs.iter().map(|((x, y), (room, to), talk)| format!("{x},{y}{}>{room}:{},{} ", if *talk { "?" } else { "" }, to.0, to.1)).collect();
        let _ = writeln!(out, "stop {} {} {} {legs}{},{} | {} at {}", s.id, if s.yes { "yes" } else { "no" }, p.frames / 60, s.at.0, s.at.1, s.what, place(s.room, s.at));
    }
    let missed = stops.iter().enumerate().filter(|(i, s)| !s.id.starts_with('o') && !way.iter().any(|p| p.stop == *i));
    left.extend(missed.map(|(_, s)| Left { id: s.id.clone(), what: s.what.clone(), room: s.room, at: s.at, why: "no way there now".into() }));
    let why = if !order.boss { "tour boss fights it" } else if way.is_empty() { "no way there now" } else { "comes after the rest" };
    let when = if !order.story { "tour story goes there" } else if way.is_empty() { "no way there now" } else { "comes after the rest" };
    left.extend(scenes.into_iter().map(|s| Left { id: s.id, what: s.what, room: s.room, at: s.at, why: when.into() }));
    left.extend(bosses.into_iter().map(|s| Left { id: s.id, what: s.what, room: s.room, at: s.at, why: why.into() }));
    // A room can have a copy for a scene of the story, with the same chests.
    left.sort_by_key(|l| !reached.contains(&l.room));
    let mut named: HashSet<&str> = way.iter().map(|p| stops[p.stop].id.as_str()).collect();
    for l in left.iter().filter(|l| named.insert(&l.id)) {
        let _ = writeln!(out, "left {} {} at {}: {}", l.id, l.what, place(l.room, l.at), l.why);
    }
    out
}

/// `tour [keys] [goal|boss|story] [ID|X,Y ..]`: the plan for the open place, without the things of these ids or on these tiles.
pub fn tour(words: &str) -> String {
    let Some(at) = map::read(false) else { return "!no map to walk on is open\n".into() }; // a page opens over it
    let words: HashSet<String> = words.split_whitespace().map(String::from).collect();
    let order = Order { keys: words.contains("keys"), goal: words.contains("goal"), boss: words.contains("boss"), story: words.contains("story"), skip: words };
    let db = Db::new(host::package_dir());
    let (Some(rooms), Some(world)) = (loaded(), world(&db)) else { return "!the scripts of this place cannot be read: walk by hand\n".into() };
    // The room that is open has to be the one of the script.
    if rooms.get(&at.id.1).is_none_or(|r| (r.w, r.h) != (at.w, at.h)) {
        return "!the scripts of this place do not fit the open map: walk by hand\n".into();
    }
    let plan = text(&rooms, (at.id.1, at.player), &world, &order, &db);
    if plan.is_empty() { "nothing\n".into() } else { plan }
}

/// The scripts of the open place.
fn loaded() -> Option<Rooms> {
    let manager = map::manager()?;
    let mut rooms = rooms(&bytes(p(manager + SCRIPT))?)?;
    for added in array(p(manager + ADDED)) {
        // One that cannot be read lacks its people only.
        bytes(p(added + 0x28)).and_then(|script| add(&script, &mut rooms));
    }
    Some(rooms)
}

/// What a ByteArray holds.
pub fn bytes(array: u64) -> Option<Vec<u8>> {
    let size = usize::try_from(rd::<i32>(array + 0x34)?).ok().filter(|n| *n < 1 << 26)?;
    block(p(array + 0x28), size)
}

fn block(at: u64, size: usize) -> Option<Vec<u8>> {
    let mut to = vec![0; size];
    (size == 0 || at >= 0x10000 && host::read(at, to.as_mut_ptr(), size)).then_some(to)
}

/// The objects of a cocos2d::__Array.
pub(crate) fn array(array: u64) -> Vec<u64> {
    let list = p(array + 0x30);
    let n = p(list).min(20_000) as usize;
    let all = block(p(list + 0x10), 8 * n).unwrap_or_default();
    all.as_chunks().0.iter().map(|a| u64::from_le_bytes(*a)).collect()
}

/// The objects of a cocos2d::__Dictionary with their numbers.
pub(crate) fn dictionary(dictionary: u64) -> Vec<(i64, u64)> {
    let mut all = Vec::new();
    let mut element = p(dictionary + 0x30);
    while element != 0 && all.len() < 100_000 {
        all.extend(rd::<i64>(p(element + 0x138)).map(|key| (key, p(element + 0x108))));
        element = p(element + 0x120);
    }
    all
}

/// The switches of the game: number, type and place in the text of that type. (F_SWITCH_MST)
static KNOWN: std::sync::Mutex<Vec<(i32, i64, usize)>> = std::sync::Mutex::new(Vec::new());

pub fn clear() {
    *KNOWN.lock().unwrap_or_else(|e| e.into_inner()) = Vec::new();
}

/// The switches that are on; None before the player's data is there.
pub fn switches(db: &Db) -> Option<HashSet<i32>> {
    let base = game_base()?;
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if known.is_empty() {
        db.mst("SWITCH", "8vAYn3IX").each(|l| {
            let get = |key| field(l, key).and_then(|v| v.parse::<i64>().ok());
            known.extend(get("8vAYn3IX").zip(get("5opcUT9t")).zip(get("QLfe23bu")).map(|((id, kind), at)| (id as i32, kind, at as usize)));
        });
    }
    let texts: HashMap<i64, Vec<u8>> = dictionary(p(base + SWITCHES)).into_iter().map(|(kind, text)| (kind, long(text + 0x28))).collect();
    if known.is_empty() || texts.is_empty() {
        return None;
    }
    Some(known.iter().filter(|(_, kind, at)| texts.get(kind).is_some_and(|t| bit(t, *at))).map(|k| k.0).collect())
}

fn world(db: &Db) -> Option<World> {
    let (base, on) = (game_base()?, switches(db)?);
    let number = |a: u64, at: u64| rd::<i32>(a + at).unwrap_or(0);
    let taken: HashSet<i32> = array(p(base + HARVESTED + 0x28)).into_iter().filter(|h| number(*h, 0x28) > 0).map(|h| number(h, 0x24)).collect();
    let harvest = array(p(base + HARVESTS + 0x28)).into_iter().map(|h| number(h, 0x24)).filter(|h| !taken.contains(h)).collect();
    let steps = dictionary(base + QUESTS).into_iter().flat_map(|(_, list)| array(list));
    let quests = steps.map(|q| (number(q, 0x28), (number(q, 0x2c), sstr(q + 0x30)))).filter(|q| q.1 .0 != 0).collect();
    let mut items = items(base);
    ["21", "22"].into_iter().for_each(|kind| items.extend(bag::of_kind(base, kind)));
    Some(World { on, harvest, quests, items })
}

/// `quest [NAME|ID]`: the steps of the side quests whose name has these words, or all that are begun, and how far the player is.
/// From the game's own notes, so a script can know whether a talk or a find has counted. `quest route`: where they go on.
pub fn quest(q: &str) -> String {
    let db = Db::new(host::package_dir());
    let Some(world) = world(&db) else { return bag::NOTHING.into() };
    if q == "route" {
        return errands::route(&db, &world, crate::location());
    }
    let told = quest_steps(q, &world, &db);
    match told.is_empty() {
        true if q.is_empty() => "!no side quest is begun\n".into(),
        true => format!("!no side quest '{q}'\n"),
        false => told,
    }
}

fn quest_steps(q: &str, world: &World, db: &Db) -> String {
    let (mut out, words) = (String::new(), q.to_lowercase());
    db.mst("QUEST_SUB", "7Svg2kdT").each(|row| {
        let get = |key| field(row, key).unwrap_or_default();
        let (id, quest) = (get("7Svg2kdT"), get("Z34jU7ue"));
        let Ok(step) = id.parse::<i32>() else { return };
        let (task, state) = (task(db, step), world.quests.get(&step));
        let wanted = match q {
            "" => state.is_some_and(|s| s.0 == 1),
            _ if q.parse::<i32>().is_ok() => [&id, &quest].contains(&&q.to_string()),
            _ => task.name.to_lowercase().contains(&words),
        };
        if !wanted {
            return;
        }
        let state = match state {
            None => "not begun".to_string(),
            Some((1, felled)) => task.lacks(db, world, felled, &[]).map_or("ready: report it".into(), |why| format!("begun, {why}")),
            Some(_) => "done".into(),
        };
        let _ = writeln!(out, "{id} {}: {state} | {}", task.name, clean(&db.text("QUEST_SUB_DETAIL", "MST_QUESTSUB_GOAL_DETAIL_", &id)));
    });
    out
}

/// How many of each item the player has, by its number.
pub(crate) fn items(base: u64) -> HashMap<i32, i32> {
    let number = |a: u64, at: u64| rd::<i32>(a + at).unwrap_or(0);
    let mut items = HashMap::new();
    array(base + ITEMS).into_iter().for_each(|i| *items.entry(number(i, 0x24)).or_insert(0) += number(i, 0x28));
    items
}

/// `grow`: see `data::grow`.
pub fn grow(q: &str) -> String {
    game_base().map_or("!nogame\n".into(), |base| crate::data::grow(q, &items(base)))
}

/// `stock`: the items that the player has: "23 Red Megacite".
pub fn stock() -> String {
    let Some(base) = game_base() else { return "!nogame\n".into() };
    let db = Db::new(host::package_dir());
    let mut all: Vec<(i32, i32)> = items(base).into_iter().filter(|i| i.1 > 0).collect();
    all.sort_unstable();
    all.into_iter().map(|(id, n)| format!("{n} {}\n", db.goods_name("20", &id.to_string()))).collect()
}

/// A libc++ string of any length.
pub(crate) fn long(at: u64) -> Vec<u8> {
    match rd::<u8>(at) {
        Some(n) if n & 1 == 0 => block(at + 1, usize::from(n >> 1)),
        _ => block(p(at + 16), p(at + 8).min(1 << 20) as usize),
    }
    .unwrap_or_default()
}

/// Four switches are one hexadecimal digit, the first one its highest bit.
pub(crate) fn bit(text: &[u8], at: usize) -> bool {
    text.get(at / 4).and_then(|c| (*c as char).to_digit(16)).is_some_and(|d| d >> (3 - at % 4) & 1 == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::data::tests::game;

    /// Writes scripts as the game reads them, in the newest form that towns use.
    #[derive(Default)]
    struct Writer(Vec<u8>);
    impl Writer {
        fn bytes(mut self, b: &[u8]) -> Writer {
            self.0.extend(b);
            self
        }
        fn shorts(self, v: &[i16]) -> Writer {
            v.iter().fold(self, |w, n| w.bytes(&n.to_be_bytes()))
        }
        fn ints(self, v: &[i32]) -> Writer {
            v.iter().fold(self, |w, n| w.bytes(&n.to_be_bytes()))
        }
    }

    const VERSION: i32 = 0x416;

    fn command(c: u8, args: &[u8]) -> Vec<u8> {
        Writer::default().bytes(&[c]).shorts(&[args.len() as i16]).bytes(args).0
    }

    fn numbers(c: u8, args: &[i32]) -> Vec<u8> {
        command(c, &Writer::default().ints(args).0)
    }

    /// (kind, tile, whether it blocks, how it is started, its switches, its script)
    type Thing = (u8, (i32, i32), bool, u8, Vec<(i32, bool)>, Vec<u8>);

    fn things(all: &[Thing]) -> Vec<u8> {
        let one = |w: Writer, (kind, (x, y), solid, term, switches, script): &Thing| {
            let w = w.ints(&[7]).bytes(&[*kind]).ints(&[x * 58, y * 58]).shorts(&[58, 58, 0, 0, 58, 58, 100]).bytes(&[0, 0, 1]);
            let w = w.bytes(&[0, u8::from(*solid), *term, 0, 0, switches.len() as u8]);
            let w = switches.iter().fold(w, |w, (s, on)| w.ints(&[*s]).bytes(&[u8::from(*on)]));
            // Two labels: its first command, and its end.
            w.bytes(&[2]).shorts(&[0, script.len() as i16]).ints(&[script.len() as i32]).bytes(script)
        };
        all.iter().fold(Writer::default().shorts(&[all.len() as i16]), one).0
    }

    /// '#' is a wall.
    fn place(rooms: &[(i16, &[&str], Vec<Thing>)]) -> Vec<u8> {
        let head = Writer::default().ints(&[1, VERSION, rooms[0].0.into(), 0, 0, 0, 0, 1]).shorts(&[5, 3]).bytes(b"abc").shorts(&[0, rooms.len() as i16]);
        rooms.iter().fold(head, |all, (id, rows, events)| {
            let (w, h) = (rows[0].len(), rows.len());
            let walls: Vec<u8> = rows.iter().flat_map(|r| r.bytes().map(|c| u8::from(c == b'#'))).collect();
            let room = Writer::default().shorts(&[*id]).ints(&[9]).shorts(&[w as i16, h as i16]).bytes(&[0, 0, 0, 0, 0]);
            let room = room.bytes(&vec![0; 4 * w * h]).bytes(&walls).bytes(&vec![0; w * h]).ints(&[0, 0]).shorts(&[0]).bytes(&things(events)).0;
            all.ints(&[room.len() as i32 + 4]).bytes(&room)
        }).0
    }

    fn chest(at: (i32, i32), id: i32) -> Thing {
        (2, at, true, 7, vec![], command(77, &[&id.to_be_bytes()[..], &[1]].concat()))
    }

    fn door(at: (i32, i32), room: i32, to: (i32, i32)) -> Thing {
        (15, at, false, 1, vec![], numbers(cmd::GOTO, &[room, to.0, to.1]))
    }

    fn planned(script: &[u8], start: Spot, world: &World, order: &Order, db: &Db) -> Vec<String> {
        text(&rooms(script).unwrap(), start, world, order, db).lines().map(String::from).collect()
    }

    #[test]
    fn the_way_leads_through_the_rooms_without_a_turn_back() {
        let script = place(&[
            (1, &["..........", "########.#", ".........."], vec![chest((9, 0), 11), door((0, 0), 2, (3, 1)), chest((0, 2), 12), door((9, 2), 1, (5, 2))]),
            (2, &["....", "...."], vec![chest((0, 0), 21), door((3, 0), 1, (2, 0))]),
        ]);
        let g = game("tour-way");
        let plan = planned(&script, (1, (1, 0)), &World::default(), &Order::default(), &Db::new(g.to_string()));
        assert_eq!(plan, [
            "stop c21 no 3 0,0>2:3,1 0,0 | chest at 0,0 in 4x2",
            "stop c11 no 8 3,0>1:2,0 9,0 | chest at 9,0",
            "stop c12 no 11 0,2 | chest at 0,2",
        ]);
    }

    #[test]
    fn what_was_taken_is_gone_and_a_lock_wants_its_key() {
        let locked = [command(cmd::IF_ITEM, &Writer::default().bytes(&[0, 1, 0, 20]).ints(&[106]).bytes(&[1, 0]).0), chest((0, 0), 5).5].concat();
        let taken = (2, (2, 0), true, 7, vec![(40, false)], chest((0, 0), 4).5);
        let script = place(&[(1, &["......"], vec![taken, (2, (5, 0), true, 7, vec![], locked), chest((0, 0), 3)])]);
        let g = game("tour-lock");
        let plan = |world: &World, keys| planned(&script, (1, (3, 0)), world, &Order { keys, ..Order::default() }, &Db::new(g.to_string()));
        assert_eq!(plan(&World::default(), true), ["stop c4 no 2 2,0 | chest at 2,0", "left c5 locked chest at 5,0: 0 keys", "left c3 chest at 0,0: no way there now"], "a chest blocks the way");
        let world = World { on: [40].into(), items: [(106, 2)].into(), ..World::default() };
        assert_eq!(plan(&world, false), ["stop c3 no 2 0,0 | chest at 0,0", "left c5 locked chest at 5,0: 2 keys, opened by tour keys"]);
        assert_eq!(plan(&world, true).iter().filter(|l| l.starts_with("stop")).count(), 2);
        let skip = Order { skip: ["c3".to_string(), "c4".to_string()].into(), ..Order::default() };
        let left = planned(&script, (1, (3, 0)), &world, &skip, &Db::new(g.to_string()));
        assert_eq!(left, ["still c3", "left c5 locked chest at 5,0: 2 keys, opened by tour keys"], "c4 is taken");
        let away = Order { skip: ["0,0".to_string()].into(), ..Order::default() };
        let left = planned(&script, (1, (3, 0)), &world, &away, &Db::new(g.to_string()));
        assert_eq!(left, ["left c5 locked chest at 5,0: 2 keys, opened by tour keys", "left c3 chest at 0,0: left out, as you said"]);
    }

    #[test]
    fn a_talk_that_only_turns_a_switch_is_told() {
        let talk = [command(cmd::SAY, &[0]), command(cmd::SWITCH, &[&77i32.to_be_bytes()[..], &[1]].concat())].concat();
        let script = place(&[(1, &["....."], vec![(1, (3, 0), true, 7, vec![], talk)])]);
        let g = game("tour-switch");
        g.write("data/static/mst_decoded/F_QUEST_MST.ndjson", "{\"Z34jU7ue\":\"5\",\"dIPkNn61\":\"76,77\"}\n");
        g.write("data/static/text_decoded/F_TEXT_QUEST.ndjson", "{\"key\":\"MST_QUEST_NAME_5\",\"v\":[\"Days of Ole\"]}\n");
        let plan = |on: &[i32]| planned(&script, (1, (0, 0)), &World { on: on.iter().copied().collect(), ..World::default() }, &Order::default(), &Db::new(g.to_string()));
        assert_eq!(plan(&[]), ["left t77 talk at 3,0: it turns on a step of the side quest Days of Ole: go there by hand"]);
        assert!(plan(&[77]).is_empty());
        // Who brings the player somewhere is a door of the plan.
        let brings = [command(cmd::SAY, &[0]), command(cmd::SWITCH, &[&77i32.to_be_bytes()[..], &[1]].concat()), numbers(cmd::GOTO, &[1, 0, 0])].concat();
        let script = place(&[(1, &["....."], vec![(1, (3, 0), true, 7, vec![], brings)])]);
        assert!(planned(&script, (1, (0, 0)), &World::default(), &Order::default(), &Db::new(g.to_string())).is_empty());
    }

    #[test]
    fn a_field_is_entered_and_left_at_its_edge() {
        // A monster waits on 2 x 2 tiles in a corner, of which the far ones cannot be reached without it.
        let map = Map::away(8, 2, vec![Ground::Flat; 16], &[], vec![vec![(0, 0), (1, 0), (0, 1), (1, 1)]]);
        let places: Places = vec![[(1, Open { map, doors: vec![] })].into()];
        let stop = |at| Stop { id: String::new(), what: String::new(), room: 1, at, yes: true, goal: false };
        let way = plan(&places, &[stop((0, 0)), stop((7, 0))], (1, (3, 0))).0;
        assert_eq!(way.iter().map(|p| (p.stop, p.frames)).collect::<Vec<_>>(), [(0, 2 * 8 + TAKE), (1, 8 * 8 + 2 * TAKE)], "two steps to 1,0, and six from there");
        // Somebody who begins a fight when talked to stands on their tile.
        let talks = [command(cmd::CHOICE, &[2]), numbers(cmd::FIGHT, &[9])].concat();
        let script = place(&[(1, &["....."], vec![(1, (3, 0), true, 7, vec![], talks)])]);
        let g = game("tour-stands");
        let plan = planned(&script, (1, (0, 0)), &World::default(), &Order { boss: true, ..Order::default() }, &Db::new(g.to_string()));
        assert_eq!(plan, ["stop b9 yes 2 3,0 | boss at 3,0"]);
    }

    #[test]
    fn a_treasure_to_step_on_is_taken_too() {
        let lies = |kind, x, id| (kind, (x, 0), false, 1, vec![], chest((0, 0), id).5);
        let script = place(&[(1, &["......"], vec![lies(2, 2, 1), lies(25, 4, 2)])]);
        let g = game("tour-lies");
        let plan = planned(&script, (1, (0, 0)), &World::default(), &Order::default(), &Db::new(g.to_string()));
        assert_eq!(plan, ["stop c1 no 2 2,0 | chest at 2,0", "stop c2 no 4 4,0 | treasure at 4,0"]);
    }

    #[test]
    fn a_boss_comes_after_the_rest_and_the_goal_after_the_boss() {
        let asks = [command(cmd::CHOICE, &[2]), numbers(cmd::FIGHT, &[1110804])].concat();
        let waits = |y| (0, (3, y), false, 1, vec![(9, false)], asks.clone());
        let script = place(&[(1, &["......", "......"], vec![chest((1, 0), 1), waits(0), waits(1), (19, (4, 1), false, 1, vec![], vec![]), chest((5, 0), 2)])]);
        let g = game("tour-boss");
        let db = Db::new(g.to_string());
        let plan = |on: &[i32], order: Order| planned(&script, (1, (2, 1)), &World { on: on.iter().copied().collect(), ..World::default() }, &order, &db);
        let boss = |skip: &[&str]| Order { boss: true, skip: skip.iter().map(|s| s.to_string()).collect(), ..Order::default() };
        let first = "stop c1 no 2 1,0 | chest at 1,0";
        assert_eq!(plan(&[], Order::default()), [first, "left c2 chest at 5,0: no way there now", "left b1110804 boss at 3,0: tour boss fights it"], "it stands before the other chest");
        assert_eq!(plan(&[], boss(&[])), [first, "left c2 chest at 5,0: no way there now", "left b1110804 boss at 3,0: comes after the rest"]);
        assert_eq!(plan(&[], boss(&["c1"])), ["still c1", "stop b1110804 yes 2 3,1 | boss at 3,1", "stop c2 no 4 5,0 | chest at 5,0"], "at the nearest tile");
        assert_eq!(plan(&[], boss(&["c1", "b1110804"])), ["still c1", "still b1110804", "still b1110804", "left c2 chest at 5,0: no way there now"], "the player does not leave it");
        assert_eq!(plan(&[], boss(&["c1", "3,1"])), ["still c1", "left b1110804 boss at 3,0: left out, as you said", "left c2 chest at 5,0: no way there now"], "nor when it is to be left out");
        assert_eq!(plan(&[9], boss(&["c1"])), ["still c1", "stop c2 no 2 5,0 | chest at 5,0"]);
        assert_eq!(plan(&[9], boss(&["c1", "c2"])), ["still c1", "still c2", "stop g1:4,1 no 2 4,1 | goal at 4,1"]);
        assert_eq!(plan(&[], Order { goal: true, ..Order::default() }).last().unwrap(), "stop g1:4,1 no 6 4,1 | goal at 4,1", "play fights it on the way");
    }

    #[test]
    fn a_goal_that_cannot_be_reached_is_told() {
        let script = place(&[(1, &["..#."], vec![(19, (3, 0), false, 1, vec![], vec![])])]);
        let g = game("tour-goal-unreached");
        let plan = planned(&script, (1, (0, 0)), &World::default(), &Order { boss: true, ..Order::default() }, &Db::new(g.to_string()));
        assert_eq!(plan, ["left g1:3,0 goal at 3,0: no way there now"]);
    }

    #[test]
    fn a_boss_asks_before_it_fights() {
        let (ask, fight) = (command(cmd::CHOICE, &[2]), numbers(cmd::FIGHT, &[7]));
        let boss = |script: &[u8]| super::boss(&commands(script));
        assert_eq!(boss(&[ask.clone(), fight.clone()].concat()), Some(7));
        for other in [fight.clone(), [fight.clone(), ask.clone()].concat(), [command(cmd::CHOICE, &[3]), fight.clone()].concat(), [ask, fight, numbers(cmd::QUEST_END, &[1, 101])].concat()] {
            assert_eq!(boss(&other), None);
        }
    }

    #[test]
    fn a_quest_is_begun_helped_and_finished_when_it_can_be() {
        let person = |x, script| (0, (x, 0), true, 7, vec![], script);
        let part = (0, (6, 1), false, 1, vec![], command(cmd::SWITCH, &[&77i32.to_be_bytes()[..], &[1]].concat()));
        let script = place(&[(1, &["........", "........"], vec![
            person(1, [numbers(cmd::QUEST_START, &[1, 101]), numbers(cmd::QUEST_END, &[1, 101])].concat()),
            person(3, numbers(cmd::QUEST_END, &[2, 201])),
            person(5, numbers(cmd::QUEST_END, &[3, 301])),
            part,
        ])]);
        let g = game("tour-quest");
        g.write("data/static/mst_decoded/F_QUEST_SUB_MST.ndjson", concat!(
            "{\"7Svg2kdT\":\"101\",\"siLGXq94\":\"3\",\"25oxcKwN\":\"77\"}\n",
            "{\"7Svg2kdT\":\"201\",\"siLGXq94\":\"1\",\"25oxcKwN\":\"20:202000100:3:100\"}\n",
            "{\"7Svg2kdT\":\"301\",\"siLGXq94\":\"2\",\"25oxcKwN\":\"900:8\"}\n"));
        g.write("data/static/mst_decoded/F_ITEM_MST.ndjson", "{\"tL6G9egd\":\"202000100\",\"52KBR9qV\":\"2\"}\n");
        let names: String = [("101", "Hammer Time"), ("201", "Lumber"), ("301", "Pests")].iter().map(|(id, n)| format!("{{\"key\":\"MST_QUESTSUB_NAME_{id}\",\"v\":[\"{n}\"]}}\n")).collect();
        g.write("data/static/text_decoded/F_TEXT_QUEST_SUB_NAME.ndjson", &names);
        let plan = |quests: &[(i32, i32, &str)], on: &[i32], orbs: i32| {
            let quests = quests.iter().map(|(id, state, felled)| (*id, (*state, felled.to_string()))).collect();
            let world = World { quests, on: on.iter().copied().collect(), items: [(202000100, orbs)].into(), ..World::default() };
            planned(&script, (1, (0, 0)), &world, &Order::default(), &Db::new(g.to_string())).iter().map(|l| l.split_once(if l.starts_with("stop") { "| " } else { " " }).unwrap().1.to_string()).collect::<Vec<_>>()
        };
        assert_eq!(plan(&[], &[], 0), ["quest \"Hammer Time\" begun at 1,0"]);
        assert_eq!(plan(&[(101, 1, "")], &[], 0), ["a part of quest \"Hammer Time\" at 6,1", "e101 quest \"Hammer Time\" at 1,0: not found yet what it asks for"]);
        assert_eq!(plan(&[(101, 1, "")], &[77], 0), ["quest \"Hammer Time\" done at 1,0"]);
        assert_eq!(plan(&[(101, 2, ""), (201, 1, "")], &[], 2), ["e201 quest \"Lumber\" at 3,0: wants 3 Life Orb, you have 2"]);
        let mut both = plan(&[(101, 2, ""), (201, 1, ""), (301, 1, "900:8")], &[], 3);
        both.sort();
        assert_eq!(both, ["quest \"Lumber\" done at 3,0", "quest \"Pests\" done at 5,0"]);
        let sets = command(cmd::SWITCH, &[&77i32.to_be_bytes()[..], &[1]].concat());
        let talk = place(&[(1, &["..."], vec![person(2, [sets, numbers(cmd::QUEST_END, &[1, 101])].concat())])]);
        let begun = World { quests: [(101, (1, String::new()))].into(), ..World::default() };
        let ends = planned(&talk, (1, (0, 0)), &begun, &Order::default(), &Db::new(g.to_string()));
        assert_eq!(ends, ["stop e101 yes 2 2,0 | quest \"Hammer Time\" done at 2,0"], "the talk is what the quest waits for");
        assert_eq!(plan(&[(101, 2, ""), (301, 1, "900:7")], &[], 3), ["e301 quest \"Pests\" at 5,0: 7 of 8 enemies felled"]);
    }

    #[test]
    fn a_side_quest_tells_how_far_each_step_is() {
        let g = game("tour-quest-steps");
        g.write("data/static/mst_decoded/F_QUEST_SUB_MST.ndjson", concat!(
            "{\"7Svg2kdT\":\"101\",\"Z34jU7ue\":\"1\",\"siLGXq94\":\"3\",\"25oxcKwN\":\"77\"}\n",
            "{\"7Svg2kdT\":\"102\",\"Z34jU7ue\":\"1\",\"siLGXq94\":\"3\",\"25oxcKwN\":\"78\"}\n",
            "{\"7Svg2kdT\":\"103\",\"Z34jU7ue\":\"1\",\"siLGXq94\":\"3\",\"25oxcKwN\":\"79\"}\n",
            "{\"7Svg2kdT\":\"201\",\"Z34jU7ue\":\"2\",\"siLGXq94\":\"2\",\"25oxcKwN\":\"900:8\"}\n",
            "{\"7Svg2kdT\":\"301\",\"Z34jU7ue\":\"3\",\"siLGXq94\":\"1\",\"25oxcKwN\":\"20:5:2:100\"}\n"));
        let names: String = [("101", "Hog 1"), ("102", "Hog 2"), ("103", "Hog 3"), ("201", "Pests")].iter().map(|(id, n)| format!("{{\"key\":\"MST_QUESTSUB_NAME_{id}\",\"v\":[\"{n}\"]}}\n")).collect();
        g.write("data/static/text_decoded/F_TEXT_QUEST_SUB_NAME.ndjson", &names);
        g.write("data/static/text_decoded/F_TEXT_QUEST_SUB_DETAIL.ndjson", "{\"key\":\"MST_QUESTSUB_GOAL_DETAIL_102\",\"v\":[\"Hear him<br>out.\"]}\n");
        let quests = [(101, (2, String::new())), (102, (1, String::new())), (201, (1, "900:7".into()))].into();
        let mut world = World { quests, ..World::default() };
        let db = Db::new(g.to_string());
        assert_eq!(quest_steps("hog", &world, &db), "101 Hog 1: done | \n102 Hog 2: begun, not found yet what it asks for | Hear him out.\n103 Hog 3: not begun | \n");
        let pests = "201 Pests: begun, 7 of 8 enemies felled | \n";
        assert_eq!([quest_steps("2", &world, &db), quest_steps("201", &world, &db)], [pests, pests], "the number of a quest or of a step, not one in a name");
        assert_eq!(quest_steps("", &world, &db), format!("102 Hog 2: begun, not found yet what it asks for | Hear him out.\n{pests}"), "what is begun");
        world.on.insert(78);
        assert_eq!(quest_steps("Hog 2", &world, &db), "102 Hog 2: ready: report it | Hear him out.\n");
        (world.quests, world.items) = ([(301, (1, String::new()))].into(), [(5, 2)].into());
        assert_eq!(quest_steps("", &world, &db), "301 : begun, wants 2 5, you have 2: give it by hand | \n", "a rare thing");
        assert_eq!(quest_steps("nobody", &world, &db), "");
    }

    #[test]
    fn hidden_doors_are_walked_around_and_added_events_belong_to_their_room() {
        let hidden = (16, (2, 0), false, 1, vec![], numbers(cmd::GOTO, &[9, 0, 0]));
        let script = place(&[(1, &[".....", "....."], vec![hidden, (19, (0, 1), false, 1, vec![], vec![]), (0, (4, 1), true, 7, vec![], numbers(cmd::QUEST_START, &[1, 101]))])]);
        let mut rooms = rooms(&script).unwrap();
        let head = Writer::default().ints(&[1, VERSION, 0, 0, 0, 0, 0]).shorts(&[1]);
        let added = head.ints(&[0]).shorts(&[1]).ints(&[1, 2]).bytes(&[0, 0]).bytes(&things(&[(14, (4, 0), false, 1, vec![], numbers(cmd::HARVEST, &[8]))])).0;
        add(&added, &mut rooms).unwrap();
        let g = game("tour-added");
        let plan = |harvest: &[i32]| text(&rooms, (1, (1, 0)), &World { harvest: harvest.iter().copied().collect(), ..World::default() }, &Order { goal: true, ..Order::default() }, &Db::new(g.to_string()));
        assert_eq!(plan(&[8]), "stop h8 no 2 4,0 | harvest at 4,0\nstop g1:0,1 no 5 0,1 | goal at 0,1\n", "the goal comes last");
        assert_eq!(plan(&[]), "stop g1:0,1 no 2 0,1 | goal at 0,1\n", "the server put nothing there");
        assert_eq!(open(&rooms, &World::default(), true)[0][&1].map.frames((1, 0)).to((3, 0)), Some(20), "two slanted steps");
    }

    #[test]
    fn only_a_door_is_walked_around_not_a_scene_of_the_story() {
        let goto = numbers(cmd::GOTO, &[1, 0, 0]);
        let walk = command(7, &[0; 17]);
        let say = numbers(cmd::SAY, &[5]);
        let leads = |script: &[u8]| super::leads(&commands(script));
        assert_eq!(leads(&[&walk[..], &goto].concat()), Some((1, (0, 0))));
        assert_eq!([&walk[..], &[&say[..], &goto].concat()].map(leads), [None, None]);
        let line = |script: Vec<u8>| place(&[(1, &["....."], vec![(0, (2, 0), false, 1, vec![], script), chest((4, 0), 1)])]);
        let g = game("tour-scene");
        let plan = |script: Vec<u8>| planned(&line(script), (1, (0, 0)), &World::default(), &Order::default(), &Db::new(g.to_string()));
        assert_eq!(plan(walk), ["stop c1 no 2 4,0 | chest at 4,0"]);
        assert_eq!(plan(goto), ["left c1 chest at 4,0: no way there now"]);
    }

    /// A jump to a label when these switches stand so.
    fn when(switches: &[(i32, bool)], label: u8) -> Vec<u8> {
        let all = switches.iter().fold(Writer::default().shorts(&[switches.len() as i16]), |w, (s, on)| w.ints(&[*s]).bytes(&[u8::from(*on)]));
        command(cmd::IF_SWITCH, &all.bytes(&[label]).0)
    }

    #[test]
    fn a_door_can_lead_to_the_copy_of_a_room_that_fits_the_story() {
        let goto = |room: i32| numbers(cmd::GOTO, &[room, 0, 0]);
        let (first, second) = (when(&[(8, true)], 0), when(&[(8, false), (9, true)], 1));
        let (jump, end) = (command(cmd::JUMP, &[0, 2]), command(cmd::END, &[]));
        let head = first.len() + end.len() + second.len();
        let script = [&first[..], &end, &second, &goto(7), &jump, &goto(17)].concat();
        let labels = [head, head + goto(7).len() + jump.len(), script.len()];
        let to = |labels: &[usize], on: &[i32]| leads(&now(&script, labels, &|s| on.contains(&s))).map(|t| t.0);
        assert_eq!([&[8][..], &[8, 9], &[9], &[]].map(|on| to(&labels, on)), [Some(7), Some(7), Some(17), Some(7)]);
        assert_eq!(to(&[], &[8]), None, "without its labels nobody knows");
        assert_eq!(now(&command(cmd::JUMP, &[0, 0]), &[0], &|_| true), [], "round and round");
        // One of two switches is enough.
        let mut any = when(&[(8, true), (9, false)], 1);
        any[3] = 1;
        let any = [any, goto(7)].concat();
        assert_eq!([&[][..], &[8, 9], &[9]].map(|on| now(&any, &[0, any.len()], &|s| on.contains(&s)).len()), [0, 0, 1]);
        // The page of the open map holds the same script and labels.
        let mut array = [0u64; 7];
        array[5] = script.as_ptr() as u64;
        array[6] = (script.len() as u64) << 32;
        let numbered = labels.map(|l| l as i32);
        let mut page = [0u64; 20];
        page[16] = array.as_ptr() as u64;
        page[18] = numbered.as_ptr() as u64;
        page[19] = page[18] + 12;
        assert_eq!(super::page(page.as_ptr() as u64), Some((script.clone(), labels.to_vec())));
        page[19] = page[18];
        assert_eq!(super::page(page.as_ptr() as u64), Some((script.clone(), vec![])));
        // Behind a question both answers count.
        for asks in [command(cmd::CHOICE, &[2]), numbers(cmd::IF_ITEM, &[0]), numbers(cmd::IF_QUEST, &[0]), command(cmd::IF_OTHER[0], &[0]), command(cmd::IF_OTHER[1], &[0])] {
            let both = [&asks[..], &when(&[(8, true)], 0), &command(cmd::JUMP, &[0, 0]), &goto(7)].concat();
            assert_eq!(now(&both, &[both.len()], &|_| true).iter().map(|c| c.0).collect::<Vec<_>>(), [asks[0], cmd::IF_SWITCH, cmd::JUMP, cmd::GOTO]);
        }
        // From the file of a place: with the switch on the door does nothing.
        let door = (15, (0, 0), false, 1, vec![], [when(&[(8, true)], 1), numbers(cmd::GOTO, &[2, 0, 0])].concat());
        let place = place(&[(1, &["..."], vec![door]), (2, &["..."], vec![chest((2, 0), 1)])]);
        let g = game("tour-copy");
        let plan = |on: &[i32]| planned(&place, (1, (2, 0)), &World { on: on.iter().copied().collect(), ..World::default() }, &Order::default(), &Db::new(g.to_string()));
        assert_eq!(plan(&[]), ["stop c1 no 3 0,0>2:0,0 2,0 | chest at 2,0 in 3x1"]);
        assert_eq!(plan(&[8]), ["left c1 chest at 2,0 in 3x1: no way there now"]);
        // What runs by itself is no door.
        let scene = (0, (0, 0), false, 4, vec![], numbers(cmd::GOTO, &[2, 0, 0]));
        let place = self::place(&[(1, &["..."], vec![scene]), (2, &["..."], vec![chest((2, 0), 1)])]);
        assert_eq!(planned(&place, (1, (2, 0)), &World::default(), &Order::default(), &Db::new(g.to_string())), ["left c1 chest at 2,0 in 3x1: no way there now"]);
    }

    #[test]
    fn a_lift_is_taken_up_and_down_again() {
        // The door of a lift is there while it stands on that floor, and turns its switch.
        let lift = |at: (i32, i32), up: bool, to: (i32, i32)| (15, at, false, 7, vec![(5, up)], [command(cmd::SWITCH, &[&5i32.to_be_bytes()[..], &[u8::from(!up)]].concat()), numbers(cmd::GOTO, &[1, to.0, to.1])].concat());
        let place = |things: Vec<Thing>| place(&[(1, &["......", "######", "......"], [vec![lift((2, 2), false, (2, 0)), lift((3, 0), true, (3, 2)), chest((0, 0), 1)], things].concat())]);
        let g = game("tour-lift");
        let plan = |things: Vec<Thing>, on: &[i32], at| planned(&place(things), (1, at), &World { on: on.iter().copied().collect(), ..World::default() }, &Order::default(), &Db::new(g.to_string()));
        let below = || vec![chest((5, 2), 2), (19, (0, 2), false, 1, vec![], vec![])];
        assert_eq!(plan(below(), &[], (1, 2)), ["stop c2 no 2 5,2 | chest at 5,2", "stop c1 no 6 2,2>1:2,0 0,0 | chest at 0,0"]);
        assert_eq!(plan(below(), &[5], (1, 0)), ["stop c1 no 2 0,0 | chest at 0,0", "stop c2 no 5 3,0>1:3,2 5,2 | chest at 5,2"], "down");
        assert_eq!(plan(below(), &[5], (1, 2)), ["stop c2 no 2 5,2 | chest at 5,2", "left c1 chest at 0,0: no way there now"], "it stands above");
        // Up, and down again by the door that is only there then.
        let order = Order { goal: true, ..Order::default() };
        let round = planned(&place(below()), (1, (1, 2)), &World::default(), &order, &Db::new(g.to_string()));
        assert_eq!(round, ["stop c1 no 3 2,2>1:2,0 0,0 | chest at 0,0", "stop c2 no 7 3,0>1:3,2 5,2 | chest at 5,2", "stop g1:0,2 no 10 0,2 | goal at 0,2"]);
    }

    #[test]
    fn the_story_goes_on_after_the_rest() {
        let turn = |s: i32| command(cmd::SWITCH, &[&s.to_be_bytes()[..], &[1]].concat());
        let quest = command(cmd::QUEST, &[&[0][..], &900i32.to_be_bytes()].concat());
        let step = |x, script: Vec<u8>| (0, (x, 0), false, 1, vec![], script);
        let g = game("tour-story");
        g.write("data/static/mst_decoded/F_STORY_SUB_MST.ndjson", "{\"6uIYE15X\":\"1\",\"dIPkNn61\":\"70,71\"}\n{\"6uIYE15X\":\"2\",\"dIPkNn61\":\"72\"}\n");
        g.write("data/static/mst_decoded/F_MISSION_MST.ndjson", "{\"qo3PECw6\":\"900\",\"dIPkNn61\":\"71\"}\n");
        let plan = |script: Vec<u8>, on: &[i32], order: Order| {
            let place = place(&[(1, &["......"], vec![step(3, script), chest((0, 0), 1)])]);
            planned(&place, (1, (1, 0)), &World { on: on.iter().copied().collect(), ..World::default() }, &order, &Db::new(g.to_string()))
        };
        let story = |skip: &[&str]| Order { story: true, skip: skip.iter().map(|s| s.to_string()).collect(), ..Order::default() };
        assert_eq!(plan(turn(72), &[], Order::default()), ["stop c1 no 2 0,0 | chest at 0,0", "left m72 the next scene of the story at 3,0: tour story goes there"]);
        assert_eq!(plan(quest.clone(), &[], story(&[]))[1], "left m71 the next scene of the story at 3,0: comes after the rest");
        assert_eq!(plan(quest.clone(), &[], story(&["c1"])), ["still c1", "stop m71 yes 2 3,0 | the next scene of the story at 3,0"]);
        for (script, on) in [(quest, &[71][..]), (turn(72), &[72]), (turn(73), &[])] {
            assert_eq!(plan(script, on, Order::default()).len(), 1, "seen before, or no step of the story");
        }
        assert_eq!(plan(turn(72), &[], Order { goal: true, ..Order::default() }).len(), 1, "an exploration leaves it to the player");
        // With both words the scene comes before the goal, which leads out; a boss stays a boss.
        let boss = [command(cmd::CHOICE, &[2]), turn(72), numbers(cmd::FIGHT, &[7])].concat();
        let both = |walls: &str, script: Vec<u8>, story: bool| {
            let place = place(&[(1, &[walls], vec![step(3, script), (19, (0, 0), false, 1, vec![], vec![])])]);
            planned(&place, (1, (1, 0)), &World::default(), &Order { boss: true, story, ..Order::default() }, &Db::new(g.to_string()))
        };
        assert_eq!(both("......", turn(72), true), ["stop m72 yes 2 3,0 | the next scene of the story at 3,0"]);
        assert_eq!(both("..#...", turn(72), true), ["left m72 the next scene of the story at 3,0: no way there now"], "it does not leave without it");
        assert_eq!(both("......", turn(72), false)[0], "stop g1:0,0 no 2 0,0 | goal at 0,0");
        assert_eq!(both("......", boss, true), ["stop b7 yes 2 3,0 | boss at 3,0"]);
        // Nor when the scene was tried and is still there.
        let left = place(&[(1, &["......"], vec![step(3, turn(72)), (19, (0, 0), false, 1, vec![], vec![])])]);
        let tried = Order { boss: true, ..story(&["m72"]) };
        assert_eq!(planned(&left, (1, (1, 0)), &World::default(), &tried, &Db::new(g.to_string())), ["still m72"]);
        let asks = both("......", [command(cmd::CHOICE, &[3]), turn(72)].concat(), true);
        assert_eq!(asks, ["left m72 the next scene of the story at 3,0: it wants a thing or a choice: go there by hand"]);
        // A line of tiles is one scene, also when one of them is left out.
        let line = place(&[(1, &["......", "......"], vec![step(3, turn(72)), (0, (3, 1), false, 1, vec![], turn(72)), chest((5, 0), 1)])]);
        let line = |skip: &[&str]| planned(&line, (1, (1, 0)), &World::default(), &story(skip), &Db::new(g.to_string()));
        assert_eq!(line(&["c1"]), ["still c1", "stop m72 yes 2 3,0 | the next scene of the story at 3,0"]);
        assert_eq!(line(&["c1", "3,1"]), ["still c1", "left m72 the next scene of the story at 3,0: left out, as you said"]);
        // Not a yes to what costs a thing, nor to a choice of three; and never by the way, as somebody who opens a door.
        for asks in [numbers(cmd::IF_ITEM, &[0, 5, 1]), command(cmd::CHOICE, &[3])] {
            assert_eq!(plan([asks, turn(72)].concat(), &[], story(&["c1"]))[1], "left m72 the next scene of the story at 3,0: it wants a thing or a choice: go there by hand");
        }
        let person = (0, (1, 0), true, 7, vec![], [numbers(cmd::SAY, &[5]), turn(72)].concat());
        let gate = (0, (3, 0), true, 0, vec![(72, false)], vec![]);
        let shut = place(&[(1, &["......"], vec![person, gate, chest((5, 0), 1)])]);
        let left = planned(&shut, (1, (0, 0)), &World::default(), &Order::default(), &Db::new(g.to_string()));
        assert_eq!(left, ["left c1 chest at 5,0: no way there now", "left m72 the next scene of the story at 1,0: tour story goes there"]);
    }

    #[test]
    fn a_fight_that_is_over_is_no_longer_walked_around() {
        // The script ends at once when its switch is on.
        let quest = command(cmd::QUEST, &[&[0][..], &900i32.to_be_bytes()].concat());
        let fight = (26, (2, 0), false, 1, vec![], [when(&[(8, true)], 1), quest].concat());
        let place = place(&[(1, &["....."], vec![fight, chest((4, 0), 1)])]);
        let g = game("tour-over");
        let plan = |on: &[i32]| planned(&place, (1, (0, 0)), &World { on: on.iter().copied().collect(), ..World::default() }, &Order::default(), &Db::new(g.to_string()));
        assert_eq!(plan(&[]), ["left c1 chest at 4,0: no way there now"]);
        assert_eq!(plan(&[8]), ["stop c1 no 2 4,0 | chest at 4,0"]);
    }

    #[test]
    fn a_talk_opens_the_way_when_nothing_else_does() {
        let (say, goto) = (numbers(cmd::SAY, &[5]), numbers(cmd::GOTO, &[2, 0, 0]));
        let turn = |on: u8| command(cmd::SWITCH, &[&77i32.to_be_bytes()[..], &[on]].concat());
        let person = |script: &[&[u8]]| (0, (1, 0), true, 7, vec![], script.concat());
        let g = game("tour-talk");
        let plan = |first: Vec<Thing>, order: &Order| {
            let script = place(&[(1, &["......"], first), (2, &["..."], vec![chest((2, 0), 9)])]);
            // That of a talk which opens nothing has a test of its own.
            planned(&script, (1, (0, 0)), &World::default(), order, &Db::new(g.to_string())).into_iter().filter(|l| !l.contains(" talk at ")).collect::<Vec<_>>()
        };
        let shut = "left c9 chest at 2,0 in 3x1: no way there now";
        assert_eq!(plan(vec![person(&[&say, &goto])], &Order::default()), ["stop c9 no 11 1,0?>2:0,0 2,0 | chest at 2,0 in 3x1"]);
        assert_eq!(plan(vec![person(&[&say, &goto])], &Order { goal: true, ..Order::default() }), [shut], "`play` asks");
        assert_eq!(plan(vec![person(&[&say, &numbers(cmd::IF_SWITCH, &[5, 0]), &goto])], &Order::default()), [shut]);
        // A door that shows when a switch is on.
        let gate = (15, (0, 0), false, 1, vec![(77, true)], goto.clone());
        // A talk on the plan is not left too.
        let whole = place(&[(1, &["......"], vec![person(&[&say, &turn(1)]), gate.clone()]), (2, &["..."], vec![chest((2, 0), 9)]), (3, &["....."], vec![person(&[&say, &turn(1)])])]);
        let whole = planned(&whole, (1, (0, 0)), &World::default(), &Order::default(), &Db::new(g.to_string()));
        assert!(whole.len() == 2 && !whole.iter().any(|l| l.contains(" talk at ")), "{whole:?}");
        let opener = "stop o1:1,0 yes 2 1,0 | talk that opens the way to a thing out of reach (chest) at 1,0";
        assert_eq!(plan(vec![person(&[&say, &turn(1)]), gate.clone()], &Order::default()), [opener, shut]);
        assert_eq!(plan(vec![person(&[&say, &turn(0)]), gate.clone()], &Order::default()), [shut], "it does not help");
        for (c, why) in [(cmd::IF_ITEM, "it costs a key"), (cmd::QUEST_START, "a quest"), (cmd::QUEST_END, "it gives something away"), (cmd::FIGHT, "a fight of the story"), (cmd::QUEST, "it begins a quest")] {
            // The quest itself is on the plan.
            let ways = |things| plan(things, &Order::default()).into_iter().filter(|l| !l.contains("| quest")).collect::<Vec<_>>();
            let more = numbers(c, &[1, 101]);
            assert_eq!(ways(vec![person(&[&say, &more, &turn(1)]), gate.clone()]), [shut], "{why}");
            assert_eq!(ways(vec![person(&[&say, &more, &goto])]), [shut], "{why}");
        }
        let copy = place(&[(1, &["......"; 2], vec![person(&[&say, &turn(1)]), gate.clone(), chest((3, 0), 9)]), (2, &["..."], vec![chest((2, 0), 9)])]);
        let copy = planned(&copy, (1, (0, 0)), &World::default(), &Order::default(), &Db::new(g.to_string()));
        assert_eq!(copy, ["stop c9 no 2 3,0 | chest at 3,0", "left t77 talk at 1,0: it turns on something: go there by hand"], "the same chest is here too");
        let choice = |n: u8| command(cmd::CHOICE, &[&[n][..], &[0; 14]].concat());
        let other = numbers(cmd::GOTO, &[1, 5, 0]);
        assert_eq!(plan(vec![person(&[&choice(2), &turn(1)]), gate.clone()], &Order::default()), [opener, shut]);
        assert_eq!(plan(vec![person(&[&choice(2), &goto])], &Order::default()), ["stop c9 no 11 1,0?>2:0,0 2,0 | chest at 2,0 in 3x1"]);
        for script in [vec![&choice(3)[..], &goto], vec![&choice(3), &turn(1)], vec![&choice(2), &goto, &other]] {
            assert_eq!(plan(vec![person(&script), gate.clone()], &Order::default()), [shut], "a choice that is not yes or no");
        }
        // The same person in a corner without a way.
        let alone = (0, (5, 0), true, 7, vec![], [&say[..], &turn(1)].concat());
        let wall = (0, (3, 0), true, 9, vec![], vec![]);
        assert_eq!(plan(vec![alone, wall, person(&[&say, &turn(1)]), gate.clone()], &Order::default()), [opener, shut], "who can be reached counts");
        let skip = Order { skip: ["o1:1,0".to_string()].into(), ..Order::default() };
        assert_eq!(plan(vec![person(&[&say, &turn(1)]), gate.clone()], &skip), ["still o1:1,0", shut]);
        let away = Order { skip: ["1,0".to_string()].into(), ..Order::default() };
        assert_eq!(plan(vec![person(&[&say, &turn(1)]), gate], &away), [shut]);
    }

    #[test]
    fn the_order_counts_the_way_to_the_goal() {
        let things = vec![chest((0, 0), 1), chest((22, 0), 2), (19, (22, 1), false, 1, vec![], vec![])];
        let script = place(&[(1, &["........................"; 2], things)]);
        let g = game("tour-order");
        let first = |goal| planned(&script, (1, (13, 0)), &World::default(), &Order { goal, ..Order::default() }, &Db::new(g.to_string()))[0].split(' ').nth(1).unwrap().to_string();
        assert_eq!((first(false), first(true)), ("c2".into(), "c1".into()));
    }

    #[test]
    fn a_goal_blocks_its_tile_and_not_its_picture() {
        let script = place(&[(1, &["....", "...."], vec![(19, (1, 0), false, 0, vec![], vec![])])]);
        let mut rooms = rooms(&script).unwrap();
        rooms.get_mut(&1).unwrap().events[0].area = covered([58.0, 0.0], [174, 116]).collect();
        let g = game("tour-goal");
        let plan = text(&rooms, (1, (3, 1)), &World::default(), &Order { goal: true, ..Order::default() }, &Db::new(g.to_string()));
        assert_eq!(plan, "stop g1:1,0 no 2 1,0 | goal at 1,0\n");
    }

    #[test]
    fn a_boss_on_a_line_that_begins_in_a_wall_is_reached() {
        let asks = [command(cmd::CHOICE, &[2]), numbers(cmd::FIGHT, &[1110804])].concat();
        let script = place(&[(1, &["#...", "#...", "...."], vec![(0, (0, 1), false, 1, vec![], asks)])]);
        let mut rooms = rooms(&script).unwrap();
        rooms.get_mut(&1).unwrap().events[0].area = covered([0.0, 58.0], [232, 58]).collect();
        let g = game("tour-line");
        let plan = text(&rooms, (1, (3, 0)), &World::default(), &Order { boss: true, ..Order::default() }, &Db::new(g.to_string()));
        assert!(plan.starts_with("stop b1110804 yes ") && plan.ends_with(" 1,1 | boss at 1,1\n"), "{plan}");
    }

    #[test]
    fn a_quest_that_waits_for_something_else_is_left_with_the_reason() {
        let g = game("tour-wait");
        g.write("data/static/text_decoded/F_TEXT_QUEST.ndjson", "{\"key\":\"MST_QUEST_NAME_7\",\"v\":[\"Lost Cat\"]}\n");
        g.write("data/static/text_decoded/F_TEXT_TOWN_NAME.ndjson", "{\"key\":\"MST_TOWN_NAME_2101\",\"v\":[\"Old Town\"]}\n");
        g.write("data/static/mst_decoded/F_QUEST_MST.ndjson", "{\"Z34jU7ue\":\"7\",\"Lxj5u3WB\":\"2\",\"6uIYE15X\":\"2101\",\"dIPkNn61\":\"70,71\"}\n");
        // Without these switches the script jumps to its end.
        let unless = |switches: &[i32]| command(cmd::IF_SWITCH, &[&[1, switches.len() as u8][..], &switches.iter().flat_map(|s| [&s.to_be_bytes()[..], &[0]].concat()).collect::<Vec<_>>(), &[1]].concat());
        let plan = |waits: &[i32], on: &[i32]| {
            let asks = (1, (2, 0), true, 7, vec![], [unless(waits), numbers(cmd::QUEST_START, &[1, 101])].concat());
            let world = World { on: on.iter().copied().collect(), ..World::default() };
            planned(&place(&[(1, &["...."], vec![asks])]), (1, (0, 0)), &world, &Order::default(), &Db::new(g.to_string()))
        };
        let (begun, left) = ("stop s101 yes 2 2,0 | quest \"\" begun at 2,0", "left s101 quest \"\" at 2,0: ");
        assert_eq!(plan(&[71], &[71]), [begun]);
        assert_eq!(plan(&[70, 71], &[70, 71]), [begun]);
        assert_eq!(plan(&[71], &[]), [format!("{left}it needs the side quest Lost Cat in Old Town first")]);
        assert_eq!(plan(&[72], &[]), [format!("{left}it cannot be begun yet")], "nobody knows what turns it on");
        assert_eq!(plan(&[70, 71], &[]), [format!("{left}it cannot be begun yet")], "more than one thing");
        let odd = (1, (2, 0), true, 7, vec![], [command(99, &[3, 0]), command(cmd::JUMP, &[0, 1]), numbers(cmd::QUEST_START, &[1, 101])].concat());
        let plan = planned(&place(&[(1, &["...."], vec![odd])]), (1, (0, 0)), &World::default(), &Order::default(), &Db::new(g.to_string()));
        assert_eq!(plan, [begun], "a jump that is not known here");
        // What the same person does for another quest goes on.
        g.write("data/static/mst_decoded/F_QUEST_SUB_MST.ndjson", "{\"7Svg2kdT\":\"102\",\"siLGXq94\":\"3\",\"25oxcKwN\":\"80\"}\n");
        let tells = (1, (2, 0), true, 7, vec![], [command(cmd::SWITCH, &[&80i32.to_be_bytes()[..], &[1]].concat()), unless(&[71]), numbers(cmd::QUEST_START, &[1, 101])].concat());
        let world = World { quests: [(102, (1, String::new()))].into(), ..World::default() };
        let plan = planned(&place(&[(1, &["...."], vec![tells])]), (1, (0, 0)), &world, &Order::default(), &Db::new(g.to_string()));
        assert_eq!(plan, ["stop p1:2,0 yes 2 2,0 | a part of quest \"\" at 2,0"]);
    }

    #[test]
    fn a_script_that_is_cut_off_is_none() {
        let script = place(&[(1, &["..", ".."], vec![chest((0, 0), 1)])]);
        assert!(rooms(&script).is_some());
        assert!((0..script.len()).all(|n| rooms(&script[..n]).is_none()));
        let two = place(&[(1, &["..", ".."], vec![]), (2, &["..", ".."], vec![])]);
        let first = (0..two.len()).filter(|n| rooms(&two[..*n]).is_some()).collect::<Vec<_>>();
        assert_eq!(first.len(), 1, "only a file that ends after a whole room counts, as that of Grandport");
        assert_eq!(rooms(&two[..first[0]]).unwrap().keys().collect::<Vec<_>>(), [&1]);
    }

    #[test]
    fn four_switches_are_one_digit() {
        assert_eq!((0..9).filter(|n| bit(b"9a", *n)).collect::<Vec<_>>(), [0, 3, 4, 6]);
    }

    /// Manual run on real files: `MAP=map.bin [ADDED="a.bin b.bin"] [AT="73 66 55"] [ON="20020001 .."] [BEGUN="201500101 .."] [WORDS="keys story"]
    /// ROOT=<exvius dir> cargo test -p agent tour::tests::real -- --ignored --nocapture`. All harvest points are full.
    #[test]
    #[ignore]
    fn real() {
        let var = |name: &str| std::env::var(name).unwrap_or_default();
        let numbers = |s: &str| s.split_whitespace().map(|n| n.parse::<i32>().unwrap()).collect::<Vec<_>>();
        let script = std::fs::read(var("MAP")).unwrap();
        let time = std::time::Instant::now();
        let mut rooms = rooms(&script).unwrap_or_else(|| panic!("{}: no map script", var("MAP")));
        for file in var("ADDED").split_whitespace() {
            add(&std::fs::read(file).unwrap(), &mut rooms).expect(file);
        }
        let at = numbers(&var("AT"));
        let at = if at.is_empty() { [8, 12, 16].map(|i| arg(&script, i).unwrap()).to_vec() } else { at };
        let scripts = rooms.values().flat_map(|r| &r.events).flat_map(|e| &e.pages).flat_map(|p| commands(&p.script));
        let world = World { on: numbers(&var("ON")).into_iter().collect(), harvest: scripts.filter(|c| c.0 == cmd::HARVEST).filter_map(|c| arg(c.1, 0)).collect(), quests: numbers(&var("BEGUN")).into_iter().map(|step| (step, (1, String::new()))).collect(), ..World::default() };
        let read = time.elapsed();
        let words = var("WORDS");
        let order = Order { keys: words.contains("keys"), goal: words.contains("goal"), boss: words.contains("boss"), story: words.contains("story"), ..Order::default() };
        let plan = text(&rooms, (at[0], (at[1], at[2])), &world, &order, &Db::new(var("ROOT")));
        println!("read in {read:?}, all in {:?}\n{plan}", time.elapsed());
    }

    /// Makes `spots.tsv` anew, from the unpacked scripts of the maps, `DIR/mp/111020100.bin` and `DIR/ev/111020111_event.bin`: `MAPS=DIR
    /// ROOT=<exvius dir> cargo test -p agent tour::tests::spots -- --ignored --nocapture | grep -P '^[pe]\t' > agent/src/spots.tsv`.
    #[test]
    #[ignore]
    fn spots() {
        let var = |name: &str| std::env::var(name).unwrap();
        let (maps, db) = (var("MAPS"), Db::new(var("ROOT")));
        let number = |l: &str, key: &str| field(l, key).unwrap_or_default();
        let (mut wanted, mut steps, mut files) = (HashSet::new(), HashSet::new(), HashMap::new());
        // Where a step is to be reported, "2:1101:56:33:25": the town, the room, and a tile two below the one in the scripts.
        let mut reports: Vec<(String, Stop)> = Vec::new();
        db.mst("QUEST_SUB", "7Svg2kdT").each(|l| {
            let step: i32 = number(l, "7Svg2kdT").parse().unwrap();
            wanted.extend(task(&db, step).switches());
            steps.insert(step);
            if let ["2", town, room, x, y] = number(l, "71BDvsNw").split(':').collect::<Vec<_>>()[..] {
                let [room, x, y] = [room, x, y].map(|n| n.parse::<i32>().unwrap());
                reports.push((town.into(), Stop { id: format!("e\t{step}"), what: String::new(), room, at: (x, y - 2), yes: false, goal: false }));
            }
        });
        db.mst("RESOURCE_MAP", "Nnb20keZ").each(|l| _ = files.insert(number(l, "Nnb20keZ"), number(l, "pJ56sAEo").replace(".cpk", "")));
        // What the game adds to the map of a place: 1 a quest of a dungeon, of which only an exploration counts, 2 a town.
        let mut added: HashMap<(&str, String), Vec<String>> = HashMap::new();
        db.mst("MAP_EXT_RESOURCE", "6uIYE15X").each(|l| {
            let id = number(l, "6uIYE15X");
            let place = match number(l, "Lxj5u3WB").as_str() {
                "1" => {
                    let quest = db.mst("MISSION", "qo3PECw6").get(&id);
                    if number(&quest, "0VkYZx1a") != "1" {
                        return;
                    }
                    ("dungeon", number(&quest, "U9iHsau3"))
                }
                _ => ("town", id),
            };
            added.entry(place).or_default().extend(number(l, "Y4PER0gB").split(',').filter_map(|r| files.get(r)).cloned());
        });
        // The doors as they are after the whole story, and for those that it shuts, before it.
        let mut story = opens::story(&db);
        for (table, key) in [("MISSION", "qo3PECw6"), ("MAP_EVENT", "6uIYE15X")] {
            db.mst(table, key).each(|l| story.extend(opens::sets(l)));
        }
        let worlds = [story, HashSet::new()].map(|on| World { on, ..World::default() });
        let mut done = HashSet::new();
        for (kind, table, key) in [("town", "TOWN", "Gh92V3Tx"), ("dungeon", "DUNGEON", "U9iHsau3")] {
            let mut places = Vec::new();
            db.mst(table, key).each(|l| places.push((number(l, key), number(l, "q4f9IdMs"))));
            for (place, file) in places.iter().filter_map(|(id, of)| Some((id, of.split(',').filter_map(|r| files.get(r)).find(|f| std::path::Path::new(&format!("{maps}/mp/{f}.bin")).exists())?))) {
                // The copies of a place in the vortex have the same map.
                if !done.insert(file) {
                    continue;
                }
                let script = std::fs::read(format!("{maps}/mp/{file}.bin")).unwrap();
                let Some(mut rooms) = rooms(&script) else { continue };
                // Where the player comes in stands in the head of each script.
                let head = |script: &[u8]| Some((arg(script, 8)?, (arg(script, 12)?, arg(script, 16)?)));
                let mut starts: Vec<Spot> = head(&script).into_iter().collect();
                for name in added.get(&(kind, place.clone())).into_iter().flatten().collect::<BTreeSet<_>>() {
                    if let Ok(script) = std::fs::read(format!("{maps}/ev/{name}_event.bin")) {
                        add(&script, &mut rooms);
                        starts.extend(head(&script));
                    }
                }
                starts.retain(|s| rooms.contains_key(&s.0));
                let mut stops: Vec<Stop> = Vec::new();
                for (&room, e, page) in rooms.iter().flat_map(|(id, r)| r.events.iter().flat_map(move |e| e.pages.iter().map(move |p| (id, e, p)))) {
                    let script = commands(&page.script);
                    let ends = script.iter().filter(|c| c.0 == cmd::QUEST_END).filter_map(|c| arg(c.1, 4)).filter(|s| steps.contains(s)).map(|s| format!("e\t{s}"));
                    let parts = turns(&script).into_iter().filter(|t| t.1 && wanted.contains(&t.0)).map(|t| format!("p\t{}", t.0));
                    for id in ends.chain(parts) {
                        if !stops.iter().any(|s| (&s.id, s.room, s.at) == (&id, room, e.at)) {
                            stops.push(Stop { id, what: String::new(), room, at: e.at, yes: false, goal: false });
                        }
                    }
                }
                let of_town = reports.iter().filter(|r| kind == "town" && r.0 == *place && rooms.contains_key(&r.1.room)).map(|r| &r.1);
                for report in of_town.cloned().collect::<Vec<_>>() {
                    if !stops.iter().any(|s| (&s.id, s.room, s.at) == (&report.id, report.room, report.at)) {
                        stops.push(report);
                    }
                }
                let ways = worlds.each_ref().map(|world| {
                    let open = open(&rooms, world, true);
                    let mut best: HashMap<usize, (u32, Vec<Leg>)> = HashMap::new();
                    for ((stop, ..), trip) in starts.iter().flat_map(|start| Planner::new(&open, &stops).trips(0, *start)) {
                        // The doors themselves too, so that the same scripts always give the same table.
                        if best.get(&stop).is_none_or(|b| (trip.0, trip.1.len(), &trip.1) < (b.0, b.1.len(), &b.1)) {
                            best.insert(stop, trip);
                        }
                    }
                    best
                });
                for (n, s) in stops.iter().enumerate() {
                    let legs = ways.iter().find_map(|w| w.get(&n)).map_or("?".into(), |w| w.1.iter().map(|((x, y), ..)| format!("{x},{y}")).collect::<Vec<_>>().join(" "));
                    println!("{}\t{kind}\t{place}\t{}x{}\t{},{}\t{legs}", s.id, rooms[&s.room].w, rooms[&s.room].h, s.at.0, s.at.1);
                }
            }
        }
    }
}
