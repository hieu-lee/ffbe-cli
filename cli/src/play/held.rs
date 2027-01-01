//! What the units hold, as the game tells it by number, and its button "reload": it gives everybody the last command with
//! one tap, where the menu of each unit takes a second or two.

use super::*;

/// A command: its kind (0 attack, 1 guard, 2 magic, 3 ability, 5 esper, 6 limit burst), and the name of a spell or an ability.
type Command = (i32, String);

/// What a unit holds, and what "reload" may give it.
#[derive(Clone, Debug, PartialEq)]
struct Held { now: Command, last: Vec<Command> }

/// A line of the reply to `held`: "1996 0  | 3 Auto Crossbow | 3 Auto Crossbow", or "| 2 Thundaga && Drain" for two casts.
fn line(l: &str) -> Option<(u32, Held)> {
    let (hp, commands) = l.split_once(' ')?;
    let mut all = commands.split(" | ").map(|c| c.split_once(' ').and_then(|(kind, name)| Some((kind.parse().ok()?, plain(name.trim()))))).collect::<Option<Vec<Command>>>()?.into_iter();
    Some((hp.parse().ok()?, Held { now: all.next()?, last: all.collect() }))
}

/// Whether a skill is for one of these: "ally", not "allies" or "magically".
pub(super) fn for_one(text: &str, whom: &str) -> bool {
    text.split(|c: char| !c.is_alphabetic()).any(|w| w == whom)
}

/// Whether a command is this skill of the menu, or these two: "thundara && drain". Not when another row begins like it too ("Fire",
/// "Fire Breath"), nor when it is for one ally, as nobody knows for whom it was the last time.
fn is(command: &Command, skill: &Skill, menu: &[Skill]) -> bool {
    let (kind, name) = command;
    let (casts, names) = (skill.casts(), name.split(AND).collect::<Vec<_>>());
    if casts.len() > 1 || names.len() > 1 {
        return casts.len() == names.len() && casts.iter().zip(names).all(|(cast, name)| is(&(*kind, name.into()), cast, menu));
    }
    let begins = |s: &Skill| !s.lb && !s.esper && s.text.strip_prefix(name.as_str()).is_some_and(|rest| rest.starts_with(' '));
    let what = match kind {
        2 | 3 => begins(skill) && menu.iter().filter(|s| begins(s)).count() == 1,
        5 => skill.esper,
        6 => skill.lb,
        _ => false,
    };
    what && !for_one(&skill.text, "ally")
}

impl Session {
    /// What each of these units holds; None for one that is not told apart from another one with other commands.
    fn held(&self, team: &[Fighter]) -> Vec<Option<Held>> {
        let reply = self.dev.agent("held");
        // A line that cannot be read could be that of a unit with the same HP.
        let all: Vec<(u32, Held)> = reply.lines().map(line).collect::<Option<_>>().unwrap_or_default();
        let now = fighters(&parse_screen(&self.screen));
        let one = |f: &Fighter| {
            // Somebody may have healed it since.
            let now = now.iter().find(|n| n.at == f.at && n.ready)?;
            let mut like = all.iter().filter(|l| l.0 == now.hp && (l.1.now.0 == 0) == now.strikes).map(|l| &l.1);
            let first = like.next()?;
            like.all(|other| other == first).then(|| first.clone())
        };
        team.iter().map(one).collect()
    }

    /// Whether a skill that a unit holds hits whom it should. One for one of several enemies may aim at another one than the
    /// one that is marked by now.
    fn aims(&self, skill: &Skill) -> bool {
        !for_one(&skill.text, "enemy") || enemies(&parse_screen(&self.screen)).len() < 2
    }

    /// The units that hold the skill which is meant for them already. `held`: of each unit of the team.
    fn have(&self, q: &Quest, team: &[Fighter], skills: &[(usize, Skill)], held: &[Option<Held>]) -> Vec<usize> {
        let has = |(i, skill): &&(usize, Skill)| self.aims(skill) && held[*i].as_ref().zip(q.menus.get(&team[*i].name)).is_some_and(|(h, menu)| is(&h.now, skill, menu));
        skills.iter().filter(has).map(|s| s.0).collect()
    }

    fn holding(&self, q: &Quest, team: &[Fighter], skills: &[(usize, Skill)]) -> Vec<usize> {
        // The screen tells already who only attacks.
        let now = fighters(&parse_screen(&self.screen));
        if !skills.iter().any(|s| now.iter().any(|n| n.at == team[s.0].at && n.ready && !n.strikes)) {
            return Vec::new();
        }
        self.have(q, team, skills, &self.held(team))
    }

    /// Tap "reload" when that gives one of these units its skill, and tell who holds it now. Who gets one that is not meant for
    /// now has the ordinary attack again. The target stays: MissionBattleManager::reloadProcess takes what the unit aims at,
    /// not what it aimed at then. `others`: more units that get a command afterwards.
    pub(super) fn reload(&mut self, q: &Quest, team: &[Fighter], skills: &[(usize, Skill)], others: &[usize]) -> Vec<usize> {
        let button = parse_screen(&self.screen).iter().find(|i| i.3 == "reload").map(|i| (i.1, i.2));
        // Who holds another command than the attack, but none that is meant: also who was brought back in this turn.
        let astray = |screen: &str, meant: &[usize]| -> Vec<(f32, f32)> {
            fighters(&parse_screen(screen)).into_iter().filter(|n| n.ready && !n.strikes && !meant.iter().any(|i| team[*i].at == n.at)).map(|n| n.at).collect()
        };
        // A command that was set by hand would be lost.
        let set = !astray(&self.screen, &skills.iter().map(|s| s.0).chain(others.iter().copied()).collect::<Vec<_>>()).is_empty();
        let Some(at) = button.filter(|_| !skills.is_empty() && self.calm() && !set) else { return self.holding(q, team, skills) };
        let held = self.held(team);
        let gains = |(i, skill): &(usize, Skill)| {
            let (Some(h), Some(menu)) = (&held[*i], q.menus.get(&team[*i].name)) else { return false };
            self.aims(skill) && !is(&h.now, skill, menu) && h.last.iter().any(|c| is(c, skill, menu))
        };
        if !skills.iter().any(gains) {
            return self.have(q, team, skills, &held);
        }
        self.tap(at);
        for _ in 0..4 {
            let holding = self.holding(q, team, skills);
            let wrong = astray(&self.screen, &holding);
            if wrong.is_empty() {
                return holding;
            }
            wrong.iter().for_each(|at| self.attack(*at));
            self.flush();
        }
        die("a unit keeps the command of an earlier turn, which nobody asked for: go on by hand")
    }

    /// Give a unit the ordinary attack.
    pub(super) fn attack(&mut self, (x, y): (f32, f32)) {
        self.push(Step::Agent(format!("s {x} {y} {x} {} 200", y - 150.0)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const MENU: &str = "BattleAbilityMenuScene 900 1600\n0 450 200 mp 60\n1 450 400 Fire Fire damage to one enemy mp 3 black 1\n2 450 500 Fire Breath Fire damage to all enemies mp 9\n3 450 600 Royal Shock Damage all enemies +LB\n4 450 700 Cura Restore HP for one ally mp 7 white 3\n5 450 800 Chainsaw Damage to all enemies mp 12\n6 90 1500 list_return\n";

    /// A battle of four units who hold and held these commands, told as the game tells them: "3 Chainsaw".
    fn game(now: [&'static str; 4], last: [&'static str; 4]) -> (Session, crate::fake::Asked) {
        meets("", now, last)
    }

    /// `more`: another enemy.
    fn meets(more: &'static str, now: [&'static str; 4], last: [&'static str; 4]) -> (Session, crate::fake::Asked) {
        const UNITS: [&str; 4] = ["Edgar LB9% 670/670 30", "Edgar LB9% 670/670 30", "Rosa LB9% 800/800 40", "Xiao LB9% 850/900 40"];
        let field = move |held: &[&str; 4]| {
            let shown = |c: &str| match &c[..1] { "0" => "attack", "1" => "defense", "6" => "limit", _ => "ability" };
            let rows: String = UNITS.iter().zip(held).enumerate().filter(|(_, (_, c))| !c.is_empty()).map(|(n, (u, c))| format!("{n} {} 1200 {u} cmd={}\n", 100 * (n + 1), shown(c))).collect();
            format!("RbBattleScene 900 1600\n0 450 300 Golem 900/900 +target\n{more}{rows}8 300 1540 reload\n")
        };
        let state = RefCell::new((now, None::<usize>));
        crate::fake::game(&field(&now), move |cmd| {
            let (now, open) = &mut *state.borrow_mut();
            match cmd.strip_prefix("m;").unwrap_or(cmd).split(&[' ', ';']).collect::<Vec<_>>()[..] {
                ["held"] => return UNITS.iter().zip(&*now).zip(last).map(|((u, now), last)| format!("{} {now} | 0  | {last}\n", u.split(&[' ', '/']).nth(2).unwrap())).collect(),
                ["ahead", "taps", ..] => {
                    let names = cmd.split(" / ").count();
                    return format!("{}\nx{}: 9 hits\ndeals 1 last @40\n", vec!["1 abi A"; names].join(" / "), " @5".repeat(names));
                }
                ["hits"] => return "@30-40 500, 3 hit frames, most 200 @30\n".into(),
                ["t", "300", "1540", ..] => *now = last,
                ["t", "450", "800", ..] => now[open.take().unwrap()] = "3 Chainsaw",
                ["t", "450", "500", ..] => now[open.take().unwrap()] = "3 Fire Breath",
                // Each swipe of a request.
                ["s", ..] => cmd.split(';').filter_map(|c| c.strip_prefix("s ")).for_each(|c| {
                    let v: Vec<usize> = c.split(' ').map(|n| n.parse().unwrap()).collect();
                    let n = v[0] / 100 - 1;
                    match v[3] { 1050 => now[n] = "0 ", 1350 => now[n] = "1 ", _ => *open = Some(n) }
                }),
                _ => {}
            }
            if open.is_some() { MENU.into() } else { field(now) }
        })
    }

    fn quest() -> Quest {
        let menu = skills(&parse_screen(MENU));
        Quest { menus: ["Edgar 670", "Rosa 800", "Xiao 900"].map(|n| (n.to_string(), menu.clone())).into(), ..Quest::new("", Vec::new()) }
    }

    /// The input of a turn, without looks.
    fn input(now: [&'static str; 4], last: [&'static str; 4], words: &[&str]) -> Vec<String> {
        let (mut s, asked) = game(now, last);
        s.do_turn(&mut quest(), words).unwrap();
        let asked = asked.borrow();
        asked.iter().flat_map(|a| a.split(';')).filter(|c| ["t", "s", "x"].contains(&c.split(' ').next().unwrap())).map(String::from).collect()
    }

    const ATTACK: [&str; 4] = ["0 "; 4];
    const SAWS: [&str; 4] = ["3 Chainsaw", "3 Chainsaw", "6 ", "0 "];

    #[test]
    fn the_same_commands_as_in_the_last_wave_take_one_tap() {
        let same = ["1=chainsaw@0", "2=chainsaw@0", "3=lb@9", "4=atk@0"];
        assert_eq!(input(ATTACK, SAWS, &same), ["t 300 1540", "x 100 1200 0 200 1200 0 300 1200 9 400 1200 0"]);
        assert_eq!(input(SAWS, ATTACK, &same).len(), 1, "held already");
        let other = input(ATTACK, SAWS, &["1=fire breath@0", "2=chainsaw@0"]);
        assert_eq!(other[0], "t 300 1540");
        assert_eq!(other[1..], ["s 100 1200 100 1050 200", "s 300 1200 300 1050 200", "s 100 1200 350 1200 200", "t 450 500", "x 100 1200 0 200 1200 0"], "only what is another one goes by the menu, and Rosa keeps no burst");
        assert!(input(["0 ", "0 ", "0 ", "3 Fire Breath"], SAWS, &["2=chainsaw@0"])[0].starts_with("s 200"), "what was set by hand stays");
        assert_eq!(input(["0 ", "0 ", "3 Fire Breath", "0 "], SAWS, &["3=?@0", "2=chainsaw@0"]), ["s 200 1200 450 1200 200", "t 450 800", "x 300 1200 0 200 1200 0"], "also when it is said to stay");
        assert_eq!(input(["0 ", "1 ", "0 ", "0 "], SAWS, &["1=chainsaw@0", "2=def"])[0], "t 300 1540", "a guard from a turn that failed does not");
        assert_eq!(input(ATTACK, SAWS, &["1=atk@0", "2=chainsaw@0"])[..2], ["t 300 1540", "s 100 1200 100 1050 200"], "no skill where none is meant");
        assert_eq!(input(ATTACK, SAWS, &["1=fire breath@0"])[0], "s 100 1200 350 1200 200", "it would give nobody what is meant");
    }

    #[test]
    fn a_command_counts_only_when_it_is_surely_the_one() {
        let menu = skills(&parse_screen(MENU));
        let same = |command: &str, row: usize| is(&line(&format!("1 {command}")).unwrap().1.now, &menu[row], &menu);
        assert_eq!(["3 Chainsaw", "3 Fire Breath", "2 Fire", "6 ", "2 Cura", "0 ", "3 "].map(|c| (0..5).filter(|row| same(c, *row)).collect::<Vec<_>>()), [vec![4], vec![1], vec![], vec![2], vec![], vec![], vec![]]);
        // What counts is the HP of now.
        let (s, _) = game(["0 ", "0 ", "3 Chainsaw", "0 "], ATTACK);
        let mut team = fighters(&parse_screen(&s.screen));
        team[2].hp = 5;
        assert_eq!(s.holding(&quest(), &team, &[(2, menu[4].clone())]), [2]);
        // The two of the same HP cannot be told apart, unless they hold the same.
        let saws = [(0, menu[4].clone())];
        let (s, _) = game(["3 Chainsaw", "3 Fire Breath", "0 ", "0 "], ATTACK);
        let team = fighters(&parse_screen(&s.screen));
        assert!(s.holding(&quest(), &team, &saws).is_empty());
        let (s, _) = game(["3 Chainsaw", "3 Chainsaw", "0 ", "0 "], ATTACK);
        assert_eq!(s.holding(&quest(), &team, &saws), [0]);
    }

    #[test]
    fn a_skill_for_one_needs_the_right_one() {
        let menu = skills(&parse_screen("BattleAbilityMenuScene 900 1600\n0 450 200 mp 60\n1 450 400 Bash Damage to one enemy, and more mp 3\n2 450 500 Cheer Raise one ally's ATK mp 9\n3 450 600 Song Heal all allies magically mp 3\n"));
        let q = Quest { menus: ["Edgar 670", "Rosa 800", "Xiao 900"].map(|n| (n.to_string(), menu.clone())).into(), ..Quest::new("", Vec::new()) };
        let wanted: Vec<(usize, Skill)> = [0, 2, 3].into_iter().zip(menu).collect();
        for (more, held) in [("", vec![0, 3]), ("7 450 400 Imp 90/90\n", vec![3])] {
            let (s, _) = meets(more, ["3 Bash", "0 ", "3 Cheer", "3 Song"], ATTACK);
            let team = fighters(&parse_screen(&s.screen));
            assert_eq!(s.holding(&q, &team, &wanted), held);
        }
        // A command of several skills has no name of its own, and a reply that cannot be read tells nothing.
        for broken in ["3 ", "x Bash"] {
            let (s, _) = meets("", ["3 Bash", "0 ", broken, "3 Song"], ATTACK);
            let team = fighters(&parse_screen(&s.screen));
            assert_eq!(s.holding(&q, &team, &wanted), if broken == "3 " { vec![0, 3] } else { vec![] });
        }
    }

    #[test]
    fn who_is_not_meant_attacks_again() {
        let (mut s, asked) = game(ATTACK, SAWS);
        let (q, mut team) = (quest(), fighters(&parse_screen(&s.screen)));
        team[2].ready = false; // she was down when the turn began
        let saw = q.menus["Edgar 670"][4].clone();
        assert_eq!(s.reload(&q, &team, &[(0, saw.clone())], &[]), [0]);
        assert_eq!(fighters(&parse_screen(&s.screen)).iter().map(|f| f.strikes).collect::<Vec<_>>(), [false, true, true, true]);
        assert_eq!(asked.borrow().iter().filter(|a| a.contains("s ")).count(), 1, "no menu: {asked:?}");
        // Nobody would gain: one look is enough.
        let (mut s, asked) = game(SAWS, ATTACK);
        let team = fighters(&parse_screen(&s.screen));
        let meant = [(0, saw.clone()), (1, saw.clone()), (2, q.menus["Rosa 800"][2].clone())];
        assert_eq!((s.reload(&q, &team, &meant, &[]), asked.borrow().len()), (vec![0, 1, 2], 1));
        // So do all turns of `play`.
        let menus = |turn: &dyn Fn(&mut Session, &mut Quest, &[Fighter])| {
            let (mut s, asked) = meets("7 450 400 Imp 90000/90000\n", ATTACK, ["3 Chainsaw"; 4]);
            let team = fighters(&parse_screen(&s.screen));
            turn(&mut s, &mut quest(), &team);
            let asked = asked.borrow();
            (asked.iter().filter(|a| a.contains("t 300 1540")).count(), asked.iter().filter(|a| a.contains("50 1200 200")).count())
        };
        assert_eq!(menus(&|s, q, team| s.together(q, team, vec![(0, saw.clone())], None).truncate(0)), (1, 0));
        assert_eq!(menus(&|s, q, team| s.strike_with(q, team, &[0], vec![(0, saw.clone())]).truncate(0)), (1, 0));
        assert_eq!(menus(&|s, q, _| s.turn(q, &Order::default())), (1, 0));
    }
}
