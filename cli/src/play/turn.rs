//! `turn`: one turn of a battle as it was planned by hand. Every command is set and checked before the first unit acts,
//! and a unit that is not named does not act: the game may still hold its command of an earlier turn.

use super::salvo::{companion_strength, kind, spoken, twice};
use super::*;

/// How long the attacks of the enemies may take until the next turn.
const ENEMIES: Duration = Duration::from_secs(40);

#[derive(Clone, Debug, PartialEq)]
enum What {
    Attack,
    Guard,
    /// The start of its row in the menu, "lb", or "esper"; of two casts both: "thundara+drain".
    Skill(String),
    Item(String),
    /// What it holds already, set by hand.
    Held,
}

/// What one unit does: "3=finish Rockbreaker@22", "2=Cura>4". Places count from 1, in the order of the screen.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Part { place: usize, what: What, frame: Option<u32>, ally: Option<usize>, finish: bool }

/// Whether a word of the command line belongs to `turn`.
pub fn is_part(word: &str) -> bool {
    word.split_once('=').is_some_and(|(place, _)| place.parse::<usize>().is_ok())
}

/// The parts of a turn, checked as far as that goes without a team.
pub(super) fn read(words: &[&str]) -> Result<Vec<Part>, String> {
    let all: Vec<Part> = words.iter().map(|w| part(w)).collect::<Result<_, _>>()?;
    if let Some(p) = all.iter().enumerate().find(|(n, p)| all[..*n].iter().any(|b| b.place == p.place)) {
        return Err(format!("turn: place {} stands there twice", p.1.place));
    }
    let free = |p: &Part| p.frame.is_none() && p.what != What::Guard;
    if all.iter().any(|p| p.frame.is_some()) && all.iter().any(free) {
        return Err("turn: give a @FRAME to every unit that does not defend, or to none".into());
    }
    if all.iter().filter(|p| p.finish).count() > 1 {
        return Err("turn: only one attack can land on the top of the chain (finish)".into());
    }
    Ok(all)
}

fn part(word: &str) -> Result<Part, String> {
    let wrong = || format!("turn: PLACE=SKILL[@FRAME][>ALLY] expected, not '{word}'");
    let place = |p: &str| p.trim().parse().ok().filter(|p| (1..=6).contains(p)).ok_or_else(wrong);
    let (at, rest) = word.split_once('=').ok_or_else(wrong)?;
    let (rest, ally) = match rest.rsplit_once('>') {
        Some((rest, ally)) => (rest, Some(place(ally)?)),
        None => (rest, None),
    };
    let (rest, frame) = match rest.rsplit_once('@') {
        Some((rest, frame)) => (rest, Some(frame.trim().parse().ok().filter(|f| *f <= 1800).ok_or_else(wrong)?)),
        None => (rest, None),
    };
    let rest = plain(rest.trim());
    let (finish, name) = rest.strip_prefix("finish ").map_or((false, rest.as_str()), |name| (true, name.trim()));
    let what = match name {
        "" => return Err(wrong()),
        "atk" | "attack" => What::Attack,
        "def" | "defend" | "guard" => What::Guard,
        "?" => What::Held,
        name => name.strip_prefix("item ").map_or_else(|| What::Skill(name.into()), |item| What::Item(item.trim().into())),
    };
    if ally.is_some() && [What::Attack, What::Guard, What::Held].contains(&what) {
        return Err(format!("turn: '{word}': an attack, a defence, or what a unit holds has no target behind '>': tap the enemy first"));
    }
    Ok(Part { place: place(at)?, what, frame, ally, finish })
}

/// The whole turn, checked as far as that goes without a tap.
fn parts(words: &[&str], team: &[Fighter]) -> Result<Vec<Part>, String> {
    let all = read(words)?;
    if all.is_empty() {
        return Err("turn: what does each unit do? For example turn 1=Chainsaw 2=atk '3=Cura>1' 4=def".into());
    }
    for p in &all {
        let there = |place: usize| team.get(place - 1).ok_or(format!("turn: there is no unit at place {place}"));
        if !there(p.place)?.ready {
            return Err(format!("turn: {} cannot act now", called(team, p.place)));
        }
        p.ally.map_or(Ok(()), |a| there(a).map(|_| ()))?;
    }
    Ok(all)
}

/// "3 Edgar".
fn called(team: &[Fighter], place: usize) -> String {
    format!("{place} {}", team[place - 1].name.rsplit_once(' ').map_or("", |n| n.0))
}

/// What a unit does, as it was asked for.
fn said(what: &What) -> String {
    match what {
        What::Attack => "atk".into(),
        What::Guard => "def".into(),
        What::Skill(name) => name.clone(),
        What::Item(name) => format!("item {name}"),
        What::Held => "?".into(),
    }
}

/// The damage to this enemy in the reply of `hits`: "@76-95 1064, 2 hit frames ..", with its name before it when there are
/// several. What begins after this frame is a counter, or poison in the turn of the enemy.
fn dealt(hits: &str, enemy: &str, until: u32) -> f32 {
    let one = |l: &str| {
        let (name, rest) = l.split_once('@')?;
        let begins: u32 = rest.split('-').next()?.parse().ok()?;
        ((name.is_empty() || plain(name.trim()) == enemy) && begins <= until).then_some(())?;
        rest.split_once(' ')?.1.split(',').next()?.parse::<f32>().ok()
    };
    hits.lines().filter_map(one).sum()
}

/// Whether the row of a skill or an item begins with these whole words.
fn begins(row: &str, name: &str) -> bool {
    row.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
}

/// The names of two casts: "thundara+drain". Not "barrage +2", nor the end of the row of a limit burst, nor three.
fn two(name: &str) -> Option<(&str, &str)> {
    let (a, b) = name.split_once('+').map(|(a, b)| (a.trim(), b.trim()))?;
    (!a.is_empty() && b.starts_with(|c: char| c.is_alphabetic()) && !b.contains('+') && !b.eq_ignore_ascii_case("lb")).then_some((a, b))
}

/// The skill of a unit that is meant by the start of its row, or both of two casts.
fn meant(name: &str, menu: &[Skill]) -> Result<Skill, String> {
    if let Some((a, b)) = two(name).filter(|_| !menu.iter().any(|s| begins(&s.text, name))) {
        let (a, b) = (meant(a, menu)?, meant(b, menu)?);
        let row = menu.iter().any(|row| row.allows(&a, &b));
        return if row { Ok(Skill::both(&a, &b)) } else { Err("it has no skill like Dual Black Magic that lets it use both in one turn".into()) };
    }
    let fit: Vec<&Skill> = menu.iter().filter(|s| match name {
        "lb" => s.lb,
        "esper" => s.esper,
        _ => begins(&s.text, name),
    }).collect();
    let short = |rows: &[&Skill]| rows.iter().map(|s| s.text.chars().take(40).collect::<String>()).collect::<Vec<_>>().join(" | ");
    match fit[..] {
        [] => Err(format!("it is not in the menu: {}", short(&menu.iter().collect::<Vec<_>>()))),
        [one] => Ok(one.clone()),
        _ => Err(format!("several rows begin so, write more of the one that you mean: {}", short(&fit))),
    }
}

/// The skill of a part without a target, when the menu of its unit is known.
fn known(q: &Quest, p: &Part, team: &[Fighter]) -> Option<Skill> {
    let What::Skill(name) = &p.what else { return None };
    meant(name, q.menus.get(&team[p.place - 1].name)?).ok().filter(|_| p.ally.is_none())
}

/// Whether the battle is over: its results are open, or something else that is no page of a battle. A menu is one, and what
/// Libra tells. The page of the results can say "Battle" too.
pub(super) fn over(screen: &str) -> bool {
    !screen.split(' ').next().is_some_and(|scene| scene.contains("Battle")) || results(screen)
}

/// Whether the command that a unit holds begins so.
fn does(screen: &str, f: &Fighter, what: &str) -> bool {
    command(&parse_screen(screen), f.at).is_some_and(|c| c.starts_with(what))
}

/// The command that a unit holds: "attack", "defense", "ability" ..
fn command(items: &Items, at: (f32, f32)) -> Option<&str> {
    items.iter().find(|i| (i.1, i.2) == at)?.3.rsplit_once(" cmd=").map(|c| c.1)
}

/// Whom a skill of this part is for, when the game asks. `pair`: it is one of two, and only one for an ally goes to that of the part.
fn target(p: &Part, team: &[Fighter], foe: Option<(f32, f32)>, text: &str, pair: bool) -> Option<(f32, f32)> {
    let ally = p.ally.filter(|_| !pair || held::for_one(text, "ally")).map(|a| team[a - 1].at);
    // A burst for all allies can ask too: then any of them will do.
    let all = Some(team[p.place - 1].at).filter(|_| text.contains("all allies") && !["enem", "one ally"].iter().any(|w| text.contains(w)));
    ally.or(all).or(foe.filter(|_| text.contains("enem")))
}

impl Session {
    /// Do this turn, tell what it did, and wait until the next one.
    pub fn planned_turn(&mut self, words: &[&str]) {
        self.do_turn(&mut Quest::new("", Vec::new()), words).unwrap_or_else(|e| die(&e));
    }

    /// `q`: with the menus that are known. After an error nobody has acted.
    pub(super) fn do_turn(&mut self, q: &mut Quest, words: &[&str]) -> Result<(), String> {
        let begun = Instant::now();
        self.refresh();
        self.back_to_field();
        // The clock of a duel goes on while this sets the commands.
        let duel = duel(&self.screen).map(String::from);
        if let Some(why) = duel.as_deref().and_then(|d| too_many(d, words.len())) {
            return Err(format!("turn: {why}"));
        }
        let items = parse_screen(&self.screen);
        let team = fighters(&items);
        if !self.screen.split(' ').next().is_some_and(|scene| scene.contains("Battle")) || team.is_empty() || self.screen.contains('»') {
            return Err("turn: no battle waits for commands".into());
        }
        let mut parts = parts(words, &team)?;
        for p in parts.iter_mut().filter(|p| p.what == What::Held) {
            let held = command(&items, team[p.place - 1].at).unwrap_or("");
            match held {
                "" => return Err(format!("turn: {} holds no command that could stay", called(&team, p.place))),
                _ if held.starts_with("attack") => p.what = What::Attack,
                _ if held.starts_with("def") => p.what = What::Guard,
                _ => {}
            }
        }
        let foes = enemies(&items);
        let alone = foes.len() == 1;
        let foe = foes.iter().find(|e| e.target).map(|e| e.at);
        // An attack without a target goes to the only one.
        let enemy = foes.into_iter().find(|e| alone || e.target);
        let known: Vec<(usize, Skill)> = parts.iter().filter_map(|p| Some((p.place - 1, known(q, p, &team)?))).collect();
        let held = self.reload(q, &team, &known, &parts.iter().filter(|p| p.what != What::Held).map(|p| p.place - 1).collect::<Vec<_>>());
        // Who needs no menu gets the command at once with the others; `order` looks whether all have it.
        for p in &parts {
            let f = &team[p.place - 1];
            match p.what {
                What::Attack if !does(&self.screen, f, "attack") => self.attack(f.at),
                What::Guard if !does(&self.screen, f, "def") => self.guard(f),
                _ => {}
            }
        }
        self.flush();
        let mut skills = Vec::new();
        for p in &parts {
            if let Some((_, skill)) = known.iter().find(|(i, _)| *i == p.place - 1 && held.contains(i)) {
                skills.push(Some(skill.clone()));
                continue;
            }
            match self.order(q, p, &team, foe) {
                Ok(skill) => skills.push(skill),
                Err(why) => {
                    self.back_to_field();
                    return Err(format!("turn: {}: {why}. Nobody has acted", called(&team, p.place)));
                }
            }
        }
        let (frames, asked, last) = self.frames_of(&parts, &skills, &team)?;
        let expected = enemy.as_ref().and_then(|e| self.expected(e, alone, &parts, &skills, &asked, &team));
        if let (Some((expected, whole, _)), Some(e)) = (expected, &enemy) {
            println!("expected {} of {} HP{}", sim::thousands(expected), sim::thousands(e.hp as f32), if whole { "" } else { ", roughly: not everything about this turn is known" });
        }
        let taps: String = parts.iter().zip(frames).map(|(p, f)| format!(" {} {} {f}", team[p.place - 1].at.0, team[p.place - 1].at.1)).collect();
        if duel.is_some() {
            println!("set up in {:.1} s", begun.elapsed().as_secs_f32());
        }
        self.push(Step::Agent(format!("x{taps}")));
        self.flush();
        self.close_libra();
        let hits = self.dev.agent("hits");
        print!("{hits}");
        // Without the others the turn is not over. That of the rival of a duel can take a minute, in which the player may want to look.
        if duel.is_none() && team.iter().enumerate().all(|(i, f)| !f.ready || parts.iter().any(|p| p.place == i + 1)) {
            self.next_turn();
        }
        // What it had left hides how much more a blow would have taken. The next wave can have one of the same name and HP.
        let left = enemy.and_then(|e| Some((enemies(&parse_screen(&self.screen)).into_iter().find(|now| now.name == e.name && now.most == e.most)?.hp, e)));
        if let (Some((expected, whole, sure)), Some((hp, e))) = (expected, left) {
            let twice = twice(&hits, last);
            let took = dealt(&hits, &e.name, last + if twice { 90 } else { 15 });
            println!("took {} of {} expected{}", sim::thousands(took), sim::thousands(expected), if twice { ": there were later hits than expected, like those of a second weapon" } else { "" });
            // Several bosses do not go past 49% or 9% of their HP in one blow.
            let stopped = took < expected && [9, 49].contains(&(u64::from(hp) * 100 / u64::from(e.most)));
            if whole && !stopped && took > 0.0 && took < e.hp as f32 && !hits.contains(" frames late") && !twice && (sure || dealt(&hits, &e.name, u32::MAX) == took) {
                sim::calibrate(kind(&e.name), took, expected, sim::calibration(kind(&e.name)).0);
            }
        }
        Ok(())
    }

    /// Close a menu, or the choice of a target.
    pub(super) fn back_to_field(&mut self) {
        for _ in 0..3 {
            if !asks_whom(&self.screen) && !unit_menu(&self.screen) {
                return;
            }
            self.push(Step::Key(4));
            self.flush();
        }
    }

    /// Give a unit its command, an attack and a guard excepted, and see that it has it; gives the skill that was chosen.
    fn order(&mut self, q: &mut Quest, p: &Part, team: &[Fighter], foe: Option<(f32, f32)>) -> Result<Option<Skill>, String> {
        let f = &team[p.place - 1];
        let at = f.at;
        let now = |s: &Session| command(&parse_screen(&s.screen), at).unwrap_or("none").to_string();
        let pair = |s: &Option<Skill>| s.as_ref().is_some_and(|s| s.casts().len() > 1);
        let (skill, text) = match &p.what {
            What::Attack | What::Guard => {
                let want = if p.what == What::Attack { "attack" } else { "def" };
                let held = now(self);
                return if held.starts_with(want) { Ok(None) } else { Err(format!("it holds the command '{held}'")) };
            }
            What::Held => return Ok(None),
            What::Skill(name) => {
                let skill = self.choose_named(q, p, team, foe, name)?;
                // What the game asks now is about the last one.
                let text = skill.casts().pop().map_or(String::new(), |last| last.text);
                (Some(skill), text)
            }
            What::Item(name) => {
                let rows = self.item_rows(f, |item| begins(item, name));
                let row = match &rows[..] {
                    [] => return Err("the party has none in its item set".into()),
                    [one] => one,
                    // Where the game does not tell what an item does, its row is no more than its name.
                    all => all.iter().find(|r| plain(r).rsplit_once(" x ").is_some_and(|r| r.0 == name)).ok_or_else(|| {
                        let rows: Vec<&str> = all.iter().filter_map(|r| r.rsplit_once(" x ")).map(|r| r.0).collect();
                        format!("several items begin so, write more of the one that you mean: {}", rows.join(" | "))
                    })?,
                };
                let at = self.show_row(row).ok_or("its row does not come into view")?;
                self.tap(at);
                (None, plain(row))
            }
        };
        self.leave_menu();
        self.close_libra(); // it shows the enemy as soon as it is chosen
        match (asks_whom(&self.screen), p.ally) {
            (true, _) => {
                let to = target(p, team, foe, &text, pair(&skill))
                    .ok_or(if text.contains("enem") { "tap the enemy first: t NAME turn .." } else { "for whom? Write >PLACE behind it" })?;
                self.tap(to);
                self.leave_menu();
                if asks_whom(&self.screen) {
                    return Err("it cannot be used on that one".into());
                }
            }
            // The first of two casts can have been for that ally.
            (false, Some(_)) if !pair(&skill) => return Err("it asks for no target".into()),
            (false, _) => {}
        }
        match now(self).as_str() {
            "none" | "attack" => Err("it did not take the command".into()),
            held if held.starts_with("def") => Err("it did not take the command".into()),
            _ => Ok(skill),
        }
    }

    /// Tap the skill that begins so in the menu of a unit. The menus are those that `play` keeps.
    fn choose_named(&mut self, q: &mut Quest, p: &Part, team: &[Fighter], foe: Option<(f32, f32)>, name: &str) -> Result<Skill, String> {
        let f = &team[p.place - 1];
        // A kept menu may be older than a new skill, or than the loss of one.
        for again in [false, true] {
            let known = q.menus.contains_key(&f.name);
            self.read_menus(q, std::slice::from_ref(f));
            let menu = q.menus.get(&f.name).ok_or("its menu does not open")?;
            let skill = match meant(name, menu) {
                Ok(skill) => skill,
                Err(_) if known && !again => {
                    q.menus.remove(&f.name);
                    continue;
                }
                Err(why) => return Err(why),
            };
            let casts = skill.casts();
            if casts.len() > 1 && p.ally.is_some() && !casts.iter().any(|c| held::for_one(&c.text, "ally")) {
                return Err("neither of them is for an ally".into());
            }
            let first = target(p, team, foe, &casts[0].text, casts.len() > 1);
            match self.choose(q, f, &skill, first) {
                Ok(()) => return Ok(skill),
                Err(why) if again || q.menus.contains_key(&f.name) => return Err(why.into()),
                Err(_) => {}
            }
        }
        unreachable!("the second round returns")
    }

    /// What this turn takes from its target, and whether that is all of it: no esper, item or unknown skill, no break or boost, and
    /// the very version of the enemy; and whether it is known when all hits come. `alone`: there is no other enemy. None when a frame was given by hand, or when the ATK of a unit is not known
    /// (`sim::note_unit`), or the DEF of the enemy.
    fn expected(&self, enemy: &Enemy, alone: bool, parts: &[Part], skills: &[Option<Skill>], asked: &[(usize, String)], team: &[Fighter]) -> Option<(f32, bool, bool)> {
        if asked.is_empty() || parts.iter().any(|p| p.frame.is_some()) {
            return None;
        }
        let helper = helper_now(team);
        let stats = |n: usize| {
            let known = match parts[n].place - 1 {
                place if helper == Some(place) => companion_strength(),
                place => sim::strength(&team[place].name, team[place].mp, team.iter().filter(|f| f.name == team[place].name).count() > 1),
            };
            // Who heals or helps needs none.
            known.or_else(|| skills[n].as_ref().is_some_and(|s| !hits(s)).then_some(([1, 0, 0], false)))
        };
        let stats: Vec<([u32; 3], bool)> = asked.iter().map(|a| stats(a.0)).collect::<Option<_>>()?;
        let actions: Vec<String> = asked.iter().zip(&stats).map(|((n, what), s)| sim::part(parts[*n].finish, s.0, what.trim_start_matches("finish "))).collect();
        let monster = self.monster(kind(&enemy.name), Some(enemy.most.into())).filter(|m| plain(&m.name) == kind(&enemy.name))?;
        let (lines, sum) = self.summed(&monster, sim::calibration(kind(&enemy.name)).0, &actions).ok()?;
        let changes = |s: &Skill| ["reduce", "lower", "boost", "raise", "increase"].iter().any(|w| s.text.contains(w)) || !alone && s.text.contains("random");
        let counts = |((line, (n, _)), (_, sure)): ((&String, &(usize, String)), &([u32; 3], bool))| {
            let strikes = line.split(' ').nth(1) != Some("-");
            (!strikes || *sure && !line.contains(" ? ")) && !skills[*n].as_ref().is_some_and(changes)
        };
        let all = parts.iter().filter(|p| p.what != What::Guard).count() == asked.len();
        let whole = all && monster.hp == u64::from(enemy.most) && lines.iter().zip(asked).zip(&stats).all(counts);
        (sum > 0.0).then_some((sum, whole, !lines.iter().any(|l| l.contains(" ~"))))
    }

    /// When each of them is tapped: as it was said, else as the attacks chain best. Also how the solver was asked for whom, and when the
    /// last hit comes.
    fn frames_of(&self, parts: &[Part], skills: &[Option<Skill>], team: &[Fighter]) -> Result<(Vec<u32>, Vec<(usize, String)>, u32), String> {
        let companion = std::fs::read_to_string(cached("companion")).unwrap_or_default();
        let names = units(&team.iter().collect::<Vec<_>>(), &companion);
        let (mut all, mut asked) = (vec![0; parts.len()], Vec::new());
        for (n, (p, skill)) in parts.iter().zip(skills).enumerate() {
            let name = match (&p.what, skill) {
                (What::Attack, _) => spoken(None, &names[p.place - 1]),
                (_, Some(skill)) => spoken(Some(skill), ""),
                _ => String::new(),
            };
            match p.frame {
                Some(f) => all[n] = f,
                None if !name.is_empty() => asked.push((n, format!("{}{name}", if p.finish { "finish " } else { "" }))),
                None => {}
            }
        }
        let mut names: Vec<String> = parts.iter().map(|p| said(&p.what)).collect();
        let (mut told, mut last) = (String::new(), 0);
        if !asked.is_empty() {
            let reply = self.dev.agent(&format!("ahead;taps {}", asked.iter().map(|a| a.1.as_str()).collect::<Vec<_>>().join(" / ")));
            let known = reply.split_once('\n').and_then(|(_, taps)| tap_frames(taps)).filter(|t| t.0.len() == asked.len());
            let (frames, chain) = known.ok_or_else(|| format!("turn: no frames, give each unit its @FRAME: {}. Nobody has acted", reply.trim()))?;
            asked.iter().zip(frames).for_each(|((n, _), f)| all[*n] = f);
            asked.iter().zip(reply.lines().next().unwrap_or("").split(" / ")).for_each(|((n, _), name)| names[*n] = name.into());
            told = format!(" | {chain}");
            last = reply.rsplit_once(" last @").and_then(|l| l.1.trim().parse().ok()).unwrap_or(0);
        }
        // What cannot land on the top would come first.
        if let Some((p, _)) = parts.iter().zip(&names).find(|(p, name)| p.finish && p.frame.is_none() && (["-", "?"].contains(&name.as_str()) || asked.iter().all(|a| parts[a.0].place != p.place))) {
            return Err(format!("turn: {}: no attack whose hits are known, so it cannot finish the chain: give each unit its @FRAME. Nobody has acted", called(team, p.place)));
        }
        println!("{}{told}", parts.iter().zip(all.iter().zip(&names)).map(|(p, (f, name))| format!("{}@{f} {name}", p.place)).collect::<Vec<_>>().join(" | "));
        Ok((all, asked, last))
    }

    /// Wait until the units have commands again, or the battle is over or tells something.
    fn next_turn(&mut self) {
        let (since, mut before) = (Instant::now(), String::new());
        while since.elapsed() < ENEMIES {
            let team = fighters(&parse_screen(&self.screen));
            // One that is in the air gets no command: then nothing changes any more.
            let due = team.iter().any(|f| f.ready) && (whole(&team) || self.screen == before);
            if due || over(&self.screen) || self.screen.contains('»') {
                return;
            }
            before = self.screen.clone();
            self.wait();
        }
    }
}

/// Why so many units cannot act now in a duel, by the line of the agent about it.
fn too_many(duel: &str, units: usize) -> Option<String> {
    if duel.starts_with("the rival's") {
        return Some(format!("{duel}: w turn waits for yours"));
    }
    let played: usize = duel.split_once("only 3 units play, ")?.1.split(' ').next()?.parse().ok()?;
    (played + units > 3).then(|| format!("{duel}: name {} at most", 3_usize.saturating_sub(played)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEAM: [&str; 4] = ["Edgar LB9% 670/670 30 cmd=attack", "Edgar LB100% 670/670 30 cmd=ability", "Rosa LB9% 800/800 40 cmd=attack", "Cecil LB9% 0/900 9"];
    const MENU: &str = "BattleAbilityMenuScene 900 1600\n0 450 200 mp 60\n1 450 400 Fire Fire damage to one enemy mp 3 black 1\n2 450 500 Fire Breath Fire damage to all enemies mp 9\n3 450 600 Royal Shock Damage all enemies +LB\n4 450 700 Cura Restore HP for one ally mp 7 white 3\n5 450 800 ~Raise Revive one ally mp 90 white 4 (MP low)\n6 450 900 Hellfire Deal fire damage to all Ifrit enemies\n7 450 1000 Thunder Lightning damage to one enemy mp 3 black 1\n8 450 1100 Curaja Restore HP for all allies mp 20 white 6\n9 450 1140 Rally Damage to one enemy and boost ATK for all allies mp 8\n10 450 1180 Share Restore HP for one ally and MP for all allies mp 9\n11 450 1220 Barrage Attack four enemies chosen at random mp 16\n12 90 1500 list_return\n";
    const ITEMS: &str = "BattleItemMenuScene 900 1600\n0 450 200 mp 60\n1 450 450 Potion x 6\n2 450 520 Phoenix Down Revive one ally from being KO'd x 5\n3 450 590 Phoenix Pinion Revive one ally x 1\n4 450 660 Elixir Water x 1\n7 450 730 Bomb Fragment Fire damage to one enemy x 3\n5 450 1000 Elixir x 2\n6 90 1500 list_return\n";

    fn battle(units: &[String]) -> String {
        let rows: String = units.iter().enumerate().map(|(n, u)| format!("{} {} 1200 {u}\n", n + 1, 100 * (n + 1))).collect();
        format!("RbBattleScene 900 1600\n0 450 300 Golem {} +target\n{rows}9 700 1540 auto\n", HP.get())
    }

    const ONCE: &str = "@30-40 500, 3 hit frames, most 200 @30\n";
    // What the last blow did, for `hits`.
    thread_local!(static HITS: std::cell::Cell<&'static str> = const { std::cell::Cell::new(ONCE) });

    // "~" when the frames of an attack are not measured.
    thread_local!(static SURE: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") });

    // The HP of the enemy.
    thread_local!(static HP: std::cell::Cell<&'static str> = const { std::cell::Cell::new("900/900") });

    /// A battle; `slow`: so many looks go by until the units have commands again.
    fn game(slow: usize) -> (Session, crate::fake::Asked) {
        let mut units: Vec<String> = TEAM.iter().map(|u| u.to_string()).collect();
        let first = battle(&units);
        let state = std::cell::RefCell::new((first.clone(), 0, slow, std::mem::take(&mut units)));
        crate::fake::game(&first, move |cmd| {
            let cmd = cmd.strip_prefix("m;").unwrap_or(cmd);
            let (screen, open, slow, units) = &mut *state.borrow_mut();
            let mut set = |n: usize, cmd: &str| units[n] = format!("{} cmd={cmd}", units[n].split(" cmd=").next().unwrap());
            match cmd.split(&[' ', ';']).collect::<Vec<_>>()[..] {
                ["ahead", "taps", ..] => {
                    let names = cmd.split(" / ").map(|n| if n.contains("cura") { "-" } else { "1 abi A" }).collect::<Vec<_>>();
                    return format!("{}\nx{}: 9 hits\ndeals 1 last @40\n", names.join(" / "), " @5".repeat(names.len()));
                }
                ["lookup:", "sim", ..] => return (0..cmd.split(" / ").count() - 1).map(|n| if cmd.split(" / ").nth(n + 1).unwrap().contains("cura") { format!("{}@0 - cura 0\n", n + 1) } else { format!("{}@0 {}7 abi A 500\n", n + 1, SURE.get()) }).collect(),
                ["hits"] => return HITS.get().into(),
                ["s", x, "1200", tx, ty, ..] => {
                    *open = x.parse::<usize>().unwrap() / 100 - 1;
                    match (tx.parse::<i32>().unwrap() - x.parse::<i32>().unwrap(), ty) {
                        (0, "1050") => set(*open, "attack"),
                        (0, _) => set(*open, "defense"),
                        (250, _) => *screen = MENU.into(),
                        _ => *screen = ITEMS.into(),
                    }
                }
                ["t", "400", "1200", ..] if screen.starts_with("BattleM") => {} // who is down cannot be cured
                ["t", "450", "700" | "450" | "520" | "730" | "1000" | "1100" | "1140" | "1180", ..] => *screen = "BattleMagicTargetSelectScene 900 1600\n0 300 1200 LB5%\n".into(),
                ["t", "450", ..] | ["t", _, "1200", ..] => {
                    set(*open, "magic");
                    *screen = String::new();
                }
                ["Key(4)", ..] => *screen = String::new(),
                ["x", ..] => (0..3).for_each(|n| units[n] = units[n].split(" cmd=").next().unwrap().into()),
                ["d", ..] if *slow > 0 => {
                    *slow -= 1;
                    if *slow == 0 {
                        (0..3).for_each(|n| units[n] = format!("{} cmd=attack", units[n]));
                    }
                }
                _ => {}
            }
            if screen.starts_with("BattleA") || screen.starts_with("BattleI") || screen.starts_with("BattleM") { screen.clone() } else { battle(units) }
        })
    }

    fn known() -> Quest {
        let menu = skills(&parse_screen(MENU));
        Quest { menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Rosa 800".into(), menu)]), ..Quest::new("", Vec::new()) }
    }

    /// What the game is asked for by this turn.
    fn asked(words: &[&str], slow: usize) -> Vec<String> {
        let (mut s, asked) = game(slow);
        s.do_turn(&mut known(), words).unwrap();
        let asked = asked.borrow();
        asked.iter().filter(|a| !["a", "held"].contains(&a.as_str())).map(|a| if a.starts_with("ahead") { a.clone() } else { a.split(';').find(|c| *c != "m").unwrap().into() }).collect()
    }

    #[test]
    fn without_frames_nobody_acts() {
        for reply in ["!agent error: timeout\n", "a / b\nx @0: 1 hits\n", ""] {
            let units = battle(&TEAM.map(String::from));
            let (mut s, asked) = crate::fake::game(&units.clone(), move |cmd| if cmd.starts_with("ahead;taps") { reply.into() } else { units.clone() });
            assert!(s.do_turn(&mut known(), &["1=atk", "3=atk"]).unwrap_err().starts_with("turn: no frames") && asked.borrow().len() == 1, "{reply}");
        }
    }

    #[test]
    fn a_duel_lets_only_those_act_whose_turn_it_is() {
        let turn = |line: &str, words: &[&str]| {
            let units = battle(&TEAM.map(String::from)) + line;
            let (mut s, asked) = crate::fake::game(&units.clone(), move |cmd| if cmd.starts_with("ahead;taps") { "!no frames\n".into() } else { units.clone() });
            let error = s.do_turn(&mut known(), words).unwrap_err();
            let asked = asked.borrow().len();
            (error, asked)
        };
        assert_eq!(turn("duel: the rival's turn, 51 s left\n", &["1=atk"]), ("turn: the rival's turn, 51 s left: w turn waits for yours".into(), 0));
        let first = "duel: your turn, 47 s left, the first one: only 3 units play, 2 did\n";
        assert_eq!(turn(first, &["1=atk", "3=atk"]), ("turn: your turn, 47 s left, the first one: only 3 units play, 2 did: name 1 at most".into(), 0));
        for (line, words) in [(first, &["1=atk"][..]), ("duel: your turn, 47 s left\n", &["1=atk", "3=atk"])] {
            assert!(turn(line, words).0.starts_with("turn: no frames"), "it goes on: {line}");
        }
    }

    #[test]
    fn the_turn_of_the_rival_is_not_waited_for() {
        // So many looks come after the blow.
        let looks = |line: &'static str| {
            let screen = move |command: &str| battle(&["Edgar LB9% 670/670 30", "Rosa LB9% 800/800 40"].map(|u| format!("{u}{command}"))) + line;
            let (mut s, asked) = crate::fake::game(&screen(" cmd=attack"), move |cmd| match cmd {
                "hits" => ONCE.into(),
                blow if blow.contains("x ") => screen(""),
                _ => screen(" cmd=attack"),
            });
            s.do_turn(&mut known(), &["1=atk@0", "2=atk@0"]).unwrap();
            let asked = asked.borrow();
            asked.iter().rev().take_while(|a| *a != "hits").count()
        };
        assert_eq!(looks("duel: your turn, 47 s left\n"), 0);
        assert!(looks("") > 0);
    }

    #[test]
    fn a_battle_that_is_over_or_tells_something_is_not_waited_for() {
        let talk = battle(&["Edgar LB9% 670/670 30".into()]) + "10 450 900 »You!\n";
        for screen in ["ResultSummaryScene 900 1600\n0 450 90 Results\n", "RbResultScene 900 1600\n0 450 90 WIN\n", "EncountBattleScene 900 1600\n0 450 90 battle_result\n", "ClsmVsCpuResultScene 900 1600\n0 450 90 Battle Results\n", "MapScene 900 1600\n0 450 90 exit\n", &talk] {
            let (mut s, asked) = crate::fake::game(screen, |_| panic!("it does not wait"));
            s.next_turn();
            assert!(asked.borrow().is_empty());
            assert_eq!(over(screen), !screen.contains('»'));
        }
    }

    #[test]
    fn what_lies_over_a_battle_does_not_end_it() {
        assert!(["BattleLibraDetailScene 900 1600\n", "BattleAbilityMenuScene 900 1600\n", "BattleMagicTargetSelectScene 900 1600\n"].iter().all(|s| !over(s)));
    }

    #[test]
    fn a_unit_in_the_air_is_not_waited_for() {
        let units = |cmd: &str| battle(&[format!("Edgar LB9% 670/670 30{cmd}"), "Kain LB9% 900/900 9".into()]);
        let (first, next) = (units(""), units(" cmd=attack"));
        let (mut s, asked) = crate::fake::game(&first, move |_| next.clone());
        s.next_turn();
        assert_eq!(asked.borrow().len(), 2, "a second look that shows the same");
    }

    #[test]
    fn a_turn_tells_what_it_takes_and_learns_from_what_it_took() {
        let turn = |words: &[&str], units: &str| {
            let _ = std::fs::remove_file(cached("calibration"));
            std::fs::write(cached("units"), units).unwrap();
            std::fs::write(cached("monsters"), "#golem\n7 monster Golem\nL9 hp900 mp1 atk1 def30 mag1 spr20\n").unwrap();
            let (mut s, asked) = game(0);
            s.do_turn(&mut known(), words).unwrap();
            let sim = asked.borrow().iter().find(|a| a.starts_with("lookup: sim")).cloned();
            (sim, std::fs::read_to_string(cached("calibration")).unwrap_or_default())
        };
        let (sim, noted) = turn(&["1=finish fire breath", "2=atk"], "Edgar 670 40: 60 212 71\n");
        assert_eq!(sim.as_deref(), Some("lookup: sim def=30 spr=20 res= cal=1.2 / finish level=60 atk=212 mag=71 row fire breath fire damage to all enemies mp 9 / level=60 atk=212 mag=71 unit Edgar"));
        assert_eq!(noted, "golem 0.600\n", "500 instead of 1,000");
        // With an esper beside them, or a break, the sum has not everything.
        let all = "Edgar 670 40: 60 212 71\nRosa 800 90: 60 9 9\n";
        for words in [["1=fire breath", "3=esper"], ["1=fire breath", "3=rally"]] {
            let (sim, noted) = turn(&words, all);
            assert!(sim.is_some() && noted.is_empty(), "{words:?}");
        }
        assert_eq!(turn(&["1=fire breath", "3=cura>1"], all).1, "golem 1.200\n", "a heal takes nothing");
        // Some attacks do not have the word damage in their row; the page of this unit was never open.
        assert_eq!(turn(&["1=fire breath", "3=barrage"], "Edgar 670 40: 60 212 71\n").1, "");
        // A late tap has broken the chain; a second strike is not in the sum.
        for told in ["the tap for @5 came 9 frames late\n@30-40 500, 3 hit frames, most 200 @30\n", "@30-40 500, 3 hit frames, most 200 @30\n@70-90 400, 3 hit frames, most 200 @70\n"] {
            HITS.set(told);
            assert_eq!(turn(&["1=fire breath"], all).1, "", "{told}");
        }
        HITS.set(ONCE);
        // Nobody has to know the strength of a healer.
        assert_eq!(turn(&["1=fire breath", "3=cura>1"], "Edgar 670 40: 60 212 71\n").1, "golem 1.200\n");
        // Hits that come late may be of a burst whose frames nobody measured.
        HITS.set("@30-40 500, 3 hit frames, most 200 @30\n@200-220 400, 3 hit frames, most 200 @200\n");
        SURE.set("");
        assert_eq!(turn(&["1=fire breath"], all).1, "golem 1.200\n");
        SURE.set("~");
        assert_eq!(turn(&["1=fire breath"], all).1, "");
        HITS.set(ONCE);
        assert_eq!(turn(&["1=fire breath"], all).1, "golem 1.200\n");
        SURE.set("");
        // A boss that stops at 49% has not shown what the blow would have taken.
        std::fs::write(cached("monsters"), "#golem\n7 monster Golem\nL9 hp2000 def30 spr20\nL9 hp10000 def30 spr20\n").unwrap();
        let learns = |hp: &'static str| {
            let _ = std::fs::remove_file(cached("calibration"));
            HP.set(hp);
            game(0).0.do_turn(&mut known(), &["1=fire breath", "2=atk"]).unwrap();
            HP.set("900/900");
            cached("calibration").exists()
        };
        assert_eq!(["980/2000", "999/2000", "950/10000", "1000/2000", "5100/10000", "1000/2001"].map(learns), [false, false, false, true, true, false], "nor has one of a version that the tables lack");
        // It fell, and the next wave has another one like it.
        let _ = std::fs::remove_file(cached("calibration"));
        let mut s = game(0).0;
        s.keep(&s.screen.replace("900/900", "400/900"));
        s.do_turn(&mut known(), &["1=fire breath"]).unwrap();
        assert!(!cached("calibration").exists());
        // The companion is known from the list.
        std::fs::write(cached("companion"), "Rosa\nMiyuki").unwrap();
        std::fs::write(cached("strength"), "534 210 60").unwrap();
        let (sim, noted) = turn(&["1=fire breath", "3=atk"], "Edgar 670 40: 60 212 71\n");
        assert!(sim.as_ref().unwrap().ends_with("level=60 atk=534 mag=210 unit Miyuki") && noted == "golem 0.600\n", "{sim:?} {noted}");
        std::fs::write(cached("strength"), "534 210").unwrap();
        assert_eq!(turn(&["1=fire breath", "3=atk"], "Edgar 670 40: 60 212 71\n").1, "", "its level is a guess");
        std::fs::remove_file(cached("companion")).unwrap();
        // Rosa's page was never open; and frames by hand are another chain.
        assert_eq!(turn(&["1=fire breath", "3=atk"], "Edgar 670 40: 60 212 71\n"), (None, String::new()));
        assert_eq!(turn(&["1=fire breath@0", "2=atk@9"], "Edgar 670 40: 60 212 71\n"), (None, String::new()));
        assert_eq!(dealt("golem a @1-9 100, 2 hit frames\nGolem B @1-9 70, 2 hit frames\nGolem B @50-60 5, 1 hit frames\nGolem B @300-300 90000, 1 hit frames\n", "golem b", 60), 75.0, "poison comes later");
    }

    #[test]
    fn every_command_is_set_before_the_units_act_together() {
        let all = asked(&["1=finish fire breath", "2=atk", "3=Cura>1"], 2);
        assert_eq!(all, [
            "s 200 1200 200 1050 200", "s 100 1200 350 1200 200", "t 450 500", "s 300 1200 550 1200 200", "t 450 700", "t 100 1200",
            "ahead;taps finish row fire breath fire damage to all enemies mp 9 / unit Edgar / row cura restore hp for one ally mp 7 white 3",
            "x 100 1200 5 200 1200 5 300 1200 5", "hits", "d 300 5000", "d 300 5000",
        ]);
    }

    #[test]
    fn a_skill_for_all_allies_needs_no_target() {
        assert_eq!(asked(&["2=rally@0"], 0)[2], "t 450 300", "the enemy that is marked");
        let mut s = game(0).0;
        let team = fighters(&parse_screen(&s.screen));
        assert!(s.order(&mut known(), &part("2=share").unwrap(), &team, Some((450.0, 300.0))).unwrap_err().starts_with("for whom?"));
        assert_eq!(asked(&["2=curaja@0"], 0), ["s 200 1200 450 1200 200", "t 450 1100", "t 200 1200", "x 200 1200 0", "hits"]);
    }

    #[test]
    fn only_an_attack_finishes_the_chain() {
        for word in ["3=finish cura>1", "3=finish esper", "3=finish def"] {
            let (mut s, asked) = game(0);
            let error = s.do_turn(&mut known(), &["1=fire breath", word]).unwrap_err();
            assert!(error.starts_with("turn: 3 Rosa: no attack") && asked.borrow().iter().all(|a| !a.contains("x ")), "{error}");
        }
        assert_eq!(asked(&["1=fire breath@0", "3=finish cura@9>1"], 0).pop().unwrap(), "hits", "as it was said");
    }

    #[test]
    fn an_evocation_is_no_part_of_the_chain() {
        let all = asked(&["1=esper", "3=fire breath"], 0);
        assert_eq!(all[1], "t 450 900");
        assert_eq!(all[4..6], ["ahead;taps row fire breath fire damage to all enemies mp 9", "x 100 1200 0 300 1200 5"]);
    }

    #[test]
    fn frames_that_were_said_count_and_who_is_not_named_does_not_act() {
        assert_eq!(asked(&["2=LB@22", "1=def"], 0), ["s 100 1200 100 1350 200", "s 200 1200 450 1200 200", "t 450 600", "x 200 1200 22 100 1200 0", "hits"], "the turn is not over");
        assert_eq!(asked(&["3=Item Potion@7>2"], 0), ["s 300 1200 50 1200 200", "t 450 450", "t 200 1200", "x 300 1200 7", "hits"]);
        assert_eq!(asked(&["3=item Phoenix Down@7>2"], 0)[1], "t 450 520", "the row tells what it does, too");
        assert_eq!(asked(&["3=item elixir@7>2"], 0)[1], "t 450 1000", "the one that is just the name");
        assert_eq!(asked(&["3=item bomb fragment@7"], 0)[1..3], ["t 450 730", "t 450 300"], "at the enemy that is marked");
        let several = game(0).0.do_turn(&mut known(), &["3=item phoenix>2"]).unwrap_err();
        assert!(several.contains("write more of the one that you mean: Phoenix Down Revive one ally from being KO'd | Phoenix Pinion Revive one ally."), "{several}");
    }

    #[test]
    fn a_command_that_cannot_be_set_is_told() {
        let of = |word: &str| {
            let (mut s, asked) = game(0);
            let whole = s.do_turn(&mut known(), &["2=lb", word]).unwrap_err();
            assert!(whole.starts_with("turn: 1 Edgar: ") && whole.ends_with("Nobody has acted"), "{whole}");
            assert!(asked.borrow().iter().all(|a| !a.contains("x ")) && s.screen.starts_with("RbBattle"), "nor the one that has its command");
            let team = fighters(&parse_screen(&s.screen));
            let r = s.order(&mut known(), &part(word).unwrap(), &team, None);
            r.map_err(|e| e.chars().take(24).collect::<String>())
        };
        assert_eq!(of("1=Cura>4"), Err("it cannot be used on tha".into()));
        let thunder = |foe| {
            let mut s = game(0).0;
            let team = fighters(&parse_screen(&s.screen));
            s.order(&mut known(), &part("1=thunder").unwrap(), &team, foe).map(|_| ())
        };
        assert_eq!([thunder(None), thunder(Some((450.0, 300.0)))], [Err("tap the enemy first: t NAME turn ..".into()), Ok(())]);
        assert_eq!([of("1=Cura"), of("1=Fire Breath>2"), of("1=raise"), of("1=item ether")], ["for whom? Write >PLACE be", "it asks for no target", "it cannot be chosen now, for", "the party has none in its"].map(|e| Err(e.chars().take(24).collect())));
        let (mut s, _) = crate::fake::game(&battle(&TEAM.map(String::from)), |_| battle(&TEAM.map(String::from)));
        let team = fighters(&parse_screen(&s.screen));
        let mut of = |word: &str| s.order(&mut Quest { menus: HashMap::new(), ..known() }, &part(word).unwrap(), &team, None).unwrap_err();
        assert_eq!([of("1=fire breath"), of("1=def"), of("2=atk")], ["its menu does not open", "it holds the command 'attack'", "it holds the command 'ability'"], "a game that takes no swipe");
    }

    #[test]
    fn a_menu_that_is_not_known_or_old_is_read() {
        let old = vec![Skill { text: "steal steal an item mp 4".into(), lb: false, esper: false, mp: 4, magic: String::new() }];
        for menus in [HashMap::new(), HashMap::from([("Edgar 670".to_string(), old)])] {
            let (mut s, _) = game(0);
            let team = fighters(&parse_screen(&s.screen));
            let mut q = Quest { menus, ..known() };
            assert_eq!(s.order(&mut q, &part("1=fire breath").unwrap(), &team, None), Ok(Some(skill("Fire Breath Fire damage to all enemies mp 9").unwrap())));
            assert_eq!(q.menus["Edgar 670"].len(), 11);
        }
    }

    #[test]
    fn a_menu_that_is_open_is_closed_first() {
        let (mut s, asked) = game(0);
        s.menu((100.0, 1200.0));
        s.do_turn(&mut known(), &["3=atk@0"]).unwrap();
        assert_eq!(asked.borrow()[1..], ["m;Key(4);d 250 6000 1500", "m;x 300 1200 0;d 250 6000 1500", "hits"]);
    }

    #[test]
    fn a_turn_is_read_and_checked_before_a_tap() {
        let of = |what, frame, ally, finish| Ok(Part { place: 3, what, frame, ally, finish });
        assert_eq!(part("3=finish Rockbreaker@22"), of(What::Skill("rockbreaker".into()), Some(22), None, true));
        assert_eq!(part("3=Item Potion@5>2"), of(What::Item("potion".into()), Some(5), Some(2), false));
        assert_eq!([part("3=ATK"), part("3=defend")], [of(What::Attack, None, None, false), of(What::Guard, None, None, false)]);
        assert!(["3=", "0=atk", "7=atk", "3=atk@x", "3=Cura>Rosa", "3=atk>2", "3=def>1"].iter().all(|w| part(w).is_err()));
        assert!(is_part("3=atk") && !is_part("s") && !is_part("a=b"));
        let team = fighters(&parse_screen(&battle(&TEAM.map(String::from))));
        let wrong = |words: &[&str]| parts(words, &team).unwrap_err();
        assert_eq!([wrong(&["5=atk"]), wrong(&["4=atk"]), wrong(&["1=Cura>5"]), wrong(&["1=atk", "1=def"])], [
            "turn: there is no unit at place 5", "turn: 4 Cecil cannot act now", "turn: there is no unit at place 5", "turn: place 1 stands there twice",
        ]);
        assert!(wrong(&["1=atk@3", "2=atk"]).contains("@FRAME") && wrong(&["1=finish a", "2=finish b"]).contains("top") && wrong(&[]).contains("For example"));
        assert!(parts(&["1=atk@3", "2=def"], &team).is_ok(), "who defends needs no frame");
    }

    #[test]
    fn a_row_is_found_by_the_start_of_it() {
        let menu = skills(&parse_screen(MENU));
        let find = |name: &str| meant(name, &menu).map(|s| s.text);
        assert_eq!(["fire breath", "fire fire", "lb"].map(|n| find(n).unwrap()), ["fire breath fire damage to all enemies mp 9", "fire fire damage to one enemy mp 3 black 1", "royal shock damage all enemies +lb"]);
        assert!(find("fire").unwrap_err().starts_with("several rows"));
        assert!(find("cur").unwrap_err().starts_with("it is not in the menu: fire fire damage"));
        assert_eq!((tap_frames("x @0 @22: 9 hits chain 8\nplanned for x1\n"), tap_frames("!bad command")), (Some((vec![0, 22], "9 hits chain 8")), None));
    }
    const DUAL: &str = "1 450 300 Thunder Lightning damage to one enemy mp 3 black 1\n2 450 400 Thundara Lightning damage to all enemies mp 9 black 2\n3 450 500 Cura Restore HP for one ally mp 7 white 3\n4 450 600 Steal Steal an item mp 4\n5 450 700 Dual Black Magic Enable black magic to be used twice in one turn mp 0\n6 450 800 Dualcast Enable magic to be used twice in one turn mp 0\n";

    /// Two units, one with skills to cast two spells. `asks`: whom a spell for one is for; `held`: what it holds, as `held` tells it,
    /// and what "reload" gives.
    fn casters(asks: bool, held: [&'static str; 2]) -> (Session, crate::fake::Asked) {
        let hp = HP.get();
        let field = move |now: &str| format!("RbBattleScene 900 1600\n0 450 300 Golem {hp} +target\n1 100 1200 Sakura LB9% 700/700 90 cmd={}\n2 200 1200 Edgar LB9% 670/670 30 cmd=attack\n8 300 1540 reload\n", if now == "0 " { "attack" } else { "magic" });
        // What it holds; whether the menu is open; the picks, of how many; who is asked for.
        let state = std::cell::RefCell::new((held[0].to_string(), false, Vec::<String>::new(), 1, false));
        crate::fake::game(&field(held[0]), move |cmd| {
            let (now, open, picks, of, whom) = &mut *state.borrow_mut();
            let name = |y: &str| DUAL.lines().find(|l| l.split(' ').nth(2) == Some(y)).map(|l| l.split(' ').nth(3).unwrap().to_string());
            match cmd.strip_prefix("m;").unwrap_or(cmd).split(&[' ', ';']).collect::<Vec<_>>()[..] {
                ["held"] => return format!("700 {now} | {} | 0 \n670 0  | 0  | 0 \n", held[1]),
                ["ahead", "taps", ..] => return format!("{}\nx{}: 9 hits\ndeals 1 last @40\n", vec!["1 abi A"; cmd.split(" / ").count()].join(" / "), " @5".repeat(cmd.split(" / ").count())),
                ["hits"] => return ONCE.into(),
                ["t", "300", "1540", ..] => *now = held[1].into(),
                ["s", "100", _, "350", ..] => (*open, *of) = (true, 1),
                ["s", "100", ..] => *now = "0 ".into(),
                ["t", "450", "700" | "800", ..] if *open => *of = 2,
                ["t", "450", y, ..] if *open && !*whom => {
                    picks.push(name(y).unwrap());
                    *whom = asks && ["300", "500"].contains(&y);
                }
                ["t", ..] if *whom => *whom = false,
                ["Key(4)", ..] => {
                    (*open, *whom) = (false, false);
                    picks.clear();
                    *now = "0 ".into();
                }
                _ => {}
            }
            if *open && !*whom && picks.len() == *of {
                (*now, *open) = (format!("2 {}", picks.join(AND)), false);
                picks.clear();
            }
            let row = |l: &str| {
                let (place, label) = l.split_at(l.match_indices(' ').nth(2).unwrap().0 + 1);
                let grey = *of > 1 && ["Steal", "Dual"].iter().any(|n| label.starts_with(n));
                let taken = if picks.first().is_some_and(|p| label.starts_with(&format!("{p} "))) { " +pick1" } else { "" };
                format!("{place}{}{label}{taken}\n", if grey { "~" } else { "" })
            };
            match (*whom, *open) {
                (true, _) => "BattleMagicTargetSelectScene 900 1600\n0 300 1200 LB5%\n".into(),
                (_, true) => format!("BattleAbilityMenuScene 900 1600\n0 450 200 mp 90\n{}9 90 1500 list_return\n", DUAL.lines().map(row).collect::<String>()),
                _ => field(now),
            }
        })
    }

    /// The taps and swipes of this turn, and how the solver was asked.
    fn cast(asks: bool, held: [&'static str; 2], words: &[&str]) -> Result<Vec<String>, String> {
        let (mut s, asked) = casters(asks, held);
        s.do_turn(&mut dual(), words)?;
        Ok(input(&asked))
    }

    fn dual() -> Quest {
        let menu = skills(&parse_screen(&format!("BattleAbilityMenuScene 900 1600\n0 450 200 mp 90\n{DUAL}")));
        Quest { menus: HashMap::from([("Sakura 700".to_string(), menu)]), ..Quest::new("", Vec::new()) }
    }

    fn input(asked: &crate::fake::Asked) -> Vec<String> {
        asked.borrow().iter().flat_map(|a| a.split(';')).filter(|c| ["t", "s", "x", "taps"].contains(&c.split(' ').next().unwrap())).map(String::from).collect()
    }

    #[test]
    fn play_casts_two_spells_too() {
        let (mut s, asked) = casters(false, ["0 ", "0 "]);
        let (mut q, team) = (dual(), fighters(&parse_screen(&s.screen)));
        let thunder = q.menus["Sakura 700"][0].clone();
        assert!(s.prepare(&mut q, &team[0], &Skill::both(&thunder, &thunder)));
        assert_eq!(input(&asked), ["s 100 1200 350 1200 200", "t 450 700", "t 450 300", "t 450 300"]);
        assert!(s.screen.contains("Sakura LB9% 700/700 90 cmd=magic"));
        // By itself it does that against a strong enemy, and there only.
        for (hp, both) in [("9000/9000", true), ("900/900", false)] {
            HP.set(hp);
            let (mut s, asked) = casters(false, ["0 ", "0 "]);
            HP.set("900/900");
            s.turn(&mut Quest { menus: [("Edgar 670".to_string(), Vec::new())].into_iter().chain(dual().menus).collect(), ..Quest::new("", Vec::new()) }, &Order::default());
            let twice = ["t 450 700", "t 450 400", "t 450 400"];
            assert_eq!(input(&asked).windows(3).any(|t| t == twice), both, "{hp}: {:?}", input(&asked));
        }
    }

    #[test]
    fn two_spells_are_cast_in_one_turn() {
        let twice = ["s 100 1200 350 1200 200", "t 450 700", "t 450 400", "t 450 400"];
        let row = "row thundara lightning damage to all enemies mp 9 black 2";
        let all = cast(false, ["0 ", "0 "], &["1=finish Thundara+Thundara", "2=atk"]).unwrap();
        assert_eq!(all, [&twice[..], &[&*format!("taps finish {row} && {row} / unit Edgar"), "x 100 1200 5 200 1200 5"]].concat());
        let other = cast(true, ["0 ", "0 "], &["1=Thunder + Thundara@3"]).unwrap();
        assert_eq!(other, ["s 100 1200 350 1200 200", "t 450 700", "t 450 300", "t 450 300", "t 450 400", "x 100 1200 3"], "the first one is for the enemy that is marked");
        let mixed = cast(true, ["0 ", "0 "], &["1=thunder+cura@3>2"]).unwrap();
        assert_eq!(mixed, ["s 100 1200 350 1200 200", "t 450 800", "t 450 300", "t 450 300", "t 450 500", "t 200 1200", "x 100 1200 3"], "white magic needs the other skill, and only that is for the ally");
        // They are held already, or come back with one tap.
        let held = "2 Thundara && Thundara";
        assert_eq!(cast(false, [held, "0 "], &["1=thundara+thundara@0"]).unwrap(), ["x 100 1200 0"]);
        assert_eq!(cast(false, ["0 ", held], &["1=thundara+thundara@0"]).unwrap(), ["t 300 1540", "x 100 1200 0"]);
        assert_eq!(cast(false, ["0 ", held], &["1=thundara+thunder@0"]).unwrap()[0], twice[0], "another pair");
        assert_eq!(cast(false, ["0 ", "2 Thundara"], &["1=thundara+thundara@0"]).unwrap()[0], twice[0], "one is not two");
        assert_eq!(cast(false, ["0 ", held], &["1=thundara@0"]).unwrap(), [twice[0], "t 450 400", "x 100 1200 0"], "nor two one");
        let wrong = |word: &str| cast(false, ["0 ", "0 "], &[word]).unwrap_err();
        assert!(wrong("1=thundara+steal").contains("no skill like Dual Black Magic") && wrong("1=thundara+blizzara").contains("it is not in the menu") && wrong("1=thundara+thundara>2").contains("neither of them is for an ally"));
    }

    #[test]
    fn half_of_two_spells_is_no_command() {
        let (mut s, _) = casters(true, ["0 ", "0 "]);
        let team = fighters(&parse_screen(&s.screen));
        let error = s.order(&mut Quest::new("", Vec::new()), &part("1=cura+thundara").unwrap(), &team, None).unwrap_err();
        assert!(error.starts_with("for whom is the first one?") && s.screen.contains("Sakura LB9% 700/700 90 cmd=attack\n"), "{error}: {}", s.screen);
    }

    #[test]
    fn what_was_set_by_hand_stays_and_is_tapped() {
        assert_eq!(cast(false, ["2 Thunder && Thunder", "2 Thundara"], &["1=?", "2=atk"]).unwrap(), ["taps unit Edgar", "x 100 1200 0 200 1200 5"]);
        assert_eq!(cast(false, ["2 Thunder", "0 "], &["1=?@7", "2=atk@0"]).unwrap(), ["x 100 1200 7 200 1200 0"]);
        assert_eq!(cast(false, ["0 ", "0 "], &["1=?", "2=atk"]).unwrap()[0], "taps unit Sakura / unit Edgar", "an attack chains");
        assert!(cast(false, ["2 Thunder", "0 "], &["1=finish ?", "2=atk"]).unwrap_err().contains("no attack whose hits are known"));
        assert!(part("1=?>2").is_err());
    }

    #[test]
    fn a_plus_stands_between_two_spells() {
        assert_eq!(["thundara+drain", "thundara + drain", "barrage +2", "king of machines damage all enemies +lb", "+lb", "cura", "fire+fire+fire"].map(two), [Some(("thundara", "drain")), Some(("thundara", "drain")), None, None, None, None, None]);
        assert!(is_part("5=Thundaga+Thundaga") && is_part("5=?"));
    }
}
