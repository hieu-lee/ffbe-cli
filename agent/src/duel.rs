//! The live duels of FFBE ReVision, which the library of that project (librevivallang.so) makes of an arena fight: whose turn it is, how
//! long it still lasts, and the buffs of both sides. Its variables have no names, so they are read only from the very version in which
//! they were found.

use crate::data::ELEM;
use crate::tour::array;
use crate::{class, host, p, party, rd, scene, sstr};
use std::fmt::Write;
use std::sync::OnceLock;

/// A text of that version, and where it stands in the library.
const KNOWN: (u64, &[u8]) = (0x5a3cb, b"the turn's time is up: the units left do not play\0");
/// u8: a duel is fought; the byte behind it: this side is the host, who plays first.
const DUEL: u64 = 0xda430;
/// f64: when the turn began, in seconds of the clock that the game notes its frames with.
const BEGAN: u64 = 0xda4a8;
/// i32: the seconds that the rival's game told last, -1 before that.
const TOLD: u64 = 0xda4b4;
/// i32: 1 our turn, 2 the rival's. (BattleManager::getNowTurn)
const SIDE: u64 = 0xda4d4;
/// u8: it is the first turn of the host, in which only three units play.
const FIRST: u64 = 0xda518;
/// The units that have played in it: begin and end of a vector of pointers.
const PLAYED: u64 = 0xda520;
/// Seconds of a turn; the animations count.
const TURN: i32 = 60;

struct Duel {
    ours: bool,
    left: i32,
    /// How many of the three units of the first turn have played.
    first: Option<u64>,
}

/// Where the library is, looked for once: an agent lives as long as its game, which has loaded it before any fight.
fn library() -> Option<u64> {
    static BASE: OnceLock<Option<u64>> = OnceLock::new();
    *BASE.get_or_init(|| host::library_with(KNOWN.0, KNOWN.1))
}

/// Whether a fight against a player is open.
fn arena() -> bool {
    class(scene()).ends_with("RbBattleScene")
}

/// Whether a duel is fought in which there is nothing to do now.
pub fn rivals_turn() -> bool {
    now().is_some_and(|d| !d.ours)
}

/// The duel that is fought now.
fn now() -> Option<Duel> {
    if !host::online() || !arena() {
        return None;
    }
    let base = library()?;
    read(base, host::now() as f64 / 1e9)
}

fn read(base: u64, now: f64) -> Option<Duel> {
    let [fought, host]: [u8; 2] = rd(base + DUEL)?;
    let side = rd::<i32>(base + SIDE)?;
    if fought != 1 || !(1..=2).contains(&side) {
        return None;
    }
    let since = (now - rd::<f64>(base + BEGAN)?).max(0.0) as i32;
    let told = rd::<i32>(base + TOLD).filter(|told| side == 2 && *told >= 0);
    let [begin, end] = rd::<[u64; 2]>(base + PLAYED)?;
    let first = host == 1 && side == 1 && rd::<u8>(base + FIRST)? == 1;
    Some(Duel { ours: side == 1, left: told.unwrap_or((TURN - since).max(0)), first: first.then_some(end.wrapping_sub(begin) / 8) })
}

impl Duel {
    fn line(&self) -> String {
        let whose = if self.ours { "your" } else { "the rival's" };
        let first = self.first.map_or(String::new(), |n| format!(", the first one: only 3 units play, {n} did"));
        format!("duel: {whose} turn, {} s left{first}\n", self.left)
    }
}

/// What the screen of a fight against a player does not tell: the clock of a duel, and the buffs of both sides.
pub fn info() -> String {
    if !arena() {
        return String::new();
    }
    let side = |units: u64, whose: &str| {
        let one = |u: u64| Some(buffs(u)).filter(|b| !b.is_empty()).map(|b| format!("{whose}{}: {b}\n", sstr(u + 0x1168).trim()));
        party(units).into_iter().filter_map(one).collect::<String>()
    };
    now().map_or(String::new(), |d| d.line()) + &side(0x310, "buffs of ") + &side(0x318, "buffs of the rival's ")
}

/// "ATK+50% 2t, mirage 1 3t" of a battle unit. (BattleUnit::getUnitBuffList, BattleUnitBuff::getBuffID, getRestTurn, getParam)
fn buffs(unit: u64) -> String {
    let one = |buff: u64| {
        let [id, turns]: [i32; 2] = rd(buff + 0x4c)?;
        let [begin, end]: [u64; 2] = rd(buff + 0x58)?;
        let params: Vec<String> = (0..end.saturating_sub(begin).min(24 * 8) / 24).map(|n| sstr(begin + 24 * n)).collect();
        Some(named(id, turns, &params))
    };
    array(p(p(unit + 0x600) + 0x30)).into_iter().take(40).filter_map(one).collect::<Vec<_>>().join(", ")
}

/// A buff by its number, its half turns, and its values. One that is not known here keeps its number. (Those of a dispel in the tables are
/// others: BattleUtils::convCmdBuffIdListToBuffIdList.)
fn named(id: i32, turns: i32, params: &[String]) -> String {
    const STATS: [&str; 4] = ["ATK", "DEF", "MAG", "SPR"];
    let value = params.first().map_or("?", |v| v.trim_start_matches('-'));
    let of = |names: &[&str], first: i32| names[(id - first) as usize].to_string();
    let mut s = match id {
        1..=4 => format!("{}+{value}%", of(&STATS, 1)),
        5..=8 => format!("{}-{value}%", of(&STATS, 5)),
        23..=30 => format!("{} res+{value}%", of(&ELEM, 23)),
        31..=38 => format!("{} res-{value}%", of(&ELEM, 31)),
        87..=94 => format!("imbue {}", of(&ELEM, 87)),
        56 => format!("mirage {value}"),
        _ => format!("buff {id} ({})", params.join(" ")),
    };
    // Each side's turn counts; over 98 it lasts.
    if (1..99).contains(&turns) {
        let _ = write!(s, " {}t", (turns + 1) / 2);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The library with these values.
    fn library(side: i32, host: u8, began: f64, told: i32, first: u8, played: u64) -> Vec<u64> {
        let mut all = vec![0u64; (PLAYED as usize + 16) / 8];
        let start = all.as_mut_ptr().cast::<u8>();
        let put = |at: u64, bytes: &[u8]| unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), start.add(at as usize), bytes.len()) };
        put(DUEL, &[1, host]);
        put(BEGAN, &began.to_le_bytes());
        put(TOLD, &told.to_le_bytes());
        put(SIDE, &side.to_le_bytes());
        put(FIRST, &[first]);
        put(PLAYED, &[0x1000u64.to_le_bytes(), (0x1000 + 8 * played).to_le_bytes()].concat());
        all
    }

    #[test]
    fn a_duel_tells_whose_turn_it_is_and_how_long() {
        let line = |library: Vec<u64>, now: f64| read(library.as_ptr() as u64, now).map(|d| d.line());
        assert_eq!(line(library(1, 1, 100.0, -1, 1, 2), 113.4).as_deref(), Some("duel: your turn, 47 s left, the first one: only 3 units play, 2 did\n"));
        assert_eq!(line(library(1, 0, 100.0, -1, 0, 0), 190.0).as_deref(), Some("duel: your turn, 0 s left\n"));
        assert_eq!(line(library(2, 1, 100.0, 51, 1, 3), 105.0).as_deref(), Some("duel: the rival's turn, 51 s left\n"));
        assert_eq!(line(library(2, 1, 100.0, -1, 0, 0), 105.0).as_deref(), Some("duel: the rival's turn, 55 s left\n"), "its game has told nothing yet");
        assert_eq!(line(library(0, 1, 100.0, -1, 0, 0), 105.0), None);
        let mut arena = library(1, 1, 100.0, -1, 0, 0);
        arena[DUEL as usize / 8] = 0;
        assert_eq!(line(arena, 105.0), None, "an arena fight is no duel");
    }

    #[test]
    fn buffs_have_names_and_turns() {
        let named = |id, turns, params: &[&str]| named(id, turns, &params.iter().map(|p| p.to_string()).collect::<Vec<_>>());
        assert_eq!([named(1, 4, &["50"]), named(6, 5, &["-45"]), named(24, 6, &["30"]), named(38, 1, &["50"]), named(87, 99, &["0"]), named(56, 6, &["2"]), named(54, 3, &["30", "50"])],
            ["ATK+50% 2t", "DEF-45% 3t", "ice res+30% 3t", "dark res-50% 1t", "imbue fire", "mirage 2 3t", "buff 54 (30 50) 2t"]);
    }
}
