//! What takes orbs: `raid`, `colo`, and `arena`. The fights go by planned turns, as `turn` takes them, or by themselves as
//! `play` does it. None of them ever goes on without an orb: the game sells those for lapis.

use super::*;

/// One planned turn, and when it is the one to do: "foe>700" = an enemy has more HP than that, "most=2800" = one with so much
/// at most, about 5 more or less, is there, "turn=1" = only in this turn.
#[derive(Clone, Debug, PartialEq)]
struct Plan { when: Vec<When>, words: Vec<String> }

#[derive(Clone, Debug, PartialEq)]
enum When { Above(u32), Most(u32), Turn(u32) }

/// How long a battle may show nothing to do: the turn of the enemies, or the way into it.
const IDLE: Duration = Duration::from_secs(90);

/// More points than one fight can give.
const MANY: u32 = 10_000;

impl When {
    fn read(word: &str) -> Option<When> {
        let number = |key: &str| word.strip_prefix(key)?.parse().ok();
        number("foe>").map(When::Above).or(number("most=").map(When::Most)).or(number("turn=").map(When::Turn))
    }
    fn holds(&self, foes: &[(u32, u32)], turn: u32) -> bool {
        match self {
            When::Above(hp) => foes.iter().any(|f| f.0 > *hp),
            When::Most(hp) => foes.iter().any(|f| f.0 > 0 && f.1.abs_diff(*hp) <= 5),
            When::Turn(n) => turn == *n,
        }
    }
}

/// The plans, which "/" separates: "foe>700 1=Chainsaw 2=atk / 1=atk 2=atk". Only "play": none, the fights go by themselves.
fn plans(words: &[&str]) -> Result<Vec<Plan>, String> {
    let one = |words: &[&str]| {
        let mut plan = Plan { when: Vec::new(), words: Vec::new() };
        for word in words {
            match When::read(word) {
                Some(when) => plan.when.push(when),
                None if turn::is_part(word) => plan.words.push(word.to_string()),
                None => return Err(format!("'{word}' is no part of a turn, and no condition like 'foe>700' most=2800 turn=1: what holds a space or > needs quotes, '1=Auto Crossbow'")),
            }
        }
        turn::read(&plan.words.iter().map(String::as_str).collect::<Vec<_>>())?;
        if plan.words.is_empty() { Err("a turn without a command".into()) } else { Ok(plan) }
    };
    if words.is_empty() || words == ["play"] { Ok(Vec::new()) } else { words.split(|w| *w == "/").map(one).collect() }
}

/// The words of a command, or those of the last time when there are none, which are kept in this file.
fn kept_words(file: &str, words: &[&str]) -> Vec<String> {
    if words.is_empty() {
        return std::fs::read_to_string(cached(file)).unwrap_or_default().lines().map(String::from).collect();
    }
    words.iter().map(|w| w.to_string()).collect()
}

/// The commands of a plan for the units that stand there: who has none defends, as the turn is over only when all have acted.
/// `strict`: also a command of somebody who cannot act now, over which `turn` complains.
fn filled(plan: &Plan, team: &[Fighter], strict: bool) -> Vec<String> {
    let place = |w: &str| w.split_once('=').and_then(|(p, _)| p.parse::<usize>().ok()).unwrap_or(0);
    let there = |w: &&String| strict || team.get(place(w).wrapping_sub(1)).is_none_or(|f| f.ready);
    let rest = (1..=team.len()).filter(|p| team[p - 1].ready && !plan.words.iter().any(|w| place(w) == *p)).map(|p| format!("{p}=def"));
    plan.words.iter().filter(there).cloned().chain(rest).collect()
}

fn keep_words(file: &str, words: &[String]) {
    let _ = std::fs::write(cached(file), words.join("\n"));
}

/// An opponent in the arena: "No. 912 Faralia 80 5060 2.00" is Faralia, whose points count twice.
#[derive(Clone, Debug, PartialEq)]
struct Rival { at: (f32, f32), name: String, ratio: f32 }

fn rivals(items: &Items) -> Vec<Rival> {
    let one = |i: &(usize, f32, f32, String)| {
        let words: Vec<&str> = i.3.strip_prefix("No. ")?.split(' ').collect();
        let [_, ref name @ .., rank, points, ratio] = words[..] else { return None };
        (rank.parse::<u32>().is_ok() && points.parse::<u32>().is_ok() && ratio.contains('.')).then_some(())?;
        Some(Rival { at: (i.1, i.2), name: name.join(" "), ratio: ratio.parse().ok()? })
    };
    items.iter().filter_map(one).collect()
}

/// The points of the player on the page of the ranking: "No. 489 Top 50% s0mple 36 46940 1.00".
fn points(items: &Items) -> Option<u32> {
    items.iter().find(|i| i.3.starts_with("No. ") && i.3.contains(" Top "))?.3.rsplit(' ').nth(1)?.parse().ok()
}

/// Fights against a rival, those that were won, and the turns of the last one.
type Known = HashMap<String, [u32; 3]>;

const RIVALS: &str = "rivals";

fn known_rivals() -> Known {
    let one = |l: &str| {
        let [fights, won, turns, name] = l.splitn(4, ' ').collect::<Vec<_>>()[..] else { return None };
        Some((name.to_string(), [fights.parse().ok()?, won.parse().ok()?, turns.parse().ok()?]))
    };
    std::fs::read_to_string(cached(RIVALS)).unwrap_or_default().lines().filter_map(one).collect()
}

/// What a fight against a rival is worth: the points by the chance to win. One who is not known is won three times of four.
fn worth(rival: &Rival, known: &Known) -> f32 {
    let chance = known.get(&rival.name).map_or(0.75, |[fights, won, turns]| 0.35 + 0.6 * *won as f32 / (*fights).max(1) as f32 - 0.04 * turns.saturating_sub(1) as f32);
    rival.ratio * chance.max(0.05)
}

impl Session {
    /// Play the battle that comes by these plans, the first one that fits in each turn, or by itself without any; how many turns it
    /// took. `strict`: stop when a command cannot be given, somebody of the team is down, or `play` finds it too hard, else then
    /// all attack.
    fn fight_by(&mut self, plans: &[Plan], strict: bool, most: Option<u32>) -> Result<u32, String> {
        let (mut turn, mut since, mut before) = (0, Instant::now(), String::new());
        // For the fights that go by themselves, and what is known of the menus.
        let mut quest = Quest::new("", Vec::new());
        // Units that attack as it starts can end it before the first command, even before the first look.
        let mut begun = false;
        loop {
            let items = parse_screen(&self.screen);
            let team = fighters(&items);
            begun |= !turn::over(&self.screen);
            let fights = field(&self.screen) && !turn::over(&self.screen);
            if self.screen.starts_with("BattleGameOver") {
                return Err("the battle is lost. It asks whether to go on for lapis: no".into());
            }
            if begun && turn::over(&self.screen) || results(&self.screen) || arena_results(&self.screen) {
                return Ok(turn);
            }
            // Who is in the air gets no command: then nothing changes any more.
            let talk = self.screen.contains('»');
            if talk || !fights || !team.iter().any(|f| f.ready) || !whole(&team) && self.screen != before {
                if since.elapsed() > IDLE {
                    return Err("no battle waits for commands: see the screen".into());
                }
                before = self.screen.clone();
                if talk {
                    self.go_on();
                    continue;
                }
                self.back_to_field();
                self.close_libra();
                self.look_again();
                continue;
            }
            let foes: Vec<(u32, u32)> = enemies(&items).iter().map(|e| (e.hp, e.most)).collect();
            if let Some(foe) = foes.iter().find(|f| most.is_some_and(|m| f.1 > m)) {
                return Err(format!("an enemy with {} HP: the fight is yours", foe.1));
            }
            if strict && !plans.is_empty() && team.iter().any(|f| f.hp == 0) {
                return Err("somebody is down: the fight is yours".into());
            }
            turn += 1;
            if turn > 30 {
                return Err("the battle does not end: see the screen".into());
            }
            if plans.is_empty() {
                self.turn(&mut quest, &Order { anyway: !strict, ..Order::default() });
                since = Instant::now();
                continue;
            }
            let plan = plans.iter().find(|p| p.when.iter().all(|w| w.holds(&foes, turn)));
            let mut give = |words: Vec<String>| self.do_turn(&mut quest, &words.iter().map(String::as_str).collect::<Vec<_>>());
            if let Err(why) = plan.ok_or("no plan for this turn".to_string()).and_then(|p| give(filled(p, &team, strict))) {
                if strict {
                    return Err(why);
                }
                say(format!("{why}: all attack"));
                give((0..team.len()).filter(|i| team[*i].ready).map(|i| format!("{}=atk@{}", i + 1, 8 * i)).collect())?;
            }
            since = Instant::now();
        }
    }

    /// `raid N [QUEST [party P] [with=UNIT ..] [atk=A] [TURN]]`
    pub fn raid(&mut self, words: &[&str]) -> Result<(), String> {
        let [number, rest @ ..] = words else { return Err("raid N: how many fights?".into()) };
        let number: u32 = number.parse().ok().filter(|n| (1..100).contains(n)).ok_or("raid N: how many fights?")?;
        let kept = kept_words("raid", rest);
        let mut words: Vec<&str> = kept.iter().map(String::as_str).collect();
        let party = party_word(&mut words);
        let (options, words): (Vec<&str>, Vec<&str>) = words.into_iter().partition(|w| w.starts_with("with=") || w.starts_with("atk="));
        let with: Vec<&str> = options.iter().filter_map(|w| w.strip_prefix("with=")).collect();
        let atk = options.iter().find_map(|w| w.strip_prefix("atk=")).map_or(Ok(0), str::parse).map_err(|_| "atk= a number expected")?;
        let (quest, turns) = words.split_at(words.iter().position(|w| w.contains(['=', '>']) || *w == "play").unwrap_or(words.len()));
        let (mut quest, plans) = (quest.join(" ").replace(';', " "), plans(turns)?);
        if turns.is_empty() && !quest.is_empty() {
            return Err("raid N QUEST TURN: what does each unit do? Or play: by itself".into());
        }
        if quest.is_empty() {
            return Err("raid N QUEST: which quest? It is kept for the next time".into());
        }
        // The orbs for the raid stand on the tile of the vortex.
        let orbs = self.orbs_at_home("vortex")?;
        let mut rose = false;
        for n in 1..=number.min(orbs) {
            let since = Instant::now();
            // Its whole name from now on: when it has got its stars, a part of the name could mean another one.
            quest = self.ready(&quest, party, &with, atk)?;
            let side = party.map_or(Vec::new(), |p| vec!["party".to_string(), p.to_string()]);
            keep_words("raid", &[vec![quest.clone()], side, options.iter().chain(turns).map(|w| w.to_string()).collect()].concat());
            self.press("departure");
            let turns = self.fight_by(&plans, true, None)?;
            let gained = self.gained(&quest);
            say(format!("raid {n} of {number}: {turns} turns, {} s: {}", since.elapsed().as_secs(), gained.join(", ")));
            rose = n < number && gained.iter().any(|g| g.contains("rank rose"));
            if rose {
                say("the rank rose, so the orbs of the arena are full again: those first, then go on".into());
                break;
            }
            self.until(|s| (!quests(&parse_screen(s)).is_empty()).then_some(()));
        }
        parse_screen(&self.screen).iter().filter(|i| i.3.starts_with("Individual Points") || i.3.starts_with("Ranking")).for_each(|i| say(i.3.clone()));
        if orbs < number && !rose { Err(format!("{orbs} fights: there are no more orbs for the raid")) } else { Ok(()) }
    }

    /// The orbs for a tile of Home.
    fn orbs_at_home(&mut self, tile: &str) -> Result<u32, String> {
        self.refresh();
        if !self.screen.starts_with("HomeScene") {
            self.travel("home");
        }
        self.until(|s| mon::orbs_on(s, tile)).ok_or(format!("Home does not show the orbs of {tile}"))
    }

    /// `colo N [max=HP] [TURN]`
    pub fn colo(&mut self, words: &[&str]) -> Result<(), String> {
        let [number, rest @ ..] = words else { return Err("colo N: how many fights?".into()) };
        let number: u32 = number.parse().ok().filter(|n| (1..100).contains(n)).ok_or("colo N: how many fights?")?;
        let (max, turns): (Vec<&str>, Vec<&str>) = rest.iter().partition(|w| w.starts_with("max="));
        let kept = kept_words("colo", &turns);
        let max: u32 = max.first().map_or(Ok(3000), |w| w[4..].parse()).map_err(|_| "max= a number expected")?;
        let plans = plans(&kept.iter().map(String::as_str).collect::<Vec<_>>())?;
        keep_words("colo", &kept);
        let orbs = self.orbs_at_home("arena")?;
        if orbs == 0 {
            return Err("there are no orbs: arena and colosseum share them".into());
        }
        let goal = number.min(orbs);
        self.travel("arena");
        self.press("rb_colosseum");
        // Steps since the last fight: a page can show a time, so it is never the same.
        let (mut done, mut fought, mut steps) = (0, false, 0);
        while done < goal || !self.screen.starts_with("ClsmVsCpuMyPage") {
            steps += 1;
            if steps > 40 {
                return Err("the way through the colosseum ends here: see the screen".into());
            }
            let items = parse_screen(&self.screen);
            let at = |label: &str| items.iter().find(|i| i.3 == label).map(|i| (i.1, i.2));
            let tap = match self.screen.split(' ').next().unwrap_or("").trim_end_matches("Scene") {
                "ClsmVsCpuMyPage" => at("colo_start"),
                "ClsmVsCpuSelectRank" => at("colo_rank_frame"),
                // "250 750": what the round has given, and what is left to its reward.
                "ClsmVsCpuSelectRound" => items.iter().find(|i| i.3.split(' ').count() == 2 && i.3.split(' ').all(|w| w.parse::<u32>().is_ok())).map(|i| (i.1, i.2)),
                "ClsmVsCpuStart" if done < goal => {
                    fought = true;
                    at("colo_battle")
                }
                "ClsmVsCpuReward" => {
                    say(format!("reward: {}", items.iter().map(|i| i.3.as_str()).filter(|l| !["ok", "Battle Results", "Round Clear Rewards"].contains(l)).collect::<Vec<_>>().join(", ")));
                    at("ok")
                }
                "ClsmVsCpuResult" => {
                    // A tap can also just end the counting of the points.
                    if std::mem::take(&mut fought) {
                        (done, steps) = (done + 1, 0);
                        say(format!("colosseum {done} of {number}: {}", items.iter().map(|i| i.3.as_str()).filter(|l| l.contains("colo_")).collect::<Vec<_>>().join(", ")));
                    }
                    frame(&self.screen).map(|(w, h)| (0.5 * w, 0.875 * h))
                }
                scene if scene.contains("Battle") => {
                    self.fight_by(&plans, false, Some(max))?;
                    None
                }
                _ => None,
            };
            match tap {
                Some(at) => self.tap(at),
                None => self.look_again(),
            }
        }
        if done < number { Err(format!("{done} fights: there are no more orbs")) } else { Ok(()) }
    }

    /// `arena [N|plan] [TURN / TURN ..]`
    pub fn arena(&mut self, words: &[&str]) -> Result<(), String> {
        let (number, rest) = match words {
            [n, rest @ ..] if n.parse::<u32>().is_ok() || *n == "plan" => (n.parse().unwrap_or(0), rest),
            rest => (99, rest),
        };
        let kept = kept_words("arena-turns", rest);
        let plans = plans(&kept.iter().map(String::as_str).collect::<Vec<_>>())?;
        keep_words("arena-turns", &kept);
        let mut orbs = self.orbs_at_home("arena")?;
        if orbs == 0 {
            return Err("there are no orbs for the arena".into());
        }
        self.travel("arena");
        let mut done = 0;
        while orbs > 0 && (done < number || number == 0) {
            let ranking = |s: &str| s.starts_with("RbRanking").then_some(());
            let row = |s: &str| ranking(s).and_then(|()| points(&parse_screen(s)));
            self.until(ranking).ok_or("the page of the arena does not open")?;
            // The row can come late, but who has not fought in this week has none.
            let before = self.until(row);
            self.press("rb_start");
            // The rules come once, or when the orbs are out: but there are some.
            let page = |s: &str| ["RbRuleInfo", "RbSelectRival"].into_iter().find(|p| s.starts_with(p));
            if self.until(page).ok_or("the opponents do not show")? == "RbRuleInfo" {
                self.press("rb_ok");
            }
            let list = self.until(|s| Some(rivals(&parse_screen(s))).filter(|r| s.starts_with("RbSelectRival") && !r.is_empty())).ok_or("the opponents do not show")?;
            let mut known = known_rivals();
            let best = list.iter().max_by(|a, b| worth(a, &known).total_cmp(&worth(b, &known))).ok_or("there is no opponent")?.clone();
            let told = |r: &Rival| format!("{} x{:.2}{}", r.name, r.ratio, known.get(&r.name).map_or(String::new(), |k| format!(" (won {} of {}, {} turns)", k[1], k[0], k[2])));
            say(format!("opponents: {}; best: {}", list.iter().map(told).collect::<Vec<_>>().join(", "), best.name));
            if number == 0 {
                return Ok(());
            }
            self.tap(best.at);
            self.answer(&["select an opponent"], |s| s.starts_with("RbStart").then_some(()))?;
            // Each win in a row gives 10% more points, up to 100%: until then the orbs go one by one. A lost fight takes one orb.
            let bonus = parse_screen(&self.screen).iter().find_map(|i| i.3.strip_prefix('+')?.strip_suffix('%')?.parse::<u32>().ok()).unwrap_or(0);
            let all = bonus >= 100 && orbs > 1;
            self.press(if all { "rb_start_all" } else { "rb_start" });
            let turns = self.fight_by(&plans, false, None)?;
            for _ in 0..20 {
                if ranking(&self.screen).is_some() {
                    break;
                }
                self.go_on();
                self.look_again();
            }
            ranking(&self.screen).ok_or("the page of the arena does not come back")?;
            let (before, after) = match (before, self.until(row)) {
                (Some(before), Some(after)) => (before, after),
                (None, after) if after.is_none_or(|a| a < MANY) => (0, after.unwrap_or(0)),
                _ => return Err("the arena did not show your points in time, so whether the fight was won: see the screen".into()),
            };
            let won = after > before;
            let entry = known.entry(best.name.clone()).or_default();
            *entry = [entry[0] + 1, entry[1] + u32::from(won), turns];
            let _ = std::fs::write(cached(RIVALS), known.iter().map(|(name, [f, w, t])| format!("{f} {w} {t} {name}\n")).collect::<String>());
            done += 1;
            let used = if all && won { orbs } else { 1 };
            orbs -= used;
            say(format!("{} {} in {turns} turns with {used} orbs, bonus {bonus}%: {before} to {after} points, {orbs} orbs left", if won { "won against" } else { "LOST against" }, best.name));
            if !won {
                return Err("a fight is lost: the bonus begins anew".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{game, SAID};
    use std::{cell::RefCell, rc::Rc};

    /// The pages around the orbs with what a tap on a label opens, and the battles, whose turns follow each other.
    struct Pages { page: &'static str, orbs: u32, raids: u32, down: &'static str, holds: [&'static str; 2], counts: bool, rises: bool, stuck: bool, quick: bool, first: &'static str, late: usize, points: u32, bonus: &'static str, wins: bool, turns: Vec<&'static str>, turn: usize, list: usize, log: Vec<String> }

    const FOES: [&str; 3] = ["Frostor 900/2800 +target", "Frostor 300/2800 +target", "Box 10/20 +target"];

    impl Pages {
        fn labels(&self) -> Vec<String> {
            let of = |w: &[&str]| w.iter().map(|w| w.to_string()).collect::<Vec<_>>();
            match self.page {
                "Home" => vec!["duel".into(), format!("remaining 57:42 {}/10 arena", self.orbs), format!("remaining {}/10 vortex", self.raids)],
                "RbRanking" => [of(&["return", "rb_colosseum"]), vec!["No. 487 Ressett 128 47200 1.00".into(), if self.late > 0 || self.points == 0 { "Event period".into() } else { format!("No. 489 Top 50% s0mple 36 {} 1.00", self.points) }], of(&["rb_start"])].concat(),
                "RbRuleInfo" => of(&["Rules", "Lapis x 1500", "rb_ok"]),
                "RbSelectRival" => of(&["Opponent Select", "4960 ＋0％", "No. 912 Faralia 80 5060 2.00", "No. 913 Joao du janeiro 63 5000 1.50", "No. 917 Fidoria 60 4900 1.00"]),
                "Confirm" => of(&["Select an opponent.", "no", "yes"]),
                "RbStart" => of(&["No. 912 Faralia", self.bonus, "rb_start", "rb_start_all"]),
                "RbResult" => of(&["[rankingbattlebg_animation]"]),
                "ClsmVsCpuMyPage" => vec!["Colosseum".into(), "colo_start".into(), format!("00:{}", self.log.len())],
                "ClsmVsCpuSelectRank" => of(&["BGN", "colo_rank_frame"]),
                "ClsmVsCpuSelectRound" => of(&["change_rank", "BGN: D", "250 750"]),
                "ClsmVsCpuStart" => of(&["partyedit", "colo_battle"]),
                "ClsmVsCpuResult" => of(&["Battle Results", "colo_roundpoint_big + 250 colo_pt_big"]),
                "ClsmVsCpuReward" => of(&["Battle Results", "Round Clear Rewards", "Tent", "ok"]),
                "GateMission" => {
                    let stars = if self.log.iter().any(|l| l.starts_with("x ")) { 3 } else { 0 };
                    vec!["return".into(), "★0/3 A Frosty Offensive PRO energy 0 battles 1 difficulty 30".into(), format!("★{stars}/3 A Frosty Offensive ELT energy 0 battles 1 difficulty 50"), "Individual Points 12,000".into()]
                }
                "SupportSelect" => {
                    let rows = if self.list == 1 { ["Miyuki lv 77", "Hieros 21 friendpoint +5 hp 2359 mp 136 atk 472 def 120 mag 145 spr 115"] } else { ["Miyuki lv 7", "Hilda 2 friendpoint +5 hp 359 mp 136 atk 172 def 120 mag 145 spr 115"] };
                    [of(&["favorite", "enemy1st", "Fi’rion lv 80", "Tiger 68 friendpoint +5 hp 2825 mp 186 atk 864 def 235 mag 103 spr 143"]), of(&rows)].concat()
                }
                "ReadyForMission" => of(&["A Frosty Offensive ELT", "Party 3", "departure"]),
                "ResultSummary" => of(&[if self.rises { "Your rank rose to 25 ." } else { "Life Orb" }, "Next"]),
                "BattleGameOver" => of(&["battle_result"]),
                "Loading" => of(&["Loading"]),
                "BattleAbilityMenu" => of(&["list_return"]),
                "BattleLibraDetail" => of(&["Frostor", "libra_close"]),
                battle if battle.ends_with("Battle") => [of(&[self.turns[self.turn]]), vec![format!("Edgar LB0% 9/9 9 cmd={}", self.holds[0]), if self.late > 0 || self.quick { format!("Xiao LB0% 9/9 {}", self.late) } else if self.down.is_empty() { format!("Xiao LB0% 9/9 9 cmd={}", self.holds[1]) } else { format!("Xiao LB0% {}", self.down) }, "auto".into()]].concat(),
                other => panic!("{other}"),
            }
        }
        fn screen(&self) -> String {
            format!("{}Scene 900 1600\n", self.page) + &self.labels().iter().enumerate().map(|(i, l)| format!("{i} 450 {} {l}\n", 100 * i + 100)).collect::<String>()
        }
        fn next(&mut self, label: &str) {
            self.page = match (self.page, label) {
                ("RbRanking", "rb_colosseum") => "ClsmVsCpuMyPage",
                // The rules show only once.
                ("RbRanking", "rb_start") if self.log.iter().any(|l| l == "rb_ok") => "RbSelectRival",
                ("RbRanking", "rb_start") => "RbRuleInfo",
                ("RbRuleInfo", "rb_ok") if self.orbs > 0 => "RbSelectRival",
                ("RbSelectRival", _) => "Confirm",
                ("Confirm", "yes") => "RbStart",
                ("RbStart", start) => {
                    self.orbs -= if start == "rb_start_all" { self.orbs } else { 1 };
                    "RbBattle"
                }
                ("RbResult", "") => {
                    self.late = if self.stuck { 99 } else { 5 };
                    "RbRanking"
                }
                ("ClsmVsCpuMyPage", "colo_start") if self.stuck => "ClsmVsCpuMyPage",
                ("ClsmVsCpuMyPage", "colo_start") if self.orbs > 0 => "ClsmVsCpuSelectRank",
                ("ClsmVsCpuSelectRank", "colo_rank_frame") => "ClsmVsCpuSelectRound",
                ("ClsmVsCpuSelectRound", "250 750") => "ClsmVsCpuStart",
                ("ClsmVsCpuStart", "colo_battle") => {
                    self.orbs -= 1;
                    if self.first == "ResultSummary" { "ClsmVsCpuResult" } else { "ColosseumBattle" }
                }
                ("ClsmVsCpuResult", "") if std::mem::take(&mut self.counts) => "ClsmVsCpuResult",
                ("ClsmVsCpuResult", "") => "ClsmVsCpuReward",
                ("ClsmVsCpuReward", "ok") => "ClsmVsCpuMyPage",
                ("GateMission", quest) if quest.contains("ELT") => "SupportSelect",
                ("SupportSelect", list @ ("favorite" | "enemy1st")) => {
                    self.list = usize::from(list == "enemy1st");
                    "SupportSelect"
                }
                ("SupportSelect", _) => "ReadyForMission",
                ("ReadyForMission", "departure") => {
                    (self.raids, self.late) = (self.raids - 1, 3);
                    "Loading"
                }
                ("BattleLibraDetail", "libra_close") => "RaidBattle",
                ("ResultSummary", "Next") => "GateMission",
                (page, label) => panic!("a tap on '{label}' of {page}"),
            };
        }
        fn answer(&mut self, cmd: &str) -> String {
            if cmd == "hits" {
                return "@1-9 100, 1 hit\n".into();
            }
            if cmd.starts_with("ahead;chain") {
                return String::new();
            }
            for step in cmd.split(';') {
                match step.split(' ').collect::<Vec<_>>()[..] {
                    ["t", _, y] => {
                        let y: f32 = y.parse().unwrap();
                        let label = parse_screen(&self.screen()).into_iter().find(|i| i.2 == y).map_or(String::new(), |i| i.3);
                        self.log.push(label.clone());
                        self.next(&label);
                    }
                    ["s", _, y, _, to, ..] => self.holds[usize::from(y == "300")] = if to.parse::<f32>().unwrap() > y.parse().unwrap() { "defense" } else { "attack" },
                    ["x", ..] => {
                        self.log.push(step.into());
                        self.turn += 1;
                        if self.turn == self.turns.len() {
                            self.turn = 0;
                            (self.page, self.points) = match self.page {
                                "RbBattle" => ("RbResult", self.points + if self.wins { 400 } else { 0 }),
                                "ColosseumBattle" => {
                                    self.counts = true;
                                    ("ClsmVsCpuResult", 0)
                                }
                                _ if !self.wins => ("BattleGameOver", 0),
                                _ => ("ResultSummary", 0),
                            };
                        }
                    }
                    ["to", "home"] => self.page = "Home",
                    ["to", "arena"] => (self.page, self.late) = ("RbRanking", self.late.max(2)),
                    ["talk"] => self.turn += 1,
                    ["d", "300", ..] if self.page == "Loading" => self.page = self.first,
                    ["d", "300", ..] if self.quick && self.page == "ColosseumBattle" => self.page = "ClsmVsCpuResult",
                    ["d", ..] => self.late = self.late.saturating_sub(1),
                    ["to", "quest", ..] => self.page = "GateMission",
                    ["m" | "a" | "scene", ..] => {}
                    _ if step == "Key(4)" && self.page == "BattleAbilityMenu" => self.page = "RaidBattle",
                    _ => panic!("{cmd}"),
                }
            }
            self.screen()
        }
    }

    fn pages(change: impl Fn(&mut Pages)) -> (Session, Rc<RefCell<Pages>>) {
        let mut pages = Pages { page: "Home", orbs: 3, raids: 7, down: "", holds: ["attack"; 2], counts: false, rises: true, stuck: false, quick: false, first: "RaidBattle", late: 0, points: 1000, bonus: "+30%", wins: true, turns: vec![FOES[0], FOES[1]], turn: 0, list: 0, log: Vec::new() };
        change(&mut pages);
        let (screen, pages) = (pages.screen(), Rc::new(RefCell::new(pages)));
        let of_game = pages.clone();
        ["raid", "colo", "arena-turns", RIVALS, "companion"].iter().for_each(|f| _ = std::fs::remove_file(cached(f)));
        SAID.take();
        (game(&screen, move |cmd| of_game.borrow_mut().answer(cmd)).0, pages)
    }

    const TURNS: [&str; 7] = ["foe>700", "most=2797", "1=atk@0", "2=atk@9", "/", "1=atk@3", "2=atk@4"];

    #[test]
    fn the_arena_takes_single_orbs_until_the_bonus_is_full() {
        let (mut s, pages) = pages(|_| ());
        let words = |n: &'static str| [&[n][..], &TURNS].concat();
        s.arena(&words("2")).unwrap();
        let said = SAID.take();
        assert_eq!(said[0], "opponents: Faralia x2.00, Joao du janeiro x1.50, Fidoria x1.00; best: Faralia");
        assert_eq!(said[1], "won against Faralia in 2 turns with 1 orbs, bonus 30%: 1000 to 1400 points, 2 orbs left");
        assert!(said[2].starts_with("opponents: Faralia x2.00 (won 1 of 1, 2 turns)"));
        assert_eq!(pages.borrow().log.iter().filter(|l| l.starts_with("x ")).take(2).collect::<Vec<_>>(), ["x 450 200 0 450 300 9", "x 450 200 3 450 300 4"], "each turn by the plan that fits");
        pages.borrow_mut().bonus = "+100%";
        pages.borrow_mut().orbs = 7;
        pages.borrow_mut().log.clear();
        s.arena(&[]).unwrap();
        assert_eq!(pages.borrow().log.iter().filter(|l| l.starts_with("x ")).collect::<Vec<_>>(), ["x 450 200 0 450 300 9", "x 450 200 3 450 300 4"], "with the turns of the last time");
        assert!(SAID.take().last().unwrap().ends_with("with 7 orbs, bonus 100%: 1800 to 2200 points, 0 orbs left"));
        assert_eq!(s.arena(&[]).unwrap_err(), "there are no orbs for the arena");
        assert!(!pages.borrow().log.iter().any(|l| l.contains("Lapis")));
    }

    #[test]
    fn a_lost_fight_ends_the_arena_and_a_plan_only_looks() {
        let (mut s, pages) = pages(|p| p.wins = false);
        assert!(s.arena(&["1=atk@0", "2=atk@0"]).unwrap_err().contains("a fight is lost"));
        assert_eq!((pages.borrow().orbs, known_rivals()["Faralia"]), (2, [1, 0, 2]));
        SAID.take();
        s.arena(&["plan"]).unwrap();
        assert!(SAID.take()[0].ends_with("Fidoria x1.00; best: Joao du janeiro"), "who won before is worth less");
        assert_eq!(pages.borrow().orbs, 2);
    }

    #[test]
    fn the_colosseum_ends_with_the_orbs() {
        let (mut s, pages) = pages(|p| p.orbs = 2);
        assert_eq!(s.colo(&["3", "1=atk@0", "2=atk@0"]).unwrap_err(), "2 fights: there are no more orbs");
        assert_eq!(pages.borrow().page, "ClsmVsCpuMyPage");
        assert_eq!(SAID.take(), ["colosseum 1 of 3: colo_roundpoint_big + 250 colo_pt_big", "reward: Tent", "colosseum 2 of 3: colo_roundpoint_big + 250 colo_pt_big", "reward: Tent"], "each fight once");
        pages.borrow_mut().orbs = 1;
        pages.borrow_mut().log.clear();
        s.colo(&["1", "max=2900"]).unwrap();
        assert_eq!(pages.borrow().log.iter().filter(|l| l.starts_with("x ")).collect::<Vec<_>>(), ["x 450 200 0 450 300 0"; 2], "with the turn of the last time");
        let (mut some, pages) = self::pages(|_| ());
        some.colo(&["1", "1=atk@0", "2=atk@0"]).unwrap();
        assert_eq!((pages.borrow().orbs, pages.borrow().page), (2, "ClsmVsCpuMyPage"), "no more than were asked for");
        SAID.take();
        some.colo(&["1", "play"]).unwrap();
        assert!(SAID.take()[0].starts_with("colosseum 1 of 1") && pages.borrow().log.iter().filter(|l| l.starts_with("x ")).count() == 4, "by itself");
        assert_eq!(self::pages(|p| p.turns = vec!["Frostor 900/3200 +target"]).0.colo(&["1", "play"]).unwrap_err(), "an enemy with 3200 HP: the fight is yours");
        self::pages(|_| ()).0.colo(&["1", "turn=9", "1=atk"]).unwrap(); // without a plan that fits all attack
        self::pages(|p| p.quick = true).0.colo(&["1", "play"]).unwrap();
        assert!(SAID.take()[0].starts_with("colosseum 1 of 1"), "over before the first command");
        let (mut at_once, pages) = self::pages(|p| (p.first, p.orbs) = ("ResultSummary", 10));
        at_once.colo(&["9", "play"]).unwrap();
        at_once.raid(&["1", "ELT", "play"]).unwrap();
        assert!(SAID.take()[18].starts_with("raid 1 of 1: 0 turns"), "over before the first look");
        assert_eq!((pages.borrow().orbs, pages.borrow().raids), (1, 6));
        assert!(self::pages(|p| p.stuck = true).0.colo(&["1", "play"]).unwrap_err().contains("ends here"));
        for number in ["0", "100", "all"] {
            assert!(s.colo(&[number]).unwrap_err().contains("how many") && s.raid(&[number, "ELT", "play"]).unwrap_err().contains("how many"));
        }
        let (mut s, _) = self::pages(|_| ());
        assert_eq!(s.colo(&["1", "max=2000", "1=atk@0"]).unwrap_err(), "an enemy with 2800 HP: the fight is yours");
    }

    #[test]
    fn raids_go_by_the_plan_with_the_companion_that_was_named() {
        let (mut s, pages) = pages(|_| ());
        s.raid(&["2", "Frosty", "ELT", "party", "3", "with=miyuki", "atk=400", "1=atk@0", "2=atk@0"]).unwrap();
        let said = SAID.take();
        assert!(said[0].starts_with("raid 1 of 2: 2 turns, ") && said[0].ends_with(": Your rank rose to 25 ."), "{said:?}");
        assert_eq!(said[1..], ["the rank rose, so the orbs of the arena are full again: those first, then go on", "Individual Points 12,000"]);
        assert!(pages.borrow().log.iter().any(|l| l.starts_with("Hieros")), "not the strongest one of all, nor the weak one of the first list");
        assert_eq!(kept_words("raid", &[]), ["A Frosty Offensive ELT", "party", "3", "with=miyuki", "atk=400", "1=atk@0", "2=atk@0"]);
        pages.borrow_mut().log.clear();
        s.raid(&["1"]).unwrap();
        assert!(SAID.take().len() == 2 && pages.borrow().log.iter().any(|l| l.starts_with("Hieros")), "with the words of the last time");
        for (with, best) in [(&["with=miyuki"][..], "Hilda"), (&["with=miyuki", "with=fi'rion"], "Tiger")] {
            let (mut s, all) = self::pages(|_| ());
            s.raid(&[&["1", "ELT"], with, &["play"]].concat()).unwrap();
            assert!(all.borrow().log.iter().any(|l| l.starts_with(best)), "the strongest one of the first list that has any: {best}");
        }
        assert!(s.raid(&["1", "ELT", "atk=900", "play"]).unwrap_err().contains("no such companion"));
        s.raid(&["1"]).unwrap();
        pages.borrow_mut().raids = 0;
        assert_eq!(s.raid(&["2"]).unwrap_err(), "0 fights: there are no more orbs for the raid", "what did not begin is not kept");
        assert!(s.raid(&["1", "ELT", "1=Auto", "Crossbow"]).unwrap_err().contains("needs quotes"));
        assert!(s.raid(&["ELT"]).unwrap_err().contains("how many"));
    }

    #[test]
    fn a_lost_fight_takes_one_orb_and_the_first_one_of_a_week_has_no_points_before() {
        let (mut s, all) = pages(|p| (p.wins, p.bonus, p.orbs) = (false, "+100%", 5));
        assert!(s.arena(&TURNS).unwrap_err().contains("a fight is lost"));
        assert!(SAID.take().last().unwrap().ends_with("with 1 orbs, bonus 100%: 1000 to 1000 points, 4 orbs left"));
        assert!(all.borrow().log.contains(&"rb_start_all".to_string()));
        assert!(pages(|p| p.stuck = true).0.arena(&TURNS).unwrap_err().contains("did not show your points"));
        SAID.take();
        assert!(pages(|p| (p.late, p.points) = (30, 20_000)).0.arena(&TURNS).unwrap_err().contains("did not show your points"), "late before the fight");
        SAID.take();
        let (mut s, _) = pages(|p| p.points = 0);
        s.arena(&[&["1"][..], &TURNS].concat()).unwrap();
        assert!(SAID.take().last().unwrap().ends_with(": 0 to 400 points, 2 orbs left"));
    }

    #[test]
    fn raids_follow_each_other_while_there_are_orbs() {
        let (mut s, all) = pages(|p| (p.rises, p.raids) = (false, 2));
        assert_eq!(s.raid(&["3", "Frosty", "1=atk@0", "2=atk@0"]).unwrap_err(), "2 fights: there are no more orbs for the raid", "the same quest, though the other one still lacks stars");
        assert_eq!(SAID.take().iter().map(|l| l.split(" s: ").last().unwrap().to_string()).collect::<Vec<_>>(), ["Life Orb", "Life Orb", "Individual Points 12,000"]);
        assert_eq!(all.borrow().raids, 0);
        all.borrow_mut().raids = 1;
        s.raid(&["1"]).unwrap(); // the next call too
        assert!(s.raid(&["1", "ELT", "party", "3"]).unwrap_err().contains("what does each unit do"));
    }

    #[test]
    fn a_battle_is_taken_up_when_all_can_act_whatever_lies_over_it() {
        for (first, turns) in [("RaidBattle", vec![FOES[2]]), ("RaidBattle", vec!["»You!", FOES[2]]), ("BattleLibraDetail", vec![FOES[2]]), ("BattleAbilityMenu", vec![FOES[2]])] {
            let (mut s, all) = pages(|p| (p.first, p.turns) = (first, turns.clone()));
            s.raid(&["1", "ELT", "1=atk@3", "2=atk@4"]).unwrap();
            assert_eq!(all.borrow().log.iter().filter(|l| l.starts_with("x ")).collect::<Vec<_>>(), ["x 450 200 3 450 300 4"], "{first} {turns:?}");
        }
    }

    #[test]
    fn after_a_lost_raid_nothing_is_tapped() {
        let (mut s, all) = pages(|p| p.wins = false);
        assert!(s.raid(&["2", "ELT", "1=atk@0", "2=atk@0"]).unwrap_err().starts_with("the battle is lost"));
        assert!(all.borrow().log.last().unwrap().starts_with("x "));
    }

    #[test]
    fn the_orbs_of_home_are_read() {
        let home = |label: &str| mon::orbs_on(&format!("HomeScene 900 1600\n0 120 1310 ~x/10 arena\n1 120 1310 {label}\n"), "arena");
        assert_eq!(["remaining 57:42 0/10 arena", "~7/10 arena", "10/10 arena", "7/10 vortex"].map(home), [Some(0), Some(7), Some(10), None]);
    }

    #[test]
    fn a_fight_goes_by_itself_too() {
        let (mut s, _) = pages(|_| ());
        s.raid(&["1", "Frosty", "ELT", "play"]).unwrap();
        assert!(SAID.take()[0].starts_with("raid 1 of 1: 2 turns, "));
    }

    #[test]
    fn who_has_no_command_defends_and_who_cannot_act_stops_a_raid() {
        let taps = |p: &Rc<RefCell<Pages>>| p.borrow().log.iter().filter(|l| l.starts_with("x ")).cloned().collect::<Vec<_>>();
        let (mut s, all) = pages(|p| p.turns = vec![FOES[2]]);
        s.raid(&["1", "ELT", "1=atk@3"]).unwrap();
        assert_eq!((taps(&all), all.borrow().holds), (vec!["x 450 200 3 450 300 0".to_string()], ["attack", "defense"]));
        const TURN: [&str; 4] = ["1", "ELT", "1=atk@3", "2=atk@4"];
        let raid = |down: &'static str, words: &[&str]| {
            let (mut s, all) = pages(|p| p.down = down);
            (s.raid(words).unwrap_err(), taps(&all).len())
        };
        assert_eq!(raid("0/9 9", &TURN), ("somebody is down: the fight is yours".into(), 0));
        assert_eq!(raid("9/9 sleep 2t 9", &TURN), ("turn: 2 Xiao cannot act now".into(), 0));
        assert_eq!(raid("", &["1", "ELT", "turn=2", "1=atk"]), ("no plan for this turn".into(), 0));
        // The arena goes on.
        let arena = |down: &'static str, words: &[&str]| {
            let (mut s, all) = pages(|p| (p.down, p.turns) = (down, vec![FOES[2]]));
            s.arena(&[&["1"], words].concat()).unwrap();
            taps(&all).concat()
        };
        assert_eq!(arena("9/9 sleep 2t 9", &TURN[2..]), "x 450 200 3");
        assert_eq!(arena("9/9 sleep 2t 9", &["turn=2", "1=atk"]), "x 450 200 0", "all who can");
        assert_eq!(arena("", &["turn=2", "1=atk"]), "x 450 200 0 450 300 8", "all attack");
        assert_eq!(arena("1/9 9 cmd=attack", &["play"]).matches("450").count(), 2, "by itself, also when `play` would stop");
        assert_eq!(arena("9/9 9", &TURN[2..]), "x 450 200 3", "who is in the air is not waited for");
    }

    #[test]
    fn a_plan_is_chosen_by_what_stands_there() {
        let all = plans(&["foe>700", "1=atk", "/", "most=2800", "turn=2", "1=def"]).unwrap();
        let fits = |foes: &[(u32, u32)], turn| all.iter().position(|p| p.when.iter().all(|w| w.holds(foes, turn)));
        assert_eq!([fits(&[(900, 900)], 1), fits(&[(700, 2796)], 2), fits(&[(700, 2796)], 1), fits(&[(0, 2800)], 2)], [Some(0), Some(1), None, None]);
        for wrong in ["turn>1", "most>2800", "foe=700", "foe", "0=atk", "7=atk", "1="] {
            assert!(plans(&["1=atk", wrong]).is_err(), "{wrong}");
        }
        for wrong in [["1=atk@0", "2=atk"], ["1=atk", "1=def"], ["1=finish Saw", "2=finish Bow"]] {
            assert!(plans(&wrong).is_err(), "before an orb is spent: {wrong:?}");
        }
        assert_eq!((plans(&["play"]), plans(&["1=atk", "/"]).unwrap_err().as_str()), (Ok(Vec::new()), "a turn without a command"));
    }
}
