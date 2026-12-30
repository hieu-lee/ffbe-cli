//! `play`: quests from their list to the reward, with their objectives. Everything is read from the
//! screen, so it also works where the save is on a server. It uses no lapis or continues, an item
//! only for an objective, and stops at any question that it does not know.

use super::*;
use crate::tour::Tries;
use std::collections::HashSet;
use std::time::Instant;

/// Something to do in the battle for an objective, and how many times it is still to be done.
#[derive(Clone, Debug, PartialEq)]
struct Want { need: Need, left: u32 }

#[derive(Clone, Debug, PartialEq)]
enum Need {
    LimitBurst,
    /// "" any, "black", "white", "green".
    Magic(String),
    Element(String),
    /// The name of the skill.
    Skill(String),
    /// The esper of this name; "" any.
    Evoke(String),
    /// An item from the set of the party; "" any.
    Item(String),
    /// The enemy of this name falls to a limit burst, or else to magic.
    Kill(String, bool),
}

/// What an objective asks for.
#[derive(Debug, PartialEq)]
enum Goal { Free, Do(Want), Party { least: usize, most: usize }, Member(String), Unknown }

/// Where a unit takes its commands; the last one is a fight on a map.
const BATTLES: [&str; 3] = ["WaveBattle", "RaidBattle", "EncountBattle"];

const ELEMENTS: [&str; 8] = ["fire", "ice", "lightning", "water", "wind", "earth", "light", "dark"];

/// What the tool shops sell for a battle.
const ITEMS: [&str; 13] = ["potion", "hi-potion", "x-potion", "ether", "phoenix down", "antidote", "eye drops", "echo herbs", "smelling salts", "gold needle", "unicorn horn", "remedy", "bacchus's wine"];

/// `line`: an objective in lower case, without its reward. One that no table knows begins with '?'.
fn goal(line: &str) -> Goal {
    let number = |s: &str| s.split_whitespace().find_map(|w| w.parse::<u32>().ok());
    let want = |need, left| Goal::Do(Want { need, left });
    let words: Vec<&str> = line.split_whitespace().collect();
    if line.starts_with('?') {
        return Goal::Unknown;
    }
    // "No magic", "No items (except keys)", "Use no more than 5 items": nothing of that is done here,
    // unless another objective asks for it.
    if ["complete the quest", "clear the quest", "clear all stages", "no ", "clear without an", "clear without using items", "clear without continuing", "use no more than"].iter().any(|p| line.starts_with(p)) {
        return Goal::Free;
    }
    if let Some(n) = line.strip_prefix("party of ").and_then(number).map(|n| n as usize) {
        return if line.contains(" or less") { Goal::Party { least: 0, most: n } } else { Goal::Party { least: n, most: 6 } };
    }
    // "Clear with only fire category units in party" is no name.
    if let Some((name, _)) = line.split_once(" in party").filter(|_| !line.starts_with("clear with")) {
        return Goal::Member(name.into());
    }
    if let ["deal", element, "damage", rest @ ..] = &words[..] {
        let times = if rest.contains(&"times") { number(line).unwrap_or(1) } else { 1 };
        return if ELEMENTS.contains(element) { want(Need::Element(element.to_string()), times) } else { Goal::Unknown };
    }
    if let Some(rest) = line.strip_prefix("defeat ") {
        let parts = [" with ", " using "].iter().find_map(|w| rest.split_once(w));
        let Some((who, how)) = parts else { return Goal::Unknown };
        let who = ["the ", "a ", "an "].iter().find_map(|a| who.strip_prefix(a)).unwrap_or(who).to_string();
        // "2 sculptures", "the red and blue wings": more than one.
        let several = who.starts_with(|c: char| c.is_ascii_digit()) || who.contains(" and ") || who.contains(',');
        return match how {
            _ if several => Goal::Unknown,
            "a limit burst" => want(Need::Kill(who, true), 1),
            "magic" => want(Need::Kill(who, false), 1),
            _ => Goal::Unknown,
        };
    }
    // "Evoke Siren", "Evoke an esper", but not "Evoke Siren and Ifrit", "Evoke Titan & Lakshmi" or "Evoke an esper 2 times".
    if let Some(who) = line.strip_prefix("evoke ") {
        let who = if ["an esper", "any esper"].contains(&who) { "" } else { who };
        return if who.contains(" and ") || who.contains('&') || number(who).is_some() { Goal::Unknown } else { want(Need::Evoke(who.into()), 1) };
    }
    let Some(rest) = line.strip_prefix("use ") else { return Goal::Unknown };
    if rest.contains("items") || rest.contains(" and ") {
        return Goal::Unknown;
    }
    let thing = ["a ", "an "].iter().find_map(|a| rest.strip_prefix(a)).unwrap_or(rest);
    if thing == "item" {
        return want(Need::Item(String::new()), 1);
    }
    if ITEMS.contains(&thing) {
        return want(Need::Item(thing.into()), 1);
    }
    if thing == "limit burst" || rest.contains("limit bursts") {
        return want(Need::LimitBurst, number(rest).unwrap_or(1));
    }
    // "Magic", "black magic 3 or more times", but not "Magic Break".
    let times = |next: &str| next.is_empty() || next.ends_with("times");
    if let Some((kind, _)) = rest.split_once("magic").filter(|(k, next)| ["", "black ", "white ", "green "].contains(k) && times(next)) {
        return want(Need::Magic(kind.trim().into()), number(rest).unwrap_or(1));
    }
    want(Need::Skill(rest.into()), 1)
}

/// The objectives on the page before a quest that are not met yet, with their rewards.
fn goal_lines(items: &Items) -> Vec<&str> {
    let from = items.iter().position(|i| i.3 == "Initial Completion Reward").map_or(items.len(), |i| i + 1);
    items[from..].iter().map(|i| i.3.as_str()).filter(|l| !["Achievement Reward", "Next"].contains(l) && !l.ends_with(" +clear")).collect()
}

/// The same without the rewards: `known` has the objective in each line, or nothing.
fn goals(lines: &[&str], known: &str) -> Vec<String> {
    let known = known.lines().chain(std::iter::repeat(""));
    lines.iter().zip(known).map(|(line, goal)| if goal.is_empty() { format!("? {line}") } else { goal.to_string() }).collect()
}

/// A label as it is compared: in lower case, and with the apostrophe of the keyboard, as the objectives
/// come. The game writes a curly one.
fn plain(s: &str) -> String {
    s.replace('\u{2019}', "'").to_lowercase()
}

/// Does the party on the page before a quest fit this objective? The units stand before "Companion";
/// behind it stands "None" when nobody helps. `alone`: as if nobody helped.
fn party_fits(items: &Items, line: &str, alone: bool) -> bool {
    let (own, rest) = items.split_at(items.iter().position(|i| i.3 == "Companion").unwrap_or(items.len()));
    let own: Vec<String> = own.iter().filter(|i| i.3.contains(" lv ")).map(|i| plain(&i.3)).collect();
    let helped = !alone && !rest.is_empty() && !rest.iter().any(|i| i.3 == "None");
    let counts = line.contains("companion included");
    let helper = |who: &str| rest.iter().any(|i| plain(&i.3).trim_start_matches("lv ").starts_with(who));
    match goal(line) {
        Goal::Party { least, most } => (least..=most).contains(&(own.len() + (helped && counts) as usize)),
        Goal::Member(who) => own.iter().any(|t| t.starts_with(&who)) || helped && counts && helper(&who),
        _ => true,
    }
}

/// A unit in its panel: "Rain LB88% 433/474 sleep 2t 17 cmd=attack". Its name has the most HP behind
/// it, as a companion may have the name of a unit. `strikes`: its command is the ordinary attack.
#[derive(Clone, Debug, PartialEq)]
struct Fighter { at: (f32, f32), name: String, lb: u32, hp: u32, most: u32, mp: u32, ready: bool, strikes: bool, stone: bool }

fn fighters(items: &Items) -> Vec<Fighter> {
    let one = |i: &(usize, f32, f32, String)| {
        let (name, rest) = i.3.split_once(" LB")?;
        let (lb, rest) = rest.split_once("% ")?;
        let mut w = rest.split_whitespace();
        let (hp, most) = w.next()?.split_once('/')?;
        let mp = w.filter_map(|m| m.parse().ok()).last().unwrap_or(0);
        Some(Fighter { at: (i.1, i.2), name: format!("{name} {most}"), lb: lb.parse().ok()?, hp: hp.parse().ok()?, most: most.parse().ok()?, mp, ready: i.3.contains(" cmd="), strikes: i.3.ends_with(" cmd=attack"), stone: i.3.contains(" petrify") })
    };
    items.iter().filter_map(one).collect()
}

/// Who of those who stand lacks most HP.
fn neediest(team: &[Fighter]) -> Option<&Fighter> {
    team.iter().filter(|f| f.hp > 0).min_by_key(|f| f.hp * 100 / f.most.max(1))
}

fn revives(skill: &str) -> bool {
    ["revive one ally", "revive all ko'd allies", "revive and fully restore"].iter().any(|w| skill.contains(w))
}

fn cures_stone(skill: &str) -> bool {
    skill.contains("cure ") && ["stone", "petrif"].iter().any(|w| skill.contains(w)) && ["one ally", "all allies"].iter().any(|w| skill.contains(w))
}

/// The ally for whom a skill is.
fn whom<'a>(skill: &str, team: &'a [Fighter]) -> Option<&'a Fighter> {
    team.iter().find(|f| f.stone && cures_stone(skill) || f.hp == 0 && revives(skill)).or_else(|| neediest(team))
}

/// An enemy: "Hornet A 50/130 sleep 2t +target".
#[derive(Debug, PartialEq)]
struct Enemy { at: (f32, f32), name: String, hp: u32, most: u32, target: bool }

fn enemies(items: &Items) -> Vec<Enemy> {
    let one = |i: &(usize, f32, f32, String)| {
        let hp = i.3.split(' ').find(|w| w.split_once('/').is_some_and(|(a, b)| a.parse::<u32>().is_ok() && b.parse::<u32>().is_ok())).filter(|_| !i.3.contains(" LB") && !i.3.starts_with("evoke gauge"))?;
        let (name, (hp, most)) = (plain(i.3.split_once(hp)?.0.trim_end()), hp.split_once('/')?);
        (!name.is_empty()).then_some(Enemy { at: (i.1, i.2), name, hp: hp.parse().ok()?, most: most.parse().ok()?, target: i.3.ends_with(" +target") })
    };
    items.iter().filter_map(one).collect()
}

/// An entry of a unit's menu: "Blizzard Ice damage to one enemy mp 3 black 1",
/// "Blade Flash Deal ice damage to one enemy +LB", or without a cost the esper that the unit carries:
/// "Lunatic Voice Deal water damage and put all Siren enemies to sleep".
#[derive(Clone, Debug, PartialEq)]
struct Skill { text: String, lb: bool, esper: bool, mp: u32, magic: String }

fn skills(items: &Items) -> Vec<Skill> {
    entries(items).into_iter().map(|e| e.1).collect()
}

/// The same with the label of each on the page. The kind of a long spell stands in a row of its own:
/// "Biora Dark damage and poison all enemies mp 12", "black 5".
fn entries(items: &Items) -> Vec<(&str, Skill)> {
    let from = choices(items).unwrap_or(items.len());
    let kind = |at: usize| items.get(at + 1).map(|i| i.3.as_str()).filter(|l| l.split_once(' ').is_some_and(|(k, n)| ["black", "white", "green"].contains(&k) && n.parse::<u32>().is_ok()));
    (from..items.len()).filter_map(|at| {
        let label = items[at].3.as_str();
        Some((label, skill(&kind(at).map_or(label.to_string(), |k| format!("{label} {k}")))?))
    }).collect()
}

fn skill(label: &str) -> Option<Skill> {
    let text = plain(&label.trim_start_matches('~').replace(" (LB gauge low)", "").replace(" (MP low)", "").replace(" (can't evoke)", ""));
    let (lb, cost) = (text.ends_with("+lb"), text.rsplit_once(" mp ").map_or("", |c| c.1).to_string());
    let mut cost = cost.split_whitespace();
    let mp = cost.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    let esper = !lb && !text.contains(" mp ") && ["enem", "allies", "ally"].iter().any(|w| text.contains(w));
    (lb || esper || mp > 0).then(|| Skill { lb, esper, mp, magic: cost.next().filter(|k| ["black", "white", "green"].contains(k)).unwrap_or("").into(), text })
}

/// The menus as they are kept between quests: the name of a unit after '#', then its skills. A unit
/// that has gained HP has a new name, so a new level is read anew.
fn menus_text(menus: &HashMap<String, Vec<Skill>>) -> String {
    menus.iter().filter(|m| !m.1.is_empty()).map(|(name, skills)| format!("#{name}\n{}", skills.iter().map(|s| format!("{}\n", s.text)).collect::<String>())).collect()
}

fn menus_kept(text: &str) -> HashMap<String, Vec<Skill>> {
    let one = |part: &str| {
        let (name, rows) = part.split_once('\n')?;
        Some((name.to_string(), rows.lines().filter_map(skill).collect()))
    };
    text.split('#').filter_map(one).collect()
}

/// Does this text of a skill deal damage of the element: "ice damage to all enemies", "deal ice magic
/// damage ..", "deal fire and ice damage .."? Not "boost ice damage for all allies".
fn deals(text: &str, element: &str) -> bool {
    let words: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let between = |w: &&str| ELEMENTS.contains(w) || ["and", "magic", "physical", "hybrid", "elemental"].contains(w);
    (0..words.len()).filter(|i| words[*i] == element).any(|i| {
        let damage = words[i + 1..].iter().find(|w| !between(w)) == Some(&"damage");
        let verb = words[..i].iter().rev().find(|w| ["deal", "boost", "raise", "increase", "reduce", "convert", "deploy", "field"].iter().any(|v| w.starts_with(v)));
        damage && verb.is_none_or(|v| v.starts_with("deal"))
    })
}

impl Need {
    fn met(&self, s: &Skill) -> bool {
        match self {
            Need::LimitBurst => s.lb,
            Need::Kill(..) | Need::Item(_) => false, // `finish` and `item` do that
            Need::Evoke(who) => s.esper && s.text.contains(who.as_str()),
            Need::Magic(kind) => !s.magic.is_empty() && s.magic.starts_with(kind.as_str()),
            Need::Element(e) => !s.esper && deals(&s.text, e),
            // "blizzard" of "blizzard ice damage ..", but not "fire" of "fira fire damage ..".
            Need::Skill(name) => s.text.strip_prefix(name.as_str()).is_some_and(|rest| rest.starts_with(' ')),
        }
    }
}

/// Do the objectives forbid this skill: "no limit bursts", "no magic", "no white magic"?
fn banned(goals: &[String], s: &Skill) -> bool {
    let no = |what: &str| goals.iter().any(|g| g.starts_with(&format!("no {what}")));
    // "Use no more than 1 limit bursts": none, unless one is needed.
    let bursts = |few: bool| goals.iter().any(|g| g.starts_with("use ") && g.contains("limit burst") && g.starts_with("use no more than") == few);
    let few = bursts(true) && !bursts(false);
    let heals = || ["restore", "recover", "revive", "cure "].iter().any(|w| s.text.contains(w));
    no("abilities") && !s.lb || if s.lb { few || no("limit bursts") } else { !s.magic.is_empty() && (no("magic") || no(&s.magic) || no("recovery magic") && heals()) }
}

/// Who does what in this turn for the objectives that are left: index of the fighter and of its skill.
fn plan(wants: &[Want], team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, goals: &[String]) -> Vec<(usize, usize)> {
    let mut left: Vec<Want> = wants.to_vec();
    let mut busy = Vec::new();
    loop {
        // The skill that meets most of what is left; of equal ones the cheapest.
        let options = team.iter().enumerate().filter(|(i, f)| f.ready && !busy.iter().any(|(b, _)| b == i)).flat_map(|(i, f)| {
            let own = menus.get(&f.name).map_or(&[][..], |m| m);
            own.iter().enumerate().filter(move |(_, s)| !banned(goals, s) && if s.lb { f.lb >= 100 } else { s.mp <= f.mp }).map(move |(k, s)| (i, k, s))
        });
        let worth = |s: &Skill| left.iter().filter(|w| w.left > 0 && w.need.met(s)).count();
        // Libra opens a page of its own, which takes time.
        let best = options.filter(|(.., s)| worth(s) > 0).max_by_key(|(.., s)| (worth(s), !s.text.starts_with("libra"), std::cmp::Reverse(s.mp)));
        let Some((i, k, s)) = best else { return busy };
        done(&mut left, s);
        busy.push((i, k));
    }
}

/// Enemies that plain attacks do not clear soon: some of them stand after two turns, or have much
/// more HP than the party. The menus that this opens take longer than a second turn of attacks.
fn tough(foes: &[Enemy], team: &[Fighter], turn: u32) -> bool {
    foes.iter().any(|e| sturdy(e.most, team) || turn > 2 && e.hp * 3 > e.most)
}

/// So much HP that no single action of the party takes it.
fn sturdy(hp: u32, team: &[Fighter]) -> bool {
    let party: u32 = team.iter().map(|f| f.most).sum();
    hp * team.len() as u32 >= party * 3
}

/// What the units can use now and may: index of the fighter and of its skill, and its cost.
fn options(team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, goals: &[String], want: &dyn Fn(&Skill) -> bool) -> Vec<(usize, usize, u32)> {
    let fits = |f: &Fighter, s: &Skill| f.ready && !s.esper && !banned(goals, s) && if s.lb { f.lb >= 100 } else { s.mp <= f.mp };
    let of = |(i, f): (usize, &Fighter)| menus.get(&f.name).into_iter().flatten().enumerate().filter(|(_, s)| fits(f, s) && want(s)).map(|(k, s)| (i, k, if s.lb { 1000 } else { s.mp })).collect::<Vec<_>>();
    team.iter().enumerate().flat_map(of).collect()
}

/// The skills of a plan. `prepare` forgets a menu that has changed, and two units can have the same one.
fn chosen(team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, plan: Vec<(usize, usize)>) -> Vec<(usize, Skill)> {
    plan.into_iter().map(|(i, k)| (i, menus[&team[i].name][k].clone())).collect()
}

/// Who heals, when somebody has lost much.
fn heal(team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, goals: &[String]) -> Option<(usize, usize)> {
    let hurt = team.iter().any(|f| f.hp > 0 && f.hp * 10 < f.most * 7);
    let heals = options(team, menus, goals, &|s| s.text.contains("restore hp") && (s.lb || s.text.contains("all allies")) && !s.text.contains("gradually"));
    heals.into_iter().filter(|_| hurt).max_by_key(|o| o.2).map(|o| (o.0, o.1))
}

/// Who can bring back an ally that is down or turned to stone, with what: the dead first, then the cheapest skill.
/// Not the unit `ender`.
fn mend(team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, goals: &[String], ender: Option<usize>) -> Vec<(usize, Skill)> {
    let (down, stone) = (team.iter().any(|f| f.hp == 0), team.iter().any(|f| f.stone));
    let mut able = options(team, menus, goals, &|s| down && revives(&s.text) || stone && cures_stone(&s.text));
    let skill = |o: &(usize, usize, u32)| &menus[&team[o.0].name][o.1];
    able.retain(|o| ender != Some(o.0));
    able.sort_by_key(|o| (!(down && revives(&skill(o).text)), o.2));
    chosen(team, menus, able.iter().map(|o| (o.0, o.1)).collect())
}

/// What to use in an ordinary turn beside attacks: somebody heals when somebody needs it, and `many` enemies get
/// skills on all of them that cost next to nothing.
fn light(team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, goals: &[String], many: bool) -> Vec<(usize, usize)> {
    let mut plan: Vec<(usize, usize)> = heal(team, menus, goals).into_iter().collect();
    let cheap = |(i, k): (usize, usize)| {
        let mp = menus[&team[i].name][k].mp;
        mp <= 5 || mp * 10 <= team[i].mp
    };
    let strikes = fillers(team, menus, goals).into_iter().filter(|o| many && cheap(*o) && plan.iter().all(|p| p.0 != o.0)).collect::<Vec<_>>();
    plan.extend(strikes);
    plan
}

/// What to use against tough enemies: somebody heals when somebody needs it, on each third turn one
/// lowers the attack of the enemy, and who can hits all enemies.
fn tactic(team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, foes: &[Enemy], turn: u32, goals: &[String]) -> Vec<(usize, usize)> {
    let options = |want: &dyn Fn(&Skill) -> bool| options(team, menus, goals, want);
    let mut plan: Vec<(usize, usize)> = heal(team, menus, goals).into_iter().collect();
    if turn % 3 == 1 && foes.iter().any(|e| e.most >= 5000) {
        let lower = options(&|s| s.text.contains("reduce atk"));
        plan.extend(lower.into_iter().find(|o| plan.iter().all(|p| p.0 != o.0)).map(|o| (o.0, o.1)));
    }
    let strikes = options(&|s| s.lb && !s.text.contains("restore") || s.text.contains("enemies") && (s.text.contains("damage") || s.text.contains("attack")) && (foes.len() > 1 || !s.magic.is_empty()));
    for i in 0..team.len() {
        if plan.iter().all(|p| p.0 != i) {
            plan.extend(strikes.iter().filter(|o| o.0 == i).max_by_key(|o| o.2).map(|o| (o.0, o.1)));
        }
    }
    plan
}

/// Who fills the gauge of the espers, with what: each hit on each enemy can give an orb, however weak
/// it is. Physical skills on all enemies have the most hits, and the cheap ones leave the enemies alive.
fn fillers(team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, goals: &[String]) -> Vec<(usize, usize)> {
    let strikes = options(team, menus, goals, &|s| !s.lb && s.magic.is_empty() && s.text.contains("all enemies") && ["damage", "attack"].iter().any(|w| s.text.contains(w)));
    (0..team.len()).filter_map(|i| strikes.iter().filter(|o| o.0 == i).min_by_key(|o| o.2)).map(|o| (o.0, o.1)).collect()
}

/// Does the fight have to fill the gauge of the espers first? Not for one that nobody carries, which
/// `play .. anyway` allows.
fn filling(orbs: u32, wants: &[Want], team: &[Fighter], menus: &HashMap<String, Vec<Skill>>) -> bool {
    orbs < 10 && wants.iter().any(|w| w.left > 0 && matches!(w.need, Need::Evoke(_)) && impossible(std::slice::from_ref(w), team, menus).is_none())
}

/// Whether somebody who stands can revive, and can heal: now or in the next turn, as a unit that was brought back
/// may act when the others did.
fn help(team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, goals: &[String]) -> (bool, bool) {
    let able: Vec<Fighter> = team.iter().map(|f| Fighter { ready: f.hp > 0 && !f.stone, ..f.clone() }).collect();
    (!options(&able, menus, goals, &|s| revives(&s.text)).is_empty(), heal(&able, menus, goals).is_some())
}

/// Why a fight goes badly: somebody is down or lost most of the HP, or the enemies stand after `turns` turns.
/// `revive`, `heal`: see `help`; then less HP is enough, as somebody who was revived has few.
fn hard(items: &Items, team: &[Fighter], turns: u32, (revive, heal): (bool, bool)) -> Option<String> {
    let lost = |f: &&Fighter| if f.hp == 0 { !revive } else { if revive || heal { f.hp * 6 < f.most } else { f.hp * 5 < f.most * 2 } };
    if let Some(f) = team.iter().find(lost) {
        return Some(format!("{} has only {}/{} HP", f.name.rsplit_once(' ').map_or("", |n| n.0), f.hp, f.most));
    }
    let turn: u32 = items.iter().find_map(|i| i.3.strip_prefix("turn ")?.parse().ok())?;
    let foe = enemies(items).into_iter().max_by_key(|e| e.hp).filter(|e| turn > turns && e.hp * 4 > e.most)?;
    Some(format!("turn {turn} and {} still has {}/{} HP", foe.name, foe.hp, foe.most))
}

fn hits(s: &Skill) -> bool {
    s.text.contains("damage") && s.text.contains("enem")
}

/// With what a unit can bring down an enemy by a limit burst, or else by magic.
fn shot(f: &Fighter, menus: &HashMap<String, Vec<Skill>>, burst: bool) -> Option<Skill> {
    let fit = |s: &&Skill| hits(s) && if burst { s.lb && f.lb >= 100 } else { !s.magic.is_empty() && s.mp <= f.mp };
    menus.get(&f.name)?.iter().filter(fit).max_by_key(|s| s.mp).cloned()
}

/// The unit that alone can bring the end which is asked for now (see `shot`); `end`: None = no such enemy is here.
fn only(team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, end: Option<bool>) -> Option<usize> {
    let mut able = (0..team.len()).filter(|i| team[*i].ready && end.is_some_and(|burst| shot(&team[*i], menus, burst).is_some()));
    able.next().filter(|_| able.next().is_none())
}

/// The names of the enemies that have to fall to a limit burst (true) or to magic, and did not yet.
fn kills(wants: &[Want]) -> impl Iterator<Item = (&String, bool)> {
    wants.iter().filter(|w| w.left > 0).filter_map(|w| if let Need::Kill(who, burst) = &w.need { Some((who, *burst)) } else { None })
}

/// The next of them, one that is here before one that is still to come, and that enemy.
fn hunted(wants: &[Want], foes: Vec<Enemy>) -> (Option<(String, bool)>, Option<Enemy>) {
    let here = kills(wants).find(|(who, _)| foes.iter().any(|e| e.name.contains(who.as_str())));
    let kill = here.or_else(|| kills(wants).next()).map(|(who, burst)| (who.clone(), burst));
    let prey = kill.as_ref().and_then(|(who, _)| foes.into_iter().find(|e| e.name.contains(who.as_str())));
    (kill, prey)
}

/// Are all enemies that have to fall in a special way so far from their end that a blow on everybody
/// does not take one of them?
fn far(wants: &[Want], foes: &[Enemy], team: &[Fighter]) -> bool {
    kills(wants).all(|(who, _)| foes.iter().filter(|e| e.name.contains(who.as_str())).all(|e| sturdy(e.hp, team)))
}

/// What is left and none of these units can do, once all their menus are known.
fn impossible<'a>(wants: &'a [Want], team: &[Fighter], menus: &HashMap<String, Vec<Skill>>) -> Option<&'a Want> {
    let known: Option<Vec<&Vec<Skill>>> = team.iter().map(|f| menus.get(&f.name)).collect();
    let known = known?;
    let some = |fit: &dyn Fn(&Skill) -> bool| known.iter().any(|m| m.iter().any(fit));
    let can = |need: &Need| match need {
        Need::LimitBurst | Need::Item(_) => true,
        Need::Kill(_, true) => some(&|s| s.lb && hits(s)),
        Need::Kill(_, false) => team.iter().any(|f| shot(f, menus, false).is_some()), // the MP may be gone
        need => some(&|s| need.met(s)),
    };
    wants.iter().find(|w| w.left > 0 && !can(&w.need))
}

fn done(wants: &mut [Want], s: &Skill) {
    wants.iter_mut().filter(|w| w.need.met(s)).for_each(|w| w.left = w.left.saturating_sub(1));
}

/// The rows of a list of quests: label, name, earned and possible stars.
fn quests(items: &Items) -> Vec<(String, String, (u32, u32))> {
    let one = |i: &(usize, f32, f32, String)| {
        let (stars, rest) = i.3.split_once('★')?.1.split_once(' ')?;
        let (a, b) = stars.split_once('/')?;
        let rest = rest.split(" energy ").next()?;
        let name = rest.strip_prefix("till rank ").map_or(rest, |r| r.trim_start_matches(|c: char| c.is_ascii_digit())).trim();
        Some((i.3.clone(), name.to_string(), (a.parse().ok()?, b.parse().ok()?)))
    };
    items.iter().filter_map(one).collect()
}

/// The companion with the most attack, of those whose whole row shows; of those with this esper ("" any),
/// if there are any. The esper stands behind the row: "Ifrit 21 lv".
fn companion<'a>(items: &'a Items, esper: Option<&str>) -> Option<&'a (usize, f32, f32, String)> {
    let attack = |l: &str| l.split_once(" atk ")?.1.split_whitespace().next()?.parse::<u32>().ok();
    let carries = |at: usize| esper.is_some_and(|e| items.get(at + 1).is_some_and(|i| i.3.ends_with(" lv") && plain(&i.3).starts_with(e)));
    items.iter().enumerate().filter(|(_, i)| i.3.contains(" spr ")).filter_map(|(at, i)| Some(((carries(at), attack(&i.3)?), i))).max_by_key(|x| x.0).map(|(_, i)| i)
}

/// The player and the unit of a companion, whose name stands over the row: "Miyuki lv 80", then
/// "Mams 116 hp 2282 mp .." or "friend Lan 200 friendpoint +10 hp ..". In battle it has the name of
/// the player.
fn helper(items: &Items, row: &str) -> Option<(String, String)> {
    let above = items.windows(2).find(|w| w[1].3 == row)?[0].3.split(' ');
    let unit = above.filter(|w| *w != "lv" && w.parse::<u32>().is_err()).collect::<Vec<_>>().join(" ");
    let player = row.split(" hp ").next()?.split(" friendpoint ").next()?.rsplit_once(' ')?.0;
    Some((player.strip_prefix("friend ").unwrap_or(player).to_string(), unit))
}

/// The units that these fighters are. `companion`: its player and its unit; an own unit that has the
/// name of the player stands before it.
fn units(team: &[&Fighter], companion: &str) -> Vec<String> {
    let mut names: Vec<String> = team.iter().map(|f| spelled(f.name.rsplit_once(' ').map_or("", |n| n.0))).collect();
    if let Some((player, unit)) = companion.split_once('\n') {
        if let Some(name) = names.iter_mut().rfind(|n| **n == spelled(player)) {
            *name = spelled(unit);
        }
    }
    names
}

/// The name of a unit without what separates attacks and commands: "Alice/Half-Nightmare".
fn spelled(unit: &str) -> String {
    unit.replace(['/', ';'], " ")
}

/// When each of these units attacks so that their hits chain best: the frames for `x`, of which
/// `solve` (the `chain` of the agent) gives the line "x @62 @0: ..". A name that is no unit attacks at
/// once, like that of a companion who was chosen by hand. None when there is no answer.
fn chained(names: &[String], solve: impl Fn(&str) -> String) -> Option<Vec<u32>> {
    let mut known: Vec<usize> = (0..names.len()).collect();
    while known.len() > 1 {
        let reply = solve(&known.iter().map(|i| format!("unit {}", names[*i])).collect::<Vec<_>>().join(" / "));
        let (found, taps) = reply.split_once('\n')?;
        // "100003806 unit Miyuki / 206001706 unit Kefka", or one that has only a part of the name.
        let mut units = found.split(" / ").map(|f| f.split_once(" unit ").map_or("", |u| u.1));
        let before = known.len();
        match found.strip_prefix("!no attack named 'unit ").and_then(|n| n.strip_suffix('\'')) {
            Some(no) => known.retain(|i| names[*i] != no),
            None if found.starts_with('!') => return None,
            None => known.retain(|i| units.next().is_some_and(|u| plain(&spelled(u)) == plain(&names[*i]))),
        }
        if known.len() < before {
            continue;
        }
        let frames: Vec<u32> = taps.strip_prefix("x @")?.split(':').next()?.split(" @").map_while(|t| t.parse().ok()).collect();
        let mut all = vec![0; names.len()];
        known.iter().zip(frames).for_each(|(i, f)| all[*i] = f);
        return Some(all);
    }
    Some(at_once(names.len()))
}

/// Without a chain: one after the other, as fast as the taps are told apart.
fn at_once(count: usize) -> Vec<u32> {
    (0..count as u32).map(|n| 2 * n).collect()
}

/// A thing on a map of an exploration: what it is, and its tile.
type Thing = (String, (i32, i32));

/// The size of the map, which tells one from another, the tile of the party, and what there is to
/// take or to go through: beside the party it is an item of the screen, else in the line of the map.
fn things(screen: &str) -> Option<(String, (i32, i32), Vec<Thing>)> {
    let tile = |t: &str| t.split_once(',').and_then(|(x, y)| Some((x.parse::<i32>().ok()?, y.parse::<i32>().ok()?)));
    let (head, list) = screen.lines().find_map(|l| l.strip_prefix("map "))?.split_once(" at ")?;
    let (at, list) = list.split_once(": ").unwrap_or((list, ""));
    let near = parse_screen(screen);
    let all = list.split("; ").chain(near.iter().map(|i| i.3.as_str())).filter_map(|t| {
        let (what, to) = t.rsplit_once(' ')?;
        ["chest", "locked chest", "harvest", "stairs", "exit", "goal"].contains(&what).then_some((what.to_string(), tile(to)?))
    });
    Some((head.to_string(), tile(at)?, all.collect()))
}

/// The way through an exploration: how often each thing of each map was tried or used, and whether its
/// boss fell.
#[derive(Default)]
struct Walk { tried: HashMap<(String, Thing), u32>, came: Option<(String, Thing)>, won: bool, steps: u32, tries: Tries }

impl Walk {
    /// Where to go next: what can be taken here, then a way that was not used yet, then back to a map
    /// that has one, and the goal at last.
    fn next(&mut self, map: &str, at: (i32, i32), here: &[Thing]) -> Option<Thing> {
        // What is gone was taken. An exit stays: the line of the map names only the nearest ones.
        self.tried.retain(|(m, t), _| m != map || here.contains(t) || ["exit", "stairs", "goal"].contains(&t.0.as_str()));
        for t in here {
            self.tried.entry((map.to_string(), t.clone())).or_insert(0);
        }
        let far = |t: &Thing| (t.1 .0 - at.0).abs() + (t.1 .1 - at.1).abs();
        let tries = |t: &Thing| self.tried[&(map.to_string(), t.clone())];
        // Without a key there is no second try at a lock.
        let takes = |t: &Thing, n: u32| ["chest", "harvest"].contains(&t.0.as_str()) && n < 2 || t.0 == "locked chest" && n < 1;
        let door = |t: &Thing| ["exit", "stairs"].contains(&t.0.as_str());
        let loot = |t: &&Thing| takes(t, tries(t));
        if let Some(t) = here.iter().filter(loot).min_by_key(|t| far(t)) {
            return Some(t.clone());
        }
        // The door through which the party came is no new one.
        let new = here.iter().filter(|t| door(t) && tries(t) == 0 && far(t) > 0 && self.came.as_ref().is_none_or(|c| c.0 != map || c.1 != **t));
        if let Some(t) = new.min_by_key(|t| far(t)) {
            return Some(t.clone());
        }
        let open = self.tried.iter().any(|((m, t), n)| m != map && (door(t) && *n == 0 && self.came.as_ref().is_none_or(|c| (&c.0, &c.1) != (m, t)) || takes(t, *n)));
        let goal = here.iter().find(|t| t.0 == "goal");
        let back = here.iter().filter(|t| door(t) && tries(t) < 4).min_by_key(|t| (tries(t), far(t)));
        // A goal that was tried in vain lies in a part of the map behind another door.
        if open || goal.is_none_or(|g| tries(g) > 1) { back.or(goal) } else { goal }.cloned()
    }
}

/// What `play` was asked for.
#[derive(Default)]
pub struct Order { pub name: String, pub all: bool, pub anyway: bool }

/// `fight`: only the battle that is on is played, up to the map.
struct Quest { name: String, goals: Vec<String>, wants: Vec<Want>, menus: HashMap<String, Vec<Skill>>, since: Instant, turns: u32, walk: Walk, fresh: bool, met: HashSet<String>, fight: bool }

impl Quest {
    fn new(name: &str, goals: Vec<String>) -> Quest {
        let wants = goals.iter().filter_map(|g| if let Goal::Do(w) = goal(g) { Some(w) } else { None }).collect();
        Quest { name: name.into(), goals, wants, menus: menus_kept(&std::fs::read_to_string(cached("menus")).unwrap_or_default()), since: Instant::now(), turns: 0, walk: Walk::default(), fresh: false, met: HashSet::new(), fight: false }
    }
    /// The one that was begun last, when a battle is on already: what was done for it is not known.
    /// A battle of the story has no objectives, nor has one that was begun by hand long after it.
    fn begun() -> Quest {
        let file = cached("quest");
        let age = std::fs::metadata(&file).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        let text = std::fs::read_to_string(&file).ok().filter(|_| age.is_some_and(|a| a < Duration::from_secs(3600))).unwrap_or_default();
        let mut lines = text.lines();
        Quest::new(lines.next().unwrap_or("this battle"), lines.map(String::from).collect())
    }
}

impl Session {
    pub fn tap(&mut self, (x, y): (f32, f32)) {
        self.push(Step::Agent(format!("t {x} {y}")));
        self.flush();
    }

    pub fn play(&mut self, order: &Order) {
        self.refresh();
        let town = |s: &Session| parse_screen(&s.screen).iter().any(|i| i.3 == "townmenu");
        let on = |s: &Session| (results(&s.screen) || BATTLES.iter().chain(&["Battle", "Map", "SupportSelect", "ReadyForMission"]).any(|b| s.screen.starts_with(b))) && !town(s);
        let listed = |s: &Session| !quests(&parse_screen(&s.screen)).is_empty() || s.screen.starts_with("MissionChallenge");
        // The one that was asked for: in the open list, or on the open start page.
        let here = |s: &Session| {
            if s.screen.starts_with("MissionChallenge") { fits(&page_name(&parse_screen(&s.screen)), &order.name) } else { quests(&s.all_rows()).iter().any(|q| fits(&q.1, &order.name)) }
        };
        if !order.name.is_empty() && !on(self) && !here(self) {
            self.travel(&format!("quest {}", order.name));
        }
        if !listed(self) && !on(self) {
            die("play: open the list of quests first, or name one");
        }
        if on(self) && !order.name.is_empty() && order.name.parse::<u64>().is_err() && !fits(&Quest::begun().name, &order.name) {
            die("play: a quest is open already: `play` alone goes on with it");
        }
        let mut tried: Vec<String> = Vec::new();
        loop {
            // A place whose last quest is done closes its list: back to it for the stars.
            let list = parse_screen(&self.screen);
            let place = list.iter().position(|i| i.3.contains('★')).and_then(|i| list[..i].last()).map(|i| i.3.clone());
            let begun = on(self).then(Quest::begun);
            let name = self.one(order, &tried, begun);
            if !listed(self) {
                // Begun from its start page: the place is the quest that the tables name for this stage.
                let known = || self.dev.agent(&format!("ahead;i quest {}", name.replace(';', " "))).split(' ').next().filter(|id| id.parse::<u64>().is_ok()).map(String::from);
                if let Some(place) = place.or_else(known) {
                    self.attempt(format!("to dungeon {place}"));
                }
            }
            println!("{name}: {}", quests(&self.all_rows()).iter().find(|r| r.1 == name).map_or("stars not seen".into(), |r| format!("★{}/{}", r.2 .0, r.2 .1)));
            tried.push(name);
            let more = |s: &Session| quests(&s.all_rows()).iter().any(|q| q.2 .0 < q.2 .1 && !tried.contains(&q.1));
            if !order.all || !more(self) {
                return;
            }
        }
    }

    /// Play one quest, or go on with one that is begun, and say how it went; gives its name.
    fn one(&mut self, order: &Order, tried: &[String], mut quest: Option<Quest>) -> String {
        let mut row: Option<String> = None;
        let mut alone = false; // the companion would be one too many
        self.waiting = None;
        let (mut idle, mut same, begun) = (Instant::now(), String::new(), Instant::now());
        loop {
            if self.screen != same {
                (idle, same) = (Instant::now(), self.screen.clone());
            } else if idle.elapsed() > Duration::from_secs(60) {
                die("play: nothing happens any more");
            }
            // Numbers and pictures that move make another screen of the same page.
            if self.waiting.is_some_and(|w| w.elapsed() > Duration::from_secs(90)) {
                die("play: a page that I do not know");
            }
            let items = parse_screen(&self.screen);
            let at = |what: &str| items.iter().find(|i| i.3 == what).map(|i| (i.1, i.2));
            if std::env::var_os("FFBE_TRACE").is_some() {
                eprintln!("{:6.1} {}", begun.elapsed().as_secs_f32(), render(&self.screen, false).replace('\n', " | ").chars().take(230).collect::<String>());
            }
            let scene = self.screen.split([' ', '\n']).next().unwrap_or("").trim_end_matches("Scene").to_string();
            // Only a fight was asked for: any other page is for whoever asked.
            if quest.as_ref().is_some_and(|q| q.fight) && !scene.contains("Battle") && !results(&self.screen) && (scene == "Map" || !talks(&items) && only_tells(&items).is_none()) {
                if scene != "Map" && quests(&items).is_empty() && idle.elapsed() < Duration::from_secs(3) {
                    self.wait(); // on the way to it
                    continue;
                }
                return String::new();
            }
            if let Some(q) = quest.as_ref().filter(|_| !quests(&items).is_empty() || ["Area", "Land", "World"].contains(&scene.as_str()) || at("townmenu").is_some()) {
                let missed: Vec<String> = q.wants.iter().filter(|w| w.left > 0).map(|w| format!("{:?}", w.need)).collect();
                let missed = if missed.is_empty() { String::new() } else { format!("; not done: {}", missed.join(", ")) };
                println!("played {}: {} turns, {} s{missed}", q.name, q.turns, q.since.elapsed().as_secs());
                let _ = std::fs::remove_file(cached("quest")); // a battle that is begun by hand is another quest
                return row.unwrap_or_else(|| q.name.clone());
            }
            match scene.as_str() {
                _ if !quests(&items).is_empty() => {
                    // The oldest one that is open stands lowest.
                    let rows = quests(&self.all_rows());
                    let named = named(&rows, &order.name).filter(|_| !order.all || tried.is_empty());
                    let open = || rows.iter().rev().find(|q| q.2 .0 < q.2 .1 && !tried.contains(&q.1));
                    let Some(q) = named.or_else(|| if order.name.is_empty() || order.all { open() } else { None }) else {
                        die(if order.name.is_empty() || order.all { "play: all quests of this list have their stars" } else { "play: this list has no such quest" })
                    };
                    row = Some(q.1.clone());
                    let at = self.show(&q.0).unwrap_or_else(|| die(&format!("play: {} does not come into view", q.1)));
                    self.tap(at);
                }
                "MissionChallenge" => {
                    let lines = goal_lines(&items);
                    let goals = goals(&lines, &self.dev.agent(&format!("goals {}", lines.join("|").replace(';', " "))));
                    let name = page_name(&items);
                    let read: Vec<Goal> = goals.iter().map(|g| goal(g)).collect();
                    let unknown: Vec<&str> = read.iter().zip(&goals).filter(|(r, _)| **r == Goal::Unknown).map(|(_, g)| g.as_str()).collect();
                    if !unknown.is_empty() && !order.anyway {
                        die(&format!("play: {name} asks for what I cannot do: {} (play .. anyway plays it without)", unknown.join("; ")));
                    }
                    let _ = std::fs::write(cached("quest"), format!("{name}\n{}", goals.join("\n")));
                    quest = Some(Quest::new(&name, goals));
                    let next = at("Next").unwrap_or_else(|| die("play: this quest cannot be started"));
                    self.tap(next);
                }
                "SupportSelect" if alone => {
                    let none = self.show("Depart without companion").unwrap_or_else(|| die("play: this party is too large with a companion, and it cannot depart without one"));
                    self.tap(none);
                }
                "SupportSelect" => match self.companion(quest.as_ref()).or_else(|| at("Depart without companion")) {
                    Some(p) => self.tap(p),
                    None => self.wait(), // the list still loads
                },
                "ReadyForMission" => {
                    let bad = |alone: bool| quest.iter().flat_map(|q| &q.goals).find(|g| !order.anyway && !party_fits(&items, g, alone));
                    if let Some(g) = bad(false) {
                        let back = at("return").filter(|_| !alone && bad(true).is_none());
                        let back = back.unwrap_or_else(|| die(&format!("play: the party does not fit: {g}")));
                        alone = true;
                        self.tap(back);
                        continue;
                    }
                    let go = items.iter().find(|i| i.3.starts_with("departure")).map(|i| (i.1, i.2)).unwrap_or_else(|| die("play: the party cannot depart"));
                    self.tap(go);
                }
                "DlcConfirm" => {
                    let yes = at("yes").or_else(|| at("ok")).unwrap_or_else(|| die("play: a download that cannot be confirmed"));
                    self.tap(yes);
                }
                "BattleAbilityMenu" | "BattleItemMenu" => {
                    self.close_menu();
                }
                // What a spell like Libra shows waits for its button.
                LIBRA if at("libra_close").is_some() => self.close_libra(),
                "BattleGameOver" => {
                    let _ = std::fs::remove_file(cached("quest"));
                    die("play: the battle is lost")
                }
                b if BATTLES.contains(&b) && fighters(&items).iter().any(|f| f.ready) && at("auto").is_some() && !self.screen.contains('»') => {
                    let q = quest.get_or_insert_with(Quest::begun);
                    q.turns += 1;
                    self.turn(q, order.anyway);
                }
                "Map" if at("townmenu").is_some() => die("play: this is a town"),
                "Map" if at("Yes").or_else(|| at("Continue")).is_some() => {
                    let asked = items.iter().find(|i| i.3.starts_with('»')).map_or("", |i| i.3.as_str()).to_lowercase();
                    let q = quest.get_or_insert_with(Quest::begun);
                    // The boss waits behind the hostile presence. After it the map stays open for the rest.
                    q.walk.won |= asked.contains("continue exploring");
                    let answer = match asked.as_str() {
                        a if a.contains("hostile presence") || a.contains("key") => "Yes",
                        a if a.contains("continue exploring") => "Continue",
                        a if a.contains("return to the map") && q.walk.won => "Yes",
                        _ => die("play: a question that I do not know"),
                    };
                    self.tap(at(answer).unwrap_or_else(|| die("play: a question without that answer")));
                }
                "Map" if !talks(&items) => {
                    if idle.elapsed() < Duration::from_secs(1) {
                        self.wait(); // a scene may begin
                        continue;
                    }
                    let q = quest.get_or_insert_with(Quest::begun);
                    if self.explore(&mut q.walk) {
                        (idle, same) = (Instant::now(), String::new());
                    }
                }
                "Confirm" | "ContinueConfirm" => die("play: this needs a decision"),
                _ if only_tells(&items).is_some() => self.tap(only_tells(&items).unwrap_or_default()),
                _ if results(&self.screen) && past_results(&self.screen).is_none() => die("play: this needs a decision"),
                _ if results(&self.screen) || talks(&items) => self.go_on(),
                _ => self.wait(),
            }
        }
    }

    /// Play the battle that is on, up to the map. What is still to do for objectives is left to `play`,
    /// which knows what was done; what they forbid counts here too.
    pub fn fight(&mut self) {
        self.one(&Order::default(), &[], Some(Quest { fight: true, wants: Vec::new(), ..Quest::begun() }));
    }

    /// A step that may fail without an end to `play`; says whether it did what it should.
    fn attempt(&mut self, step: String) -> bool {
        let mut out = self.dev.steps(settled(vec![Step::Agent(step)]));
        let failed = out.starts_with('!') && !out.starts_with("!frozen");
        if failed {
            out = out.split_once('\n').map_or(String::new(), |o| o.1.to_string());
        }
        self.ran = true;
        self.waiting = None;
        self.accept(out);
        !failed
    }

    /// Walk to the next thing of an exploration; false while the map cannot be read.
    fn explore(&mut self, walk: &mut Walk) -> bool {
        let Some((map, at, here)) = things(&self.screen) else {
            self.wait();
            return false;
        };
        walk.steps += 1;
        // The agent knows the shortest way over all there is. What it does not know is looked for.
        let next = |s: &Session, tries: &Tries| tour::read(&s.dev.agent(&format!("tour keys goal{}", tries.skip()))).plan?.0.into_iter().next();
        let mut planned = false;
        while let Some(stop) = next(self, &walk.tries).filter(|_| walk.steps < 200) {
            (planned, walk.steps) = (true, walk.steps + 1);
            walk.tries.count(&stop.id);
            if !self.visit(&stop) {
                walk.tries.undo(&stop.id); // the same thing is next, like the goal after its boss
            }
            if !on_map(&self.screen) {
                return true;
            }
        }
        if planned {
            return true;
        }
        let Some(to) = walk.next(&map, at, &here).filter(|_| walk.steps < 200) else { die("play: no way left on this map: go on by hand, then play goes on") };
        let failed = !self.attempt(format!("g {} {}", to.1 .0, to.1 .1));
        if !failed && self.fights() {
            return true; // on the way; the same thing is next
        }
        *walk.tried.entry((map.clone(), to.clone())).or_insert(0) += 1;
        if let Some((new, at, here)) = things(&self.screen).filter(|t| t.0 != map) {
            let door = here.into_iter().filter(|t| ["exit", "stairs"].contains(&t.0.as_str())).min_by_key(|t| (t.1 .0 - at.0).abs() + (t.1 .1 - at.1).abs());
            walk.came = door.map(|d| (new, d));
        }
        true
    }

    /// The best companion of the whole list, brought into view.
    fn companion(&mut self, quest: Option<&Quest>) -> Option<(f32, f32)> {
        let esper = quest.and_then(|q| q.wants.iter().find_map(|w| if let Need::Evoke(who) = &w.need { Some(who.as_str()) } else { None }));
        let rows = self.all_rows();
        let label = &companion(&rows, esper)?.3;
        if let Some((player, unit)) = helper(&rows, label) {
            let _ = std::fs::write(cached("companion"), format!("{player}\n{unit}"));
        }
        self.show(label)
    }

    /// Where a row of the page is, brought into view.
    fn show(&mut self, label: &str) -> Option<(f32, f32)> {
        find_label(&parse_screen(&self.screen), label, true).or_else(|| self.scroll_to(label, true))
    }

    pub fn wait(&mut self) {
        self.waiting.get_or_insert_with(Instant::now);
        let out = self.dev.agent("d 300 5000");
        self.accept(out);
    }

    /// One turn: what the objectives need first, then everybody at once.
    fn turn(&mut self, q: &mut Quest, anyway: bool) {
        let items = parse_screen(&self.screen);
        let mut team = fighters(&items);
        let (kill, prey) = hunted(&q.wants, enemies(&items));
        // Before the enemy that has to fall to a limit burst comes, the gauges are kept for it. Once it
        // was here and is gone, that is over, though another one may come.
        if let (Some((who, _)), Some(_)) = (&kill, &prey) {
            q.met.insert(who.clone());
        }
        let keep = prey.is_none() && kill.as_ref().is_some_and(|(who, burst)| *burst && !q.met.contains(who));
        let orbs = items.iter().find_map(|i| i.3.strip_prefix("evoke gauge ")?.split('/').next()?.parse::<u32>().ok()).unwrap_or(0);
        // The wait for a full gauge takes its time, which has passed when the esper was evoked.
        let evokes = q.wants.iter().any(|w| matches!(w.need, Need::Evoke(_)));
        let turns = if evokes || prey.is_some() && kill.as_ref().is_some_and(|k| k.1) { 30 } else { 5 };
        let foes = enemies(&items);
        // On a map one fight follows the other: cheap skills on all enemies make them short.
        let many = self.screen.starts_with("EncountBattle") && foes.len() > 1;
        if many || team.iter().any(|f| f.stone || f.hp * 10 < f.most * 7) {
            self.read_menus(q, &team);
        }
        // A menu that was kept from an earlier quest may lack a new spell.
        if !q.fresh && hard(&items, &team, turns, help(&team, &q.menus, &q.goals)).is_some() {
            team.iter().filter(|f| f.ready).for_each(|f| drop(q.menus.remove(&f.name)));
            q.fresh = true;
            self.read_menus(q, &team);
        }
        if let Some(why) = hard(&items, &team, turns, help(&team, &q.menus, &q.goals)).filter(|_| !anyway) {
            die(&format!("play: {why}. Look up what the enemies do (ffbe i monster NAME /hpN), plan the fight and go on by hand, or play .. anyway"));
        }
        let usable = |w: &Want| w.left > 0 && match w.need {
            Need::LimitBurst => !keep && team.iter().any(|f| f.lb >= 100),
            Need::Kill(..) => prey.is_some(),
            Need::Item(_) => false,
            _ => true,
        };
        let turn = items.iter().find_map(|i| i.3.strip_prefix("turn ")?.parse().ok()).unwrap_or(1);
        let tough = tough(&foes, &team, turn);
        if tough || q.wants.iter().any(usable) {
            self.read_menus(q, &team);
        }
        // What was kept from an earlier quest may be older than a new ability.
        if !q.fresh && impossible(&q.wants, &team, &q.menus).is_some() {
            q.menus.clear();
            self.read_menus(q, &team);
        }
        for w in q.wants.iter_mut().filter(|w| w.left > 0) {
            let (Need::Item(name), Some(f)) = (&w.need, team.iter_mut().find(|f| f.ready)) else { continue };
            if self.item(f, name) {
                (w.left, f.ready) = (w.left - 1, false);
            } else if !anyway {
                die(&format!("play: the item set of the party has no {name}. Leave the quest (menu) and add it (itemedit on the page of the party), or play .. anyway"));
            }
        }
        if let Some(w) = impossible(&q.wants, &team, &q.menus).filter(|_| !anyway) {
            die(&format!("play: nobody here can do this: {:?}. Leave the quest (menu) and change the party, or play .. anyway", w.need));
        }
        // With `anyway` an enemy that nobody can bring down like that is fought like the others.
        let given_up = |w: &&Want| matches!(&w.need, Need::Kill(who, _) if kill.as_ref().is_some_and(|k| k.0 == *who)) && impossible(std::slice::from_ref(*w), &team, &q.menus).is_some();
        let (kill, prey, keep) = if q.wants.iter().any(|w| given_up(&w)) { (None, None, false) } else { (kill, prey, keep) };
        // Somebody brings an ally back, but not the only unit that can bring the end which is asked for. A skill
        // can be shut, for example by silence: then the next one is tried.
        let end = prey.as_ref().and(kill.as_ref()).map(|k| k.1);
        let (mut mended, mut tried) = (None, false);
        for _ in 0..2 {
            let menders = if self.calm() { mend(&team, &q.menus, &q.goals, only(&team, &q.menus, end)) } else { Vec::new() };
            tried |= !menders.is_empty();
            mended = menders.iter().find(|(i, skill)| self.cast(q, &team[*i], skill)).cloned();
            // A kept menu that has changed is forgotten by now: the new one may have the skill.
            if mended.is_some() || menders.is_empty() || team.iter().all(|f| !f.ready || q.menus.contains_key(&f.name)) {
                break;
            }
            self.read_menus(q, &team);
        }
        if let Some((i, skill)) = mended {
            done(&mut q.wants, &skill);
            team[i].ready = false;
        } else if let Some(f) = team.iter().find(|f| f.hp == 0).filter(|_| tried && !anyway) {
            die(&format!("play: {} is down and cannot be revived now. Go on by hand, or play .. anyway", f.name.rsplit_once(' ').map_or("", |n| n.0)));
        }
        // The limit bursts wait for the enemy that has to fall to one. What else is to be done comes
        // before its end, but not from the only unit that can bring it.
        // One that has to fall to magic lets a limit burst pass while it is far from its end.
        let filling = filling(orbs, &q.wants, &team, &q.menus);
        let save = keep || filling || prey.as_ref().is_some_and(|p| kill.as_ref().is_some_and(|k| k.1) || !sturdy(p.hp, &team));
        let saving = |save: bool| q.goals.iter().cloned().chain(save.then(|| "no limit bursts".to_string())).collect::<Vec<_>>();
        let (goals, tactics) = (saving(save), saving(keep));
        let now: Vec<Want> = q.wants.iter().filter(|w| !filling || !matches!(w.need, Need::Evoke(_))).cloned().collect();
        let mut steps = plan(&now, &team, &q.menus, &goals);
        let ender = only(&team, &q.menus, end);
        steps.retain(|(i, k)| ender != Some(*i) || q.menus[&team[*i].name][*k].esper);
        for (i, skill) in chosen(&team, &q.menus, steps) {
            if self.cast(q, &team[i], &skill) {
                done(&mut q.wants, &skill);
                team[i].ready = false;
            }
        }
        // The enemy that has to fall may be the last one: the esper comes before its end. Without area
        // skills only the weakest strikes it (`finish`), which gives most orbs for its HP.
        let fills = filling && (prey.is_none() || !fillers(&team, &q.menus, &q.goals).is_empty() && far(&q.wants, &foes, &team));
        if let (Some(prey), Some((_, burst)), false) = (prey, kill, fills) {
            // Healing goes on, but not by the only unit that can bring the end.
            if let Some((i, k)) = heal(&team, &q.menus, &q.goals).filter(|(i, _)| self.fights() && only(&team, &q.menus, end) != Some(*i)) {
                let skill = q.menus[&team[i].name][k].clone();
                team[i].ready = !self.cast(q, &team[i], &skill);
            }
            if self.fights() {
                // Near its end each blow may be the last one, so then it is the one that is asked for.
                self.finish(q, &team, &prey, burst, filling && prey.hp * 3 > prey.most);
            }
            return;
        }
        if fills && self.calm() {
            self.fill(q, &mut team);
        } else {
            let plan = if tough { tactic(&team, &q.menus, &foes, turn, &tactics) } else { light(&team, &q.menus, &tactics, many) };
            for (i, skill) in chosen(&team, &q.menus, plan) {
                if self.calm() {
                    self.prepare(q, &team[i], &skill);
                }
            }
        }
        // The first ones may have ended the wave, and there is talk between waves.
        if !self.calm() || team.iter().all(|f| !f.ready) {
            return;
        }
        // Who got a skill or guards has another command now.
        let now = fighters(&parse_screen(&self.screen));
        let (strike, other): (Vec<&Fighter>, Vec<&Fighter>) = team.iter().filter(|f| f.ready).partition(|f| now.iter().any(|n| n.name == f.name && n.strikes));
        let frames = [self.chain(&strike), at_once(other.len())].concat();
        let taps: String = strike.iter().chain(&other).zip(frames).map(|(f, t)| format!(" {} {} {t}", f.at.0, f.at.1)).collect();
        self.push(Step::Agent(format!("x{taps}")));
        self.flush();
    }

    /// The frames at which the ordinary attacks of these units chain best. They are kept for each
    /// party, as the search takes a second; at another battle speed they are at most two frames off.
    fn chain(&self, team: &[&Fighter]) -> Vec<u32> {
        if team.len() < 2 {
            return at_once(team.len());
        }
        let companion = std::fs::read_to_string(cached("companion")).unwrap_or_default();
        let names = units(team, &companion);
        let key = format!("{}: ", names.join(" / "));
        let kept = std::fs::read_to_string(cached("chains")).unwrap_or_default();
        let old = kept.lines().find_map(|l| l.strip_prefix(&key)).map(|l| l.split(' ').filter_map(|f| f.parse().ok()).collect::<Vec<u32>>());
        old.filter(|f| f.len() == team.len()).unwrap_or_else(|| {
            let Some(new) = chained(&names, |q| self.dev.agent(&format!("ahead;chain {q}"))) else { return at_once(team.len()) };
            let line = new.iter().map(u32::to_string).collect::<Vec<_>>().join(" ");
            let _ = std::fs::write(cached("chains"), format!("{kept}{key}{line}\n"));
            new
        })
    }

    /// A turn to fill the gauge of the espers: one heals when somebody needs it, who can fill the gauge
    /// strikes, the others guard. When nobody can fill it, everybody attacks.
    fn fill(&mut self, q: &mut Quest, team: &mut [Fighter]) {
        if let Some((i, k)) = heal(team, &q.menus, &q.goals) {
            let skill = q.menus[&team[i].name][k].clone();
            team[i].ready = !self.cast(q, &team[i], &skill);
            if !self.calm() {
                return;
            }
        }
        let fillers = fillers(team, &q.menus, &q.goals);
        for (_, f) in team.iter().enumerate().filter(|(i, f)| f.ready && !fillers.is_empty() && fillers.iter().all(|s| s.0 != *i)) {
            self.push(Step::Agent(format!("s {} {} {} {} 200", f.at.0, f.at.1, f.at.0, f.at.1 + 150.0)));
        }
        for (i, skill) in chosen(team, &q.menus, fillers) {
            self.prepare(q, &team[i], &skill);
        }
    }

    /// Learn the menus of the units that are not known yet, and keep them for the next quest.
    fn read_menus(&mut self, q: &mut Quest, team: &[Fighter]) {
        q.fresh |= q.menus.is_empty();
        let new: Vec<&Fighter> = team.iter().filter(|f| f.ready && !q.menus.contains_key(&f.name)).collect();
        for f in &new {
            self.menu(f.at);
            if self.screen.starts_with("BattleAbilityMenu") {
                q.menus.insert(f.name.clone(), skills(&self.all_rows()));
            }
            self.close_menu();
        }
        if !new.is_empty() {
            let _ = std::fs::write(cached("menus"), menus_text(&q.menus));
        }
    }

    /// Use an item on whoever lacks most HP.
    fn item(&mut self, f: &Fighter, name: &str) -> bool {
        let (x, y) = f.at;
        self.push(Step::Agent(format!("s {x} {y} {} {y} 200", x - 250.0)));
        self.flush();
        let row = parse_screen(&self.screen).into_iter().find(|i| i.3.contains(" x ") && plain(&i.3).starts_with(name));
        let Some(row) = row else {
            self.close_menu();
            return false;
        };
        self.tap((row.1, row.2));
        self.ally(name);
        self.tap(f.at);
        true
    }

    /// Where one ally is to be chosen: the one for whom this skill is.
    fn ally(&mut self, skill: &str) {
        self.leave_menu();
        self.close_libra(); // it shows the enemy as soon as it is chosen
        if self.screen.split(' ').next().is_some_and(|scene| scene.contains("TargetSelect")) {
            let team = fighters(&parse_screen(&self.screen));
            whom(skill, &team).iter().for_each(|f| self.tap(f.at));
            self.leave_menu();
        }
        if !self.fights() {
            die("play: choose the target, then go on by hand");
        }
    }

    /// Choose a skill in the menu of a unit and use it.
    fn cast(&mut self, q: &mut Quest, f: &Fighter, skill: &Skill) -> bool {
        let there = self.prepare(q, f, skill);
        if there {
            self.tap(f.at);
        }
        there
    }

    /// Choose a skill in the menu of a unit. A menu that has it no more is forgotten, to be read anew.
    fn prepare(&mut self, q: &mut Quest, f: &Fighter, skill: &Skill) -> bool {
        self.menu(f.at);
        let rows = self.all_rows();
        let row = entries(&rows).into_iter().find(|e| e.1 == *skill).map(|e| e.0);
        let gone = row.is_none(); // not only disabled for now
        let at = row.filter(|r| !r.starts_with('~')).and_then(|r| self.show(r));
        let Some(at) = at else {
            if gone {
                q.menus.remove(&f.name);
            }
            self.close_menu();
            return false;
        };
        self.tap(at);
        self.ally(&skill.text);
        true
    }

    /// Does the battle take commands, without talk before them?
    fn calm(&self) -> bool {
        self.fights() && !self.screen.contains('»')
    }

    pub fn fights(&self) -> bool {
        BATTLES.iter().any(|b| self.screen.starts_with(b))
    }

    /// A turn against the enemy that has to fall to a limit burst (or to magic). Who can, uses it, the
    /// companion first, who is the strongest. Until somebody can, everybody fights the other enemies,
    /// and when there are none only the weakest strikes it, to fill the gauges. `spare`: not yet.
    fn finish(&mut self, q: &mut Quest, team: &[Fighter], prey: &Enemy, burst: bool, spare: bool) {
        let shot = |f: &Fighter, q: &Quest| if spare { None } else { shot(f, &q.menus, burst) };
        let mut left: Vec<&Fighter> = team.iter().filter(|f| f.ready).collect();
        // Another one that has to fall in such a way is not struck down by the way.
        let next: Vec<String> = kills(&q.wants).filter(|(who, _)| !prey.name.contains(who.as_str())).map(|(who, _)| who.clone()).collect();
        let others = |s: &Session| enemies(&parse_screen(&s.screen)).into_iter().find(|e| e.name != prey.name && !next.iter().any(|n| e.name.contains(n)));
        if left.iter().all(|f| shot(f, q).is_none()) {
            if let Some(other) = others(self) {
                if !other.target {
                    self.tap(other.at);
                }
                // One by one, as the target moves on to the next enemy when one falls.
                for f in left {
                    if others(self).is_none() || !self.fights() {
                        break;
                    }
                    self.tap(f.at);
                }
                return;
            }
        }
        if !prey.target {
            self.tap(prey.at);
        }
        let there = |s: &Session| s.fights() && enemies(&parse_screen(&s.screen)).iter().any(|e| e.name == prey.name);
        for f in team.iter().rev().filter(|f| f.ready) {
            let Some(skill) = shot(f, q) else { continue };
            if !self.cast(q, f, &skill) {
                continue;
            }
            done(&mut q.wants, &skill);
            left.retain(|l| l.at != f.at);
            if !there(self) {
                q.wants.iter_mut().filter(|w| matches!(&w.need, Need::Kill(who, _) if prey.name.contains(who.as_str()))).for_each(|w| w.left = 0);
                return;
            }
        }
        let weakest = left.iter().min_by_key(|f| f.most).map(|f| f.at);
        for f in left {
            if weakest != Some(f.at) {
                self.push(Step::Agent(format!("s {} {} {} {} 200", f.at.0, f.at.1, f.at.0, f.at.1 + 150.0))); // guards
            }
            self.push(Step::Agent(format!("t {} {}", f.at.0, f.at.1)));
        }
        self.flush();
    }

    fn menu(&mut self, (x, y): (f32, f32)) {
        self.push(Step::Agent(format!("s {x} {y} {} {y} 200", x + 250.0)));
        self.flush();
    }

    fn close_menu(&mut self) {
        if unit_menu(&self.screen) {
            self.push(Step::Key(4)); // the button at its end may belong to the last row
            self.flush();
        }
    }
}

/// The quest of a start page: its name stands over the tabs.
fn page_name(items: &Items) -> String {
    items.windows(2).find(|w| w[1].3.starts_with("mission")).map_or(String::new(), |w| w[0].3.clone())
}

/// Does each word that was asked for begin a word of the name? A number has to be the whole one.
fn fits(name: &str, asked: &str) -> bool {
    let words = |s: &str| plain(s).split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).map(String::from).collect::<Vec<_>>();
    let name = words(name);
    let number = |w: &str| w.bytes().all(|c| c.is_ascii_digit());
    let asked = words(asked);
    !asked.is_empty() && asked.iter().all(|a| name.iter().any(|n| if number(a) { n == a } else { n.starts_with(a.as_str()) }))
}

/// The row that was asked for: of several the one of just this name, else the lowest that lacks stars.
fn named<'a>(rows: &'a [(String, String, (u32, u32))], asked: &str) -> Option<&'a (String, String, (u32, u32))> {
    let fit = || rows.iter().rev().filter(|q| fits(&q.1, asked));
    fit().find(|q| fits(asked, &q.1)).or_else(|| fit().find(|q| q.2 .0 < q.2 .1)).or_else(|| fit().next())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(lines: &[&str]) -> Items {
        lines.iter().enumerate().map(|(i, l)| (i, 10.0, i as f32 * 100.0, l.to_string())).collect()
    }

    #[test]
    fn objectives_become_things_to_do() {
        let want = |need, left| Goal::Do(Want { need, left });
        for (line, g) in [
            ("complete the quest", Goal::Free),
            ("no magic", Goal::Free),
            ("use no more than 5 items", Goal::Free),
            ("clear without an ally being ko'd", Goal::Free),
            ("use a limit burst", want(Need::LimitBurst, 1)),
            ("use 3 or more limit bursts", want(Need::LimitBurst, 3)),
            ("use magic 4 or more times", want(Need::Magic("".into()), 4)),
            ("use magic", want(Need::Magic("".into()), 1)),
            ("use green magic", want(Need::Magic("green".into()), 1)),
            ("deal light damage to an enemy", want(Need::Element("light".into()), 1)),
            ("deal ice damage 3 times or more to an enemy", want(Need::Element("ice".into()), 3)),
            ("deal fire and light damage to an enemy", Goal::Unknown),
            ("use mirror of equity", want(Need::Skill("mirror of equity".into()), 1)),
            ("party of 3 or less (companion included)", Goal::Party { least: 0, most: 3 }),
            ("party of 2 or more (companion included)", Goal::Party { least: 2, most: 6 }),
            ("rain in party (companion included)", Goal::Member("rain".into())),
            ("use magic break", want(Need::Skill("magic break".into()), 1)),
            ("use magic 3 or more times", want(Need::Magic("".into()), 3)),
            ("clear with only fire category units in party (companion included)", Goal::Unknown),
            ("clear without using items", Goal::Free),
            ("use an item", want(Need::Item("".into()), 1)),
            ("use a potion", want(Need::Item("potion".into()), 1)),
            ("use 3 items", Goal::Unknown),
            ("evoke siren", want(Need::Evoke("siren".into()), 1)),
            ("evoke an esper", want(Need::Evoke("".into()), 1)),
            ("evoke siren and ifrit", Goal::Unknown),
            ("evoke titan & lakshmi", Goal::Unknown),
            ("evoke an esper 2 times or more", Goal::Unknown),
            ("defeat the chimera with a limit burst", want(Need::Kill("chimera".into(), true), 1)),
            ("defeat siren using magic", want(Need::Kill("siren".into(), false), 1)),
            ("defeat the flamesblade with an esper", Goal::Unknown),
            ("defeat 2 glacial sculptures with a limit burst", Goal::Unknown),
            ("defeat the red, blue, and orange wings with a limit burst", Goal::Unknown),
            ("clear all stages in the area", Goal::Free),
            ("? Use Fire Lapis x 20", Goal::Unknown),
        ] {
            assert_eq!(goal(line), g, "{line}");
        }
    }

    #[test]
    fn a_page_of_objectives_and_a_list_of_quests_are_read() {
        let page = items(&["return", "home", "Latius Woods - Central", "mission +selected", "Initial Completion Reward", "Complete the quest Lapis x 40", "Achievement Reward", "Use Blizzard Lapis x 20", "No continues Lapis x 20 +clear", "Next"]);
        assert!(fits("Suzume\u{2019}s Teaching", "suzume's") && fits("Earth Shrine - Exit", "exit earth shrine") && !fits("Fulan Pass - South", "central"));
        let rows = |l: &[(&str, u32)]| l.iter().map(|(n, s)| (String::new(), n.to_string(), (*s, 3))).collect::<Vec<_>>();
        let pick = |l: &[(&str, u32)], asked: &str| named(&rows(l), asked).map(|q| q.1.clone());
        assert_eq!(pick(&[("Stage 10", 0), ("Stage 1", 3)], "stage 1").as_deref(), Some("Stage 1"));
        assert_eq!(pick(&[("Earth Shrine - Exit", 0), ("Earth Shrine", 3), ("Earth Shrine - Entrance", 0)], "earth shrine").as_deref(), Some("Earth Shrine"), "just this name");
        assert_eq!(pick(&[("Earth Shrine - Trial", 0), ("Earth Shrine - Exit", 0), ("Earth Shrine - Entrance", 3)], "earth").as_deref(), Some("Earth Shrine - Exit"));
        assert_eq!(pick(&[("Earth Shrine - Exit", 3)], "wind"), None);
        assert_eq!(goals(&goal_lines(&page), "complete the quest\n\n"), ["complete the quest", "? Use Blizzard Lapis x 20"], "one that no table knows");
        let list = items(&["return", "Latius Woods", "NEW ★0/3 till rank 20 Latius Woods - South energy 0 battles 3 difficulty 2", "★2/4 Latius Woods - Central energy 5 battles 3 difficulty 1", "★0/3 700 Years of Memories energy 5"]);
        assert_eq!(quests(&list).into_iter().map(|q| (q.1, q.2)).collect::<Vec<_>>(), [("Latius Woods - South".to_string(), (0, 3)), ("Latius Woods - Central".to_string(), (2, 4)), ("700 Years of Memories".to_string(), (0, 3))]);
        let friends = items(&["lv Vaan 12", "Yatos 19 hp 1117 mp 46 atk 42 def 41 mag 37 spr 37", "BlastFk 62 hp 2789 mp 103 atk 437 def 159 mag 128 spr 137", "Seed 55 hp 2800 mp 110 atk 917 def 213"]);
        assert_eq!(companion(&friends, None).map(|i| i.0), Some(2), "the row that is cut off does not count");
        let friends = items(&["Yatos 19 hp 1117 mp 46 atk 42 def 41 mag 37 spr 37", "Ifrit 1 lv", "BlastFk 62 hp 2789 mp 103 atk 437 def 159 mag 128 spr 137", "Siren 9 lv"]);
        assert_eq!(["ifrit", "siren", "golem"].map(|e| companion(&friends, Some(e)).map(|i| i.0)), [Some(0), Some(2), Some(2)], "the esper of the objective comes first");
        assert_eq!(companion(&friends[..3].to_vec(), Some("")).map(|i| i.0), Some(0), "any esper");
    }

    #[test]
    fn a_fight_that_is_not_won_by_attacks_is_noticed() {
        let why = |turn: &str, foe: &str, unit: &str| {
            let items = items(&[turn, foe, unit]);
            hard(&items, &fighters(&items), 5, (false, false))
        };
        assert_eq!(why("turn 2", "Ghoul B 9300/9300 +target", "Miyuki LB100% 1108/1108 60"), None);
        assert_eq!(why("turn 2", "Ghoul B 9300/9300 +target", "Miyuki LB100% 433/1108 60").as_deref(), Some("Miyuki has only 433/1108 HP"));
        assert_eq!(why("turn 6", "Ghoul B 7000/9300", "Miyuki LB100% 1108/1108 60").as_deref(), Some("turn 6 and ghoul b still has 7000/9300 HP"));
        let long = items(&["turn 6", "Ghoul B 7000/9300", "Miyuki LB100% 1108/1108 60"]);
        assert_eq!(hard(&long, &fighters(&long), 30, (false, false)), None, "the wait for a limit burst");
        assert_eq!(why("turn 6", "Ghoul B 900/9300", "Miyuki LB100% 1108/1108 60"), None, "as good as won");
        let helped = |unit: &str, revive, heal| hard(&items(&["turn 2"]), &fighters(&items(&[unit])), 5, (revive, heal)).is_none();
        let (low, dying, down) = ("Rain LB0% 300/1000 9", "Rain LB0% 100/1000 9", "Rain LB0% 0/1000 9");
        assert_eq!([helped(low, false, true), helped(low, true, false), helped(low, false, false), helped(dying, true, true)], [true, true, false, false]);
        assert_eq!([helped(down, true, false), helped(down, false, true)], [true, false]);
    }

    #[test]
    fn tough_enemies_meet_the_best_skills() {
        let menu = |l: &[&str]| skills(&items(&[&["mp 99"], l].concat()));
        let menus: HashMap<String, Vec<Skill>> = [
            ("Santa Roselia 1564", menu(&["Celestial Healing Restore HP and cure poison +LB", "Cura Restore HP for all allies mp 7 white 3", "Regen Gradually restore HP for one ally mp 3 white 4"])),
            ("Kefka 1756", menu(&["Wings of Ruin Damage and reduce all elemental resistance for all enemies +LB", "Blizzara Ice damage to all enemies mp 9 black 3", "Biora Dark damage and poison all enemies mp 12 black 5"])),
            ("Xiao 2286", menu(&["Kick Damage all enemies mp 9", "Power Break Damage and reduce ATK for one enemy mp 7"])),
        ].map(|(n, m)| (n.to_string(), m)).into();
        let used = |roselia: &str, foes: &[&str], turn: u32, banned: &str| {
            let team = fighters(&items(&[roselia, "Kefka LB100% 1756/1756 10 cmd=attack", "Xiao LB0% 2286/2286 87 cmd=attack"]));
            let foes = enemies(&items(foes));
            tactic(&team, &menus, &foes, turn, &[banned.to_string()]).into_iter().map(|(i, k)| menus[&team[i].name][k].text.split(' ').next().unwrap().to_string()).collect::<Vec<_>>()
        };
        let (well, hurt) = ("Santa Roselia LB0% 1564/1564 95 cmd=attack", "Santa Roselia LB0% 900/1564 95 cmd=attack");
        assert_eq!(used(well, &["Ghoul A 9300/9300", "Ghoul B 9300/9300"], 2, ""), ["wings", "kick"], "the MP do not reach for Biora");
        assert_eq!(used(hurt, &["Ghoul A 9300/9300", "Ghoul B 9300/9300"], 1, "no limit bursts"), ["cura", "power", "blizzara"]);
        let team = |roselia: &str| fighters(&items(&[roselia, "Kefka LB100% 1756/1756 10 cmd=attack"]));
        let full = "Santa Roselia LB100% 900/1564 95 cmd=attack";
        assert_eq!(used(full, &["Ghoul A 9300/9300"], 2, ""), ["celestial", "wings"]);
        assert_eq!(used(full, &["Ghoul A 9300/9300", "Ghoul B 9300/9300"], 2, "no limit bursts"), ["cura", "blizzara", "kick"], "spells while the gauges are kept");
        assert_eq!((heal(&team(well), &menus, &[]), heal(&team(hurt), &menus, &[])), (None, Some((0, 1))));
        assert_eq!(used(hurt, &["Ghoul A 9300/9300"], 2, "no magic"), ["wings"], "one enemy is struck, not kicked");
        let hard = |foe: &str, turn: u32| tough(&enemies(&items(&[foe])), &fighters(&items(&[well, "Xiao LB0% 2286/2286 87"])), turn);
        assert!(sturdy(9300, &fighters(&items(&[well]))) && !sturdy(2000, &fighters(&items(&[well]))));
        assert!(!hard("Shark 3200/3200", 1) && !hard("Shark 3200/3200", 2) && hard("Shark 3200/3200", 3) && hard("Ghoul 9300/9300", 1));
    }

    #[test]
    fn an_ally_who_is_down_or_stone_is_brought_back() {
        let menu = |l: &[&str]| skills(&items(&[&["mp 99"], l].concat()));
        let menus = HashMap::from([
            ("Santa Roselia 1564".to_string(), menu(&["Cura Restore HP for all allies mp 7 white 3", "Esunaga Cure poison, blind, and petrification for all allies mp 21 white 6", "Stona Cure stone for one ally mp 5 white 3", "Raise Revive one ally from being KO'd mp 12 white 4"])),
            ("Rain 900".to_string(), menu(&["Barrier Boost resistance to poison and stone for all allies mp 5"])),
        ]);
        let team = |rain: &str| fighters(&items(&["Santa Roselia LB0% 1500/1564 95 cmd=attack", rain, "Cecil LB5% 100/900 9 cmd=attack"]));
        let used = |rain: &str, ender| mend(&team(rain), &menus, &[], ender).iter().map(|(i, s)| format!("{i} {} {}", s.text.split(' ').next().unwrap(), whom(&s.text, &team(rain)).unwrap().name)).collect::<Vec<_>>();
        assert_eq!(used("Rain LB5% 500/900 petrify 9", None), ["0 stona Rain 900", "0 esunaga Rain 900"]);
        assert_eq!(used("Rain LB5% 0/900 9", None), ["0 raise Rain 900"]);
        assert_eq!(used("Rain LB5% 0/900 petrify 9", None)[..2], ["0 raise Rain 900", "0 stona Rain 900"], "the dead first");
        assert_eq!(used("Rain LB5% 0/900 9", Some(0)), [""; 0]);
        assert_eq!(used("Rain LB5% 500/900 poison 9 cmd=attack", None), [""; 0]);
        let acted = |roselia: &str| help(&fighters(&items(&[roselia, "Rain LB5% 270/900 9 cmd=attack", "Cecil LB5% 0/900 9"])), &menus, &[]);
        assert_eq!(acted("Santa Roselia LB0% 1500/1564 95"), (true, true), "she has acted in this turn");
        assert_eq!([acted("Santa Roselia LB0% 1500/1564 6"), acted("Santa Roselia LB0% 0/1564 95"), acted("Santa Roselia LB0% 9/1564 petrify 95")], [(false, false); 3]);
        let hurt = fighters(&items(&["Santa Roselia LB0% 1500/1564 95 cmd=attack", "Rain LB5% 0/900 9"]));
        assert_eq!(heal(&hurt, &menus, &[]), None, "nobody heals the dead");
        assert_eq!(whom("cure restore hp for one ally", &team("Rain LB5% 500/900 9")).unwrap().name, "Cecil 900");
    }

    #[test]
    fn who_cannot_revive_now_leaves_it_to_another() {
        let units = "1 100 1200 Rosa LB0% 800/800 60 cmd=attack\n2 400 1200 Rain LB5% 0/900 9\n3 700 1200 Lid LB0% 700/700 50 cmd=attack\n";
        let battle = format!("EncountBattleScene 900 1600\n0 450 300 Hornet 50/130 +target\n{units}4 700 1540 auto\n");
        let menu = |raise: &str| format!("BattleAbilityMenuScene 900 1600\n0 450 200 mp 60\n1 450 400 {raise}\n2 90 1500 list_return\n");
        let raise = "Raise Revive one ally from being KO'd mp 12 white 4";
        let (first, second, target) = (menu(&format!("~{raise}")), menu(raise), format!("BattleMagicTargetSelectScene 900 1600\n{units}"));
        let turn = |rosa: &str, lid: &str| {
            let screen = std::cell::RefCell::new(battle.clone());
            let next = [("s 100 1200 350", first.clone()), ("s 700 1200 950", second.clone()), ("Key(4)", battle.clone()), ("t 450 400", target.clone()), ("t 400 1200", battle.clone())];
            let (mut s, asked) = crate::fake::game(&battle, move |cmd| {
                if let Some((_, page)) = next.iter().find(|n| cmd.contains(n.0)) {
                    *screen.borrow_mut() = page.clone();
                }
                screen.borrow().clone()
            });
            let own = |unit: &str, raise: &str| (unit.to_string(), skill(raise).into_iter().collect());
            let mut q = Quest { menus: HashMap::from([own("Rosa 800", rosa), own("Lid 700", lid), own("Rain 900", "")]), ..Quest::new("", vec!["use white magic".into()]) };
            s.turn(&mut q, false);
            assert_eq!(q.wants[0].left, 0, "it counts for the objective");
            let asked = asked.borrow();
            asked.iter().flat_map(|a| a.split(';')).filter(|c| ["s ", "t ", "x ", "Key"].iter().any(|w| c.starts_with(w))).map(String::from).collect::<Vec<_>>()
        };
        let (rosa, lid, cast) = ("s 100 1200 350 1200 200", "s 700 1200 950 1200 200", ["t 450 400", "t 400 1200", "t 700 1200", "x 100 1200 0"]);
        assert_eq!(turn(raise, raise), [&[rosa, "Key(4)", lid], &cast[..]].concat());
        assert_eq!(turn("", &raise.replace("12", "20")), [&[lid, "Key(4)", lid, "Key(4)", lid], &cast[..]].concat(), "a kept menu with an old cost is read again");
        assert_eq!(turn("", ""), [&[rosa, "Key(4)", lid, "Key(4)", rosa, "Key(4)", lid], &cast[..]].concat(), "kept menus without the spell are read again before the end");
        let opens = |screen: String| {
            let (mut s, asked) = crate::fake::game(&screen.clone(), move |_| screen.clone());
            s.turn(&mut Quest { menus: HashMap::new(), ..Quest::new("", Vec::new()) }, false);
            let asked = asked.borrow();
            asked.iter().any(|a| a.contains("s 100"))
        };
        let well = battle.replace("0/900 9", "900/900 9");
        let two = well.replace("4 700 1540 auto", "4 700 300 Wasp 40/40\n5 700 1540 auto");
        assert_eq!([opens(well), opens(two.replace("Encount", "Wave")), opens(two)], [false, false, true], "menus open for several enemies on a map");
    }

    #[test]
    fn attacks_chain_by_the_frames_of_the_solver() {
        let names = |l: &[&str]| l.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let solve = |q: &str| match q {
            "unit Miyuki / unit Kefka" => "100003806 unit Miyuki / 206001706 unit Kefka\nx @62 @0: 5 hits chain 4 spark 1 x1.45 x2.75 peak x2.90\n",
            "unit Alice Half-Nightmare / unit Kefka" => "7 unit Alice/Half-Nightmare / 206001706 unit Kefka\nx @0 @9: 5 hits\n",
            "unit Miyuki / unit Dark / unit Kefka" => "100003806 unit Miyuki / 8 unit Dark Fina / 206001706 unit Kefka\nx @1 @2 @3: 9 hits\n",
            "unit Mams / unit Miyuki / unit Kefka" | "unit Mams / unit Kefka" => "!no attack named 'unit Mams'\n",
            _ => "!agent error: timeout\n",
        }.to_string();
        assert_eq!(chained(&names(&["Miyuki", "Kefka"]), solve), Some(vec![62, 0]));
        assert_eq!(chained(&names(&["Alice Half-Nightmare", "Kefka"]), solve), Some(vec![0, 9]));
        assert_eq!(chained(&names(&["Miyuki", "Dark", "Kefka"]), solve), Some(vec![62, 0, 0]), "another unit");
        assert_eq!(chained(&names(&["Mams", "Miyuki", "Kefka"]), solve), Some(vec![0, 62, 0]), "an unknown name");
        assert_eq!(chained(&names(&["Mams", "Kefka"]), solve), Some(vec![0, 2]), "one alone has no chain");
        assert_eq!(chained(&names(&["Rain", "Fina"]), solve), None, "no answer");
        let list = items(&["Ifrit 21 lv", "Miyuki lv 80", "Mams 116 hp 2282 mp 98 atk 900 def 200 mag 90 spr 150", "lv Dark Fina 12", "Big Joe 9 hp 900 mp 9 atk 9 def 9 mag 9 spr 9", "Paladin Sylvie lv 120", "friend Lan 200 friendpoint +10 hp 24552 mp 1680 atk 1150 def 9 mag 9 spr 9"]);
        let of = |row: usize| helper(&list, &list[row].3);
        assert_eq!([of(2), of(4), of(6)], [("Mams", "Miyuki"), ("Big Joe", "Dark Fina"), ("Lan", "Paladin Sylvie")].map(|(p, u)| Some((p.into(), u.into()))));
        let team = fighters(&items(&["Rain LB9% 9/9 9 cmd=attack", "Alice/Half-Nightmare LB9% 9/9 9 cmd=attack", "Rain LB9% 8/8 9 cmd=attack"]));
        assert_eq!(units(&team.iter().collect::<Vec<_>>(), "Rain\nKefka"), ["Rain", "Alice Half-Nightmare", "Kefka"], "a player with the name of a unit");
        assert_eq!(fighters(&items(&["Rain LB9% 9/9 9 cmd=attack", "Fina LB9% 9/9 9 cmd=guard"])).iter().map(|f| f.strikes).collect::<Vec<_>>(), [true, false]);
    }

    #[test]
    fn an_esper_is_evoked_when_its_gauge_is_full() {
        let menu = |l: &[&str]| skills(&items(&[&["Anet 9/9", "Kefka", "mp 99"], l, &["list_return"]].concat()));
        let menus: HashMap<String, Vec<Skill>> = [
            ("Kefka 1756", menu(&["Wings of Ruin Damage all enemies +LB", "~Lunatic Voice (can't evoke) Deal water damage and put all Siren enemies to sleep", "Biora Dark damage and poison all enemies mp 12", "black 5", "Drain Drain HP from one enemy mp 5 black 4"])),
            ("Miyuki 1681", menu(&["Mugen Damage all enemies +LB", "Hellfire Deal fire damage to all Ifrit enemies", "Hide Allow caster to escape battle for a set number of turns mp 0"])),
            ("Rain 2200", menu(&["Hellfire Deal fire damage to all Ifrit enemies"])),
        ].map(|(n, m)| (n.to_string(), m)).into();
        let team = fighters(&items(&["Kefka LB100% 1756/1756 90 cmd=attack", "Miyuki LB100% 1681/1681 90 cmd=attack", "Rain LB0% 2200/2200 90 cmd=attack"]));
        let evoke = |who: &str| Want { need: Need::Evoke(who.into()), left: 1 };
        assert_eq!(skill("Lunatic Voice Deal water damage and put all Siren enemies to sleep").as_ref(), Some(&menus["Kefka 1756"][1]), "the same when it can be evoked");
        assert_eq!(plan(&[evoke("siren")], &team, &menus, &[]), [(0, 1)]);
        assert_eq!(plan(&[evoke("ifrit")], &team[..2], &menus, &[]), [(1, 1)]);
        assert_eq!(impossible(&[evoke("golem")], &team, &menus), Some(&evoke("golem")));
        let fills = |orbs: u32, w: Want| filling(orbs, &[w], &team, &menus);
        assert_eq!([fills(9, evoke("siren")), fills(10, evoke("siren")), fills(0, evoke("golem")), fills(0, Want { left: 0, ..evoke("siren") })], [true, false, false, false]);
        assert_ne!(menus_kept("#Kefka 1756\nbiora dark damage and poison all enemies mp 12\n")["Kefka 1756"][0], menus["Kefka 1756"][2], "without its kind it is another skill, so `prepare` does not find it and forgets the old menu");
        let water = Want { need: Need::Element("water".into()), left: 1 };
        assert_eq!(plan(std::slice::from_ref(&water), &team, &menus, &[]), [], "an esper is not spent on another objective");
        assert_eq!(tactic(&team, &menus, &enemies(&items(&["Ghoul A 9300/9300", "Ghoul B 9300/9300"])), 2, &["no limit bursts".into()]), [(0, 2)], "nor on tough enemies");
        assert_eq!(fillers(&team, &menus, &[]), [], "a spell has one hit");
        let edgar = fighters(&items(&["Kefka LB100% 1756/1756 90 cmd=attack", "Edgar LB9% 670/670 30 cmd=attack"]));
        let menus = HashMap::from([("Edgar 670".to_string(), menu(&["Tools Damage all enemies +LB", "Chainsaw Damage all enemies mp 12", "Auto Crossbow Damage all enemies mp 3"]))]);
        assert_eq!(fillers(&edgar, &menus, &[]), [(1, 2)], "the cheapest");
        let menus = HashMap::from([
            ("Edgar 670".to_string(), menu(&["Auto Crossbow Damage all enemies mp 3"])),
            ("Xiao 900".to_string(), menu(&["Kick Damage all enemies mp 9"])),
            ("Rosa 800".to_string(), menu(&["Cura Restore HP for all allies mp 7 white 3", "Tornado Kick Damage all enemies mp 4"])),
        ]);
        let turn = |rosa: &str, xiao: &str, many| light(&fighters(&items(&["Edgar LB9% 670/670 30 cmd=attack", xiao, rosa])), &menus, &[], many);
        let (well, hurt, rich, poor) = ("Rosa LB0% 800/800 60 cmd=attack", "Rosa LB0% 400/800 60 cmd=attack", "Xiao LB9% 900/900 90 cmd=attack", "Xiao LB9% 900/900 89 cmd=attack");
        assert_eq!(turn(well, rich, true), [(0, 0), (1, 0), (2, 1)]);
        assert_eq!(turn(well, poor, true), [(0, 0), (2, 1)], "nine MP are much now");
        assert_eq!(turn(hurt, poor, true), [(2, 0), (0, 0)], "who heals does not strike");
        assert_eq!((turn(hurt, rich, false), turn(well, rich, false)), (vec![(2, 0)], vec![]), "one enemy");
    }

    #[test]
    fn a_menu_that_still_closes_is_waited_for_also_after_the_choice_of_an_ally() {
        let menu = "BattleAbilityMenuScene 900 1600\n0 450 300 mp 18\n";
        let target = "BattleMagicTargetSelectScene 900 1600\n0 200 1200 Rain LB5% 5/9 18\n1 600 1200 Lasswell LB5% 9/9 20\n";
        let battle = "WaveBattleScene 900 1600\n0 700 1540 menu\n";
        let (mut s, asked) = crate::fake::script(menu, &[target, menu, battle]);
        s.ally("cure");
        assert_eq!(*asked.borrow(), ["d 60 300", "m;t 200 1200;d 250 6000 1500", "d 60 300"], "who lacks HP");
        assert!(s.fights());
    }

    #[test]
    fn an_exploration_is_walked_to_its_end() {
        let zone = |at: &str, list: &str| format!("MapScene 900 1600\n0 1 1 minimap\nmap {at}: {list}\n");
        let mut walk = Walk::default();
        let next = |screen: &str, walk: &mut Walk| {
            let (map, at, here) = things(screen).unwrap();
            let to = walk.next(&map, at, &here);
            to.iter().for_each(|t| *walk.tried.get_mut(&(map.clone(), t.clone())).unwrap() += 1);
            to.map(|t| format!("{} {},{}", t.0, t.1 .0, t.1 .1))
        };
        let start = zone("83x120 at 60,9", "chest 65,41; exit 48,61; exit 12,104");
        assert_eq!(next(&start, &mut walk).as_deref(), Some("chest 65,41"));
        let start = zone("83x120 at 60,9", "exit 48,61; exit 12,104; obj 1,1");
        assert_eq!(next(&start, &mut walk).as_deref(), Some("exit 48,61"));
        // A small room: what is beside the party is an item of the screen.
        let room = "MapScene 900 1600\n0 1 1 exit 12,20\n1 1 1 locked chest 14,12\nmap 29x32 at 12,19\n";
        walk.came = Some(("29x32".into(), ("exit".into(), (12, 20))));
        assert_eq!([0; 2].map(|_| next(room, &mut walk).unwrap()), ["locked chest 14,12", "exit 12,20"]);
        assert_eq!(next(&start, &mut walk).as_deref(), Some("exit 12,104"));
        // An exit that is too far away to be named is still known as used.
        assert_eq!(next(&zone("83x120 at 12,100", "exit 12,104"), &mut walk).as_deref(), Some("exit 12,104"));
        assert_eq!(walk.tried[&("83x120".to_string(), ("exit".to_string(), (48, 61)))], 1);
        let end = zone("71x62 at 27,14", "goal 37,37; exit 27,13; harvest 47,35");
        walk.came = Some(("71x62".into(), ("exit".into(), (27, 13))));
        assert_eq!(next(&end, &mut walk).as_deref(), Some("harvest 47,35"));
        assert_eq!(next(&zone("71x62 at 47,35", "goal 37,37; exit 27,13"), &mut walk).as_deref(), Some("goal 37,37"), "all else is done");
        let parted = zone("71x62 at 47,35", "goal 37,37; exit 27,13");
        assert_eq!([0; 2].map(|_| next(&parted, &mut walk).unwrap()), ["goal 37,37", "exit 27,13"], "no way to the goal from here");
    }

    #[test]
    fn the_companion_counts_where_the_objective_says_so() {
        let page = |last: &[&str]| items(&[&["6 ls None", "Rain lv 60", "Kefka lv 61", "leader", "no esper", "Companion", "Items"], last].concat());
        let (helped, alone) = (page(&["Potion x 6", "Lan 200", "Guardian of the Underworld Chow lv 120"]), page(&["None", "Potion x 6"]));
        assert!(party_fits(&helped, "party of 3 or less (companion included)", false));
        assert!(!party_fits(&helped, "party of 2 or less (companion included)", false) && party_fits(&alone, "party of 2 or less (companion included)", false));
        assert!(party_fits(&helped, "party of 2 or less", false) && !party_fits(&helped, "party of 1 or less", false));
        assert!(party_fits(&helped, "party of 3 or more (companion included)", false) && !party_fits(&alone, "party of 3 or more (companion included)", false));
        assert!(party_fits(&helped, "guardian of the underworld chow in party (companion included)", false) && !party_fits(&helped, "guardian of the underworld chow in party", false));
        assert!(party_fits(&helped, "party of 2 or less (companion included)", true), "without the companion it would do");
        assert!(party_fits(&helped, "rain in party", false) && !party_fits(&helped, "lasswell in party", false));
    }

    #[test]
    fn an_objective_takes_only_what_counts_for_it() {
        for text in ["blizzara ice damage to all enemies mp 9", "fira deal ice magic damage to all enemies", "deal fire and ice damage to one enemy", "reduce fire resistance and deal ice physical damage to one enemy"] {
            assert!(deals(text, "ice"), "{text}");
        }
        for text in ["boost ice damage of lb, abilities, and magic for all allies", "attack and boost ice damage", "deal fire damage and reduce ice resistance of one enemy", "ice resistance up"] {
            assert!(!deals(text, "ice"), "{text}");
        }
        let forbids = |goal: &str, label: &str| banned(&[goal.to_string()], &skill(label).unwrap());
        assert!(forbids("no recovery magic", "Cura Restore HP for all allies mp 7 white 3") && !forbids("no recovery magic", "Banish Deal light damage to one enemy mp 3 white 2"));
        assert!(forbids("use no more than 1 limit bursts", "Kick Damage one enemy +LB") && !forbids("use no more than 5 items", "Kick Damage one enemy +LB"));
    }

    #[test]
    fn ailments_do_not_hide_a_fighter() {
        let page = items(&["turn 2", "Ochu 340/850 sleep 2t +target", "Hornet A 50/130", "evoke gauge 6/10", "Cecil LB50% 1549/2088 poison 82 cmd=attack"]);
        assert_eq!(enemies(&page).iter().map(|e| (e.name.as_str(), e.hp, e.target)).collect::<Vec<_>>(), [("ochu", 340, true), ("hornet a", 50, false)]);
        let team = fighters(&items(&["Rain LB5% 0/900 9", "Kefka LB5% 300/1700 9", "Xiao LB5% 900/2000 9"]));
        assert_eq!(neediest(&team).map(|f| f.name.as_str()), Some("Kefka 1700"), "nobody heals the dead");
        assert_eq!(enemies(&items(&["King\u{2019}s Eye 9/9"]))[0].name, "king's eye");
        assert!(Need::Skill("sword king's slash".into()).met(&skill("Sword King\u{2019}s Slash Damage one enemy mp 9").unwrap()));
        assert_eq!(fighters(&page).iter().map(|f| (f.name.as_str(), f.mp)).collect::<Vec<_>>(), [("Cecil 2088", 82)]);
    }

    #[test]
    fn libra_is_cast_only_when_no_other_spell_is_there() {
        let team = fighters(&items(&["Cecil LB10% 432/432 18 cmd=attack"]));
        let cast = |spells: &[&str]| {
            let menu = skills(&items(&[&["mp 18"], spells].concat()));
            plan(&[Want { need: Need::Magic("".into()), left: 1 }], &team, &HashMap::from([("Cecil 432".to_string(), menu)]), &[])
        };
        assert_eq!(cast(&["Libra Reveal the stats of one enemy mp 1 white 1", "Cure Restore HP to one ally mp 3 white 1"]), [(0, 1)]);
        assert_eq!(cast(&["Libra Reveal the stats of one enemy mp 1 white 1"]), [(0, 0)]);
    }

    #[test]
    fn the_page_of_libra_is_closed_before_the_battle_goes_on() {
        let battle = "WaveBattleScene 900 1600\n0 700 1540 menu\n";
        let (mut s, asked) = crate::fake::script(crate::tests::LIBRA_PAGE, &[battle]);
        s.ally("cure");
        assert_eq!((asked.borrow().len(), s.fights()), (1, true));
    }

    #[test]
    fn an_exploration_is_walked_by_the_plan_of_the_agent() {
        let map = "MapScene 900 1600\n0 98 1510 menu\nmap 9x9 at 1,1\n";
        let (mut s, asked) = crate::fake::script(map, &[
            "stop c1 no 5 6,1 | chest at 6,1\nstop g1:8,8 no 9 8,8 | goal at 8,8\n",
            "EncountBattleScene 900 1600\n0 700 1540 menu\n",
            "stop c1 no 5 6,1 | chest at 6,1\nstop g1:8,8 no 9 8,8 | goal at 8,8\n",
            "> Potion obtained.\nMapScene 900 1600\n0 98 1510 menu\nmap 9x9 at 5,1\n",
            "stop g1:8,8 no 9 8,8 | goal at 8,8\n",
            "!asks\n> A hostile presence.\nMapScene 900 1600\n0 450 1200 »A hostile presence.\n1 300 1400 Yes\n2 600 1400 No\n",
            "stop g1:8,8 no 9 8,8 | goal at 8,8\n",
            "> The end.\nMissionResultScene 900 1600\n0 450 1500 Next\n",
        ]);
        let mut walk = Walk::default();
        assert!(s.explore(&mut walk) && s.fights());
        s.keep(map);
        assert!(s.explore(&mut walk) && s.screen.contains("hostile"));
        s.keep(map);
        assert!(s.explore(&mut walk) && results(&s.screen));
        assert_eq!(asked.borrow()[2..], ["tour keys goal", "visit ask ask 6,1;d 250 6000 1500", "tour keys goal c1", "visit ask ask 8,8;d 250 6000 1500", "tour keys goal c1", "visit ask ask 8,8;d 250 6000 1500"], "the chest again after the fight, the goal after its boss");
    }

    #[test]
    fn a_fight_on_the_way_ends_at_the_map() {
        let result = "EncountBattleScene 900 1600\n0 450 200 battle_result\n";
        let map = "MapScene 900 1600\n0 98 1510 menu\n1 98 900 townmenu\n";
        let (mut s, asked) = crate::fake::script(result, &[map, map]);
        std::fs::write(cached("quest"), "Earth Shrine\n").unwrap();
        s.fight();
        assert_eq!((asked.borrow().len(), s.screen.as_str()), (2, map));
        assert!(cached("quest").exists(), "the quest of `play` is not over");
        let (mut s, asked) = crate::fake::script("PictureTutoScene 900 1600\n0 855 261 [tuto_close_btn]\n", &[map]);
        s.fight();
        assert!(asked.borrow()[0].contains("t 855 261"), "a page of help over the fight is closed");
        let list = "DungeonScene 900 1600\n0 450 500 ★0/3 Earth Shrine - Exit energy 5 battles 3 difficulty 10\n1 90 270 return\n";
        let (mut s, asked) = crate::fake::script(result, &[list, list]);
        s.fight();
        assert_eq!((asked.borrow().len(), s.screen.as_str()), (2, list), "the next quest is not begun");
    }

    #[test]
    fn a_turn_does_what_is_left_with_the_best_skill() {
        let team = fighters(&items(&["turn 1", "Hornet A 130/130 +target", "Lasswell LB100% 432/432 18 cmd=attack", "Rain LB40% 502/502 18 cmd=attack", "Cecil LB100% 9/9 5"]));
        assert_eq!(team.iter().map(|f| (f.name.as_str(), f.lb, f.mp, f.ready)).collect::<Vec<_>>(), [("Lasswell 432", 100, 18, true), ("Rain 502", 40, 18, true), ("Cecil 9", 100, 5, false)]);
        let menu = |l: &[&str]| skills(&items(&[&["Gigantoad 195/195", "Rain", "mp 18"], l, &["list_return"]].concat()));
        let menus = HashMap::from([
            ("Lasswell 432".to_string(), menu(&["Blade Flash Deal ice damage to one enemy +LB", "Blizzard Ice damage to one enemy mp 3 black 1"])),
            ("Rain 502".to_string(), menu(&["~Flame Sword (LB gauge low) Deal fire damage to one enemy +LB", "Fira Fire damage to all enemies mp 9 black 3", "Fire Fire damage to one enemy mp 3 black 1"])),
        ]);
        assert_eq!(menus["Lasswell 432"][1], Skill { text: "blizzard ice damage to one enemy mp 3 black 1".into(), lb: false, esper: false, mp: 3, magic: "black".into() });
        let want = |need, left| Want { need, left };
        let burst = want(Need::LimitBurst, 1);
        // The same line keeps the gauges for an enemy that has to fall to a limit burst.
        let burst_banned = ["no limit bursts".to_string()];
        assert_eq!(plan(&[want(Need::Element("ice".into()), 1)], &team, &menus, &burst_banned), [(0, 1)], "a spell where bursts are forbidden");
        assert_eq!(menus_kept(&menus_text(&menus)), menus, "kept for the next quest");
        assert_eq!(plan(&[burst.clone(), want(Need::Element("ice".into()), 1)], &team, &menus, &[]), [(0, 0)], "one skill for both");
        assert_eq!(plan(&[burst.clone(), want(Need::Skill("fire".into()), 1)], &team, &menus, &[]), [(0, 0), (1, 2)], "Fire is not Fira");
        assert_eq!(plan(&[want(Need::Magic("white".into()), 1)], &team, &menus, &[]), []);
        assert_eq!(plan(&[want(Need::Magic("".into()), 3)], &team, &menus, &[]).len(), 2, "one action for each unit");
        assert_eq!(plan(&[want(Need::LimitBurst, 0)], &team, &menus, &[]), []);
        let (fire, white) = (want(Need::Element("fire".into()), 1), want(Need::Magic("white".into()), 1));
        assert_eq!(impossible(&[fire.clone(), white.clone()], &team[..2], &menus), Some(&white), "nobody has white magic");
        assert_eq!(impossible(&[fire], &team[..2], &menus), None);
        assert_eq!(impossible(&[white], &team, &menus), None, "the menu of Cecil is not known yet");
        let kill = |burst| want(Need::Kill("siren".into(), burst), 1);
        assert_eq!(impossible(&[kill(true), kill(false)], &team[..2], &menus), None);
        let two = [want(Need::Kill("unei".into(), true), 1), want(Need::Kill("doga".into(), false), 1)];
        let next = |wants: &[Want], foes: &[&str]| {
            let (kill, prey) = hunted(wants, enemies(&items(foes)));
            (kill.map(|k| k.0), prey.map(|e| e.name))
        };
        assert_eq!(next(&two, &["Doga 500/500", "Hornet 9/9"]), (Some("doga".into()), Some("doga".into())), "the one that is here");
        assert_eq!(next(&two, &["Hornet 9/9"]), (Some("unei".into()), None));
        assert_eq!(next(&two[..0], &["Doga 500/500"]), (None, None));
        let area = |foes: &[&str]| far(&two, &enemies(&items(foes)), &team);
        assert!(area(&["Doga 5000/9000", "Hornet 9/9"]) && area(&["Hornet 9/9"]));
        assert!(!area(&["Doga 300/9000"]) && !area(&["Doga 5000/9000", "Unei 300/9000"]), "each of them counts");
        assert_eq!([only(&team, &menus, Some(true)), only(&team, &menus, Some(false)), only(&team, &menus, None)], [Some(0), None, None], "one gauge is full, two have spells");
        let healer = HashMap::from([("Cecil 9".to_string(), menu(&["Moon's Protection Boost DEF and SPR for all allies +LB", "Blizzard Ice damage to one enemy mp 9 black 1"]))]);
        assert_eq!(impossible(&[kill(true)], &team[2..], &healer), Some(&kill(true)), "a limit burst that does not strike");
        assert_eq!(impossible(&[kill(false)], &team[2..], &healer), Some(&kill(false)), "5 MP are too few");
    }
}
