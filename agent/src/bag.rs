//! What the player has, as the game holds it in its memory: gear, materia, items, and the trust of the units. FFBE ReVision keeps
//! it on its server and sends it at the start and after each change, so this asks nobody, opens no page, and scrolls no list.

use crate::data::Db;
use crate::tour::{array, dictionary, items};
use crate::{game_base, host, rd};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const GEAR: u64 = 0x3a2cea0; // UserEquipItemInfoList::shared()
const MATERIA: u64 = 0x3a2d740; // UserMateriaInfoList::shared()
const UNITS: u64 = 0x3a2af40; // UserUnitInfoList::shared(): a dictionary

/// Numbers of the kinds of goods in the tables.
const KINDS: [(&str, &str); 3] = [("gear", "21"), ("materia", "22"), ("items", "20")];
/// Those of which news are told.
const LISTS: [&str; 2] = ["21", "22"];

pub const NOTHING: &str = "!nothing like this is there: has the player signed in?\n";

/// How many of each thing of a kind there are, by its number. (UserItemInfoCommon::getItemId and getItemNum)
pub fn of_kind(base: u64, kind: &str) -> BTreeMap<i32, i32> {
    match kind {
        "21" => counts(base + GEAR),
        "22" => counts(base + MATERIA),
        _ => items(base).into_iter().filter(|i| i.1 > 0).collect(),
    }
}

fn counts(list: u64) -> BTreeMap<i32, i32> {
    let mut all = BTreeMap::new();
    for [id, n] in array(list).into_iter().filter_map(|thing| rd::<[i32; 2]>(thing + 0x24)).filter(|t| t[1] > 0) {
        *all.entry(id).or_insert(0) += n;
    }
    all
}

/// `bag [gear|materia|items|trust] [TEXT]`: all of that, or what has TEXT in its line.
pub fn bag(q: &str) -> String {
    let Some(base) = game_base() else { return "!nogame\n".into() };
    let (word, rest) = q.trim().split_once(' ').unwrap_or((q.trim(), ""));
    let db = Db::kept(&host::package_dir());
    let one = KINDS.iter().filter(|k| k.0 == word).collect::<Vec<_>>();
    let text = if one.is_empty() && word != "trust" { q } else { rest }.trim().to_lowercase();
    let fits = |l: &String| l.to_lowercase().contains(&text);
    let mut out = String::new();
    if word == "trust" {
        out.extend(trust(base, &db).into_iter().filter(fits));
    } else {
        for (name, kind) in if one.is_empty() { KINDS.iter().collect() } else { one } {
            let lines: Vec<String> = of_kind(base, kind).iter().map(|(id, n)| format!("{} x{n}\n", db.goods_name(kind, &id.to_string()))).filter(fits).collect();
            if !lines.is_empty() {
                out += &format!("{name}: {}\n{}", lines.len(), lines.concat());
            }
        }
    }
    if out.is_empty() { NOTHING.into() } else { out }
}

/// "Cyan lv 60: trust 12.3%", the highest first. (UnitInfoBase::getUnitID, getLv, getAffinityPoint)
fn trust(base: u64, db: &Db) -> Vec<String> {
    let one = |unit: u64| {
        let [id, level]: [i32; 2] = rd(unit + 0x4c)?;
        let [trust, above]: [i32; 2] = rd(unit + 0x318)?;
        Some((trust, above, level, id))
    };
    let mut units: Vec<_> = dictionary(base + UNITS).into_iter().filter_map(|u| one(u.1)).collect();
    units.sort_unstable_by(|a, b| b.cmp(a));
    let percent = |points: i32| format!("{}.{}%", points / 10, points % 10);
    let line = |(trust, above, level, id): &(i32, i32, i32, i32)| {
        let above = if *above > 0 { format!(", super trust {}", percent(*above)) } else { String::new() };
        format!("{} lv {level}: trust {}{above}\n", db.name("unit", &id.to_string()), percent(*trust))
    };
    units.iter().map(line).collect()
}

/// By kind and number: how many there are.
type Stock = BTreeMap<(&'static str, i32), i32>;

/// What was there at the last look, and what came since: when it was seen, and how many.
struct News { stock: Stock, came: BTreeMap<(&'static str, i32), (Instant, i32)> }

static NEWS: Mutex<News> = Mutex::new(News { stock: Stock::new(), came: BTreeMap::new() });
/// How long that is told.
const NEWS_FOR: Duration = Duration::from_secs(600);

impl News {
    /// A kind that had nothing at the last look was not there yet, as before the player has signed in: then nobody knows what of it is new.
    fn see(&mut self, mut stock: Stock, at: Instant) {
        for kind in LISTS {
            let has = |stock: &Stock| stock.keys().any(|k| k.0 == kind);
            if !has(&stock) {
                stock.extend(self.stock.iter().filter(|s| s.0 .0 == kind).map(|(what, n)| (*what, *n)));
            } else if has(&self.stock) {
                for (what, n) in stock.iter().filter(|s| s.0 .0 == kind) {
                    let more = n - self.stock.get(what).unwrap_or(&0);
                    if more > 0 {
                        let came = self.came.entry(*what).or_insert((at, 0));
                        *came = (at, came.1 + more);
                    }
                }
            }
        }
        self.stock = stock;
    }

    fn forget(&mut self, at: Instant) {
        self.came.retain(|_, c| at.duration_since(c.0) < NEWS_FOR);
    }
}

/// Lines about gear and materia that came lately, as a reward of trust that is complete: "new: Kaiser Knuckles".
pub fn news() -> String {
    let Some(base) = game_base().filter(|_| host::online()) else { return String::new() };
    let stock = || LISTS.into_iter().flat_map(|kind| of_kind(base, kind).into_iter().map(move |(id, n)| ((kind, id), n))).collect::<Stock>();
    let mut news = NEWS.lock().unwrap_or_else(|e| e.into_inner());
    let now = stock();
    // A list that the game is just filling again would make news of all the rest the next time.
    let settled = || {
        std::thread::sleep(Duration::from_millis(50));
        stock() == now
    };
    news.forget(Instant::now());
    if now != news.stock && settled() {
        news.see(now, Instant::now());
    }
    if news.came.is_empty() {
        return String::new();
    }
    let db = Db::kept(&host::package_dir());
    let count = |n: i32| if n > 1 { format!(" x{n}") } else { String::new() };
    news.came.iter().map(|((kind, id), (_, n))| format!("new: {}{}\n", db.goods_name(kind, &id.to_string()), count(*n))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_came_is_told_for_ten_minutes_with_its_number() {
        let (mut news, start) = (News { stock: Stock::new(), came: BTreeMap::new() }, Instant::now());
        let mut look = |seconds: u64, stock: &[((&'static str, i32), i32)]| {
            let at = start + Duration::from_secs(seconds);
            news.forget(at);
            news.see(stock.iter().copied().collect(), at);
            news.came.iter().map(|(what, c)| (*what, c.1)).collect::<Vec<_>>()
        };
        let (knife, ring) = (("21", 1), ("22", 7));
        assert_eq!(look(0, &[]), [], "nobody has signed in");
        assert_eq!(look(0, &[(knife, 2)]), [], "the first look");
        assert_eq!(look(1, &[(knife, 2), (ring, 1)]), [], "the materia come later");
        assert_eq!(look(2, &[(knife, 3), (ring, 2)]), [(knife, 1), (ring, 1)]);
        assert_eq!(look(300, &[(knife, 5)]), [(knife, 3), (ring, 1)], "one line for each thing");
        assert_eq!(look(301, &[(knife, 5), (ring, 2)]), [(knife, 3), (ring, 1)], "a list that was gone for a moment");
        assert_eq!(look(800, &[(knife, 1), (ring, 2)]), [(knife, 3)], "what was sold is no news");
        assert_eq!(look(1900, &[(knife, 2), (ring, 2)]), [(knife, 1)], "the old news do not count any more");
    }

    /// An array of things as the game holds them: their number, and how many.
    #[test]
    fn a_list_of_the_game_is_counted() {
        let things = [(7, 1), (7, 2), (9, 0)].map(|(id, n): (i32, i32)| {
            let mut thing = [0u8; 0x40];
            thing[0x24..0x28].copy_from_slice(&id.to_le_bytes());
            thing[0x28..0x2c].copy_from_slice(&n.to_le_bytes());
            thing
        });
        let pointers = things.each_ref().map(|t| t.as_ptr() as u64);
        let inner = [3u64, 4, pointers.as_ptr() as u64];
        let list = [0, 0, 0, 0, 0, 0, inner.as_ptr() as u64];
        assert_eq!(counts(list.as_ptr() as u64), [(7, 3)].into());
    }
}
