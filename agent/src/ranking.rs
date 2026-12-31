//! `ranking`: the places in the arena of FFBE ReVision, as the server told them last. The game keeps the list only while a page
//! of the arena is open (RbUtil::removeCache), so this looks at its memory each second and keeps a copy with its time in a
//! file. That asks the server for nothing and touches nothing. `ranking ask` lets the game itself send the request of its page of
//! the ranking, once.

use crate::data::{field, Db};
use crate::{game_base, host, p, rd, sstr};
use std::fmt::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// RbRankingInfoList::shared(): vectors of (place, RbRankingInfo*). The first one is the ranking of this week, which the page of
/// the arena and the result of a fight show.
const RANKING: u64 = 0x3a48200;
const RECORD: u64 = 0x3a349c0; // UserRbInfo::shared()
const SEASON: u64 = 0x3a48098; // OpeRbInfo::shared()
const USER: u64 = 0x3a2b600; // UserInfo::shared()

/// Seconds since 1970.
type Time = u64;

/// A player of the list. `top`: "Top 3%".
#[derive(Clone, Debug, PartialEq)]
struct Row { place: i32, top: i32, points: i32, own: bool, name: String }

/// The own record of this week.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Record { points: i32, wins: i32, fights: i32, streak: i32 }

/// What the memory of the game holds now. `at`: where the rows are, as an answer makes all of them anew. `asked`: how it went when
/// the game was asked to send for them (host::ranking_state).
#[derive(Clone, Debug, Default, PartialEq)]
struct Seen { rows: Vec<Row>, at: Vec<u64>, record: Record, season: i32, asked: u32 }

/// The lowest bits of that when the rows are new.
const ANSWERED: u32 = 3;

/// The last copy. The times are those of the first look that found it. `late`: it was there at the very first look, so it can be
/// older than that. A time of 0: nothing was seen in this week, and what stands there is of the one before.
#[derive(Clone, Debug, Default, PartialEq)]
struct Kept { rows: Vec<Row>, time: Time, late: bool, record: Record, since: Time, season: i32, asked: u32 }

fn look(base: u64) -> Option<Seen> {
    let asked = host::ranking_state(); // before the rows that it tells of
    let [first, end]: [u64; 2] = rd(base + RANKING)?;
    let n = end.checked_sub(first).filter(|n| n % 16 == 0 && *n < 16 * 500)? / 16;
    let me = sstr(base + USER + 0x20);
    let at: Vec<u64> = (0..n).map(|i| p(first + 16 * i + 8)).collect();
    let row = |a: &u64| {
        let [points, top]: [i32; 2] = rd(a + 0x4c)?;
        let row = Row { place: rd(a + 8)?, top, points, own: !me.is_empty() && sstr(a + 0x10) == me, name: sstr(a + 0x28).replace(['\n', '\r'], " ") };
        // The game may be making the list at this moment.
        (row.place > 0 && points >= 0 && !row.name.is_empty()).then_some(row)
    };
    let rows = at.iter().map(row).collect::<Option<_>>()?;
    let [points, _, streak, _, fights, wins]: [i32; 6] = rd(base + RECORD + 0x24)?;
    Some(Seen { rows, at, record: Record { points, wins, fights, streak }, season: rd(base + SEASON)?, asked })
}

/// Take over what is new since the look before. Whether anything was.
fn keep(kept: &mut Kept, before: Option<&Seen>, seen: &Seen, now: Time) -> bool {
    let old = kept.clone();
    if seen.season > 0 && seen.season != kept.season {
        // A new week. What the game holds of the last one says nothing about it, also when another agent looks at it later.
        (kept.season, kept.time, kept.since) = (seen.season, 0, 0);
    }
    let answered = seen.asked != kept.asked && seen.asked & 15 == ANSWERED;
    kept.asked = seen.asked;
    // The list is empty while no page of the arena is open.
    let new = answered || match before {
        Some(before) => (&seen.rows, &seen.at) != (&before.rows, &before.at),
        None => seen.rows != old.rows,
    };
    if new && !seen.rows.is_empty() {
        (kept.rows, kept.time, kept.late) = (seen.rows.clone(), now, before.is_none());
    }
    if seen.record.fights > 0 && seen.record != before.map_or(old.record, |b| b.record) {
        (kept.record, kept.since) = (seen.record, now);
    }
    *kept != old
}

/// The copy as a file: the numbers of a line are in the order of the fields.
fn text(k: &Kept) -> String {
    let r = &k.record;
    let mut s = format!("list {} {}\nrecord {} {} {} {} {}\nseason {}\nasked {}\n", k.time, u8::from(k.late), k.since, r.points, r.wins, r.fights, r.streak, k.season, k.asked);
    k.rows.iter().for_each(|r| writeln!(s, "row {} {} {} {} {}", r.place, r.top, r.points, u8::from(r.own), r.name).unwrap());
    s
}

fn parse(s: &str) -> Kept {
    let mut k = Kept::default();
    for l in s.lines() {
        let words: Vec<&str> = l.splitn(6, ' ').collect();
        let n = |i: usize| words.get(i).and_then(|w| w.parse::<i64>().ok()).unwrap_or(0);
        let i = |at: usize| n(at) as i32;
        match words[0] {
            "list" => (k.time, k.late) = (n(1) as Time, n(2) == 1),
            "record" => (k.since, k.record) = (n(1) as Time, Record { points: i(2), wins: i(3), fights: i(4), streak: i(5) }),
            "season" => k.season = i(1),
            "asked" => k.asked = i(1) as u32,
            "row" if words.len() == 6 => k.rows.push(Row { place: i(1), top: i(2), points: i(3), own: n(4) == 1, name: words[5].into() }),
            _ => {}
        }
    }
    k
}

fn file() -> PathBuf {
    PathBuf::from(host::package_dir()).join("ffbe-cli-ranking.txt")
}

fn read() -> Kept {
    parse(&std::fs::read_to_string(file()).unwrap_or_default())
}

fn now() -> Time {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The copy, and what the game held at the look before.
static LAST: Mutex<Option<(Kept, Option<Seen>)>> = Mutex::new(None);

/// Look now. The copy after that.
fn update() -> Kept {
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let (kept, before) = last.get_or_insert_with(|| (read(), None));
    // A list that is being made looks different at once after that.
    if let Some(seen) = game_base().and_then(|base| Some((look(base)?, look(base)?))).filter(|s| s.0 == s.1).map(|s| s.0) {
        if keep(kept, before.as_ref(), &seen, now()) {
            // Whole or not at all: another program can read it at any time.
            let new = file().with_extension("new");
            let _ = std::fs::write(&new, text(kept)).and_then(|()| std::fs::rename(&new, file()));
        }
        *before = Some(seen);
    }
    kept.clone()
}

/// Look each second, as long as `on`.
pub fn watch(on: impl Fn() -> bool) {
    while on() {
        update();
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// `ranking`: the copy, the time by the clock of the copy, and when the week ends.
pub fn copy() -> String {
    if !host::online() {
        return "!only FFBE ReVision has an arena\n".into();
    }
    reply(&update(), &Db::kept(&host::package_dir()), now())
}

/// `ranking ask`: let the game send its own request for the list. "asked STATE" with the state before that; the `asked` line of the
/// copy tells when it is another one, and how it went.
pub fn ask() -> String {
    if !host::online() {
        return "!only FFBE ReVision has an arena\n".into();
    }
    if game_base().is_none() {
        // Without an agent the program for lookups answers, which does not look at the game.
        return "!no agent runs beside the game: ffbe s starts it\n".into();
    }
    match update().asked {
        0 => "!this ReVision.exe cannot ask the server, a newer one is needed\n".into(),
        before => host::ask_ranking().map_or_else(|e| format!("!{e}\n"), |()| format!("asked {before}\n")),
    }
}

fn reply(kept: &Kept, db: &Db, now: Time) -> String {
    // As RbUtil::getRbShortSeasonMst() finds the week.
    let week = db.mst("RB_SS", "6Z9DxQFf").get(&kept.season.to_string());
    text(kept) + &format!("now {now}\n") + &field(&week, "m8ivD4NX").map_or(String::new(), |end| format!("ends {end}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(place: i32, points: i32, name: &str) -> Row {
        Row { place, top: 1, points, own: name == "Me", name: name.into() }
    }

    #[test]
    fn a_list_is_kept_with_the_time_at_which_it_came() {
        let none = Seen { season: 7, ..Seen::default() };
        let page = Seen { rows: vec![row(1, 900, "Ann Lee"), row(5, 300, "Me")], at: vec![16, 32], record: Record { points: 300, wins: 9, fights: 10, streak: 2 }, season: 7, asked: 0 };
        let mut kept = Kept::default();
        assert!(keep(&mut kept, None, &none, 100) && !keep(&mut kept, Some(&none), &none, 101), "only the season");
        assert!(keep(&mut kept, Some(&none), &page, 200));
        assert_eq!((kept.time, kept.late, kept.since, kept.rows.len()), (200, false, 200, 2));
        assert!(!keep(&mut kept, Some(&page), &page, 300), "the page is still open");
        assert!(!keep(&mut kept, Some(&page), &Seen { rows: vec![], at: vec![], ..page.clone() }, 400), "it was left: the copy stays");
        // The same places again, but from a new answer.
        assert!(keep(&mut kept, Some(&page), &Seen { at: vec![48, 64], ..page.clone() }, 500));
        assert_eq!((kept.time, kept.since), (500, 200), "the record is as it was");
        assert_eq!(parse(&text(&kept)), kept);
        // Another agent starts: what is there already can be older than its first look, unless it is what was kept.
        let mut other = parse(&text(&kept));
        assert!(!keep(&mut other, None, &page, 600));
        assert!(keep(&mut other, None, &Seen { rows: vec![row(4, 350, "Me")], ..page }, 700) && other.late);
        assert_eq!(parse(&text(&other)), other);
        assert_eq!(parse(""), Kept::default());
    }

    #[test]
    fn an_answer_that_was_asked_for_is_new_also_when_it_says_the_same() {
        let seen = |asked| Seen { rows: vec![row(5, 300, "Me")], at: vec![16], season: 7, asked, ..Seen::default() };
        let mut kept = Kept::default();
        assert!(keep(&mut kept, None, &seen(1), 100) && kept.late);
        // The first message: sent, then answered with the same places at the same address.
        assert!(keep(&mut kept, Some(&seen(1)), &seen(1 << 4 | 2), 200));
        assert_eq!((kept.time, kept.asked), (100, 18));
        assert!(keep(&mut kept, Some(&seen(18)), &seen(1 << 4 | ANSWERED), 201));
        assert_eq!((kept.time, kept.late), (201, false));
        assert!(!keep(&mut kept, Some(&seen(19)), &seen(19), 202));
        // The second one fails. Another agent sees at its first look that the third one was answered, but not when.
        assert!(keep(&mut kept, Some(&seen(19)), &seen(2 << 4 | 4), 300));
        let mut other = parse(&text(&kept));
        assert_eq!(other.time, 201);
        assert!(keep(&mut other, None, &seen(3 << 4 | ANSWERED), 400));
        assert_eq!((other.time, other.late), (400, true));
    }

    #[test]
    fn a_new_week_begins_with_nothing_of_the_old_one() {
        let old = Seen { rows: vec![row(5, 300, "Me")], at: vec![16], record: Record { points: 300, wins: 9, fights: 10, streak: 2 }, season: 7, asked: 0 };
        let mut kept = Kept::default();
        assert!(keep(&mut kept, None, &old, 100));
        // The game knows the new week, and holds the old places and record.
        let turned = Seen { season: 8, ..old.clone() };
        assert!(keep(&mut kept, Some(&old), &turned, 200));
        assert_eq!((kept.season, kept.time, kept.since), (8, 0, 0));
        assert!(!keep(&mut kept, Some(&turned), &turned, 201));
        assert!(!keep(&mut parse(&text(&kept)), None, &turned, 202), "nor for another agent");
        let page = Seen { rows: vec![row(9, 20, "Me")], at: vec![48], record: Record { points: 20, wins: 1, fights: 1, streak: 1 }, season: 8, asked: 0 };
        assert!(keep(&mut kept, Some(&turned), &page, 300));
        assert_eq!((&kept.rows, kept.time, kept.record, kept.since), (&page.rows, 300, page.record, 300));
        // Season and places in the same look.
        let mut kept = Kept { season: 7, rows: old.rows.clone(), time: 100, ..Kept::default() };
        assert!(keep(&mut kept, Some(&old), &page, 300));
        assert_eq!((kept.rows, kept.season, kept.time), (page.rows, 8, 300));
    }

    #[test]
    fn the_reply_has_the_copy_and_the_end_of_its_week() {
        let g = crate::data::tests::game("arena-weeks");
        g.write("data/static/mst_decoded/F_RB_SS_MST.ndjson", "{\"6Z9DxQFf\":\"589\",\"m8ivD4NX\":\"2026-12-27 23:59:59\"}\n{\"6Z9DxQFf\":\"590\",\"m8ivD4NX\":\"2027-01-03 23:59:59\"}\n");
        let mut kept = Kept { rows: vec![Row { top: 3, ..row(5, 300, "Me") }, row(6, 200, "Ann Lee")], time: 100, late: true, record: Record { points: 310, wins: 9, fights: 10, streak: 2 }, since: 90, season: 590, asked: 35 };
        let of = |kept: &Kept| reply(kept, &Db::new(g.to_string()), 160);
        assert_eq!(of(&kept), "list 100 1\nrecord 90 310 9 10 2\nseason 590\nasked 35\nrow 5 3 300 1 Me\nrow 6 1 200 0 Ann Lee\nnow 160\nends 2027-01-03 23:59:59\n");
        kept.season = 591;
        assert!(of(&kept).ends_with("now 160\n"), "a week that the tables do not know");
    }

    #[test]
    fn the_list_and_the_record_are_read_as_the_game_holds_them() {
        // A short std::string: its length twice, then its bytes.
        let string = |memory: &mut [u8], at: usize, s: &str| {
            memory[at] = 2 * s.len() as u8;
            memory[at + 1..at + 1 + s.len()].copy_from_slice(s.as_bytes());
        };
        let set = |memory: &mut [u8], at: usize, v: &[i32]| v.iter().enumerate().for_each(|(i, v)| memory[at + 4 * i..at + 4 * i + 4].copy_from_slice(&v.to_le_bytes()));
        let player = |place: i32, id: &str, name: &str, points: i32, top: i32| {
            let mut m = vec![0u8; 0x68];
            set(&mut m, 8, &[place]);
            string(&mut m, 0x10, id);
            string(&mut m, 0x28, name);
            set(&mut m, 0x4c, &[points, top]);
            m
        };
        let mut players = [player(1, "111", "Ann", 900, 1), player(5, "222", "Me", 300, 3)];
        let list: Vec<u64> = players.iter().enumerate().flat_map(|(i, m)| [i as u64, m.as_ptr() as u64]).collect();
        // Only what is read of the library is there.
        let mut library = vec![0u8; (RANKING - USER) as usize + 0x100];
        let base = library.as_ptr() as u64 - USER;
        string(&mut library, 0x20, "222");
        set(&mut library, (RECORD - USER) as usize + 0x24, &[300, 0, 2, 4, 10, 9]);
        set(&mut library, (SEASON - USER) as usize, &[1006]);
        let ends = list.as_ptr_range();
        library[(RANKING - USER) as usize..][..8].copy_from_slice(&(ends.start as u64).to_le_bytes());
        library[(RANKING - USER) as usize + 8..][..8].copy_from_slice(&(ends.end as u64).to_le_bytes());
        let seen = look(std::hint::black_box(base)).unwrap();
        assert_eq!(seen.rows, [Row { place: 1, top: 1, points: 900, own: false, name: "Ann".into() }, Row { place: 5, top: 3, points: 300, own: true, name: "Me".into() }]);
        assert_eq!((seen.record, seen.season), (Record { points: 300, wins: 9, fights: 10, streak: 2 }, 1006));
        // A row that the game is making has no name yet.
        std::hint::black_box(&mut players)[1][0x28] = 0;
        assert_eq!(look(std::hint::black_box(base)), None);
    }
}
