//! `mon`: the state of the account in one line, and what is due now. It only looks: Home is read when it is
//! open, else the last reading counts, in which only the orbs go on by the clock, and a new day ends the finished
//! quests of FFBE ReVision. It starts no game and taps nothing.

use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since 1970.
pub type Time = u64;
const HOUR: Time = 3600;
const DAY: Time = 24 * HOUR;

/// What FFBE ReVision offers again each day or week, which no page tells: key for `mon done`, days, what to do.
const TASKS: [(&str, u64, &str); 5] = [
    ("freesummon", 1, "take the free summon of the day"),
    ("gilshop", 1, "gil shop: NRG Restore 10 x5"),
    ("gilshop50", 7, "gil shop: NRG Restore 50 x5, once a week"),
    ("dailies", 1, "do the daily quests (craft 1, colosseum 3 wins ..)"),
    ("bonus5", 1, "win 5 arena fights: series bonus"),
];

/// Orbs, of which one comes back each hour.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Orbs { have: u64, most: u64, next: Time }

impl Orbs {
    /// How many there are now.
    fn now(self, now: Time) -> u64 {
        let new = if now < self.next { 0 } else { 1 + (now - self.next) / HOUR };
        self.most.min(self.have + new)
    }
    /// When there is no place for one more.
    fn full(self) -> Time {
        self.next + self.most.saturating_sub(self.have + 1) * HOUR
    }
}

/// What Home showed at a time.
#[derive(Clone, Debug, PartialEq)]
struct Home { at: Time, revision: bool, rank: u64, energy: (u64, u64), gil: u64, lapis: u64, quests: u64, mail: u64, raid: Option<Orbs>, arena: Option<Orbs> }

impl Home {
    /// The finished daily quests that can still be claimed: in FFBE ReVision those of an older day are lost.
    fn quests(&self, now: Time) -> u64 {
        if self.revision && period(self.at, 1) != period(now, 1) { 0 } else { self.quests }
    }
}

/// "4,820,721"
pub fn number(s: &str) -> Option<u64> {
    s.replace(',', "").parse().ok()
}

fn pair(s: &str) -> Option<(u64, u64)> {
    let (a, b) = s.split_once('/')?;
    Some((number(a.trim())?, number(b.trim())?))
}

/// "57:42" or "1:02:03" in seconds.
fn countdown(s: &str) -> Option<u64> {
    let parts: Vec<u64> = s.split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    (parts.len() > 1).then(|| parts.iter().fold(0, |t, p| 60 * t + p))
}

/// The orbs on a tile of Home: "10/10 vortex", "remaining 57:42 0/10 arena", or "remaining 7/10 vortex" with
/// the time in a label of its own near the tile. The tiles come later than the rest of Home, and the time may too:
/// till then `last` counts.
fn orbs(items: &Items, tile: &str, now: Time, last: Option<Orbs>) -> Option<Orbs> {
    let time = |label: &str| label.split(' ').find_map(countdown);
    if items.iter().any(|i| i.3 == tile || i.3 == format!("{tile} (locked)")) {
        return None; // no raid, or no arena, is on
    }
    let of_tile = |i: &&(usize, f32, f32, String)| i.3.ends_with(&format!(" {tile}")) && i.3.contains('/');
    let Some(item) = items.iter().filter(of_tile).max_by_key(|i| time(&i.3).is_some()) else { return last };
    let Some((have, most)) = item.3.split(' ').find_map(pair) else { return last };
    let off = |i: &(usize, f32, f32, String)| (i.1 - item.1).abs() + (i.2 - item.2).abs();
    let near = || items.iter().filter(|i| off(i) < 300.0 && countdown(&i.3).is_some()).min_by(|a, b| off(a).total_cmp(&off(b))).and_then(|i| countdown(&i.3));
    let next = match time(&item.3).or_else(near) {
        Some(seconds) => now + seconds,
        None => last.map(|l| l.next).filter(|next| *next > now).unwrap_or(now + HOUR),
    };
    Some(Orbs { have, most, next })
}

/// The items of Home, also those with '~': something lies over them.
fn items_of(screen: &str) -> Items {
    parse_screen(screen).into_iter().map(|i| (i.0, i.1, i.2, i.3.trim_start_matches('~').into())).collect()
}

/// How many orbs a tile of the open Home shows.
pub fn orbs_on(screen: &str, tile: &str) -> Option<u32> {
    u32::try_from(orbs(&items_of(screen), tile, 0, None)?.have).ok()
}

/// `last`: the reading before.
fn home(screen: &str, now: Time, last: Option<&Home>) -> Option<Home> {
    let items = items_of(screen);
    let after = |word: &str| items.iter().find_map(|i| i.3.strip_prefix(word)?.strip_prefix(' ').map(String::from));
    // "2 mission", or only "mission".
    let count = |word: &str, before: Option<u64>| {
        let label = items.iter().find_map(|i| i.3.strip_suffix(word).filter(|n| n.is_empty() || n.ends_with(' ')));
        label.map(|n| number(n.trim()).unwrap_or(0)).or(before).unwrap_or(0)
    };
    if !screen.starts_with("HomeScene ") {
        return None;
    }
    // "coin 627 dia 3,170": a number that is just drawn anew can be missing. Then that of before counts.
    let money = after("coin").unwrap_or_default();
    let (gil, lapis) = money.split_once("dia").unwrap_or((&money, ""));
    Some(Home {
        at: now,
        revision: items.iter().any(|i| i.3 == "duel") || last.is_some_and(|l| l.revision),
        rank: after("RANK").and_then(|r| number(&r)).or(last.map(|l| l.rank))?,
        energy: after("NRG").and_then(|n| pair(&n)).or(last.map(|l| l.energy))?,
        gil: number(gil.trim()).or(last.map(|l| l.gil)).unwrap_or(0),
        lapis: number(lapis.trim()).or(last.map(|l| l.lapis)).unwrap_or(0),
        quests: count("mission", last.map(|l| l.quests(now))),
        mail: count("mail", last.map(|l| l.mail)),
        raid: orbs(&items, "vortex", now, last.and_then(|l| l.raid)),
        arena: orbs(&items, "arena", now, last.and_then(|l| l.arena)),
    })
}

/// A reading as it is kept: its numbers in one line. Orbs that Home does not show are three zeros.
fn kept(h: &Home) -> String {
    let orbs = |o: Option<Orbs>| o.map_or([0; 3], |o| [o.have, o.most, o.next]);
    let all = [&[h.at, h.revision.into(), h.rank, h.energy.0, h.energy.1, h.gil, h.lapis, h.quests, h.mail][..], &orbs(h.raid), &orbs(h.arena)].concat();
    all.iter().map(u64::to_string).collect::<Vec<_>>().join(" ")
}

fn read_kept(line: &str) -> Option<Home> {
    let all: Vec<u64> = line.split_whitespace().map(|w| w.parse().ok()).collect::<Option<_>>()?;
    let [at, revision, rank, energy, most_energy, gil, lapis, quests, mail, a, b, c, d, e, f] = all[..] else { return None };
    let orbs = |have, most, next| (most > 0).then_some(Orbs { have, most, next });
    Some(Home { at, revision: revision == 1, rank, energy: (energy, most_energy), gil, lapis, quests, mail, raid: orbs(a, b, c), arena: orbs(d, e, f) })
}

/// The day of FFBE ReVision, or its week, which begins on Monday. A day begins at 0:00 UTC, as its page of daily quests says.
fn period(at: Time, days: u64) -> u64 {
    // 1970 began on a Thursday.
    (at / DAY + if days == 7 { 3 } else { 0 }) / days
}

/// "2027-01-09T20:00" or "2027-01-09" in a zone so many seconds east of Greenwich.
pub fn date(s: &str, zone: i64) -> Option<Time> {
    let (day, clock) = s.split_once('T').unwrap_or((s, "0:00"));
    let day: Vec<i64> = day.split('-').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    let [y, m @ 1..=12, d @ 1..=31] = day[..] else { return None };
    let (h, min) = clock.split_once(':')?;
    let (h, min): (i64, i64) = (h.parse().ok().filter(|h| (0..24).contains(h))?, min.parse().ok().filter(|m| (0..60).contains(m))?);
    // Years that begin in March have their odd day at the end.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 1 - 719_468;
    (days * DAY as i64 + (h * 60 + min) * 60 - zone).try_into().ok()
}

/// The time, and the zone of this PC.
pub fn here() -> (Time, i64) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    (now, Command::new("date").arg("+%z").output().map_or(0, |o| zone(&String::from_utf8_lossy(&o.stdout))))
}

/// Seconds east of Greenwich, from "+0100".
fn zone(s: &str) -> i64 {
    let n: i64 = s.trim().parse().unwrap_or(0);
    (n / 100 * 60 + n % 100) * 60
}

pub fn clock(at: Time, zone: i64) -> String {
    let minutes = (at as i64 + zone).rem_euclid(DAY as i64) / 60;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// "3d 4h", "2h", "40min".
pub fn span(seconds: u64) -> String {
    match seconds {
        s if s >= DAY => format!("{}d {}h", s / DAY, s % DAY / HOUR),
        s if s >= HOUR => format!("{}h", s / HOUR),
        s => format!("{}min", s / 60),
    }
}

/// The report: the numbers, what is due with the greatest waste first, dates, and the first thing to do. At most twelve
/// lines. `done`: when each task was done; `dates`: what ends or begins when; `unused`: stock that lies there.
fn report(h: &Home, done: &[(String, Time)], dates: &[(Time, String)], now: Time, zone: i64, unused: &[String]) -> Vec<String> {
    let mut head = format!("{} rank={} nrg={}/{} gil={} lapis={}", clock(now, zone), h.rank, h.energy.0, h.energy.1, h.gil, h.lapis);
    let mut due: Vec<(u8, String)> = Vec::new();
    for (name, orbs, place) in [("arena", h.arena, "arena"), ("raid", h.raid, "vortex")] {
        let Some(o) = orbs else { continue };
        let have = o.now(now);
        head += &format!(" {name}={have}/{}", o.most);
        if have == o.most {
            due.push((0, format!("{name} orbs are full, each hour one is lost: ffbe to {place}")));
            continue;
        }
        head += &format!(" {name}_full={}", clock(o.full(), zone));
        if o.full() < now + HOUR {
            due.push((4, format!("{name} orbs are full at {}: ffbe to {place}", clock(o.full(), zone))));
        }
    }
    let (ends, quests) = ((now / DAY + 1) * DAY, h.quests(now));
    head += &format!(" quests={quests} mail={}", h.mail);
    if now > h.at + 60 {
        head += &format!(" read={}", if now > h.at + DAY { format!("{} ago", span(now - h.at)).replace(' ', "_") } else { clock(h.at, zone) });
    }
    let until = if h.revision { format!(" before {}, in {}, or they are lost", clock(ends, zone), span(ends - now)) } else { String::new() };
    due.extend((quests > 0).then(|| (1, format!("claim {quests} finished daily quests{until}: Home, mission"))));
    due.extend((h.mail > 0).then(|| (1, format!("claim {} mails: Home, mail", h.mail))));
    for (key, days, what) in TASKS.iter().filter(|_| h.revision) {
        if !done.iter().any(|(k, at)| k == key && period(*at, *days) == period(now, *days)) {
            due.push((3, format!("{what} (then: ffbe mon done {key})")));
        }
    }
    let mut dates: Vec<&(Time, String)> = dates.iter().filter(|d| d.0 > now).collect();
    dates.sort();
    due.extend(dates.iter().filter(|d| d.0 < now + 2 * DAY).map(|(at, what)| (2, format!("in {}: {what}", span(at - now)))));
    due.extend(unused.iter().map(|u| (5, format!("unused: {u}"))));
    due.sort_by_key(|d| d.0);
    let later = dates.iter().filter(|d| d.0 >= now + 2 * DAY).map(|(at, what)| format!("in {}: {what}", span(at - now)));
    let next = due.first().map_or("nothing is due".to_string(), |d| d.1.clone());
    let mut lines: Vec<String> = std::iter::once(head).chain(due.into_iter().map(|d| format!("- {}", d.1)).chain(later).take(10)).collect();
    lines.push(format!("NEXT: {next}"));
    lines
}

fn read_done(text: &str) -> Vec<(String, Time)> {
    text.lines().filter_map(|l| l.split_once(' ').and_then(|(key, at)| Some((key.into(), at.parse().ok()?)))).collect()
}

fn read_dates(text: &str) -> Vec<(Time, String)> {
    text.lines().filter_map(|l| l.split_once(' ').and_then(|(at, what)| Some((at.parse().ok()?, what.into())))).collect()
}

/// `mon`, `mon done KEY`, `mon date WHEN TEXT`: what to print, or what is wrong. `ask`: the agent of the running game, else nothing.
pub fn mon(words: &[&str], ask: &dyn Fn(&str) -> String) -> Result<String, String> {
    let (now, zone) = here();
    let file = |name: &str| std::fs::read_to_string(cached(name)).unwrap_or_default();
    let keep = |name: &str, text: String| std::fs::write(cached(name), text).map_err(|e| format!("mon: {}: {e}", cached(name).display()));
    let (mut done, mut dates) = (read_done(&file("mon-done")), read_dates(&file("mon-dates")));
    match words {
        [] => {
            let last = read_kept(&file("mon"));
            let open = ask("d");
            let home = home(&open, now, last.as_ref()).or(last).ok_or("mon: Home was not read yet: ffbe to home mon")?;
            keep("mon", kept(&home))?;
            // Nothing is open: the game does not run.
            let unused = if home.revision && !open.is_empty() { grow::unused(ask, home.gil) } else { Vec::new() };
            Ok(report(&home, &done, &dates, now, zone, &unused).join("\n"))
        }
        ["done", key] if TASKS.iter().any(|t| t.0 == *key) => {
            done.retain(|d| d.0 != *key);
            done.push((key.to_string(), now));
            keep("mon-done", done.iter().map(|(key, at)| format!("{key} {at}\n")).collect())?;
            Ok(format!("noted: {key}"))
        }
        ["done", ..] => Err(format!("mon done: one of {}", TASKS.map(|t| t.0).join(", "))),
        ["date", when, what @ ..] if !what.is_empty() => {
            let at = date(when, zone).filter(|at| *at > now).ok_or("mon date: a time to come, as 2027-01-09T20:00 or 2027-01-09")?;
            let what = what.join(" ").replace('\n', " ");
            dates.retain(|d| d.0 > now && d.1 != what); // the same with another time takes its place
            dates.push((at, what.clone()));
            keep("mon-dates", dates.iter().map(|(at, what)| format!("{at} {what}\n")).collect())?;
            Ok(format!("noted: in {}: {}", span(at - now), what))
        }
        _ => Err("mon, mon done KEY, or mon date WHEN TEXT".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "HomeScene 900 1600\n0 195 104 RANK 23\n1 355 104 NRG 1086 /63\n2 623 104 coin 620,522 dia 34,490\n6 320 251 dailyreward\n7 703 250 2 mission\n9 819 1150 mail\n10 320 1310 remaining 7/10 vortex\n11 791 1327 duel\n12 111 1327 remaining 57:42 0/10 arena\n13 407 1230 49:45\n14 582 1327 world\n";
    /// 2026-12-30 19:39:08 in a zone one hour east.
    const NOW: Time = 1_798_655_948;

    #[test]
    fn home_is_read_and_kept() {
        let h = home(HOME, NOW, None).unwrap();
        assert_eq!((h.rank, h.energy, h.gil, h.lapis, h.quests, h.mail, h.revision), (23, (1086, 63), 620_522, 34_490, 2, 0, true));
        assert_eq!(h.raid, Some(Orbs { have: 7, most: 10, next: NOW + 49 * 60 + 45 }), "its time stands beside the tile");
        assert_eq!(h.arena, Some(Orbs { have: 0, most: 10, next: NOW + 57 * 60 + 42 }));
        assert_eq!(read_kept(&kept(&h)), Some(h));
        let old = home("HomeScene 900 1600\n0 1 1 RANK 250\n1 1 1 NRG 187/187\n2 1 1 coin 5 dia 6\n3 819 1150 3 mail\n4 320 1310 vortex\n5 1 1 arena (locked)\n", NOW, None).unwrap();
        assert_eq!((old.energy, old.mail, old.revision, old.raid, old.arena), ((187, 187), 3, false, None, None));
        assert_eq!(read_kept(&kept(&old)), Some(old));
        assert_eq!(home(&HOME.replace("HomeScene", "ShopScene"), NOW, None), None);
        assert_eq!([read_kept(""), read_kept("1 2 x")], [None, None]);
    }

    #[test]
    fn what_a_loading_home_does_not_show_yet_is_that_of_before() {
        let h = home(HOME, NOW, None).unwrap();
        for part in ["10 320", "6 320"] {
            assert_eq!(home(&HOME[..HOME.find(part).unwrap()], NOW + 60, Some(&h)), Some(Home { at: NOW + 60, ..h.clone() }));
        }
        let quests_later = |revision, after| home(&HOME[..HOME.find("7 703").unwrap()], NOW + after, Some(&Home { revision, ..h.clone() })).unwrap().quests;
        assert_eq!([quests_later(true, 60), quests_later(true, DAY), quests_later(false, DAY)], [2, 0, 2], "those of an older day are lost");
        let read = |s: &str| home(s, NOW, Some(&h)).unwrap();
        assert_eq!((read(&HOME.replace("2 mission", "mission")).quests, read(&HOME.replace(" 0/10 arena", " /10 arena")).arena), (0, h.arena));
        assert_eq!(read(&HOME.replace("remaining 7/10 vortex", "vortex")).raid, None, "the raid is over");
        let covered = ["RANK", "NRG", "coin", "2 mission", "mail", "remaining 7", "remaining 57", "duel", "49:45"].iter().fold(HOME.to_string(), |s, w| s.replace(w, &format!("~{w}")));
        assert_eq!(home(&covered, NOW, None), Some(h.clone()), "a window lies over it");
        let beside = HOME.replace("remaining 57:42 0/10 arena", "remaining 0/10 arena").replace("13 407", "13 198 1230 57:42\n13 407");
        assert_eq!((read(&beside).arena, read(&beside).raid), (h.arena, h.raid), "each has its own time");
        let raid = |s: &str, last| home(s, NOW + 60, last).unwrap().raid.unwrap();
        let no_time = HOME.replace("13 407 1230 49:45\n", "");
        assert_eq!((raid(&no_time, Some(&h)), raid(&no_time, None)), (h.raid.unwrap(), Orbs { have: 7, most: 10, next: NOW + 60 + HOUR }));
        assert_eq!(raid(&no_time, None).now(NOW + 60), 7, "none comes for a time that is not known");
        let money = |label: &str| home(&HOME.replace("coin 620,522 dia 34,490", label), NOW, Some(&h)).map(|h| (h.gil, h.lapis));
        assert_eq!(["coin 627 dia", "coin 627 dia 5", "coin", "dia 5"].map(money), [Some((627, 34_490)), Some((627, 5)), Some((620_522, 34_490)), Some((620_522, 34_490))]);
        let bare = HOME.replace("NRG 1086 /63", "NRG /63").replace("RANK 23", "RANK");
        assert_eq!((home(&bare, NOW, Some(&h)), home(&bare, NOW, None)), (Some(h.clone()), None));
        let twice = HOME.replace("12 111", "11 120 1310 ~0/10 arena\n12 111");
        assert_eq!(home(&twice, NOW, None).unwrap().arena, h.arena, "the label with the time");
    }

    #[test]
    fn orbs_come_back_each_hour() {
        let o = Orbs { have: 7, most: 10, next: 1000 };
        assert_eq!([999, 1000, 1000 + HOUR, 1000 + 9 * HOUR].map(|t| o.now(t)), [7, 8, 9, 10]);
        assert_eq!((o.full(), o.now(o.full() - 1), o.now(o.full())), (1000 + 2 * HOUR, 9, 10));
    }

    #[test]
    fn times_are_those_of_the_player_and_days_those_of_the_game() {
        assert_eq!((date("2026-12-30T19:39", 3600), date("2026-12-30T18:39", 0)), (Some(NOW - 8), Some(NOW - 8)));
        assert_eq!((date("1970-01-01", 0), date("2028-02-29", 0), date("2028-03-01", 0)), (Some(0), Some(1_835_395_200), Some(1_835_481_600)));
        assert_eq!(["2026-13-01", "2026-12", "tomorrow", "2026-12-30T25:00", "2026-12-30 19:39"].map(|d| date(d, 0)), [None; 5]);
        assert_eq!((zone("+0100\n"), zone("-0330"), clock(NOW, 3600), clock(NOW, -12600)), (3600, -12600, "19:39".into(), "15:09".into()));
        let at = |d: &str| date(d, 3600).unwrap();
        assert_ne!(period(at("2026-12-30T00:59"), 1), period(at("2026-12-30T01:00"), 1), "a new day");
        assert_eq!(period(at("2026-12-28T01:00"), 7), period(at("2027-01-04T00:59"), 7), "Monday to Monday");
        assert_ne!(period(at("2026-12-28T00:59"), 7), period(at("2026-12-28T01:00"), 7));
        assert_eq!([90_000, 7300, 90].map(span), ["1d 1h", "2h", "1min"]);
    }

    #[test]
    fn the_report_begins_with_the_greatest_waste() {
        let h = home(HOME, NOW, None).unwrap();
        let done = [("freesummon", NOW), ("gilshop", NOW - DAY), ("gilshop50", NOW - DAY), ("dailies", NOW), ("bonus5", NOW)].map(|(k, t)| (k.to_string(), t));
        let dates = [(NOW + 10 * DAY, "raid ends".to_string()), (NOW + DAY, "arena week ends".into()), (NOW - 5, "over".into())];
        assert_eq!(report(&h, &done, &dates, NOW, 3600, &[]), [
            "19:39 rank=23 nrg=1086/63 gil=620522 lapis=34490 arena=0/10 arena_full=05:36 raid=7/10 raid_full=22:28 quests=2 mail=0",
            "- claim 2 finished daily quests before 01:00, in 5h, or they are lost: Home, mission",
            "- in 1d 0h: arena week ends",
            "- gil shop: NRG Restore 10 x5 (then: ffbe mon done gilshop)",
            "in 10d 0h: raid ends",
            "NEXT: claim 2 finished daily quests before 01:00, in 5h, or they are lost: Home, mission",
        ]);
        let later = report(&h, &done, &[], NOW + 3 * HOUR, 3600, &[]);
        assert!(later[0].contains(" arena=3/10 arena_full=05:36 raid=10/10 quests=2 mail=0 read=19:39"), "{}", later[0]);
        assert_eq!(later.last().unwrap(), "NEXT: raid orbs are full, each hour one is lost: ffbe to vortex");
        assert!(report(&h, &done, &[], NOW + 2 * HOUR, 3600, &[]).contains(&"- raid orbs are full at 22:28: ffbe to vortex".to_string()));
        let many: Vec<(Time, String)> = (0..20).map(|n| (NOW + n * HOUR + 1, "x".into())).collect();
        assert_eq!(report(&h, &[], &many, NOW, 0, &[]).len(), 12);
        let stock = report(&h, &done, &[], NOW, 3600, &["8 Red Megacite for Ifrit".into()]);
        assert_eq!(stock[stock.len() - 2], "- unused: 8 Red Megacite for Ifrit", "after what has a time");
        let old = report(&Home { mail: 3, ..h.clone() }, &done, &[], NOW + 26 * HOUR, 3600, &[]);
        assert!(old[0].ends_with(" quests=0 mail=3 read=1d_2h_ago") && old.contains(&"- claim 3 mails: Home, mail".to_string()), "{old:?}");
        assert!(report(&Home { revision: false, ..h.clone() }, &done, &[], NOW + DAY, 3600, &[]).contains(&"- claim 2 finished daily quests: Home, mission".to_string()));
        let quiet = Home { quests: 0, revision: false, ..h };
        assert_eq!(report(&quiet, &[], &[], NOW, 0, &[])[1..], ["NEXT: nothing is due"]);
    }

    #[test]
    fn stock_for_an_esper_that_was_open_is_named_in_its_game() {
        let (mut s, _) = crate::fake::script("", &[]);
        let _ = ["mon", "grown"].map(|f| std::fs::remove_file(cached(f)));
        s.keep("BeastDetailScene 900 1600\n1 450 40 Ifrit\n2 90 140 0 CP\n3 90 200 lv 11/30\n");
        let game = |home: String| mon(&[], &move |q| match q {
            "d" => home.clone(),
            "stock" => "8 Red Megacite\n".into(),
            "i esper Ifrit" => "2 esper Ifrit\nEXP and CP x1.5 from Red Esper Ore, Red Megacite\n".into(),
            _ => panic!("{q}"),
        }).unwrap();
        let line = "\n- unused: 8 Red Megacite for Ifrit (lv 11/30): ffbe esper feed NAME\n";
        assert!(!game(HOME.replace("duel", "")).contains("unused"), "not for Exvius Offline");
        assert!(game(HOME.into()).contains(line));
        assert!(mon(&[], &|q| if q == "d" { String::new() } else { panic!("the game does not run") }).unwrap().contains("rank=23"));
    }

    #[test]
    fn what_is_done_and_what_comes_is_kept() {
        let _game = crate::fake::script("", &[]); // its own folder for files
        let none = |_: &str| panic!("it needs no game");
        let nothing = |_: &str| String::new();
        let _ = ["mon", "mon-done", "mon-dates"].map(|f| std::fs::remove_file(cached(f)));
        assert_eq!(mon(&[], &nothing).unwrap_err(), "mon: Home was not read yet: ffbe to home mon");
        mon(&["done", "gilshop"], &none).unwrap();
        assert!(mon(&["done", "shop"], &none).unwrap_err().contains("gilshop"));
        assert!(mon(&["date", "2999-01-09T20:00", "the", "end"], &none).is_ok());
        assert!(mon(&["date", "2999-01-08T20:00", "the", "end"], &none).is_ok());
        assert_eq!(read_dates(&std::fs::read_to_string(cached("mon-dates")).unwrap()).len(), 1, "a corrected time");
        assert!(mon(&["date", "2999-01-09T20:00"], &none).is_err() && mon(&["date", "soon", "x"], &none).is_err() && mon(&["date", "2026-01-09", "x"], &none).is_err() && mon(&["x"], &none).is_err());
        assert!(mon(&[], &|q| if q == "d" { HOME.into() } else { String::new() }).unwrap().contains(": the end\nNEXT: "));
        let shown = mon(&[], &nothing).unwrap();
        assert!(shown.contains("rank=23 ") && !shown.contains("done gilshop)") && shown.contains("done gilshop50)"), "read again without the game: {shown}");
    }
}
