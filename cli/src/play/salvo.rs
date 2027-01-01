//! What a blow will take: the solver tells the frames and how many times ATK²/DEF comes of each skill in the chain, and what
//! earlier blows took tells how much HP one time is. So all limit bursts come together when they surely end it.

use super::*;

/// The last blow at an enemy: its name, its HP before it, how many times ATK²/DEF the own units and the companion (`helper`)
/// dealt, and whether it was of limit bursts.
pub(super) struct Aim { pub who: String, pub hp: u32, pub own: f32, pub helper: f32, pub burst: bool }

/// What the solver tells about a turn: when each unit is tapped, how many times ATK²/DEF comes of it, which of them is the
/// companion, and when the last hit comes.
pub(super) struct Solved { frames: Vec<u32>, deals: Vec<f32>, helper: Option<usize>, last: u32 }

/// Whether the reply of `hits` ("@76-95 1064, 2 hit frames, most 889 @95") has hits of a second strike: about 50 frames after
/// the last one that was expected. Later ones are counters, or poison.
pub(super) fn twice(reply: &str, last: u32) -> bool {
    let mut ends = reply.lines().filter_map(|l| l.split(' ').find_map(|w| w.strip_prefix('@')?.split_once('-')?.1.parse::<u32>().ok()));
    ends.any(|end| (last + 15..last + 90).contains(&end))
}

/// What a plan promises is taken for this part of it: hits miss a frame of the chain, and the damage varies.
const SURE: f32 = 0.8;

impl Quest {
    /// What the last blow took tells the HP for one time ATK²/DEF.
    pub(super) fn learn(&mut self, foes: &[Enemy]) {
        let Some(Aim { who, hp: before, own, helper, burst }) = self.aim.take() else { return };
        let took = foes.iter().find(|e| e.name == who).map_or(0, |e| before.saturating_sub(e.hp)) as f32;
        if took == 0.0 || own + helper == 0.0 {
            return; // it is gone, or another one of this name has come; or it was not struck
        }
        self.meet(&who);
        // What limit bursts took counts from then on.
        if self.proven && !burst {
            return;
        }
        let known = self.rate;
        let expected = self.takes((own, helper));
        match self.helper.filter(|h| *h > 0.0) {
            _ if helper == 0.0 && own > 0.0 => self.rate = took / own,
            _ if own == 0.0 && helper > 0.0 => self.helper = Some(took / helper),
            known if self.rate > 0.0 && expected > 0.0 => {
                self.rate *= took / expected;
                self.helper = known.map(|h| h * took / expected).or(self.helper);
            }
            Some(h) if self.rate == 0.0 && took > h * helper => self.rate = (took - h * helper) / own,
            _ => {}
        }
        self.proven |= burst && self.rate != known;
    }

    /// What blows take is known for one kind of enemy: another one has another DEF and SPR.
    fn meet(&mut self, enemy: &str) {
        if self.kind != kind(enemy) {
            (self.kind, self.rate, self.proven, self.helper, self.gentle) = (kind(enemy).into(), 0.0, false, None, 0);
        }
    }

    /// How many limit bursts may still come together: "use no more than 2 limit bursts". One always may, as an enemy that has to
    /// fall to one needs it.
    pub(super) fn allowed(&self) -> usize {
        let limit = |g: &String| g.strip_prefix("use no more than ").filter(|g| g.contains("limit burst"))?.split(' ').next()?.parse::<usize>().ok();
        self.goals.iter().filter_map(limit).min().map_or(usize::MAX, |most| most.saturating_sub(self.spent).max(1))
    }

    /// The HP that a blow takes. A companion about whom nothing is known counts like the others, though most are stronger.
    fn takes(&self, (own, helper): (f32, f32)) -> f32 {
        own * self.rate + helper * self.helper.filter(|h| *h > 0.0).unwrap_or(self.rate)
    }
}

/// The name of an enemy without the letter that tells it from others of its kind: "golem a".
pub(super) fn kind(enemy: &str) -> &str {
    enemy.rsplit_once(' ').filter(|n| n.1.len() == 1).map_or(enemy, |n| n.0)
}

/// The HP for one time ATK²/DEF of the companion, half of what the formula gives: own units took so little of it (2026-12-30),
/// and what is not sure must not be tried. `told`: its level, ATK and MAG; `monster`: the lines of `i monster`, of which
/// those with this HP count, if there are any.
fn helper_rate(told: [u32; 3], monster: &str, hp: u32) -> Option<f32> {
    let [level, atk, mag] = told.map(|n| n as f32);
    let all: Vec<&str> = monster.lines().filter(|l| l.starts_with('L')).collect();
    let same: Vec<&str> = all.iter().copied().filter(|l| l.contains(&format!(" hp{hp} "))).collect();
    let most = |stat: &str| if same.is_empty() { &all } else { &same }.iter().filter_map(|l| l.split(' ').find_map(|w| w.strip_prefix(stat)?.parse::<f32>().ok())).max_by(f32::total_cmp).filter(|s| *s > 0.0);
    Some((atk * atk / most("def")?).max(mag * mag / most("spr")?) * (1.0 + level / 100.0) * 0.5)
}

/// ATK, MAG and level of the companion in this row of the list, for `helper_rate`; its name stands over it, in one of the games
/// with its level.
pub(super) fn strength(rows: &Items, row: &str) -> Option<String> {
    let after = |text: &str, word: &str| text.split_once(word)?.1.split(' ').next()?.parse::<u32>().ok();
    let above = &rows.windows(2).find(|w| w[1].3 == row)?[0].3;
    let level = above.split(' ').find_map(|w| w.parse::<u32>().ok()).map_or(String::new(), |level| format!(" {level}"));
    Some(format!("{} {}{level}", after(row, " atk ")?, after(row, " mag ")?))
}

/// Level, ATK and MAG of the companion that was chosen last; and whether that is sure: FFBE ReVision does not show the level, for which
/// a careful guess has to do.
pub(super) fn companion_strength() -> Option<([u32; 3], bool)> {
    let told = std::fs::read_to_string(cached("strength")).ok()?;
    match told.split(' ').filter_map(|n| n.trim().parse().ok()).collect::<Vec<u32>>()[..] {
        [atk, mag, level] => Some(([level, atk, mag], true)),
        [atk, mag] => Some(([60, atk, mag], false)),
        _ => None,
    }
}

/// How the solver is asked about what a unit does: its skill, or its normal attack. "" for an esper: the tables have
/// abilities with the names of theirs.
pub(super) fn spoken(skill: Option<&Skill>, unit: &str) -> String {
    match skill {
        None => format!("unit {unit}"),
        Some(skill) if skill.esper => String::new(),
        Some(skill) => skill.text.split(AND).map(|cast| format!("row {}", spelled(cast))).collect::<Vec<_>>().join(AND),
    }
}

impl Session {
    /// What comes of it when these units use these skills (None: attack). When not each of them does the same for an objective, all of them are tapped before the first
    /// hit, which can end the wave; cheap skills that only fill gauges come on one frame (`same`). The limit burst of the
    /// companion, who is often far stronger than all others, lands on the top of the chain when more comes of all so. None
    /// when the solver does not know, also not what one of the skills deals.
    pub(super) fn solve(&self, q: &Quest, team: &[Fighter], acts: &[(usize, Option<&Skill>)], same: bool) -> Option<Solved> {
        let plain = self.solve_so(q, team, acts, same, false)?;
        if same || acts.len() < 2 || !plain.helper.is_some_and(|h| acts[h].1.is_some_and(|s| s.lb)) {
            return Some(plain);
        }
        // Before anything has shown what the own units take they count like the companion: else what they lose would be nothing.
        let own = if q.rate > 0.0 { q.rate } else { q.helper.filter(|h| *h > 0.0).unwrap_or(1.0) };
        let companion = q.helper.filter(|h| *h > 0.0).unwrap_or(own);
        let takes = |s: &Solved| {
            let (ours, theirs) = sums(&s.deals, s.helper);
            ours * own + theirs * companion
        };
        let top = self.solve_so(q, team, acts, same, true).filter(|top| takes(top) > takes(&plain));
        Some(top.unwrap_or(plain))
    }

    /// `top`: the companion comes as the last one.
    fn solve_so(&self, q: &Quest, team: &[Fighter], acts: &[(usize, Option<&Skill>)], same: bool, top: bool) -> Option<Solved> {
        let companion = std::fs::read_to_string(cached("companion")).unwrap_or_default();
        let (names, helper) = (units(&team.iter().collect::<Vec<_>>(), &companion), helper_at(team, &companion));
        let mut asked: Vec<String> = acts.iter().map(|(i, skill)| spoken(*skill, &names[*i])).collect();
        if asked.is_empty() || asked.contains(&String::new()) {
            return None;
        }
        if let Some(last) = acts.iter().position(|a| top && Some(a.0) == helper) {
            asked[last].insert_str(0, "finish ");
        }
        let missed = |w: &Want| {
            let count = acts.iter().filter(|a| a.1.is_some_and(|s| w.need.met(s))).count();
            w.left > 0 && count > 0 && (count < acts.len() || count.min(w.left as usize) > 1)
        };
        let when = if same { "same " } else if q.wants.iter().any(missed) { "close " } else { "" };
        let request = format!("ahead;taps {when}{}", asked.join(" / "));
        let reply = self.solved.borrow_mut().entry(request).or_insert_with_key(|request| self.dev.agent(request)).clone();
        let (frames, _) = tap_frames(reply.split_once('\n')?.1)?;
        let (deals, last) = reply.lines().find_map(|l| l.strip_prefix("deals ")?.split_once(" last @"))?;
        let deals: Vec<f32> = deals.split(' ').filter_map(|d| d.parse().ok()).collect();
        let last = last.parse().ok()?;
        let known = |(act, deals): (&(usize, Option<&Skill>), &f32)| *deals > 0.0 || act.1.is_some_and(|s| !hits(s));
        (frames.len() == acts.len() && deals.len() == acts.len() && acts.iter().zip(&deals).all(known)).then(|| Solved { frames, deals, helper: acts.iter().position(|a| Some(a.0) == helper), last })
    }

    /// Everybody who has a command acts on the frames of the solver; `rest`: who guards. `foe`: the one that is struck, to learn
    /// from. `same`: see `solve`. False when the solver does not know.
    pub(super) fn fire(&mut self, q: &mut Quest, team: &[Fighter], acts: &[(usize, Option<&Skill>)], rest: &[usize], foe: Option<&Enemy>, same: bool) -> bool {
        let Some(Solved { frames, deals, helper, last }) = self.solve(q, team, acts, same) else { return false };
        let taps = rest.iter().map(|i| (*i, 0)).chain(acts.iter().map(|a| a.0).zip(frames));
        let taps: String = taps.map(|(i, f)| format!(" {} {} {f}", team[i].at.0, team[i].at.1)).collect();
        // What some did before in this turn may still take HP.
        let foe = foe.filter(|foe| whole(team) && self.aimed(foe));
        self.push(Step::Agent(format!("x{taps}")));
        self.flush();
        let burst = acts.iter().all(|a| a.1.is_some_and(|s| s.lb));
        q.aim = foe.map(|foe| {
            // With a weapon in each hand attacks and skills strike twice, limit bursts do not: then hits come after the last
            // one. Who of them has two is not known, so it counts for all, which is the careful measure.
            let twice = !burst && twice(&self.dev.agent("hits"), last);
            let times = if twice { 2.0 } else { 1.0 };
            let (own, helper) = sums(&deals, helper);
            Aim { who: foe.name.clone(), hp: foe.hp, own: own * times, helper: helper * times, burst }
        });
        true
    }

    /// Down to how much HP the enemy has to be hurt until all limit bursts together surely end it (`Quest::reach`). None as
    /// long as no blow has shown what one takes, or when the tables do not tell what a burst deals.
    pub(super) fn reckon(&mut self, q: &mut Quest, team: &[Fighter], prey: &Enemy) {
        q.meet(&prey.name);
        let full: Vec<Fighter> = team.iter().map(|f| Fighter { ready: f.hp > 0, lb: 100, ..f.clone() }).collect();
        let shots = shots(&full, &q.menus, &q.goals);
        if q.helper.is_none() && helper_now(team).is_some_and(|h| shots.iter().any(|s| s.0 == h)) {
            let monster = look_up(&*self.dev, "i", &format!("monster {}", kind(&prey.name)));
            q.helper = Some(companion_strength().and_then(|told| helper_rate(told.0, &monster, prey.most)).unwrap_or(0.0));
        }
        let own = shots.iter().any(|s| helper_now(team) != Some(s.0));
        let known = if own { q.rate > 0.0 } else { q.helper.is_some_and(|h| h > 0.0) };
        q.reach = if known { self.takes(q, team, &self.strongest(q, team, shots, u32::MAX)) } else { None };
    }

    /// How much HP these limit bursts surely take together.
    fn takes(&self, q: &Quest, team: &[Fighter], shots: &[(usize, Skill)]) -> Option<u32> {
        let solved = self.solve(q, team, &shots.iter().map(|(i, s)| (*i, Some(s))).collect::<Vec<_>>(), false)?;
        Some((q.takes(sums(&solved.deals, solved.helper)) * SURE) as u32)
    }

    /// All of these limit bursts, or the strongest of them: no more than an objective allows, and no more than it takes for this
    /// HP when another enemy has to fall to one too (`u32::MAX`: all that may come).
    fn strongest(&self, q: &Quest, team: &[Fighter], mut shots: Vec<(usize, Skill)>, hp: u32) -> Vec<(usize, Skill)> {
        let most = q.allowed();
        let spare = hp < u32::MAX && kills(&q.wants).filter(|k| k.1 == How::Burst).count() > 1;
        if shots.len() <= most && !spare {
            return shots;
        }
        // While nothing is known the companion counts as the strongest: it stands last.
        shots.sort_by_key(|s| std::cmp::Reverse((self.takes(q, team, std::slice::from_ref(s)).unwrap_or(0), s.0)));
        shots.truncate(most);
        let enough = (1..shots.len()).find(|n| spare && self.takes(q, team, &shots[..*n]).is_some_and(|takes| takes >= hp));
        shots.truncate(enough.unwrap_or(most));
        shots
    }

    /// The limit bursts that are full now and may be used, and how much HP they surely take together. One that poisons is among
    /// them only when they end it with it and not without it: the poison would take the enemy from the others.
    pub(super) fn salvo(&self, q: &Quest, team: &[Fighter], prey: &Enemy) -> (Vec<(usize, Skill)>, u32) {
        let of = |goals: &[String]| {
            let shots = self.strongest(q, team, shots(team, &q.menus, goals), prey.hp);
            let takes = self.takes(q, team, &shots).unwrap_or(0);
            (shots, takes)
        };
        let clean = of(&without_poison(&q.goals));
        if clean.1 >= prey.hp { clean } else { Some(of(&q.goals)).filter(|all| all.1 >= prey.hp).unwrap_or(clean) }
    }
}

/// What comes of the own units, and of the companion, who stands at this place among them.
fn sums(deals: &[f32], helper: Option<usize>) -> (f32, f32) {
    let companion = helper.map_or(0.0, |h| deals[h]);
    (deals.iter().sum::<f32>() - companion, companion)
}

/// How many limit bursts can come together now against one that may live on: poison would take it from the others.
pub(super) fn together(q: &Quest, team: &[Fighter]) -> usize {
    shots(team, &q.menus, &without_poison(&q.goals)).len().min(q.allowed())
}

/// The limit bursts with which these units can bring an enemy down now.
fn shots(team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, goals: &[String]) -> Vec<(usize, Skill)> {
    (0..team.len()).filter(|i| team[*i].ready).filter_map(|i| Some((i, shot(&team[i], menus, How::Burst, goals)?))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_strike_is_seen_in_the_reply_of_hits() {
        let reply = "the tap for @4 came 9 frames late\nGolem @76-95 1064, 2 hit frames, most 889 @95\nGolem @124-131 2788, 1 hit frames, most 2788 @124\n";
        assert_eq!([95, 80, 131, 20].map(|last| twice(reply, last)), [true, true, false, true]);
        assert!(!twice(reply, 0) && !twice("no hits in battle by the last x\n", 95));
    }

    #[test]
    fn the_burst_of_a_strong_companion_lands_on_the_top_of_the_chain() {
        std::fs::write(cached("companion"), "Mams\nMiyuki").unwrap();
        let burst = |lb| Skill { text: "tools damage all enemies".into(), lb, esper: false, mp: 0, magic: String::new() };
        let units: Items = ["Edgar LB100% 900/900 9 cmd=attack", "Mams LB100% 900/900 9 cmd=attack"].iter().enumerate().map(|(i, l)| (i, 100.0 * i as f32, 9.0, l.to_string())).collect();
        let team = fighters(&units);
        // On the top the companion does 5 instead of 3, and the other one 1 instead of 4.
        let solved = |rate: f32, helper: f32, skill: Skill, same: bool| {
            let (s, asked) = crate::fake::game("", |cmd| if cmd.contains("finish ") { "a / finish b\nx @0 @40: 9 hits\ndeals 1 5 last @50\n" } else { "finish a / b\nx @30 @0: 9 hits\ndeals 4 3 last @50\n" }.into());
            let q = Quest { rate, helper: Some(helper), ..Quest::new("", Vec::new()) };
            let frames = s.solve(&q, &team, &[(0, Some(&skill)), (1, Some(&skill))], same).unwrap().frames;
            let asked = asked.borrow().len();
            (frames, asked)
        };
        assert_eq!(solved(100.0, 400.0, burst(true), false), (vec![0, 40], 2), "2,100 HP, not 1,600");
        assert_eq!(solved(100.0, 100.0, burst(true), false), (vec![30, 0], 2), "one like the others does not");
        assert_eq!(solved(0.0, 0.0, burst(true), false), (vec![30, 0], 2), "nor when nothing is known of either: 7 times, not 6");
        assert_eq!(solved(0.0, 400.0, burst(true), false), (vec![30, 0], 2), "nor before the others have shown what they take");
        assert_eq!([solved(100.0, 400.0, burst(false), false), solved(100.0, 400.0, burst(true), true)], [(vec![30, 0], 1), (vec![30, 0], 1)], "no burst, or what only fills gauges");
    }

    #[test]
    fn the_strength_of_a_companion_is_read_from_the_list_and_the_monster() {
        let row = "Mams 116 hp 2282 mp 98 atk 400 def 200 mag 90 spr 150";
        let rows = [(0, 0.0, 0.0, "Miyuki lv 80".to_string()), (1, 0.0, 0.0, row.into())].to_vec();
        assert_eq!(strength(&rows, row).as_deref(), Some("400 90 80"));
        let row = "Dude Bro 127 friendpoint +5 hp 2289 mp 157 atk 534 def 217 mag 210 spr 175";
        let rows = [(8, 0.0, 0.0, "Miyuki".to_string()), (9, 0.0, 0.0, row.into())].to_vec();
        assert_eq!(strength(&rows, row).as_deref(), Some("534 210"), "FFBE ReVision does not show the level");
        for (kept, known) in [("400 90 80", Some(([80, 400, 90], true))), ("534 210", Some(([60, 534, 210], false))), ("", None)] {
            std::fs::write(cached("strength"), kept).unwrap();
            assert_eq!(companion_strength(), known);
        }
        let monster = "307001000 monster Brachiosaur\nL65 hp230000 mp400 atk300 def25 mag245 spr25 res ice-50%\nL70 hp250000 mp400 atk300 def40 mag245 spr25\n";
        assert_eq!([1, 230_000].map(|hp| helper_rate([80, 400, 90], monster, hp).map(f32::round)), [Some(3600.0), Some(5760.0)], "the harder one of two, or the one with this HP");
        assert_eq!(helper_rate([80, 400, 90], "!no match\n", 1), None);
    }
}
