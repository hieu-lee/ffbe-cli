//! `ranking`: the places in the arena of FFBE ReVision, from the copy that the agent keeps of what the server told the game last.
//! `ranking live` lets the game ask for them first, once.

use super::mon::{clock, date, span, Time};
use super::sim::thousands;

/// "13:16, 12min ago"; with "before" when it was there before anybody looked.
fn age(at: Time, late: bool, now: Time, zone: i64) -> String {
    format!("{}{}, {} ago", if late { "before " } else { "" }, clock(at, zone), span(now.saturating_sub(at)))
}

fn weekday(at: Time, zone: i64) -> &'static str {
    ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][((at as i64 + zone).div_euclid(86400).rem_euclid(7)) as usize]
}

/// `copy`: the reply of the agent. What to print, or what is wrong.
pub fn ranking(copy: &str, zone: i64) -> Result<String, String> {
    if let Some(error) = copy.strip_prefix('!') {
        return Err(format!("ranking: {}", error.trim()));
    }
    let rest = |word: &str| copy.lines().find_map(|l| l.strip_prefix(word)?.strip_prefix(' '));
    let numbers = |word: &str| rest(word).unwrap_or_default().split(' ').map(|n| n.parse().unwrap_or(0)).collect::<Vec<i64>>();
    let ends = rest("ends").and_then(|end| {
        let (day, clock) = end.split_once(' ')?;
        date(&format!("{day}T{}", clock.rsplit_once(':')?.0), 0)
    });
    // "row 5 1 369215 1 Name": place, percent, points, own.
    let row = |l| -> Option<([i64; 4], &str)> {
        let words: Vec<&str> = str::strip_prefix(l, "row ")?.splitn(5, ' ').collect();
        let n = |i: usize| words.get(i)?.parse().ok();
        Some(([n(0)?, n(1)?, n(2)?, n(3)?], *words.get(4)?))
    };
    let mut rows: Vec<([i64; 4], &str)> = copy.lines().filter_map(row).collect();
    let ([time, late, ..], [since, points, wins, fights, streak, ..]) = (&numbers("list")[..], &numbers("record")[..]) else {
        return Err(format!("ranking: no copy came, but {copy:?}"));
    };
    // The times are those of Windows, whose clock can differ from that of WSL.
    let now = numbers("now")[0] as Time;
    // What stands there with the time 0 is of the week before.
    if *time == 0 {
        rows.clear();
    }
    if rows.is_empty() && *since == 0 {
        return Err("ranking: nothing was seen yet of this week. The page of the arena or the end of an arena fight brings it: ffbe to arena".into());
    }
    let mut out = Vec::new();
    match rows.iter().find(|r| r.0[3] == 1) {
        Some((me, name)) => out.push(format!("No. {} Top {}% {} {} points", me[0], me[1], name, thousands(me[2] as f32))),
        None if rows.is_empty() => out.push("no list was seen yet".into()),
        None => out.push("you are not on the list".into()),
    }
    out.extend((!rows.is_empty()).then(|| format!("as of {}", age(*time as Time, *late == 1, now, zone))));
    if *since > 0 {
        // The end of a fight can bring it before the list.
        out.push(format!("record: {} points, {wins} wins in {fights} fights, {streak} in a row, first seen {}", thousands(*points as f32), age(*since as Time, false, now, zone)));
    }
    out.extend(rows.iter().map(|(r, name)| format!("{:>5} {} {}{}", r[0], thousands(r[2] as f32), name, if r[3] == 1 { " (you)" } else { "" })));
    if let Some(end) = ends {
        let left = if end > now { format!("in {}", span(end - now)) } else { "over: the game has not told the new one yet".into() };
        out.push(format!("the week ends {} {} here, {left}", weekday(end, zone), clock(end, zone)));
    }
    Ok(out.join("\n"))
}

/// Let the game ask its server for the places: the last copy after that, and why it is not live. `ask`: the agent.
pub fn live(ask: &dyn Fn(&str) -> String, pause: &dyn Fn()) -> (String, Option<String>) {
    let state = |reply: &str| reply.lines().find_map(|l| l.strip_prefix("asked ")?.parse::<u32>().ok());
    let asked = ask("ranking ask");
    let Some(before) = state(&asked) else {
        let copy = ask("ranking");
        let why = (!copy.starts_with('!')).then(|| asked.trim().trim_start_matches('!').into()); // else that says it
        return (copy, why);
    };
    // The game waits up to 5 seconds for its own requests, then for the answer.
    let (mut copy, mut now) = (String::new(), before);
    for turn in 1..=60 {
        pause();
        copy = ask("ranking");
        now = state(&copy).unwrap_or(before);
        if now & 15 != ASKED && (now != before || turn > 20) {
            break;
        }
    }
    let why = match now & 15 {
        how if now == before && how != ASKED => "the game did not take the request: it hangs, or its window is minimised",
        ASKED => "the server has not answered yet: ffbe ranking tells the places once they are there",
        3 => return (copy, None),
        4 => "the request failed: the server did not answer",
        5 => "the server answered without places",
        6 => "the game itself waits for its server",
        7 => "no player is in, or a page with a ranking or the end of an arena fight is open",
        8 => "the last request was less than a minute ago",
        _ => "this ReVision.exe tells a state that ffbe does not know",
    };
    (copy, Some(why.into()))
}
const ASKED: u32 = 2;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_game_is_asked_once_and_every_outcome_is_told() {
        // What the agent says to the message, and the states that the copies show after it.
        let of = |first: &str, states: &[u32]| {
            let (asks, looks) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
            let (copy, why) = live(&|q| {
                if q == "ranking ask" {
                    asks.set(asks.get() + 1);
                    return first.into();
                }
                let at = looks.replace(looks.get() + 1);
                format!("list 9 0\nasked {}\n", states[at.min(states.len() - 1)])
            }, &|| ());
            assert_eq!((asks.get(), copy.starts_with("list 9 0")), (1, true));
            (looks.get(), why.unwrap_or_default())
        };
        assert_eq!(of("asked 1\n", &[1, 18, 18, 19]), (4, String::new()));
        assert_eq!(of("asked 19\n", &[19, 34, 36]), (3, "the request failed: the server did not answer".into()));
        assert_eq!(of("asked 19\n", &[40]), (1, "the last request was less than a minute ago".into()));
        assert_eq!(of("asked 18\n", &[18, 19]), (2, String::new()), "the request of another call was under way");
        let (looks, why) = of("asked 1\n", &[1]);
        assert!(looks == 21 && why.starts_with("the game did not take the request"), "{looks} {why}");
        let (looks, why) = of("asked 1\n", &[18]);
        assert!(looks == 60 && why.starts_with("the server has not answered yet"), "{looks} {why}");
        assert_eq!(of("!no agent runs\n", &[0]), (1, "no agent runs".into()));
        assert_eq!(live(&|_| "!only FFBE ReVision has an arena\n".into(), &|| ()).1, None);
    }

    #[test]
    fn the_copy_is_told_with_its_age() {
        let at = date("2026-12-31T12:16", 0).unwrap();
        let copy = format!("list {at} 0\nrecord {} 377215 41 45 3\nseason 590\nrow 1 1 1234567 0 Ann Lee\nrow 4 1 400000 0 Bo\nrow 5 1 373215 1 s0mple\nrow 6 2 9000 0 Cy\nnow {}\nends 2027-01-03 23:59:59\n", at + 600, at + 720);
        let told = ranking(&copy, 3600).unwrap();
        assert_eq!(told.lines().collect::<Vec<_>>(), [
            "No. 5 Top 1% s0mple 373,215 points", "as of 13:16, 12min ago", "record: 377,215 points, 41 wins in 45 fights, 3 in a row, first seen 13:26, 2min ago",
            "    1 1,234,567 Ann Lee", "    4 400,000 Bo", "    5 373,215 s0mple (you)", "    6 9,000 Cy", "the week ends Mon 00:59 here, in 3d 11h",
        ]);
        assert!(ranking(&copy, -3600).unwrap().contains("the week ends Sun 22:59 here"));
        assert!(ranking(&copy.replacen(" 0\n", " 1\n", 1), 0).unwrap().contains("as of before 12:16"));
        assert!(ranking(&copy.replace("ends 2027-01-03", "ends 2026-12-30"), 0).unwrap().ends_with("over: the game has not told the new one yet"));
        assert!(ranking(&copy.replace(" 1 s0mple", " 0 s0mple"), 0).unwrap().starts_with("you are not on the list"));
    }

    #[test]
    fn nothing_seen_is_said_and_where_it_comes_from() {
        assert!(ranking("list 0 0\nrecord 0 0 0 0 0\nseason 0\nnow 9\n", 0).unwrap_err().contains("ffbe to arena"));
        assert_eq!(ranking("!only FFBE ReVision has an arena\n", 0).unwrap_err(), "ranking: only FFBE ReVision has an arena");
        assert!(ranking("", 0).is_err());
        let old = ranking("list 0 0\nrecord 0 300 9 10 2\nseason 8\nrow 5 1 300 1 Me\nnow 9\n", 0);
        assert!(old.unwrap_err().contains("nothing was seen yet of this week"), "of the week before");
        let record = ranking("list 0 0\nrecord 5 100 1 1 1\nseason 0\nnow 65\n", 0).unwrap();
        assert!(record.starts_with("no list was seen yet\nrecord: 100 points"), "{record}");
    }
}
