//! `play`: quests from their list to the reward, with their objectives. Everything is read from the
//! screen, so it also works where the save is on a server. It uses no lapis or continues, an item
//! only for an objective, and stops at any question that it does not know.

use super::*;
use crate::tour::{places, Tries};
use std::collections::HashSet;
use std::time::Instant;

mod auto;
mod held;
mod orbs;
mod salvo;
pub mod turn;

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
    /// The enemy of this name falls like that.
    Kill(String, How),
}

/// What has to bring an enemy down.
#[derive(Clone, Copy, Debug, PartialEq)]
enum How { Burst, Magic, Esper }

impl How {
    /// Whether an objective is met by the way when an enemy is brought down like that. One for a certain esper or kind
    /// of magic may not be.
    fn meets(self, need: &Need) -> bool {
        match (self, need) {
            (How::Burst, Need::LimitBurst) => true,
            (How::Magic, Need::Magic(kind)) => kind.is_empty(),
            (How::Esper, Need::Evoke(who)) => who.is_empty(),
            _ => false,
        }
    }
}

/// What an objective asks for.
#[derive(Debug, PartialEq)]
enum Goal { Free, Do(Want), Party { least: usize, most: usize }, Member(String), Unknown }

/// Where a unit takes its commands; the last one is a fight on a map.
const BATTLES: [&str; 3] = ["WaveBattle", "RaidBattle", "EncountBattle"];

const ELEMENTS: [&str; 8] = ["fire", "ice", "lightning", "water", "wind", "earth", "light", "dark"];

const ESPERS: [&str; 22] = [
    "siren", "ifrit", "shiva", "carbuncle", "diabolos", "golem", "ramuh", "titan", "tetra sylphid", "odin", "lakshmi", "leviathan", "alexander", "phoenix", "bahamut", "fenrir", "anima", "asura", "kokuryu",
    "marlboro", "bismarck", "garuda",
];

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
            "a limit burst" => want(Need::Kill(who, How::Burst), 1),
            "magic" => want(Need::Kill(who, How::Magic), 1),
            "an esper" => want(Need::Kill(who, How::Esper), 1),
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
    // "Magic", "black magic 3 or more times", "magic 8 times or more", but not "Magic Shot" or "Magic Break".
    let times = |next: &str| next.is_empty() || next.trim_start().starts_with(|c: char| c.is_ascii_digit());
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
pub fn plain(s: &str) -> String {
    s.replace('\u{2019}', "'").to_lowercase()
}

/// Does the party on the page before a quest fit this objective? The units stand before "Companion";
/// behind it stands "None" when nobody helps. `alone`: as if nobody helped.
fn party_fits(items: &Items, line: &str, alone: bool) -> bool {
    let (own, rest) = items.split_at(items.iter().position(|i| i.3 == "Companion").unwrap_or(items.len()));
    let own: Vec<String> = own.iter().filter(|i| i.3.contains(" lv ")).map(|i| plain(&i.3)).collect();
    let helped = !alone && !rest.is_empty() && !rest.iter().any(|i| i.3 == "None");
    // "Party of 5 or less" means the companion too: more than five own units there never are. With less it may not.
    let counts = line.contains("companion included") || line.starts_with("party of 5 or less");
    let helper = |who: &str| rest.iter().any(|i| plain(&i.3).trim_start_matches("lv ").starts_with(who));
    match goal(line) {
        Goal::Party { least, most } => (least..=most).contains(&(own.len() + (helped && counts) as usize)),
        Goal::Member(who) => own.iter().any(|t| t.starts_with(&who)) || helped && counts && helper(&who),
        _ => true,
    }
}

/// Ailments with which a unit takes no command.
const HELPLESS: [&str; 7] = ["paralysis", "sleep", "petrify", "stop", "confusion", "charm", "berserk"];

/// A unit in its panel: "Rain LB88% 433/474 sleep 2t 17 cmd=attack". Its name has the most HP behind
/// it, as a companion may have the name of a unit. `strikes`: its command is the ordinary attack.
#[derive(Clone, Debug, PartialEq)]
struct Fighter { at: (f32, f32), name: String, lb: u32, hp: u32, most: u32, mp: u32, ready: bool, strikes: bool, stone: bool, confused: bool, helpless: bool }

fn fighters(items: &Items) -> Vec<Fighter> {
    let one = |i: &(usize, f32, f32, String)| {
        let (name, rest) = i.3.split_once(" LB")?;
        let (lb, rest) = rest.split_once("% ")?;
        let mut w = rest.split_whitespace();
        let (hp, most) = w.next()?.split_once('/')?;
        let mp = w.filter_map(|m| m.parse().ok()).last().unwrap_or(0);
        Some(Fighter { at: (i.1, i.2), name: format!("{name} {most}"), lb: lb.parse().ok()?, hp: hp.parse().ok()?, most: most.parse().ok()?, mp, ready: i.3.contains(" cmd="), strikes: i.3.ends_with(" cmd=attack"), stone: i.3.contains(" petrify"), confused: i.3.contains(" confusion"), helpless: HELPLESS.iter().any(|a| i.3.contains(&format!(" {a}"))) })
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

/// Whether a skill cures what this ally has: stone or confusion.
fn cures(skill: &str, f: &Fighter) -> bool {
    let what = |ill: bool, words: &[&str]| ill && words.iter().any(|w| skill.contains(w));
    skill.contains("cure ") && (what(f.stone, &["stone", "petrif"]) || what(f.confused, &["confus"])) && ["one ally", "all allies"].iter().any(|w| skill.contains(w))
}

/// The ally for whom a skill is.
fn whom<'a>(skill: &str, team: &'a [Fighter]) -> Option<&'a Fighter> {
    team.iter().find(|f| cures(skill, f) || f.hp == 0 && revives(skill)).or_else(|| neediest(team))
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

/// Between the rows of two casts of one unit in one turn.
const AND: &str = " && ";

impl Skill {
    /// Two casts, which count as one skill. They need a row of the menu that allows them (`doubles`).
    fn both(a: &Skill, b: &Skill) -> Skill {
        Skill { text: format!("{}{AND}{}", a.text, b.text), lb: false, esper: false, mp: a.mp + b.mp, magic: a.magic.clone() }
    }

    fn casts(&self) -> Vec<Skill> {
        self.text.split(AND).filter_map(skill).collect()
    }

    /// Of which kinds of magic this skill lets its unit use two in one turn: "enable white or green magic to be used twice ..". No
    /// kind = of any.
    fn doubles(&self) -> Option<Vec<&str>> {
        let before = self.text.split_once("twice in one turn")?.0.rsplit_once(" magic ")?.0;
        Some(before.rsplit(|c: char| !c.is_alphabetic()).take_while(|w| !["enable", "use"].contains(w)).filter(|w| !["", "or", "and"].contains(w)).collect())
    }

    /// Whether it lets its unit use both of them.
    fn allows(&self, a: &Skill, b: &Skill) -> bool {
        self.doubles().is_some_and(|kinds| [a, b].iter().all(|s| !s.magic.is_empty() && (kinds.is_empty() || kinds.contains(&&*s.magic))))
    }
}

fn skills(items: &Items) -> Vec<Skill> {
    entries(items).into_iter().map(|e| e.1).collect()
}

/// The same with the label of each on the page. The kind of a long spell stands in a row of its own:
/// "Biora Dark damage and poison all enemies mp 12", "black 5".
fn entries(items: &Items) -> Vec<(&str, Skill)> {
    let from = choices(items).unwrap_or(items.len());
    // Where the list goes over its edge, the kind of a spell can stand there without its row: not the kind of the one above.
    let kind = |at: usize| items.get(at + 1).filter(|k| (k.2 - items[at].2).abs() < 75.0).map(|i| i.3.as_str()).filter(|l| is_kind(l));
    // The MP of the unit, over which a row lies there, can stand in the middle of it: "Water 147 Water damage .. mp 3", or
    // before it.
    let own = items[..from].last().map_or(String::new(), |mp| mp.3.replacen("mp", "", 1) + " ");
    (from..items.len()).filter_map(|at| {
        let label = items[at].3.as_str();
        let end = label.rfind(" mp ").or(label.rfind("+LB")).unwrap_or(label.len());
        let clean = format!(" {}", label[..end].trim_start_matches('~')).replacen(&own, " ", 1).trim_start().to_string() + &label[end..];
        Some((label, skill(&kind(at).map_or(clean.clone(), |k| format!("{clean} {k}")))?))
    }).collect()
}

/// The kinds of magic.
const KINDS: [&str; 3] = ["black", "white", "green"];

/// "black 5"
fn is_kind(words: &str) -> bool {
    words.split_once(' ').is_some_and(|(kind, level)| KINDS.contains(&kind) && level.parse::<u32>().is_ok())
}

fn skill(label: &str) -> Option<Skill> {
    let text = plain(&row_of(label));
    let (lb, cost) = (text.ends_with("+lb"), text.rsplit_once(" mp ").map_or("", |c| c.1).to_string());
    let mut cost = cost.split_whitespace();
    let mp = cost.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    // The kind of a spell stands behind what is left of a row that was cut at the edge of the list.
    let cut = text.rmatch_indices(' ').nth(1).is_some_and(|(at, _)| is_kind(&text[at + 1..]));
    let esper = !lb && !cut && !text.contains(" mp ") && ["enem", "allies", "ally"].iter().any(|w| text.contains(w));
    (lb || esper || mp > 0 || text.contains("twice in one turn")).then(|| Skill { lb, esper, mp, magic: cost.next().filter(|k| KINDS.contains(k)).unwrap_or("").into(), text })
}

/// The menus as they are kept between quests: the name of a unit after '#', then its skills. A unit
/// that has gained HP has a new name, so a new level is read anew.
fn menus_text(menus: &HashMap<String, Vec<Skill>>) -> String {
    menus.iter().filter(|m| !m.1.is_empty()).map(|(name, skills)| format!("#{name}\n{}", skills.iter().map(|s| format!("{}\n", s.text)).collect::<String>())).collect()
}

fn menus_kept(text: &str) -> HashMap<String, Vec<Skill>> {
    let one = |part: &str| {
        let (name, rows) = part.split_once('\n')?;
        let mut all = Vec::new();
        collect(&mut all, rows.lines().filter_map(skill).collect()); // some were kept with pieces of rows
        Some((name.to_string(), all))
    };
    text.split('#').filter_map(one).collect()
}

/// Where they are kept. An older file "menus" has only the first page of each, "skills" some with the kind of another spell, and
/// "skill-lists" no skill for two casts.
const KEPT: &str = "skill-rows";

fn kept_menus() -> HashMap<String, Vec<Skill>> {
    menus_kept(&std::fs::read_to_string(cached(KEPT)).unwrap_or_default())
}

/// The name of a skill and what it does, without what it costs.
fn without_cost(s: &Skill) -> &str {
    if s.lb { s.text.trim_end_matches("+lb").trim_end() } else { s.text.rsplit_once(" mp ").map_or(&s.text, |t| t.0) }
}

/// Whether the first is the second one with the MP of the unit before it, as older versions kept some: "170 Biora ..".
fn numbered(a: &Skill, b: &Skill) -> bool {
    let rest = a.text.split_once(' ').filter(|(n, _)| n.parse::<u32>().is_ok()).map(|t| t.1);
    rest.is_some_and(|rest| rest.starts_with(&b.text) || b.text.starts_with(rest))
}

/// Whether the first is only a piece of the second one, whose row was cut at the edge of the list: "Silence mp 5" and "Chance of
/// silencing one enemy", which looks like the row of an esper.
fn piece(a: &Skill, b: &Skill) -> bool {
    let name = !a.esper && a.lb == b.lb && a.mp == b.mp && without_cost(b).strip_prefix(without_cost(a)).is_some_and(|rest| rest.starts_with(' '));
    numbered(a, b) || !numbered(b, a) && (name || a.esper && b.text.contains(&format!(" {}", a.text)))
}

/// Whether the first is the second one without its kind.
fn part(a: &Skill, b: &Skill) -> bool {
    a.magic.is_empty() && !b.magic.is_empty() && b.text.strip_prefix(a.text.as_str()).is_some_and(|rest| rest.starts_with(' '))
}

/// The row of a skill on the page: whether it is grey, and where it is.
fn row_of_skill(items: &Items, skill: &Skill) -> Option<(bool, (f32, f32))> {
    let label = entries(items).into_iter().find(|e| e.1 == *skill || part(&e.1, skill))?.0;
    items.iter().find(|i| i.3 == label).map(|i| (label.starts_with('~'), (i.1, i.2)))
}

/// Add what this page of a menu has. The kind of a spell can be missing at the edge of a page ("fira .. mp 9", and on the
/// next page "fira .. mp 9 black 2"): then the whole one counts.
fn collect(all: &mut Vec<Skill>, page: Vec<Skill>) {
    for s in page {
        if !all.iter().any(|a| *a == s || part(&s, a) || piece(&s, a)) {
            all.retain(|a| !part(a, &s) && !piece(a, &s));
            all.push(s);
        }
    }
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
            Need::Skill(name) => !s.text.contains("twice in one turn") && s.text.strip_prefix(name.as_str()).is_some_and(|rest| rest.starts_with(' ')),
        }
    }
}

/// Do the objectives forbid this skill: "no limit bursts", "no magic", "no white magic"?
fn banned(goals: &[String], s: &Skill) -> bool {
    // "no poison" is no objective of a quest, `without_poison` adds it.
    let no = |what: &str| goals.iter().any(|g| g.starts_with(&format!("no {what}")));
    // "Use no more than 1 limit bursts": none, unless one is needed.
    let bursts = |few: bool| goals.iter().any(|g| g.starts_with("use ") && g.contains("limit burst") && g.starts_with("use no more than") == few);
    let few = bursts(true) && !bursts(false);
    let heals = || ["restore", "recover", "revive", "cure "].iter().any(|w| s.text.contains(w));
    // Magic is no ability, nor is an esper: there are quests with "No abilities" and "Use black magic".
    no("abilities") && !s.lb && !s.esper && s.magic.is_empty() || no("poison") && poisons(s) || if s.lb { few || no("limit bursts") } else { !s.magic.is_empty() && (no("magic") || no(&s.magic) || no("recovery magic") && heals()) }
}

/// Whether a skill can poison enemies. That takes a part of all their HP each turn, also of one that has to fall to
/// something else, or must not fall yet.
fn poisons(s: &Skill) -> bool {
    s.text.contains("poison") && s.text.contains("enem") && !s.text.contains("cure")
}

/// The units whose menus are known that can poison an enemy, with what: "Edgar (bio blaster)".
pub fn poisoners() -> Vec<String> {
    // The name of a skill ends where the game's words for its effect begin.
    let told = |w: &str| ["deal", "damage", "chance", "inflict", "poison", "physical", "magic", "attack"].contains(&w) || ELEMENTS.contains(&w);
    let name = |s: &Skill| s.text.split(' ').enumerate().take_while(|(n, w)| *n == 0 || !told(w)).map(|w| w.1).collect::<Vec<_>>().join(" ");
    let mut all: Vec<String> = kept_menus().iter().filter_map(|(unit, menu)| {
        let skills: Vec<String> = menu.iter().filter(|s| poisons(s)).map(name).collect();
        (!skills.is_empty()).then(|| format!("{} ({})", unit.rsplit_once(' ').map_or("", |n| n.0), skills.join(", ")))
    }).collect();
    all.sort();
    all.dedup();
    all
}

/// These objectives, and no skill that poisons.
fn without_poison(goals: &[String]) -> Vec<String> {
    goals.iter().cloned().chain(["no poison".to_string()]).collect()
}

/// Who does what in this turn for the objectives that are left: index of the fighter and of its skill.
fn plan(wants: &[Want], team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, goals: &[String]) -> Vec<(usize, usize)> {
    let mut left: Vec<Want> = wants.to_vec();
    let mut busy = Vec::new();
    loop {
        // The skill that meets most of what is left; of equal ones the cheapest that does not poison.
        let options = team.iter().enumerate().filter(|(i, f)| f.ready && !busy.iter().any(|(b, _)| b == i)).flat_map(|(i, f)| {
            let own = menus.get(&f.name).map_or(&[][..], |m| m);
            own.iter().enumerate().filter(move |(_, s)| !banned(goals, s) && if s.lb { f.lb >= 100 } else { s.mp <= f.mp }).map(move |(k, s)| (i, k, s))
        });
        let worth = |s: &Skill| left.iter().filter(|w| w.left > 0 && w.need.met(s)).count();
        // Libra opens a page of its own, which takes time.
        let best = options.filter(|(.., s)| worth(s) > 0).max_by_key(|(.., s)| (worth(s), !s.text.starts_with("libra"), !poisons(s), std::cmp::Reverse(s.mp)));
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

/// Who can bring back an ally that is down, turned to stone or confused, with what: the dead first, then the cheapest
/// skill. A confused one strikes the party.
/// Not the unit `ender`.
fn mend(team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, goals: &[String], ender: Option<usize>) -> Vec<(usize, Skill)> {
    let down = team.iter().any(|f| f.hp == 0);
    let mut able = options(team, menus, goals, &|s| down && revives(&s.text) || team.iter().any(|f| cures(&s.text, f)));
    let skill = |o: &(usize, usize, u32)| &menus[&team[o.0].name][o.1];
    able.retain(|o| ender != Some(o.0));
    able.sort_by_key(|o| (!(down && revives(&skill(o).text)), o.2));
    chosen(team, menus, able.iter().map(|o| (o.0, o.1)).collect())
}

fn cheap(f: &Fighter, s: &Skill) -> bool {
    s.mp <= 5 || s.mp * 10 <= f.mp
}

/// Those who can act in this fight, the weakest first; also who has acted in this turn. A strong unit that was just
/// revived is not the weakest because it is the only one that is left.
fn weak(team: &[Fighter]) -> Vec<usize> {
    let mut all: Vec<usize> = (0..team.len()).filter(|i| team[*i].hp > 0 && !team[*i].helpless).collect();
    all.sort_by_key(|i| team[*i].most);
    all
}

/// Whether everybody who can act may still do so in this turn.
fn whole(team: &[Fighter]) -> bool {
    team.iter().all(|f| f.ready || f.hp == 0 || f.helpless)
}

/// The place of the companion in this team. In a battle it has the name of its player; an own unit of that name stands
/// before it. `kept`: its player and its unit.
fn helper_at(team: &[Fighter], kept: &str) -> Option<usize> {
    let player = kept.lines().next()?;
    team.iter().rposition(|f| f.name.rsplit_once(' ').is_some_and(|n| n.0 == player))
}

/// The same with the companion that was chosen last.
fn helper_now(team: &[Fighter]) -> Option<usize> {
    helper_at(team, &std::fs::read_to_string(cached("companion")).unwrap_or_default())
}

/// What to use in an ordinary turn beside attacks: somebody heals when somebody needs it, and `many` enemies get
/// skills on all of them that cost next to nothing.
fn light(team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, goals: &[String], many: bool) -> Vec<(usize, usize)> {
    let mut plan: Vec<(usize, usize)> = heal(team, menus, goals).into_iter().collect();
    let fits = |(i, k): &(usize, usize)| cheap(&team[*i], &menus[&team[*i].name][*k]) && plan.iter().all(|p| p.0 != *i);
    let strikes: Vec<_> = fillers(team, menus, goals).into_iter().filter(|o| many && fits(o)).collect();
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

/// Twice the spell that this unit shall use, when it has a skill for that and the MP.
fn doubled(f: &Fighter, menus: &HashMap<String, Vec<Skill>>, goals: &[String], skill: Skill) -> Skill {
    let can = menus.get(&f.name).is_some_and(|menu| menu.iter().any(|row| row.allows(&skill, &skill) && !banned(goals, row)));
    if can && hits(&skill) && skill.mp * 2 <= f.mp { Skill::both(&skill, &skill) } else { skill }
}

/// Who fills the gauge of the espers, with what: each hit on each enemy can give an orb, however weak
/// it is. Physical skills on all enemies have the most hits, and the cheap ones leave the enemies alive.
fn fillers(team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, goals: &[String]) -> Vec<(usize, usize)> {
    let strikes = options(team, menus, goals, &|s| !s.lb && s.magic.is_empty() && s.text.contains("all enemies") && ["damage", "attack"].iter().any(|w| s.text.contains(w)));
    (0..team.len()).filter_map(|i| strikes.iter().filter(|o| o.0 == i).min_by_key(|o| o.2)).map(|o| (o.0, o.1)).collect()
}

/// Does the fight have to fill the gauge of the espers first? Not for one that nobody carries, which
/// `play .. anyway` allows.
fn filling(orbs: u32, wants: &[Want], team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, goals: &[String]) -> bool {
    orbs < 10 && wants.iter().any(|w| w.left > 0 && matches!(w.need, Need::Evoke(_) | Need::Kill(_, How::Esper)) && impossible(std::slice::from_ref(w), team, menus, goals).is_none())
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

/// Whether a skill brings an enemy down like that, with a full gauge and MP.
fn ends(s: &Skill, how: How, goals: &[String]) -> bool {
    hits(s) && match how {
        // "Use no more than 1 limit burst" does not forbid the one that is asked for.
        How::Burst => s.lb && (!poisons(s) || goals.iter().all(|g| g != "no poison")),
        How::Magic => !s.magic.is_empty() && !banned(goals, s),
        How::Esper => s.esper,
    }
}

/// With what a unit can bring down an enemy as it is asked for. An esper needs the full gauge too.
fn shot(f: &Fighter, menus: &HashMap<String, Vec<Skill>>, how: How, goals: &[String]) -> Option<Skill> {
    let fit = |s: &&Skill| ends(s, how, goals) && match how {
        How::Burst => f.lb >= 100,
        How::Magic => s.mp <= f.mp,
        How::Esper => true,
    };
    menus.get(&f.name)?.iter().filter(fit).max_by_key(|s| s.mp).cloned()
}

/// The unit that alone can bring the end which is asked for now (see `shot`); `end`: None = no such enemy is here.
fn only(team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, end: Option<How>, goals: &[String]) -> Option<usize> {
    let mut able = (0..team.len()).filter(|i| team[*i].ready && end.is_some_and(|how| shot(&team[*i], menus, how, goals).is_some()));
    able.next().filter(|_| able.next().is_none())
}

/// Frames between the hits that fill the gauge of the espers: each hit counts, and a chain only takes more HP. (The limit
/// gauges want the hits on one frame.)
const ORBS: u32 = 45;

/// How hard a turn may strike an enemy that must not fall yet, the hardest first.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, Eq, Ord)]
enum Blow {
    Everybody,
    /// Cheap skills with many hits, all on one frame: that fills the limit gauges best for the HP that it takes. Without
    /// such skills the two weakest attack.
    Volley,
    /// As many of a volley as the enemy surely stands: also one of them fills the gauges better than an attack.
    Part,
    /// The weakest unit alone.
    Weakest,
}

/// The HP of a unit on average: a measure for what a party can do.
fn mean(team: &[Fighter]) -> u32 {
    team.iter().map(|f| f.most).sum::<u32>() / team.len().max(1) as u32
}

/// The hardest blow that leaves an enemy more than `limit` percent of its HP, or a volley that leaves it anything.
/// `took`: the most HP that a turn of everybody and a volley have taken, and some more; before that is known a careful guess
/// counts, for everybody four times a volley.
fn blow(hp: u32, most: u32, team: &[Fighter], took: [u32; 2], limit: u32) -> Blow {
    let after = |took: u32, guess: u32| u64::from(hp.saturating_sub(if took > 0 { took } else { guess }));
    if after(took[0] / 2 * 3, if took[1] > 0 { took[1].saturating_mul(6) } else { 12 * mean(team) }) * 100 > u64::from(most) * u64::from(limit) {
        Blow::Everybody
    } else if after(took[1] / 4 * 5, 3 * mean(team)) > 0 {
        Blow::Volley
    } else {
        Blow::Weakest
    }
}

/// Whether twice the careful guess about everybody (see `blow`) leaves an enemy more than half of its HP.
fn far_off(foe: &Enemy, team: &[Fighter]) -> bool {
    foe.hp.saturating_sub(24 * mean(team)) > foe.most / 2
}

/// How many percent of its HP an enemy has at most when the blow comes that is to bring it down. Limit bursts are kept
/// until they are sure to do it: one that leaves it alive leaves all gauges empty. Five `together` in one chain take more than
/// fewer.
fn limit(how: How, together: usize) -> u32 {
    match how {
        How::Burst if together >= 5 => 60,
        How::Burst => 45,
        _ => 50,
    }
}

/// So many turns the limit gauges are filled with less than a volley.
const GENTLE: u32 = 3;

/// Whether an enemy still has too much HP for that blow. `reach`: what all limit bursts together surely take, when that is
/// known. `together`: so many limit bursts can come now.
fn held(prey: &Enemy, team: &[Fighter], how: How, reach: Option<u32>, together: usize) -> bool {
    match reach.filter(|_| how == How::Burst) {
        Some(reach) => prey.hp > reach,
        None => sturdy(prey.hp, team) && u64::from(prey.hp) * 100 > u64::from(prey.most) * u64::from(limit(how, together)),
    }
}

/// The objectives for what is to bring an enemy down: when it could live on after it (it is not `frail`), poison would take
/// it from the others.
fn clean_end(goals: &[String], frail: bool) -> Vec<String> {
    if frail { goals.to_vec() } else { without_poison(goals) }
}

/// How many of these units have a full gauge and may use it.
fn full(team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, goals: &[String]) -> u32 {
    team.iter().filter(|f| f.ready && f.lb >= 100 && menus.get(&f.name).is_some_and(|m| m.iter().any(|s| s.lb && !banned(goals, s)))).count() as u32
}

/// How many of these units can fill a gauge and use it: more bursts than that cannot come together.
fn bursters(team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, goals: &[String]) -> u32 {
    let filled: Vec<Fighter> = team.iter().filter(|f| f.hp > 0).map(|f| Fighter { ready: true, lb: 100, ..f.clone() }).collect();
    full(&filled, menus, goals)
}

/// How many limit bursts are still asked for.
fn bursts(wants: &[Want]) -> u32 {
    wants.iter().filter(|w| w.need == Need::LimitBurst).map(|w| w.left).sum()
}

/// The names of the enemies that have to fall in a certain way, and did not yet.
fn kills(wants: &[Want]) -> impl Iterator<Item = (&String, How)> {
    wants.iter().filter(|w| w.left > 0).filter_map(|w| if let Need::Kill(who, how) = &w.need { Some((who, *how)) } else { None })
}

/// The next of them, one that is here before one that is still to come, and that enemy.
fn hunted(wants: &[Want], foes: Vec<Enemy>) -> (Option<(String, How)>, Option<Enemy>) {
    let here = kills(wants).find(|(who, _)| foes.iter().any(|e| e.name.contains(who.as_str())));
    let kill = here.or_else(|| kills(wants).next()).map(|(who, how)| (who.clone(), how));
    let prey = kill.as_ref().and_then(|(who, _)| foes.into_iter().find(|e| e.name.contains(who.as_str())));
    (kill, prey)
}

/// The hardest blow that is safe for half of the HP of an enemy when the companion takes part. A volley, in which it does
/// not, tells nothing about that.
fn blow_of_all(foe: &Enemy, team: &[Fighter], took: [u32; 2]) -> Blow {
    let everybody = if took[0] > 0 { took[0] } else { 8 * mean(team) };
    blow(foe.hp, foe.most, team, [everybody, took[1]], 50)
}

/// Are all enemies that have to fall in a special way so far from their end that a blow of everybody on everybody
/// does not take one of them?
fn far(wants: &[Want], foes: &[Enemy], team: &[Fighter], took: [u32; 2]) -> bool {
    kills(wants).all(|(who, _)| foes.iter().filter(|e| e.name.contains(who.as_str())).all(|e| blow_of_all(e, team, took) == Blow::Everybody))
}

/// What is left and none of these units can do, once all their menus are known.
fn impossible<'a>(wants: &'a [Want], team: &[Fighter], menus: &HashMap<String, Vec<Skill>>, goals: &[String]) -> Option<&'a Want> {
    let known: Option<Vec<&Vec<Skill>>> = team.iter().map(|f| menus.get(&f.name)).collect();
    let known = known?;
    let some = |fit: &dyn Fn(&Skill) -> bool| known.iter().any(|m| m.iter().any(fit));
    let can = |need: &Need| match need {
        Need::LimitBurst | Need::Item(_) => true,
        Need::Kill(_, How::Magic) => team.iter().any(|f| shot(f, menus, How::Magic, goals).is_some()), // the MP may be gone
        need => some(&|s| able(need, s, goals)),
    };
    wants.iter().find(|w| w.left > 0 && !can(&w.need))
}

/// The units in the party on the page before a quest, with their levels: "Edgar lv 60". They stand before "Companion".
fn own(items: &Items) -> impl Iterator<Item = (&str, &str)> {
    items.iter().take_while(|i| i.3 != "Companion").filter_map(|i| i.3.split_once(" lv "))
}

fn party(items: &Items) -> Vec<&str> {
    own(items).map(|u| u.0).collect()
}

/// The levels of these units together.
fn levels(items: &Items) -> u32 {
    own(items).filter_map(|u| u.1.parse::<u32>().ok()).sum()
}

/// Whether a kept menu is that of a unit with this name.
fn is_of(menu: &str, unit: &str) -> bool {
    menu.rsplit_once(' ').is_some_and(|m| m.0 == unit)
}

/// What no unit of the party on the page before a quest can do, as far as their menus are known from earlier battles. None
/// when one of them is not known, or nothing is missing. An esper that the page shows may be a new one.
fn lacking<'a>(wants: &'a [Want], page: &Items, menus: &HashMap<String, Vec<Skill>>, goals: &[String]) -> Option<&'a Want> {
    let skills: Vec<Vec<&Skill>> = party(page).iter().map(|unit| menus.iter().filter(|m| is_of(m.0, unit)).flat_map(|m| m.1).collect()).collect();
    if skills.is_empty() || skills.iter().any(|s| s.is_empty()) {
        return None;
    }
    // "Ifrit 18" or "Ifrit 18 lv": those of the party, and that of the companion.
    let carried = |who: &str| {
        page.iter().filter_map(|i| i.3.strip_suffix(" lv").unwrap_or(&i.3).rsplit_once(' ')).any(|(name, level)| {
            level.parse::<u32>().is_ok() && if who.is_empty() { ESPERS.contains(&plain(name).as_str()) } else { plain(name) == who }
        })
    };
    let shown = |need: &Need| match need {
        Need::Item(_) => true,
        Need::Evoke(who) => carried(who),
        Need::Kill(_, How::Esper) => carried(""),
        _ => false,
    };
    wants.iter().find(|w| !shown(&w.need) && !skills.iter().flatten().any(|s| able(&w.need, s, goals)))
}

/// What `play .. steal` asks for.
fn theft() -> Want {
    Want { need: Need::Skill("steal".into()), left: 1 }
}

/// Whether this skill can do it at all, with full gauges and MP.
fn able(need: &Need, s: &Skill, goals: &[String]) -> bool {
    match need {
        Need::Kill(_, how) => ends(s, *how, goals),
        need => !banned(goals, s) && need.met(s),
    }
}

/// `play .. plan`: each objective, and who can do it of the units whose menus are known.
fn outlook(goals: &[String], menus: &HashMap<String, Vec<Skill>>) -> Vec<String> {
    let who = |need: &Need| {
        let mut names: Vec<&str> = menus.iter().filter(|m| m.1.iter().any(|s| able(need, s, goals))).filter_map(|m| m.0.rsplit_once(' ')).map(|n| n.0).collect();
        names.sort();
        names.dedup();
        if names.is_empty() { "nobody whose menu is known".to_string() } else { names.join(", ") }
    };
    goals.iter().map(|g| format!("{g}: {}", match goal(g) {
        Goal::Free => "nothing to do".into(),
        Goal::Unknown => "NOT COVERED".into(),
        Goal::Party { .. } | Goal::Member(_) => "the party decides".into(),
        Goal::Do(Want { need: Need::Item(_), .. }) => "from the item set of the party".into(),
        Goal::Do(w) => who(&w.need),
    })).collect()
}

/// Whether another wave has come after turn `last`: the turns are counted from 1 in each. `acted`: somebody did something
/// in that turn. When it goes on, as for a unit that was just revived, the others have no command any more.
fn new_wave(last: u32, acted: bool, turn: u32, team: &[Fighter]) -> bool {
    turn < last || turn == 1 && last == 1 && acted && whole(team)
}

/// How many waves `i quest` tells for this quest: "Earth Shrine - Exit: 5NRG 3 battles 10 rank exp". Quests of several
/// places can share a name, so the row of the list counts first (`listed_waves`).
fn waves(name: &str, told: &str) -> u32 {
    let row = told.lines().map(plain).find_map(|l| l.strip_prefix(&plain(name))?.strip_prefix(": ").map(String::from));
    row.and_then(|r| r.split_once(" battles")?.0.rsplit(' ').next()?.parse().ok()).unwrap_or(0)
}

/// The same from the row of the list that was opened last, of which the name and the row are kept.
fn seen_waves(name: &str, listed: &str) -> Option<u32> {
    listed.split_once('\n').filter(|l| plain(l.0) == plain(name)).and_then(|l| listed_waves(l.1))
}

/// The same from its row in a list of quests: ".. energy 5 battles 3 difficulty 10".
fn listed_waves(row: &str) -> Option<u32> {
    row.split_once(" battles ")?.1.split(' ').next()?.parse().ok()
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

/// The esper that a companion should carry: the one that has to be evoked, else any ("") that brings an enemy down.
fn esper(wants: &[Want]) -> Option<&str> {
    let of = |w: &'_ Want| match &w.need {
        Need::Evoke(who) if !who.is_empty() => 2,
        Need::Evoke(_) | Need::Kill(_, How::Esper) => 1,
        _ => 0,
    };
    let want = wants.iter().max_by_key(|w| of(w)).filter(|w| of(w) > 0)?;
    Some(if let Need::Evoke(who) = &want.need { who } else { "" })
}

/// The ATK in the row of a companion.
fn attack(row: &str) -> Option<u32> {
    row.split_once(" atk ")?.1.split_whitespace().next()?.parse().ok()
}

/// The companion with the most attack, of those whose whole row shows; of those with this esper ("" any),
/// if there are any. The esper stands behind the row: "Ifrit 21 lv".
fn companion<'a>(items: &'a Items, esper: Option<&str>) -> Option<&'a (usize, f32, f32, String)> {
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
        let (frames, _) = tap_frames(taps)?;
        let mut all = vec![0; names.len()];
        known.iter().zip(frames).for_each(|(i, f)| all[*i] = f);
        return Some(all);
    }
    Some(at_once(names.len()))
}

/// Whether the battle asks for the target of a command.
fn asks_whom(screen: &str) -> bool {
    screen.split(' ').next().is_some_and(|scene| scene.contains("TargetSelect"))
}

/// The frames of the line "x @0 @22: 17 hits chain 16 .." of the solver, and what stands behind them.
fn tap_frames(reply: &str) -> Option<(Vec<u32>, &str)> {
    let (taps, told) = reply.lines().next()?.strip_prefix('x')?.split_once(':')?;
    Some((taps.split_whitespace().map(|t| t.strip_prefix('@')?.parse().ok()).collect::<Option<_>>()?, told.trim()))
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

/// The look through all pages of the party, from the first one, for one that fits the objectives: which page was open before,
/// and of each its number and, when it fits, whether its units can do what is asked for as far as their menus are known,
/// whether it fits with a companion, and the levels together.
struct Look { from: u32, all: Vec<(u32, Option<(bool, bool, u32)>)> }

/// The page that was open before such a look, the one that was taken, and the quest: the game opens that page for the next
/// quest too.
const TURNED: &str = "turned";

impl Look {
    /// The page to go back to, when the open one was only taken for the objectives of another quest than this. Asked once for
    /// each quest, also when another party was named: then that one stays.
    fn back(open: u32, quest: &str) -> Option<u32> {
        let kept = std::fs::read_to_string(cached(TURNED)).ok()?;
        let [from, taken, of] = kept.splitn(3, ' ').collect::<Vec<_>>()[..] else { return None };
        if of == quest {
            return None; // it may not have departed
        }
        let _ = std::fs::remove_file(cached(TURNED)); // another page was turned to since, or it is done with
        from.parse().ok().filter(|_| taken.parse() == Ok(open))
    }
}

/// What `play` was asked for.
#[derive(Default)]
pub struct Order { pub name: String, pub all: bool, pub anyway: bool, pub plan: bool, pub steal: bool, pub party: Option<u32> }

/// Take "party 2" out of the words of `play`: the page of the party before a quest. A name can hold "party" too.
pub fn party_word(words: &mut Vec<&str>) -> Option<u32> {
    let (at, number) = (0..words.len()).rev().filter(|i| words[*i] == "party").find_map(|i| Some((i, words.get(i + 1)?.parse().ok()?)))?;
    words.drain(at..at + 2);
    Some(number)
}

/// The number of the open page of the party: "Party 10".
fn page_of_party(items: &Items) -> Option<u32> {
    items.iter().find_map(|i| i.3.strip_prefix("Party ")?.parse().ok())
}

/// Which way to the page of this party: the name of the arrow, None when it is open. The page tells "Party 10".
fn turn_party(items: &Items, wanted: u32) -> Result<Option<&'static str>, String> {
    let open = page_of_party(items).ok_or("play: this page does not tell which party it is")?;
    Ok(match open.cmp(&wanted) {
        std::cmp::Ordering::Less => Some("mini_arrow_r"),
        std::cmp::Ordering::Equal => None,
        std::cmp::Ordering::Greater => Some("mini_arrow_l"),
    })
}

/// `fight`: only the battle that is on is played, up to the map. `waves`: how many there are, 0 = that is not known, None = not asked yet; `wave`: the
/// one that is on, `last`: its turn before this one, `acted`: something was done in it, `stolen`: the one in which something was stolen. `took`: see `blow`;
/// `struck`: the enemy that was struck last, its HP before that, and with which of these. `careful`: how many turns the last wave
/// was only kept alive. `kind`: the enemy for which these count: `rate`: the HP that the own units take for one time ATK²/DEF, 0 = not known yet, `proven`: by a limit burst, and `helper` the
/// companion, None = not asked yet; `aim`: the blow that tells it, `reach`: see `reckon`; `gentle`: how many turns the gauges were
/// filled with less than a volley; `spent`: how many limit bursts brought an enemy down or tried to. `confuses`: an enemy confuses. `no_thief`: it was said that nobody can steal. `no_items`: what the party
/// has none of.
struct Quest { name: String, goals: Vec<String>, wants: Vec<Want>, menus: HashMap<String, Vec<Skill>>, since: Instant, turns: u32, walk: Walk, fresh: bool, met: HashSet<String>, fight: bool, waves: Option<u32>, wave: u32, last: u32, acted: bool, stolen: u32, took: [u32; 2], struck: Option<(String, u32, usize)>, careful: u32, kind: String, rate: f32, proven: bool, helper: Option<f32>, aim: Option<salvo::Aim>, reach: Option<u32>, gentle: u32, spent: usize, confuses: bool, no_thief: bool, no_items: HashSet<String> }

impl Quest {
    fn new(name: &str, goals: Vec<String>) -> Quest {
        let wants = goals.iter().filter_map(|g| if let Goal::Do(w) = goal(g) { Some(w) } else { None }).collect();
        Quest { name: name.into(), goals, wants, menus: kept_menus(), since: Instant::now(), turns: 0, walk: Walk::default(), fresh: false, met: HashSet::new(), fight: false, waves: None, wave: 0, last: u32::MAX, acted: false, stolen: 0, took: [0; 2], struck: None, careful: 0, kind: String::new(), rate: 0.0, proven: false, helper: None, aim: None, reach: None, gentle: 0, spent: 0, confuses: false, no_thief: false, no_items: HashSet::new() }
    }
    /// For `resumed`.
    fn keep_wave(&self) {
        let _ = std::fs::write(cached("wave"), format!("{} {} {}", self.wave, self.last, self.waves.map_or(String::new(), |n| n.to_string())));
    }
    /// What the party on the page before a quest cannot do, as far as its menus are known.
    fn lacks(&self, page: &Items, steal: bool) -> Option<Want> {
        let wants: Vec<Want> = self.wants.iter().cloned().chain(steal.then(theft)).collect();
        lacking(&wants, page, &self.menus, &self.goals).cloned()
    }

    /// What the party on the page before a quest could not do when its menus were seen last. It may have learned it
    /// since: a kept note about this quest and party lets the next try depart, once, and its menus are read anew.
    fn refuses(&mut self, page: &Items, steal: bool) -> Option<Want> {
        let before = std::fs::read_to_string(cached("refused")).unwrap_or_default();
        let _ = std::fs::remove_file(cached("refused"));
        let missing = self.lacks(page, steal)?;
        let note = format!("{}: {}", self.name, party(page).join(", "));
        if note == before {
            self.menus.retain(|menu, _| !party(page).iter().any(|unit| is_of(menu, unit)));
            return None;
        }
        let _ = std::fs::write(cached("refused"), note);
        Some(missing)
    }
    /// The one that was begun last, when a battle is on already: what was done for it is not known.
    /// A battle of the story has no objectives, nor has one that was begun by hand long after it.
    fn begun() -> Quest {
        let file = cached("quest");
        let age = std::fs::metadata(&file).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        let text = std::fs::read_to_string(&file).ok().filter(|_| age.is_some_and(|a| a < Duration::from_secs(3600))).unwrap_or_default();
        Quest::resumed(&text, &std::fs::read_to_string(cached("wave")).unwrap_or_default())
    }
    /// From its name and goals, and from its wave, its turn and the number of its waves as `turn` left them.
    fn resumed(text: &str, wave: &str) -> Quest {
        let mut lines = text.lines();
        let quest = Quest::new(lines.next().unwrap_or("this battle"), lines.map(String::from).collect());
        match wave.split_whitespace().map(|n| n.parse().ok()).collect::<Option<Vec<u32>>>().as_deref() {
            Some(&[wave, last, ref waves @ ..]) => Quest { wave, last, waves: waves.first().copied(), ..quest },
            _ => quest,
        }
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
        if on(self) && order.plan {
            die("play: this page comes after the start page of a quest: go back to it, or to the list, for plan");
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
            if order.plan {
                return;
            }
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
        let mut turned = 0; // pages of the party
        // The page of the party to turn to. When the open one does not fit and none was named, all of them are looked through.
        let (mut party, mut look, mut unfit, mut first): (Option<u32>, Option<Look>, bool, bool) = (order.party, None, false, true);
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
                if scene != "Map" && !places(&self.screen) && quests(&items).is_empty() && idle.elapsed() < Duration::from_secs(3) {
                    self.wait(); // on the way to it
                    continue;
                }
                return String::new();
            }
            if let Some(q) = quest.as_ref().filter(|_| !quests(&items).is_empty() || places(&self.screen) || at("townmenu").is_some()) {
                let missed: Vec<String> = q.wants.iter().filter(|w| w.left > 0).map(|w| format!("{:?}", w.need)).collect();
                let missed = if missed.is_empty() { String::new() } else { format!("; not done: {}", missed.join(", ")) };
                println!("played {}: {} turns, {} s{missed}", q.name, q.turns, q.since.elapsed().as_secs());
                let _ = std::fs::remove_file(cached("quest")); // a battle that is begun by hand is another quest
                return row.unwrap_or_else(|| q.name.clone());
            }
            if order.plan && ["SupportSelect", "ReadyForMission"].contains(&scene.as_str()) {
                die("play: this quest has no page with objectives. It has not begun");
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
                    let _ = std::fs::write(cached("listed"), format!("{}\n{}", q.1, q.0));
                    let at = self.show(&q.0).unwrap_or_else(|| die(&format!("play: {} does not come into view", q.1)));
                    self.tap(at);
                }
                "MissionChallenge" => {
                    let lines = goal_lines(&items);
                    let goals = goals(&lines, &self.dev.agent(&format!("goals {}", lines.join("|").replace(';', " "))));
                    let name = page_name(&items);
                    if order.plan {
                        println!("{name}");
                        outlook(&goals, &kept_menus()).iter().for_each(|l| println!("- {l}"));
                        self.poison_of(&goals).iter().for_each(|l| println!("- {l}"));
                        return name;
                    }
                    let read: Vec<Goal> = goals.iter().map(|g| goal(g)).collect();
                    let unknown: Vec<&str> = read.iter().zip(&goals).filter(|(r, _)| **r == Goal::Unknown).map(|(_, g)| g.as_str()).collect();
                    if !unknown.is_empty() && !order.anyway {
                        die(&format!("play: {name} asks for what I cannot do: {} (play .. anyway plays it without)", unknown.join("; ")));
                    }
                    let _ = std::fs::write(cached("quest"), format!("{name}\n{}", goals.join("\n")));
                    // `plan`, or a try that did not depart, may have seen its row in the list.
                    let waves = std::fs::read_to_string(cached("listed")).ok().and_then(|l| seen_waves(&name, &l));
                    let begun = Quest { waves, ..Quest::new(&name, goals) };
                    begun.keep_wave();
                    quest = Some(begun);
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
                    let number = page_of_party(&items);
                    if std::mem::take(&mut first) {
                        let before = number.and_then(|n| Look::back(n, quest.as_ref().map_or("", |q| &q.name)));
                        party = party.or(before);
                    }
                    if let Some(wanted) = party {
                        if let Some(arrow) = turn_party(&items, wanted).unwrap_or_else(|e| die(&e)) {
                            turned += 1;
                            let to = at(arrow).filter(|_| turned < 60).unwrap_or_else(|| die(&format!("play: there is no way to party {wanted}")));
                            self.tap(to);
                            continue;
                        }
                    }
                    if unfit {
                        die("play: no party fits the objectives: put one together, or play .. anyway");
                    }
                    let bad = |alone: bool| quest.iter().flat_map(|q| &q.goals).find(|g| !order.anyway && !party_fits(&items, g, alone));
                    if let (Some(Look { from, all }), Some(number)) = (look.as_mut(), number) {
                        party = None;
                        if all.last().is_none_or(|last| last.0 < number) {
                            let helped = bad(false).is_none();
                            let able = quest.as_ref().is_none_or(|q| q.lacks(&items, order.steal).is_none());
                            let fits = (helped || bad(true).is_none()) && levels(&items) > 0;
                            all.push((number, fits.then(|| (able, helped, levels(&items)))));
                            if let Some(on) = at("mini_arrow_r") {
                                self.tap(on);
                                continue;
                            }
                        }
                        // The last page stays, or the first one comes again.
                        let fits = all.iter().filter(|p| p.1.is_some()).max_by_key(|p| p.1).map(|p| p.0);
                        match fits {
                            Some(fits) => {
                                println!("play: party {fits} fits the objectives");
                                let _ = std::fs::write(cached(TURNED), format!("{from} {fits} {}", quest.as_ref().map_or("", |q| &q.name)));
                            }
                            None => unfit = true,
                        }
                        (party, look) = (fits.or(Some(*from)), None);
                        continue;
                    }
                    if let Some(g) = bad(false) {
                        if let Some(back) = at("return").filter(|_| !alone && bad(true).is_none()) {
                            alone = true;
                            self.tap(back);
                            continue;
                        }
                        let Some(from) = number.filter(|_| order.party.is_none()) else { die(&format!("play: the party does not fit: {g}")) };
                        println!("play: this party does not fit ({g}): looking through the others");
                        (party, look) = (Some(1), Some(Look { from, all: Vec::new() }));
                        continue;
                    }
                    if let Some(w) = quest.as_mut().filter(|_| !order.anyway).and_then(|q| q.refuses(&items, order.steal)) {
                        die(&format!("play: nobody in this party could do this when I saw their menus: {:?}. Not departed: change the party. If they can do it now, or the companion can, the same command departs", w.need));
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
                    self.turn(q, order);
                }
                "Map" if at("townmenu").is_some() => die("play: this is a town"),
                "Map" if at("Yes").or_else(|| at("Continue")).is_some() => {
                    let asked = items.iter().find(|i| i.3.starts_with('»')).map_or("", |i| i.3.as_str()).to_lowercase().replace("<br>", " ");
                    let q = quest.get_or_insert_with(Quest::begun);
                    // The boss waits behind the hostile presence. After it the map stays open for the rest.
                    q.walk.won |= asked.contains("continue exploring");
                    let answer = match asked.as_str() {
                        a if ["hostile presence", "sense enemies", "key"].iter().any(|w| a.contains(w)) => "Yes",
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

    /// The goal of an exploration has asked whether to leave it, and its boss is beaten: yes, and on to the list of quests.
    pub fn leave(&mut self) {
        let mut quest = Quest::new("the exploration", Vec::new());
        quest.walk.won = true;
        self.one(&Order::default(), &[], Some(quest));
    }

    /// Whether poison works on the enemies that have to fall in a certain way. A quest does not tell which version of them comes.
    fn poison_of(&self, goals: &[String]) -> Vec<String> {
        let wants = Quest::new("", goals.to_vec()).wants;
        if kills(&wants).next().is_none() || self.dev.other().is_none() {
            return Vec::new();
        }
        let of = |who: &String| {
            let hardest = self.monster(who, None).filter(|m| plain(&m.name) == *who)?;
            Some(format!("{who}, in its hardest version: {}", self.poison(&hardest)?))
        };
        kills(&wants).filter_map(|(who, _)| of(who)).collect()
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
        let esper = quest.and_then(|q| esper(&q.wants));
        let rows = self.all_rows();
        let label = &companion(&rows, esper)?.3;
        self.noted_companion(&rows, label)
    }

    /// Bring the row of this companion into view, and keep who it is: in the battle it has another name.
    fn noted_companion(&mut self, rows: &Items, label: &str) -> Option<(f32, f32)> {
        if let Some((player, unit)) = helper(rows, label) {
            let _ = std::fs::write(cached("companion"), format!("{player}\n{unit}"));
            let _ = std::fs::write(cached("strength"), salvo::strength(rows, label).unwrap_or_default());
        }
        self.show(label)
    }

    /// Where a row of the page is, brought into view.
    fn show(&mut self, label: &str) -> Option<(f32, f32)> {
        find_label(&parse_screen(&self.screen), label, true).or_else(|| self.scroll_to(label, true))
    }

    /// The same for just this row: "Ether x 9" may still be out of view while "Turbo Ether x 9" shows.
    fn show_row(&mut self, row: &str) -> Option<(f32, f32)> {
        let find = |items: &Items| items.iter().find(|i| i.3 == row).map(|i| (i.1, i.2));
        find(&parse_screen(&self.screen)).or_else(|| self.pan_to(find))
    }

    pub fn wait(&mut self) {
        self.waiting.get_or_insert_with(Instant::now);
        let out = self.dev.agent("d 300 5000");
        self.accept(out);
    }

    /// One turn: what the objectives need first, then everybody at once.
    fn turn(&mut self, q: &mut Quest, order: &Order) {
        let anyway = order.anyway;
        let items = parse_screen(&self.screen);
        let mut team = fighters(&items);
        let turn = items.iter().find_map(|i| i.3.strip_prefix("turn ")?.parse().ok()).unwrap_or(1);
        q.wave += u32::from(new_wave(q.last, std::mem::take(&mut q.acted), turn, &team));
        q.last = turn;
        if !q.wants.is_empty() {
            q.keep_wave();
        }
        q.confuses |= team.iter().any(|f| f.confused);
        let (kill, prey) = hunted(&q.wants, enemies(&items));
        // Before the enemy that has to fall to a limit burst comes, the gauges are kept for it, and that of the
        // espers for one that has to fall to an esper. Once it was here and is gone, that is over, though another
        // one may come.
        if let (Some((who, _)), Some(_)) = (&kill, &prey) {
            q.met.insert(who.clone());
        }
        let coming = kill.as_ref().is_some_and(|(who, how)| *how == How::Burst && (prey.is_some() || !q.met.contains(who)));
        // The burst that ends it counts too. More of them than that are not kept, but used before.
        let more = coming && q.wants.iter().any(|w| w.need == Need::LimitBurst && w.left > 1);
        let keep = coming && prey.is_none();
        let orbs = items.iter().find_map(|i| i.3.strip_prefix("evoke gauge ")?.split('/').next()?.parse::<u32>().ok()).unwrap_or(0);
        // The wait for a full gauge takes its time, which has passed when the esper was evoked.
        let evokes = q.wants.iter().any(|w| matches!(w.need, Need::Evoke(_) | Need::Kill(_, How::Esper)));
        let turns = if evokes || prey.is_some() || q.careful > 0 { 30 } else { 5 };
        let foes = enemies(&items);
        // What the last blow took.
        if let Some((who, before, kind)) = q.struck.take() {
            let hp = foes.iter().find(|e| e.name == who).map_or(before, |e| e.hp);
            q.took[kind] = q.took[kind].max(before.saturating_sub(hp));
        }
        q.learn(&foes);
        self.solved.take();
        // On a map one fight follows the other: cheap skills on all enemies make them short.
        let many = self.screen.starts_with("EncountBattle") && foes.len() > 1;
        if many || order.steal || team.iter().any(|f| f.stone || f.confused || f.hp * 10 < f.most * 7) {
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
            Need::LimitBurst => (!keep || more) && team.iter().any(|f| f.lb >= 100),
            Need::Kill(..) => prey.is_some(),
            Need::Item(_) => false,
            _ => true,
        };
        let tough = tough(&foes, &team, turn);
        if tough || q.wants.iter().any(usable) {
            self.read_menus(q, &team);
        }
        // What was kept from an earlier quest may be older than a new ability.
        if !q.fresh && impossible(&q.wants, &team, &q.menus, &q.goals).is_some() {
            team.iter().for_each(|f| drop(q.menus.remove(&f.name)));
            q.fresh = true;
            self.read_menus(q, &team);
        }
        for w in q.wants.iter_mut().filter(|w| w.left > 0) {
            let (Need::Item(name), Some(f)) = (&w.need, team.iter_mut().find(|f| f.ready)) else { continue };
            if q.no_items.contains(name) {
                continue;
            }
            if self.item(f, name) {
                (w.left, f.ready) = (w.left - 1, false);
            } else if anyway {
                q.no_items.insert(name.clone()); // it cannot be done, and nothing waits for it
            } else {
                die(&format!("play: the item set of the party has no {name}. Leave the quest (menu) and add it (itemedit on the page of the party), or play .. anyway"));
            }
        }
        if let Some(w) = impossible(&q.wants, &team, &q.menus, &q.goals).filter(|_| !anyway) {
            die(&format!("play: nobody here can do this: {:?}. Leave the quest (menu) and change the party, or play .. anyway", w.need));
        }
        // With `anyway` an enemy that nobody can bring down like that is fought like the others.
        let given_up = |w: &&Want| matches!(&w.need, Need::Kill(who, _) if kill.as_ref().is_some_and(|k| k.0 == *who)) && impossible(std::slice::from_ref(*w), &team, &q.menus, &q.goals).is_some();
        let (kill, prey, keep, coming) = if q.wants.iter().any(|w| given_up(&w)) { (None, None, false, false) } else { (kill, prey, keep, coming) };
        // Somebody brings an ally back, but not the only unit that can bring the end which is asked for. A skill
        // can be shut, for example by silence: then the next one is tried.
        // Before the end can come, as with too much HP or an empty gauge, who brings it does what the others do.
        q.reach = None;
        if let (Some(prey), Some((_, How::Burst))) = (&prey, &kill) {
            self.reckon(q, &team, prey);
        }
        let frail = prey.as_ref().is_some_and(|p| !sturdy(p.hp, &team));
        let together = salvo::together(q, &team);
        let sure = q.reach.is_some() && prey.as_ref().is_some_and(|p| self.salvo(q, &team, p).1 >= p.hp);
        let end = prey.as_ref().zip(kill.as_ref()).map(|(prey, k)| (prey, k.1)).filter(|(prey, how)| {
            let due = if q.reach.is_some() { sure } else { !held(prey, &team, *how, None, together) && (*how != How::Esper || orbs >= 10) };
            due && team.iter().any(|f| f.ready && shot(f, &q.menus, *how, &clean_end(&q.goals, frail || sure)).is_some())
        }).map(|e| e.1);
        let (mut mended, mut tried) = (None, false);
        for _ in 0..2 {
            let ender = self.ender(q, &team, end, frail);
            let menders = if self.calm() { mend(&team, &q.menus, &q.goals, ender) } else { Vec::new() };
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
        if order.steal && !q.no_thief && impossible(&[theft()], &team, &q.menus, &q.goals).is_some() {
            println!("play: nobody here can steal");
            q.no_thief = true;
        }
        if order.steal && q.stolen != q.wave && self.calm() {
            let thief = options(&team, &q.menus, &q.goals, &|s| theft().need.met(s)).into_iter().map(|o| (o.0, o.1)).next();
            for (i, skill) in chosen(&team, &q.menus, thief.into_iter().collect()) {
                if self.cast(q, &team[i], &skill) {
                    done(&mut q.wants, &skill);
                    (team[i].ready, q.stolen) = (false, q.wave);
                }
            }
        }
        // The limit bursts wait for the enemy that has to fall to one. What else is to be done comes
        // before its end, but not from the only unit that can bring it.
        // One that has to fall to magic lets a limit burst pass while it is far from its end.
        let filling = filling(orbs, &q.wants, &team, &q.menus, &q.goals);
        // In the last wave the first of several bursts can end it: they come together, as soon as enough gauges are full.
        let waits = self.waits(q, &team, end, frail);
        // Nobody is poisoned who has to fall in its own way, unless something that is asked for can only be done so.
        let bare = without_poison(&q.goals);
        let shut = |w: &Want, goals: &[String]| impossible(std::slice::from_ref(w), &team, &q.menus, goals).is_some();
        let needed = q.wants.iter().any(|w| !matches!(w.need, Need::Kill(..)) && shut(w, &bare) && !shut(w, &q.goals));
        let may = if prey.is_some() && !needed { &bare } else { &q.goals };
        let asked = bursts(&q.wants).saturating_sub(u32::from(coming)).min(bursters(&team, &q.menus, may));
        let few = waits && full(&team, &q.menus, may) < asked;
        let strong = foes.iter().max_by_key(|e| e.hp).is_some_and(|e| blow_of_all(e, &team, q.took) == Blow::Everybody);
        // More bursts than the one that ends it come before it, or while it has too much HP to fall to them; in the last
        // wave only while it is far from its end, later all of them together (`finish`).
        let early = |p: &Enemy| more && held(p, &team, How::Burst, q.reach, together) && (strong || !waits);
        let save = few && !strong || keep && !more || filling || prey.as_ref().is_some_and(|p| kill.as_ref().is_some_and(|k| k.1 == How::Burst) && !early(p) || !sturdy(p.hp, &team));
        let saving = |save: bool, clean: bool| {
            let goals = if clean { without_poison(&q.goals) } else { q.goals.clone() };
            goals.into_iter().chain(save.then(|| "no limit bursts".to_string())).collect::<Vec<_>>()
        };
        let clean = waits || prey.is_some();
        let (goals, tactics, sparing) = (saving(save, (prey.is_some() || few) && !needed), saving(keep, clean), saving(true, clean));
        // A full gauge is kept for the enemy that has to fall to an esper, like the bursts, until it is hurt enough.
        let kept = kill.as_ref().is_some_and(|(who, how)| *how == How::Esper && prey.as_ref().map_or(!q.met.contains(who), |p| held(p, &team, How::Esper, None, 0)));
        let now: Vec<Want> = q.wants.iter().filter(|w| !(filling || kept) || !matches!(w.need, Need::Evoke(_))).cloned()
            .map(|w| if coming && w.need == Need::LimitBurst { Want { left: w.left.saturating_sub(1), ..w } } else { w }).collect();
        let mut steps = plan(&now, &team, &q.menus, &goals);
        let ender = self.ender(q, &team, end, frail);
        steps.retain(|(i, k)| ender != Some(*i) || q.menus[&team[*i].name][*k].esper);
        // A wave that waits is not poisoned by a second mage. Bursts come together and may end it.
        steps.retain(|(i, k)| {
            let s = &q.menus[&team[*i].name][*k];
            s.lb || !waits || needed || !poisons(s)
        });
        // Where bursts are due, all of it comes on one frame: the first blow can end the wave. Who has something else to do
        // may leave too few of them.
        let mut steps = chosen(&team, &q.menus, steps);
        let due = steps.iter().filter(|(_, s)| s.lb).count() as u32;
        if waits && !strong && due < asked {
            steps.retain(|(_, s)| !s.lb);
        }
        let (shots, steps) = if steps.iter().any(|(_, s)| s.lb) { (steps, Vec::new()) } else { (Vec::new(), steps) };
        for (i, skill) in steps {
            if self.cast(q, &team[i], &skill) {
                done(&mut q.wants, &skill);
                team[i].ready = false;
                if let (Some(prey), Some((_, how))) = (&prey, &kill) {
                    if ends(&skill, *how, &[]) && self.fell(q, prey) {
                        return; // the next call sees who is left
                    }
                }
            }
        }
        if self.calm() && !shots.is_empty() {
            let used: Vec<Skill> = shots.iter().map(|s| s.1.clone()).collect();
            for i in self.together(q, &team, shots, None) {
                team[i].ready = false;
            }
            if let (Some(prey), Some((_, how))) = (&prey, &kill) {
                if used.iter().any(|s| ends(s, *how, &[])) && self.fell(q, prey) {
                    return;
                }
            }
        }
        // What was done may have ended the wave: the next one is for the next call, which counts it.
        let shown = parse_screen(&self.screen);
        let now = shown.iter().find_map(|i| i.3.strip_prefix("turn ")?.parse().ok()).unwrap_or(turn);
        if q.acted && new_wave(turn, true, now, &fighters(&shown)) {
            return;
        }
        let last = self.waits(q, &team, end, frail);
        // The enemy that has to fall may be the last one: the esper comes before its end. When a
        // blow of everybody could take it, or there are no area skills, `finish` fills the gauge with more care.
        let fills = filling && (prey.is_none() || !fillers(&team, &q.menus, &without_poison(&q.goals)).is_empty() && far(&q.wants, &enemies(&shown), &team, q.took));
        if let (Some(prey), Some((_, how)), false) = (prey, kill, fills) {
            // Healing goes on, but not by the only unit that can bring the end.
            let ender = self.ender(q, &team, end, frail);
            self.somebody_heals(q, &mut team, ender);
            // Who has healed may be missed for the bursts that have to come together.
            let last = self.waits(q, &team, end, frail);
            if self.fights() {
                // Near its end each blow may be the last one, so then it is the one that is asked for.
                let prey = enemies(&parse_screen(&self.screen)).into_iter().find(|e| e.name == prey.name).unwrap_or(prey);
                let spare = filling && prey.hp * 3 > prey.most || how == How::Esper && orbs < 10 || last;
                q.careful += u32::from(last && !held(&prey, &team, how, q.reach, salvo::together(q, &team)));
                self.finish(q, &team, &prey, how, spare, if filling || how == How::Esper { ORBS } else { 0 });
            }
            return;
        }
        // What was done for the objectives in this turn has hurt the enemies already.
        let strongest = enemies(&parse_screen(&self.screen)).into_iter().max_by_key(|e| e.hp);
        if let Some(foe) = strongest.filter(|_| last && self.calm()) {
            let blow = blow_of_all(&foe, &team, q.took);
            if blow != Blow::Everybody {
                q.careful += 1;
                self.somebody_heals(q, &mut team, None);
                if self.calm() {
                    self.strike_gently(q, &team, blow, &foe, if fills { ORBS } else { 0 });
                }
                return;
            }
            // Far from its end: an ordinary turn. One for the gauge of the espers tells nothing about such turns.
            q.struck = (!fills && whole(&team) && self.aimed(&foe)).then_some((foe.name, foe.hp, 0));
        }
        // Bursts take more than the turns before have shown.
        let tactics = if last { sparing } else { tactics };
        if fills && self.calm() {
            self.fill(q, &mut team);
        } else {
            let plan = if tough { tactic(&team, &q.menus, &foes, turn, &tactics) } else { light(&team, &q.menus, &tactics, many) };
            let skills = chosen(&team, &q.menus, plan).into_iter().map(|(i, s)| (i, if tough { doubled(&team[i], &q.menus, &tactics, s) } else { s })).collect::<Vec<_>>();
            let held = self.reload(q, &team, &skills, &[]);
            for (i, skill) in skills {
                if self.calm() && !held.contains(&i) {
                    self.prepare(q, &team[i], &skill);
                }
            }
        }
        // The first ones may have ended the wave, and there is talk between waves.
        if !self.calm() || team.iter().all(|f| !f.ready) {
            return;
        }
        q.acted = true;
        self.act(&team, if fills { ORBS } else { 2 }, q.confuses);
    }

    /// The only unit that can bring the end which is asked for now. While the last wave waits, no end comes, and that unit is
    /// free for the rest.
    fn ender(&self, q: &mut Quest, team: &[Fighter], end: Option<How>, frail: bool) -> Option<usize> {
        only(team, &q.menus, end, &clean_end(&q.goals, frail)).filter(|_| !self.waits(q, team, end, frail))
    }

    /// Whether this is the last wave, which must not fall while something is still to be done in it. Not for ever: it may be
    /// out of MP. `frail`: the enemy that has to fall in a certain way would fall to a limit burst now, so these are over: also
    /// what is left of an attack could take it.
    fn waits(&self, q: &mut Quest, team: &[Fighter], end: Option<How>, frail: bool) -> bool {
        let goals = clean_end(&q.goals, frail);
        // Also while the full gauges do not surely end it yet: `finish` waits for that itself.
        let end = end.or(q.reach.map(|_| How::Burst));
        let enders = end.map_or(0, |how| team.iter().filter(|f| f.ready && shot(f, &q.menus, how, &goals).is_some()).count() as u32);
        // The bursts of all come together with the one that brings the end, see `finish`.
        let enders = if end == Some(How::Burst) && enders > 0 { full(team, &q.menus, &goals) } else { enders };
        let by_the_way = |w: &Want| end.is_some_and(|how| how.meets(&w.need) && if how == How::Burst { w.left.min(bursters(team, &q.menus, &goals)) } else { w.left } <= enders.max(1));
        let over = |w: &Want| match &w.need {
            Need::Kill(..) => true,
            Need::Item(name) => q.no_items.contains(name),
            Need::LimitBurst => frail,
            _ => false,
        };
        let open = q.wants.iter().any(|w| w.left > 0 && !over(w) && !by_the_way(w) && impossible(std::slice::from_ref(w), team, &q.menus, &q.goals).is_none());
        if !open || q.careful >= 20 || !self.screen.starts_with("WaveBattle") {
            return false;
        }
        let many = *q.waves.get_or_insert_with(|| waves(&q.name, &self.dev.agent(&format!("ahead;i quest {}", q.name.replace(';', " ")))));
        (1..=q.wave).contains(&many)
    }

    /// Everybody who is ready acts: ordinary attacks on the frames that chain them, commands that were chosen `apart`
    /// frames from each other. `first`: the companion before the others, as an enemy confuses: the strongest unit is
    /// the greatest danger for the party, and may not come to strike for it again.
    fn act(&mut self, team: &[Fighter], apart: u32, first: bool) {
        // Who got a skill or guards has another command now.
        let now = fighters(&parse_screen(&self.screen));
        let (strike, other): (Vec<&Fighter>, Vec<&Fighter>) = team.iter().filter(|f| f.ready).partition(|f| now.iter().any(|n| n.at == f.at && n.strikes));
        let frames = [self.chain(&strike), (0..other.len() as u32).map(|n| apart * n).collect()].concat();
        let companion = helper_now(team).filter(|_| first).map(|i| team[i].at);
        let leads = |f: &Fighter| companion == Some(f.at);
        let wait = if strike.iter().chain(&other).any(|f| leads(f)) { 60 } else { 0 };
        let mut taps: Vec<(u32, (f32, f32))> = strike.iter().chain(&other).zip(frames).map(|(f, t)| (if leads(f) { 0 } else { t + wait }, f.at)).collect();
        if wait > 0 {
            taps.sort_by_key(|t| t.0);
        }
        self.push(Step::Agent(format!("x{}", taps.iter().map(|(t, at)| format!(" {} {} {t}", at.0, at.1)).collect::<String>())));
        self.flush();
    }

    /// These units use these skills in one chain, and so that none that counts for an objective is left out when the first
    /// one ends the wave. Gives who did. `foe`: at whom, when nobody else
    /// strikes in this turn: then it tells what they take.
    fn together(&mut self, q: &mut Quest, team: &[Fighter], skills: Vec<(usize, Skill)>, foe: Option<&Enemy>) -> Vec<usize> {
        let held = self.reload(q, team, &skills, &[]);
        let ready: Vec<(usize, Skill)> = skills.into_iter().filter(|(i, skill)| held.contains(i) || self.prepare(q, &team[*i], skill)).collect();
        if !ready.is_empty() {
            let acts: Vec<(usize, Option<&Skill>)> = ready.iter().map(|(i, skill)| (*i, Some(skill))).collect();
            if !self.fire(q, team, &acts, &[], foe, false) {
                let taps: String = ready.iter().map(|(i, _)| format!(" {} {} 0", team[*i].at.0, team[*i].at.1)).collect();
                self.push(Step::Agent(format!("x{taps}")));
                self.flush();
            }
            q.acted = true;
            ready.iter().for_each(|(_, skill)| done(&mut q.wants, skill));
        }
        ready.into_iter().map(|(i, _)| i).collect()
    }

    /// A blow on an enemy that must not fall yet; `apart`: see `act`.
    fn strike_gently(&mut self, q: &mut Quest, team: &[Fighter], blow: Blow, foe: &Enemy, apart: u32) {
        let able: Vec<usize> = (0..team.len()).filter(|i| team[*i].ready).collect();
        let mut ready = able.clone();
        if ready.is_empty() {
            return; // all did something for the objectives
        }
        q.acted = true;
        if blow == Blow::Weakest {
            return self.weakest(team, &ready.iter().map(|i| &team[*i]).collect::<Vec<_>>());
        }
        // A turn of a part of them tells nothing about the next one.
        let whole = whole(team);
        // The companion may take more than all the others: it strikes only what is very far from its end.
        let companion = helper_now(team).filter(|_| blow == Blow::Volley || !far_off(foe, team));
        let own = |i: &usize| companion != Some(*i);
        let mut strikes = chosen(team, &q.menus, fillers(team, &q.menus, &without_poison(&q.goals)));
        strikes.retain(|(i, skill)| own(i) && (blow == Blow::Everybody || cheap(&team[*i], skill)));
        if blow == Blow::Part {
            // The weakest first; and a part of them has less of a chain than all, from whom the share of each is known.
            strikes.sort_by_key(|s| team[s.0].most);
            let each = if q.took[1] > 0 { q.took[1] / strikes.len().max(1) as u32 } else { u32::MAX / 8 };
            let hp = enemies(&parse_screen(&self.screen)).iter().map(|e| e.hp).min().unwrap_or(0);
            let some = (1..strikes.len()).rev().find(|n| (each / 4 * 5).saturating_mul(*n as u32) < hp).unwrap_or(0);
            if some == 0 {
                return self.weakest(team, &able.iter().map(|i| &team[*i]).collect::<Vec<_>>());
            }
            strikes.truncate(some);
        }
        if blow != Blow::Everybody {
            ready = if strikes.is_empty() { weak(team) } else { strikes.iter().map(|s| s.0).collect() };
        }
        ready.retain(own);
        if blow == Blow::Volley && strikes.is_empty() {
            ready.truncate(2);
        }
        let by_skill = blow == Blow::Volley && !strikes.is_empty();
        let used = self.strike_with(q, team, &ready, strikes);
        if self.calm() {
            q.struck = (whole && blow != Blow::Part && (by_skill || self.aimed(foe))).then(|| (foe.name.clone(), foe.hp, usize::from(blow == Blow::Volley)));
            let acts: Vec<(usize, Option<&Skill>)> = ready.iter().map(|i| (*i, used.iter().find(|u| u.0 == *i).map(|u| &u.1))).collect();
            let rest: Vec<usize> = able.into_iter().filter(|i| !ready.contains(i)).collect();
            // For the gauge of the espers the hits come apart, and where an enemy confuses the companion goes first.
            if apart == 0 && !(q.confuses && blow == Blow::Everybody) && self.fire(q, team, &acts, &rest, Some(foe), blow != Blow::Everybody) {
                return;
            }
            self.act(team, apart, q.confuses && blow == Blow::Everybody);
        }
    }

    /// Whether attacks go to this enemy: only then their damage tells about a turn against it.
    fn aimed(&self, foe: &Enemy) -> bool {
        let foes = enemies(&parse_screen(&self.screen));
        foes.len() == 1 || foes.iter().any(|e| e.target && e.name == foe.name)
    }

    /// Of those who are left only the weakest of the team strikes, the others guard.
    fn weakest(&mut self, team: &[Fighter], left: &[&Fighter]) {
        let weakest = weak(team).first().map(|i| team[*i].at);
        for f in left {
            if weakest != Some(f.at) {
                self.guard(f);
            }
            self.push(Step::Agent(format!("t {} {}", f.at.0, f.at.1)));
        }
        self.flush();
    }

    fn guard(&mut self, f: &Fighter) {
        self.push(Step::Agent(format!("s {} {} {} {} 200", f.at.0, f.at.1, f.at.0, f.at.1 + 150.0)));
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
        self.somebody_heals(q, team, None);
        let fillers = chosen(team, &q.menus, fillers(team, &q.menus, &without_poison(&q.goals)));
        if self.calm() && !fillers.is_empty() {
            let strikers: Vec<usize> = fillers.iter().map(|s| s.0).collect();
            self.strike_with(q, team, &strikers, fillers);
        }
    }

    /// One heals at once when somebody needs it, but not the unit `ender`.
    fn somebody_heals(&mut self, q: &mut Quest, team: &mut [Fighter], ender: Option<usize>) {
        // Several bursts that are asked for wait for each other.
        let goals: Vec<String> = q.goals.iter().cloned().chain((bursts(&q.wants) > 1).then(|| "no limit bursts".to_string())).collect();
        let healer = heal(team, &q.menus, &goals).filter(|(i, _)| self.fights() && ender != Some(*i));
        for (i, skill) in chosen(team, &q.menus, healer.into_iter().collect()) {
            if self.cast(q, &team[i], &skill) {
                done(&mut q.wants, &skill);
                team[i].ready = false;
            }
        }
    }

    /// These units get their commands, some of them a skill; the others guard. Gives the skills that could be chosen.
    fn strike_with(&mut self, q: &mut Quest, team: &[Fighter], strikers: &[usize], mut skills: Vec<(usize, Skill)>) -> Vec<(usize, Skill)> {
        let held = self.reload(q, team, &skills, &[]);
        (0..team.len()).filter(|i| team[*i].ready && !strikers.contains(i)).for_each(|i| self.guard(&team[i]));
        skills.retain(|(i, skill)| held.contains(i) || self.prepare(q, &team[*i], skill));
        self.flush();
        skills
    }

    /// Learn the menus of the units that are not known yet, and keep them for the next quest.
    fn read_menus(&mut self, q: &mut Quest, team: &[Fighter]) {
        q.fresh |= q.menus.is_empty();
        let new: Vec<&Fighter> = team.iter().filter(|f| f.ready && !q.menus.contains_key(&f.name)).collect();
        for f in &new {
            self.menu(f.at);
            if self.screen.starts_with("BattleAbilityMenu") {
                let mut all = Vec::new();
                self.through(["page -1", "page 1"], |rows| {
                    collect(&mut all, skills(rows));
                    None::<()>
                });
                q.menus.insert(f.name.clone(), all);
            }
            self.close_menu();
        }
        if !new.is_empty() {
            let _ = std::fs::write(cached(KEPT), menus_text(&q.menus));
        }
    }

    /// All rows of the open list that are drawn, and where the list begins when it can have more.
    fn rows(&self) -> (Items, Option<f32>) {
        let (mut rows, top) = drawn(&self.dev.agent("a"));
        if let Some(top) = top {
            // A row that has gone over the top of the list lies over what stands there, as the MP of the unit.
            let mut all = parse_screen(&self.screen);
            all.retain(|i| i.2 < top);
            all.extend(rows.into_iter().filter(|i| i.2 >= top));
            rows = all;
        }
        (rows, top)
    }

    /// Look through the open list, page by page in these directions, until `find` has what it wants. A list draws only
    /// the rows near the screen.
    fn through<T>(&mut self, pages: [&str; 2], mut find: impl FnMut(&Items) -> Option<T>) -> Option<T> {
        for page in pages {
            for _ in 0..60 {
                let (rows, top) = self.rows();
                if let Some(found) = find(&rows) {
                    return Some(found);
                }
                if top.is_none() {
                    return None;
                }
                let before = self.screen.clone();
                self.scroll(page);
                if self.screen == before {
                    break;
                }
            }
        }
        None
    }

    /// Use an item on the ally for whom it is: who is down, or lacks most HP.
    fn item(&mut self, f: &Fighter, name: &str) -> bool {
        let row = self.item_rows(f, |item| item.starts_with(name)).into_iter().next();
        let Some((at, row)) = row.and_then(|row| Some((self.show_row(&row)?, row))) else {
            self.close_menu();
            return false;
        };
        self.tap(at);
        self.ally(&plain(&row)); // the row can tell for whom it is
        self.tap(f.at);
        true
    }

    /// Open the items of a unit, and give the rows that fit: "Potion x 6", or with what it does "Phoenix Down Revive one ally from
    /// being KO'd x 5".
    fn item_rows(&mut self, f: &Fighter, named: impl Fn(&str) -> bool) -> Vec<String> {
        let (x, y) = f.at;
        self.push(Step::Agent(format!("s {x} {y} {} {y} 200", x - 250.0)));
        self.flush();
        let fits = |label: &str| label.rsplit_once(" x ").is_some_and(|item| named(&plain(item.0)));
        let all = |rows: &Items| rows.iter().map(|i| i.3.clone()).filter(|l| fits(l)).collect::<Vec<_>>();
        self.through(["page 1", "page -1"], |rows| Some(all(rows)).filter(|fit| !fit.is_empty())).unwrap_or_default()
    }

    /// Where one ally is to be chosen: the one for whom this skill is.
    fn ally(&mut self, skill: &str) {
        self.leave_menu();
        self.close_libra(); // it shows the enemy as soon as it is chosen
        if asks_whom(&self.screen) {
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
        q.acted |= there;
        if there {
            self.tap(f.at);
        }
        there
    }

    /// Choose a skill in the menu of a unit, and the ally for whom it is.
    fn prepare(&mut self, q: &mut Quest, f: &Fighter, skill: &Skill) -> bool {
        let there = self.choose(q, f, skill, None).is_ok();
        if there {
            self.ally(&skill.text);
        }
        there
    }

    /// Tap a skill in the menu of a unit, or both of two casts. A menu that has it no more is forgotten, to be read anew. `to`: whom
    /// the first cast is for, when the game asks before the second one.
    fn choose(&mut self, q: &mut Quest, f: &Fighter, skill: &Skill, to: Option<(f32, f32)>) -> Result<(), &'static str> {
        let casts = skill.casts();
        let [a, b] = &casts[..] else {
            self.menu(f.at);
            return self.tap_row(q, f, skill);
        };
        let row = q.menus.get(&f.name).and_then(|menu| menu.iter().find(|row| row.allows(a, b))).cloned().ok_or("it has no skill that lets it use both in one turn")?;
        self.menu(f.at);
        let taken = self.tap_both(q, f, [&row, a, b], to);
        if taken.is_err() {
            self.back_to_field(); // half of it is no command
        }
        taken
    }

    fn tap_both(&mut self, q: &mut Quest, f: &Fighter, [row, a, b]: [&Skill; 3], to: Option<(f32, f32)>) -> Result<(), &'static str> {
        self.tap_row(q, f, row)?;
        self.tap_row(q, f, a)?;
        if asks_whom(&self.screen) {
            self.tap(to.ok_or("for whom is the first one? Mark the enemy before, or write >PLACE for an ally")?);
            if asks_whom(&self.screen) {
                return Err("the first one cannot be used on that one");
            }
        }
        self.tap_row(q, f, b)?;
        self.leave_menu();
        if unit_menu(&self.screen) { Err("it did not take both of them") } else { Ok(()) }
    }

    /// Find a skill in the open menu of a unit, and tap it.
    fn tap_row(&mut self, q: &mut Quest, f: &Fighter, skill: &Skill) -> Result<(), &'static str> {
        let mut why = "it cannot be chosen now, for example for want of MP";
        // The rows can be drawn before the game has looked what the unit can use.
        for again in [false, true] {
            match self.through(["page 1", "page -1"], |rows| row_of_skill(rows, skill).map(|r| r.0)) {
                Some(true) if again => {}
                Some(true) => self.look_again(),
                Some(false) => match self.show_skill(skill) {
                    Some(at) => {
                        self.tap(at);
                        return Ok(());
                    }
                    None => {
                        why = "its row does not come into view";
                        break;
                    }
                },
                None => {
                    q.menus.remove(&f.name);
                    why = "it is in the menu no more";
                    break;
                }
            }
        }
        self.close_menu();
        Err(why)
    }

    /// Scroll to a skill in the open menu. Its label changes on the way: at the edge the kind of a spell is missing, and at the
    /// top the MP of the unit stands in the middle of it.
    fn show_skill(&mut self, skill: &Skill) -> Option<(f32, f32)> {
        let mut last = None;
        loop {
            if let Some((_, at)) = row_of_skill(&parse_screen(&self.screen), skill) {
                return Some(at);
            }
            let at = row_of_skill(&self.rows().0, skill)?.1;
            if last.replace(at) == Some(at) {
                return None; // the end of the list
            }
            self.scroll(&format!("pan {} {}", at.0, at.1));
        }
    }

    /// Does the battle take commands, without talk before them?
    fn calm(&self) -> bool {
        self.fights() && !self.screen.contains('»')
    }

    pub fn fights(&self) -> bool {
        // Those of the arena and the colosseum have results that `play` does not know: only `arena` and `colo` begin them.
        BATTLES.iter().chain(&["ColosseumBattle", "RbBattle"]).any(|b| self.screen.starts_with(b))
    }

    /// A turn against the enemy that has to fall in a certain way. Who can, does it, the companion first, who is
    /// the strongest, but not before a strong enemy is hurt enough (`limit`). Until then everybody fights the other
    /// enemies, and when there are none this one, as hard as it can stand (`blow`). `spare`: not yet. `apart`: see `act`.
    fn finish(&mut self, q: &mut Quest, team: &[Fighter], prey: &Enemy, how: How, spare: bool, apart: u32) {
        q.acted = true;
        let together = salvo::together(q, team);
        let hold = held(prey, team, how, q.reach, together);
        // All bursts that are full come together, as soon as they surely end it.
        let known = how == How::Burst && q.reach.is_some();
        let (salvo, takes) = if known && !spare { self.salvo(q, team, prey) } else { (Vec::new(), 0) };
        let goals = clean_end(&q.goals, if known { takes >= prey.hp } else { !sturdy(prey.hp, team) });
        // After the last gentle turn the full ones are tried rather than a volley.
        let closed = spare || if known { takes < prey.hp && (q.gentle < GENTLE || salvo.is_empty()) } else { hold };
        let shot = |f: &Fighter, q: &Quest| if closed { None } else { shot(f, &q.menus, how, &goals) };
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
            if !prey.target {
                self.tap(prey.at);
            }
            // Another one that has to fall in its own way gets its part of a blow on all enemies.
            let foes = enemies(&parse_screen(&self.screen));
            let rest = foes.iter().filter(|e| e.name != prey.name && next.iter().any(|n| e.name.contains(n))).map(|e| blow(e.hp, e.most, team, q.took, 0));
            // Down to what the full gauges take, or all of them, everybody strikes, which fills them too. Below that a volley does.
            let percent = |hp: u32| (u64::from(hp) * 100 / u64::from(prey.most)).min(100) as u32;
            let limit = match q.reach.filter(|_| known) {
                Some(_) if takes > 0 => percent(takes),
                Some(reach) => percent(reach).min(limit(how, together)),
                None if hold => limit(how, together),
                None => 100,
            };
            let mut blow = rest.fold(blow(prey.hp, prey.most, team, q.took, limit), Ord::max);
            // The gauges fill slowly like that: not for ever, unless something else is still to be done. When all are full, the
            // enemy only has to be brought down to what they take.
            let empty = |f: &Fighter| f.hp > 0 && f.lb < 100 && self::shot(&Fighter { lb: 100, ..f.clone() }, &q.menus, how, &q.goals).is_some();
            if how == How::Burst && !spare {
                if team.iter().any(empty) {
                    q.gentle = if blow == Blow::Weakest { q.gentle + 1 } else { 0 };
                }
                if q.gentle == GENTLE + 1 {
                    println!("play: the limit gauges do not fill in time: {} may fall without its limit burst", prey.name);
                }
                if blow == Blow::Weakest {
                    blow = if q.gentle > GENTLE { Blow::Volley } else { Blow::Part };
                }
            }
            return self.strike_gently(q, team, blow, prey, apart);
        }
        if !prey.target {
            self.tap(prey.at);
        }
        if how == How::Burst {
            // Where several are asked for, those that only heal or help count too.
            let any = |f: &Fighter| q.menus.get(&f.name)?.iter().find(|s| s.lb && f.lb >= 100 && !banned(&goals, s)).filter(|_| bursts(&q.wants) > 1).cloned();
            let burst = |i: usize| if known { salvo.iter().find(|s| s.0 == i).map(|s| s.1.clone()) } else { shot(&team[i], q) };
            // The companion first, when there may be only some.
            let mut shots: Vec<(usize, Skill)> = (0..team.len()).rev().filter(|i| team[*i].ready).filter_map(|i| Some((i, burst(i).or_else(|| any(&team[i]))?))).take(q.allowed()).collect();
            shots.reverse();
            q.spent += shots.len();
            q.gentle = 0;
            let used = self.together(q, team, shots, Some(prey));
            left.retain(|l| used.iter().all(|i| team[*i].at != l.at));
            if self.fell(q, prey) {
                return;
            }
            // An attack could end it now.
            for f in left {
                self.guard(f);
                self.push(Step::Agent(format!("t {} {}", f.at.0, f.at.1)));
            }
            return self.flush();
        }
        for f in team.iter().rev().filter(|f| f.ready) {
            let Some(skill) = shot(f, q) else { continue };
            if !self.cast(q, f, &skill) {
                continue;
            }
            done(&mut q.wants, &skill);
            left.retain(|l| l.at != f.at);
            if self.fell(q, prey) {
                return;
            }
        }
        self.weakest(team, &left);
    }

    /// Whether the enemy is gone after the blow that was to bring it down: then that is done.
    fn fell(&self, q: &mut Quest, prey: &Enemy) -> bool {
        let there = self.fights() && enemies(&parse_screen(&self.screen)).iter().any(|e| e.name == prey.name);
        if !there {
            q.wants.iter_mut().filter(|w| matches!(&w.need, Need::Kill(who, _) if prey.name.contains(who.as_str()))).for_each(|w| w.left = 0);
        }
        !there
    }

    fn menu(&mut self, (x, y): (f32, f32)) {
        self.opened = Some((x, y));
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
            ("use magic shot", want(Need::Skill("magic shot".into()), 1)),
            ("use magic 8 times or more", want(Need::Magic("".into()), 8)),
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
            ("defeat the chimera with a limit burst", want(Need::Kill("chimera".into(), How::Burst), 1)),
            ("defeat siren using magic", want(Need::Kill("siren".into(), How::Magic), 1)),
            ("defeat the flamesblade with an esper", want(Need::Kill("flamesblade".into(), How::Esper), 1)),
            ("defeat the flamesblade with a counter", Goal::Unknown),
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
        assert_eq!(used(hurt, &["Ghoul A 93000/93000", "Ghoul B 9300/9300"], 1, "no black magic"), ["cura", "power", "wings"], "also against a boss");
        let hard = |foe: &str, turn: u32| tough(&enemies(&items(&[foe])), &fighters(&items(&[well, "Xiao LB0% 2286/2286 87"])), turn);
        assert!(sturdy(9300, &fighters(&items(&[well]))) && !sturdy(2000, &fighters(&items(&[well]))));
        assert!(!hard("Shark 3200/3200", 1) && !hard("Shark 3200/3200", 2) && hard("Shark 3200/3200", 3) && hard("Ghoul 9300/9300", 1));
    }

    #[test]
    fn a_spell_is_cast_twice_where_a_skill_allows_it() {
        let menu = |row: &str| skills(&items(&["mp 99", "Blizzara Ice damage to all enemies mp 9 black 3", "Kick Damage all enemies mp 9", "Cura Restore HP for all allies mp 7 white 3", row]));
        let with = |row: &str, mp: u32, goal: &str, skill: usize| {
            let team = fighters(&items(&[&format!("Sakura LB0% 1756/1756 {mp} cmd=attack")]));
            let menus = HashMap::from([("Sakura 1756".to_string(), menu(row))]);
            doubled(&team[0], &menus, &[goal.to_string()], menus["Sakura 1756"][skill].clone()).casts().len()
        };
        let dual = "Dual Black Magic Enable black magic to be used twice in one turn mp 0";
        assert_eq!([with(dual, 18, "", 0), with(dual, 17, "", 0), with(dual, 99, "", 1), with(dual, 99, "", 2)], [2, 1, 1, 1], "no MP, no spell, no attack");
        assert_eq!(["Dual White Magic Use white magic twice in one turn mp 0", "Dualcast Enable magic to be used twice in one turn mp 0", "Dual Blue Magic Use blue magic twice in one turn mp 0", "Rage Use blood abilities twice in one turn mp 0", "Dual Magic Enable specific magic to be used twice in one turn mp 0", "Dual Arts Enable black or green magic to be used twice in one turn mp 0", "Dual Arts Enable white, black, and green magic to be used twice in one turn mp 0"]
            .map(|row| with(row, 99, "", 0)), [1, 2, 1, 1, 1, 2, 2]);
        let uses = |name: &str, row: &str| Need::Skill(name.into()).met(&skill(row).unwrap());
        assert!(!uses("dualcast", "Dualcast Enable magic to be used twice in one turn mp 0") && !uses("rage", "Rage Use blood abilities twice in one turn mp 0"), "by itself it does nothing");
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
        let burst = menu(&["Celestial Healing Restore HP and cure poison, silence, and confusion for all allies +LB"]);
        let mad = |lb: u32| mend(&fighters(&items(&[&format!("Santa Roselia LB{lb}% 1500/1564 95 cmd=attack"), "Rain LB5% 500/900 confusion 2t 9"])), &HashMap::from([("Santa Roselia 1564".to_string(), burst.clone())]), &[], None).len();
        assert_eq!((mad(100), mad(99)), (1, 0), "a full gauge cures confusion");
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
            let next = [("s 100 1200 350", first.clone()), ("s 700 1200 950", second.clone()), ("Key(4)", battle.clone()), ("t 450 400", target.clone()), ("t 400 1200", battle.clone()), ("t 700 1200", battle.replace("700/700 50 cmd=attack", "700/700 50"))];
            let (mut s, asked) = crate::fake::game(&battle, move |cmd| {
                if let Some((_, page)) = next.iter().find(|n| cmd.contains(n.0)) {
                    *screen.borrow_mut() = page.clone();
                }
                screen.borrow().clone()
            });
            let own = |unit: &str, raise: &str| (unit.to_string(), skill(raise).into_iter().collect());
            let mut q = Quest { menus: HashMap::from([own("Rosa 800", rosa), own("Lid 700", lid), own("Rain 900", "")]), ..Quest::new("", vec!["use white magic".into()]) };
            s.turn(&mut q, &Order::default());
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
            s.turn(&mut Quest { menus: HashMap::new(), ..Quest::new("", Vec::new()) }, &Order::default());
            let asked = asked.borrow();
            asked.iter().any(|a| a.contains("s 100"))
        };
        let well = battle.replace("0/900 9", "900/900 9");
        let two = well.replace("4 700 1540 auto", "4 700 300 Wasp 40/40\n5 700 1540 auto");
        assert_eq!([opens(well), opens(two.replace("Encount", "Wave")), opens(two)], [false, false, true], "menus open for several enemies on a map");
    }

    #[test]
    fn an_enemy_that_must_not_fall_yet_is_struck_as_hard_as_it_can_stand() {
        let team = fighters(&items(&["Rain LB0% 1000/1000 9", "Edgar LB0% 500/500 9"])); // 750 HP on average
        assert_eq!([(20_000, 45), (17_000, 45), (2300, 100), (2200, 100)].map(|(hp, limit)| blow(hp, 20_000, &team, [0, 0], limit)), [Blow::Everybody, Blow::Volley, Blow::Volley, Blow::Weakest]);
        // Once it is known what a turn takes, that counts with some more.
        assert_eq!([12_100, 12_000].map(|hp| blow(hp, 20_000, &team, [2000, 0], 45)), [Blow::Everybody, Blow::Volley]);
        assert_eq!([15_001, 15_000].map(|hp| blow(hp, 20_000, &team, [0, 1000], 45)), [Blow::Everybody, Blow::Volley], "a volley tells about everybody");
        assert_eq!([251, 250].map(|hp| blow(hp, 20_000, &team, [0, 200], 100)), [Blow::Volley, Blow::Weakest]);
        assert_eq!(blow(4_000_000_000, 4_000_000_000, &team, [0, 0], 45), Blow::Everybody);
    }

    #[test]
    fn five_full_bursts_may_come_earlier_than_fewer() {
        // Who only heals with it, or is not full, does not strike; nor more than an objective allows.
        let team = fighters(&items(&["Rain LB100% 900/900 9 cmd=attack", "Rain LB100% 900/900 9 cmd=attack", "Rosa LB100% 900/900 9 cmd=attack", "Rain LB50% 900/900 9 cmd=attack"]));
        let burst = |text: &str| vec![Skill { text: text.into(), lb: true, esper: false, mp: 0, magic: String::new() }];
        let menus = HashMap::from([("Rain 900".to_string(), burst("wave damage to all enemies")), ("Rosa 900".into(), burst("restore hp for all allies"))]);
        let quest = |goals: &[&str]| Quest { menus: menus.clone(), ..Quest::new("", goals.iter().map(|g| g.to_string()).collect()) };
        assert_eq!([&[][..], &["use no more than 1 limit bursts"]].map(|g| salvo::together(&quest(g), &team)), [2, 1]);
        let poison = Quest { menus: HashMap::from([("Rain 900".to_string(), burst("damage and poison all enemies"))]), ..Quest::new("", Vec::new()) };
        assert_eq!(salvo::together(&poison, &team), 0, "one that poisons does not come before the end is sure");
        let foe = |hp: u32| Enemy { at: (0.0, 0.0), name: "ochu".into(), hp, most: 100_000, target: true };
        let holds = |full: usize, hp: u32, how: How| held(&foe(hp), &team, how, None, full);
        assert_eq!([holds(5, 60_000, How::Burst), holds(5, 61_000, How::Burst), holds(4, 45_000, How::Burst), holds(4, 46_000, How::Burst)], [false, true, false, true]);
        assert!(holds(5, 51_000, How::Magic));
        // In a turn: so many tap their burst.
        let fired = |full: usize, hp: u32| {
            let units: Vec<String> = (0..5).map(|i| format!("Edgar LB{}% 900/900 30 cmd=attack", if i < full { 100 } else { 9 })).collect();
            let q = Quest::new("", vec!["defeat ochu with a limit burst".into()]);
            let taps = against(&format!("Ochu {hp}/100000"), &units.iter().map(String::as_str).collect::<Vec<_>>(), q, &Order { anyway: true, ..Order::default() }).0;
            taps.iter().filter(|t| *t == "t 450 500").count()
        };
        assert_eq!([fired(5, 60_000), fired(5, 61_000), fired(4, 60_000), fired(4, 45_000)], [5, 0, 0, 4]);
        assert!(held(&foe(60_000), &team, How::Burst, Some(50_000), 5), "what they surely take counts more");
    }

    #[test]
    fn a_wave_is_known_by_its_first_turn() {
        let team = |rain: &str| fighters(&items(&["Edgar LB0% 500/500 9 cmd=attack", rain]));
        let (ready, acted) = (team("Rain LB0% 9/9 9 cmd=attack"), team("Rain LB0% 9/9 9"));
        assert!(new_wave(u32::MAX, false, 1, &ready) && new_wave(3, true, 1, &acted), "the first one, and a lower turn");
        assert!(new_wave(1, true, 1, &ready) && new_wave(1, true, 1, &team("Rain LB0% 0/9 9")) && new_wave(1, true, 1, &team("Rain LB0% 9/9 paralysis 2t 9")), "a wave that took one turn");
        assert!(!new_wave(1, true, 1, &acted) && !new_wave(1, false, 1, &ready) && !new_wave(1, true, 2, &ready) && !new_wave(4, true, 4, &ready), "a tap that got lost");
        let told = "11101 quest Earth Shrine\nEarth Shrine - Exit: 5NRG 3 battles 10 rank exp\nobjectives: No items\nEarth Shrine: 5NRG 1 battles 9 rank exp\n";
        assert_eq!(["Earth Shrine - Exit", "Earth Shrine", "Earth", "this battle"].map(|name| waves(name, told)), [3, 1, 0, 0]);
        assert_eq!(waves("Darkness\u{2019}s Influence", "Darkness's Influence: 5NRG 2 battles"), 2);
        assert_eq!(["★0/3 Earth Shrine - Exit energy 5 battles 3 difficulty 10", "★0/3 700 Years energy 5"].map(listed_waves), [Some(3), None]);
        let kept = "Suzume\u{2019}s Hill\n★0/3 Suzume\u{2019}s Hill energy 5 battles 4";
        assert_eq!(["Suzume's Hill", "Suzume's", ""].map(|name| seen_waves(name, kept)), [Some(4), None, None]);
    }

    #[test]
    fn a_quest_that_is_taken_up_again_goes_on_in_its_wave() {
        let quest = |wave: &str| Quest::resumed("Earth Shrine\nuse magic\n", wave);
        assert_eq!([quest("2 5 3"), quest("2 5 "), quest(""), quest("2")].map(|q| (q.wants.len(), q.wave, q.last, q.waves)), [(1, 2, 5, Some(3)), (1, 2, 5, None), (1, 0, u32::MAX, None), (1, 0, u32::MAX, None)]);
        assert_eq!(Quest::resumed("", "").name, "this battle");
    }

    #[test]
    fn what_the_party_cannot_do_is_known_before_the_quest() {
        let menu = |l: &[&str]| skills(&items(&[&["mp 99"], l].concat()));
        let menus = HashMap::from([
            ("Edgar 670".to_string(), menu(&["Tools Damage all enemies +LB", "Auto Crossbow Damage all enemies mp 3"])),
            ("Rosa 800".to_string(), menu(&["Banish Light damage to one enemy mp 3 white 2", "Prayer Restore HP for all allies +LB"])),
        ]);
        let page = |more: &[&str]| items(&[&["Edgar lv 60", "Edgar lv 40"], more, &["Companion", "Zack lv 90"]].concat());
        let want = |goal: &str| Quest::new("", vec![goal.into()]).wants;
        let lacks = |goal: &str, more: &[&str]| lacking(&want(goal), &page(more), &menus, &[]).is_some();
        assert!(lacks("use magic", &[]) && !lacks("use magic", &["Rosa lv 50"]) && !lacks("use magic", &["Rosa lv 50", "Cid lv 1"]));
        assert!(lacks("deal fire damage to an enemy", &["Rosa lv 50", "no esper"]) && !lacks("use a limit burst", &[]) && !lacks("use an item", &[]));
        assert!(lacks("evoke an esper", &["empty slot", "Party 10", "no esper", "no esper"]) && !lacks("evoke an esper", &["no esper", "Ifrit 18"]));
        assert!(lacks("defeat golem with an esper", &["no esper"]) && !lacks("defeat golem with an esper", &["Ifrit 18"]));
        assert!(lacks("evoke siren", &["Ifrit 18"]) && !lacks("evoke siren", &["Siren 21"]) && !lacks("evoke siren", &["Siren 1 lv"]), "a new esper stands on the page");
        assert!(!lacks("use magic", &["Cid lv 1"]), "his menu is not known");
        let _game = crate::fake::script("", &[]); // its own folder for files
        // Rosa has white magic, Shantotto has not.
        let black = HashMap::from([("Shantotto 700".to_string(), menu(&["Fire Fire damage to one enemy mp 3 black 1"]))]);
        let goals = ["no black magic".to_string(), "use magic".to_string()];
        let refused = |page: Items, menus: &HashMap<String, Vec<Skill>>| lacking(&want("use magic"), &page, menus, &goals).is_some();
        assert_eq!([refused(items(&["Shantotto lv 9", "Companion"]), &black), refused(items(&["Rosa lv 9", "Companion"]), &menus)], [true, false]);
        assert!(lacking(&want("use black magic"), &items(&["Shantotto lv 9", "Companion"]), &black, &["no abilities (including passive)".to_string()]).is_none());
        assert!(!banned(&["no abilities".to_string()], &menu(&["Hellfire Deal fire damage to all Ifrit enemies"])[0]));
        let end = |goals: &[String]| lacking(&want("defeat the ochu with magic"), &items(&["Shantotto lv 9", "Companion"]), &black, goals).is_some();
        assert_eq!([end(&goals), end(&[])], [true, false], "nor with a kind of magic that is forbidden");
        assert_eq!(outlook(&goals, &black)[1], "use magic: nobody whose menu is known");
        let mut quest = Quest { menus: menus.clone(), ..Quest::new("Woods", vec!["use magic".into()]) };
        let magic = want("use magic").pop();
        assert_eq!((quest.refuses(&page(&[]), false), quest.menus.len()), (magic.clone(), 2));
        assert_eq!(quest.refuses(&page(&["Edgar lv 9"]), false), magic, "another party");
        assert_eq!((quest.refuses(&page(&["Edgar lv 9"]), false), quest.menus.len()), (None, 1), "the same command departs and reads their menus again");
        quest.menus = menus.clone();
        assert_eq!(quest.refuses(&page(&["Edgar lv 9"]), false), magic, "it departs once");
        assert_eq!(Quest { menus: menus.clone(), ..Quest::new("", Vec::new()) }.refuses(&page(&[]), true), Some(theft()));
        let esper_of = |goals: &[&str]| esper(&Quest::new("", goals.iter().map(|g| g.to_string()).collect()).wants).map(String::from);
        assert_eq!(esper_of(&["evoke siren", "evoke an esper"]).as_deref(), Some("siren"));
        assert_eq!([esper_of(&["defeat golem with an esper", "evoke siren"]), esper_of(&["defeat golem with an esper"]), esper_of(&["use magic"])], [Some("siren".into()), Some("".into()), None]);
        assert_eq!(outlook(&["no continues", "use magic", "evoke siren", "defeat the ochu with a limit burst", "use an item", "dance"].map(String::from), &menus), [
            "no continues: nothing to do", "use magic: Rosa", "evoke siren: nobody whose menu is known", "defeat the ochu with a limit burst: Edgar", "use an item: from the item set of the party", "dance: NOT COVERED",
        ]);
    }

    #[test]
    fn a_menu_is_read_and_used_to_the_end_of_its_list() {
        // Each page draws only its own rows; the list is left in the middle by who used it last.
        const PAGES: [&str; 3] = [
            "0 450 200 mp 147\n1 450 400 Burst Magic damage to all enemies +LB\n2 450 600 Fire Fire damage to one enemy mp 3 black 1\n3 450 800 Fira Fire damage to all enemies mp 9\n",
            "0 450 200 mp 147\n3 450 400 Fira Fire damage to all enemies mp 9\n4 450 440 black 2\n5 450 600 Thunder Lightning damage to one enemy mp 3 black 1\n",
            "0 450 200 mp 147\n5 450 400 Thunder Lightning damage to one enemy mp 3 black 1\n6 450 600 Thundara Lightning damage to all enemies mp 9 black 2\n",
        ];
        let battle = "WaveBattleScene 900 1600\n0 450 300 Jelly 90/90 +target\n1 100 1200 Shantotto LB0% 1664/1664 147 cmd=attack\n9 700 1540 auto\n";
        let state = std::cell::Cell::new((1, false)); // the page, and whether the menu is open
        let (mut s, asked) = crate::fake::game(battle, move |cmd| {
            let (page, open) = state.get();
            let (page, open) = match cmd {
                c if c.contains("s 100 1200") => (page, true),
                c if c.contains("Key(4)") || c.contains("t 450") => (page, false),
                c if c.contains("page 1") => ((page + 1).min(2), open),
                c if c.contains("page -1") => (page - usize::from(page > 0), open),
                _ => (page, open),
            };
            state.set((page, open));
            // In the view of everything a row over the top of the list takes the MP into its label.
            let all = |page: usize| if page == 0 { PAGES[0].into() } else { PAGES[page].replace("0 450 200 mp 147", "0 450 250 Burst Magic damage to all enemies +LB mp 147") };
            match (open, cmd) {
                (true, "a") => format!("BattleAbilityMenuScene 900 1600 list 300 1500\n{}", all(page)),
                (true, _) => format!("BattleAbilityMenuScene 900 1600\n{}", PAGES[page]),
                _ => battle.into(),
            }
        });
        let team = fighters(&parse_screen(battle));
        let mut q = Quest { menus: HashMap::new(), ..Quest::new("", Vec::new()) };
        s.read_menus(&mut q, &team);
        let mut names: Vec<String> = q.menus["Shantotto 1664"].iter().map(|s| format!("{} {}", s.text.split(' ').next().unwrap(), s.magic)).collect();
        names.sort();
        assert_eq!(names, ["burst ", "fira black", "fire black", "thundara black", "thunder black"]);
        let skill = |name: &str| q.menus["Shantotto 1664"].iter().find(|s| s.text.starts_with(name)).unwrap().clone();
        let (first, last) = (skill("burst"), skill("thundara"));
        for (skill, tap, page) in [(&first, "t 450 400", "page -1"), (&last, "t 450 600", "page 1")] {
            asked.borrow_mut().clear();
            assert!(s.prepare(&mut q, &team[0], skill) && [tap, page].iter().all(|what| asked.borrow().iter().any(|a| a.contains(what))), "{page} to {tap}");
        }
        assert_eq!(super::skill("Fire Fire damage to one enemy mp 3 black 1 +pick1 +pick2"), super::skill("Fire Fire damage to one enemy mp 3 black 1"), "taken already");
        // At the edge of the list: the kind of a row that is cut off, and the MP of the unit in the middle of one.
        let edge = |rows: &str| skills(&parse_screen(&format!("BattleAbilityMenuScene 900 1600\n0 450 200 mp 147\n{rows}"))).into_iter().map(|s| (s.text, s.magic)).collect::<Vec<_>>();
        assert_eq!(edge("1 450 400 Auto Crossbow Damage all enemies mp 3\n2 180 520 green 3\n"), [("auto crossbow damage all enemies mp 3".into(), "".into())]);
        assert_eq!(edge("1 450 400 Water 147 Water damage to one enemy mp 3\n2 180 440 black 1\n"), [("water water damage to one enemy mp 3 black 1".into(), "black".into())]);
        assert_eq!(edge("1 450 400 ~147 Water Water damage to one enemy mp 3 black 1\n")[0].0, "water water damage to one enemy mp 3 black 1", "before a grey one");
        assert_eq!(edge("1 450 400 Mugen 147 Damage all enemies +LB\n")[0].0, "mugen damage all enemies +lb");
        // A row that is cut in pieces, in whatever order they come.
        let whole = "Silence Chance of silencing one enemy mp 5";
        let rows = ["Lunatic Voice Deal water damage and put all Siren enemies to sleep", "Silence mp 5", "Chance of silencing one enemy", "Chance of silencing one enemy green 2", whole, "Fire Fire damage to one enemy mp 5",
            "Deal water damage and put all Siren enemies to sleep", "~9 Lunatic Voice Deal water damage and put all Siren enemies to sleep", "Ruin Damage all enemies +LB", "Ruin +LB", "Damage all enemies", "Fire Breath Fire damage to all enemies mp 9"];
        for order in [rows.to_vec(), rows.iter().rev().copied().collect()] {
            let mut all = Vec::new();
            order.iter().for_each(|l| collect(&mut all, skills(&items(&["mp 9", l]))));
            let mut names: Vec<&str> = all.iter().map(|s| s.text.split(' ').next().unwrap()).collect();
            names.sort();
            assert_eq!((names, all.iter().filter(|s| s.esper).count()), (vec!["fire", "fire", "lunatic", "ruin", "silence"], 1));
            let order = [&order[..], &["170 Fire Breath Fire damage to all enemies mp 9 black 5"]].concat();
            let mut kept = menus_kept(&format!("#Rosa 9\n{}\n", order.join("\n").to_lowercase())).remove("Rosa 9").unwrap();
            [&mut kept, &mut all].into_iter().for_each(|l| l.sort_by(|a, b| a.text.cmp(&b.text)));
            assert_eq!(kept, all, "also from a file of before");
        }
        let page = |l: &str| skills(&items(&["mp 9", l]));
        for order in [["fira burns mp 9", "fira burns mp 9 black 2"], ["fira burns mp 9 black 2", "fira burns mp 9"]] {
            let mut all = Vec::new();
            order.iter().for_each(|l| collect(&mut all, page(l)));
            assert_eq!(all, page("fira burns mp 9 black 2"), "a row that was cut");
        }
        let gone = Skill { text: "blizzard".into(), ..first };
        assert!(!s.prepare(&mut q, &team[0], &gone) && q.menus.is_empty(), "forgotten, to be read anew");
    }

    #[test]
    fn a_row_is_shown_though_its_label_changes_on_the_way() {
        let battle = "WaveBattleScene 900 1600\n0 450 300 Jelly 90/90 +target\n1 100 1200 Shantotto LB0% 1664/1664 190 cmd=attack\n9 700 1540 auto\n";
        let stonga = skill("Stonga Earth damage to all enemies mp 20 black 6").unwrap();
        // Below the edge the kind is missing; in view it is there, or the MP of the unit stands in the label. `grey`: so many looks.
        let choose = |shown: &'static str, grey: u32| {
            let (open, near, looks) = (std::cell::Cell::new(false), std::cell::Cell::new(false), std::cell::Cell::new(0));
            let (mut s, asked) = crate::fake::game(battle, move |cmd| {
                open.set(open.get() && !["Key(4)", "t 450"].iter().any(|c| cmd.contains(c)) || cmd.contains("s 100 1200"));
                near.set(near.get() || cmd.contains("pan 450 1700"));
                let fire = "1 450 400 Fire Fire damage to one enemy mp 3 black 1\n";
                let row = match (near.get() && !shown.is_empty(), cmd) {
                    (false, "a") => "2 450 1700 Stonga Earth damage to all enemies mp 20\n".to_string(),
                    (false, _) => String::new(),
                    (true, _) => format!("2 450 900 {shown}\n"),
                };
                looks.set(looks.get() + u32::from(cmd == "a"));
                let row = if looks.get() <= grey { row.replace("Stonga", "~Stonga") } else { row };
                match (open.get(), cmd) {
                    (true, "a") => format!("BattleAbilityMenuScene 900 1600 list 300 1500\n0 450 200 mp 190\n{fire}{row}"),
                    (true, _) => format!("BattleAbilityMenuScene 900 1600\n0 450 200 mp 190\n{fire}{row}"),
                    _ => battle.into(),
                }
            });
            let team = fighters(&parse_screen(battle));
            let chosen = s.choose(&mut Quest::new("", Vec::new()), &team[0], &stonga, None);
            let tapped = asked.borrow().iter().any(|a| a.contains("t 450 900"));
            (chosen, tapped)
        };
        for shown in ["Stonga Earth damage to all enemies mp 20 black 6", "Stonga 190 Earth damage to all enemies mp 20 black 6", "190 Stonga Earth damage to all enemies mp 20"] {
            assert_eq!(choose(shown, 0), (Ok(()), true), "{shown}");
        }
        assert_eq!(choose("Stonga Earth damage to all enemies mp 20 black 6", 1), (Ok(()), true), "grey only at first");
        assert_eq!(choose("Stonga Earth damage to all enemies mp 20 black 6", 9), (Err("it cannot be chosen now, for example for want of MP"), false));
        assert_eq!(choose("", 0), (Err("its row does not come into view"), false), "the list does not move");
        assert_eq!(choose("Aero Wind damage to one enemy mp 3 black 2", 0), (Err("its row does not come into view"), false));
    }

    #[test]
    fn the_party_is_turned_to_before_the_departure() {
        let page = |n: u32| format!("ReadyForMissionScene 900 1600\n0 90 90 return\n1 450 200 Party {n}\n2 100 200 mini_arrow_l\n3 800 200 mini_arrow_r\n4 450 400 Edgar lv 60\n5 450 1000 Companion\n6 450 1400 departure\n");
        let screen = std::cell::RefCell::new(page(1));
        let (mut s, asked) = crate::fake::game(&page(1), move |cmd| {
            match cmd {
                c if c.contains("t 800 200") => *screen.borrow_mut() = page(2),
                c if c.contains("t 450 1400") => *screen.borrow_mut() = "DungeonScene 900 1600\n0 90 90 return\n1 450 400 ★3/3 Earth Shrine energy 5 battles 3\n".into(),
                _ => {}
            }
            screen.borrow().clone()
        });
        s.play(&Order { party: Some(2), ..Order::default() });
        let taps: Vec<String> = asked.borrow().iter().flat_map(|a| a.split(';')).filter(|c| c.starts_with("t ")).map(String::from).collect();
        assert_eq!(taps, ["t 800 200", "t 450 1400"]);
    }

    #[test]
    fn a_party_that_fits_the_objectives_is_looked_for() {
        // The strongest one of those that fit; an empty one and one with too many do not.
        let parties = |n: usize| [&["Rain lv 60", "Lasswell lv 60", "Fina lv 60", "Nichol lv 60"][..], &["Edgar lv 60", "Cecil lv 50"], &["Edgar lv 60", "Xiao lv 62"], &[], &["Rain lv 60", "Terra lv 60", "Kefka lv 60"]][n - 1];
        const SUPPORT: &str = "SupportSelectScene 900 1600\n0 450 650 Miyuki lv 77\n1 450 700 Tiger 68 hp 2825 mp 186 atk 864 def 235 mag 103 spr 143\n2 450 1200 Depart without companion\n";
        let play = |goal: &'static str, open: usize, wraps: bool, order: Order| {
            let name = if goal == "no items" { "Fire Shrine" } else { "Earth Shrine" };
            let list = format!("DungeonScene 900 1600\n0 90 90 return\n1 450 400 ★0/3 {name} energy 5 battles 3\n");
            let first = list.clone();
            let page = move |n: usize, helped: bool| {
                let helper = if helped { "Miyuki lv 77" } else { "None" };
                let units: String = parties(n).iter().enumerate().map(|(i, u)| format!("{} 450 {} {u}\n", i + 4, 400 + 50 * i)).collect();
                format!("ReadyForMissionScene 900 1600\n0 90 90 return\n1 450 200 Party {n}\n2 100 200 mini_arrow_l\n3 800 200 mini_arrow_r\n{units}8 450 1000 Companion\n9 450 1040 {helper}\n10 450 1400 departure\n")
            };
            let state = std::cell::RefCell::new((list.to_string(), open, false));
            let (mut s, asked) = crate::fake::game(&first, move |cmd| {
                let (screen, n, helped) = &mut *state.borrow_mut();
                if cmd.starts_with("goals ") {
                    return format!("{goal}\n");
                }
                for tap in cmd.split(';').filter(|c| c.starts_with("t ")) {
                    *screen = match tap {
                        "t 450 400" => {
                            let goals: String = goal.lines().map(|l| format!("2 450 300 {l} Potion x 1\n")).collect();
                            format!("MissionChallengeScene 900 1600\n0 450 90 {name}\n1 450 150 mission +selected\n1 450 200 Initial Completion Reward\n{goals}4 450 1400 Next\n")
                        }
                        "t 450 1400" if screen.starts_with("Mission") => SUPPORT.into(),
                        "t 90 90" => SUPPORT.into(),
                        "t 450 1200" | "t 450 700" => {
                            *helped = tap == "t 450 700";
                            page(*n, *helped)
                        }
                        "t 100 200" | "t 800 200" => {
                            *n = match (tap, *n) { ("t 100 200", 1) => 1, ("t 100 200", n) => n - 1, (_, 5) => if wraps { 1 } else { 5 }, (_, n) => n + 1 };
                            page(*n, *helped)
                        }
                        "t 450 1400" => format!("{}departed with {n}{}\n", list.replace("0/3", "3/3") + "2 450 900 ", if *helped { " and Miyuki" } else { "" }),
                        other => panic!("{other}"),
                    };
                }
                screen.clone()
            });
            s.play(&order);
            let taps = asked.borrow().iter().flat_map(|a| a.split(';').map(String::from).collect::<Vec<_>>()).filter(|c| c.ends_with(" 200") && c.starts_with("t ")).count();
            (s.screen.lines().last().unwrap_or("").to_string(), taps)
        };
        for wraps in [false, true] {
            assert_eq!(play("party of 2 or less", 1, wraps, Order::default()).0, "2 450 900 departed with 3 and Miyuki");
        }
        assert_eq!(play("party of 2 or less", 2, false, Order::default()), ("2 450 900 departed with 2 and Miyuki".into(), 0), "one that fits stays");
        assert_eq!(play("party of 2 or less", 1, false, Order { anyway: true, ..Order::default() }), ("2 450 900 departed with 1 and Miyuki".into(), 0));
        let before = |open| {
            assert!(play("party of 2 or less", 1, false, Order::default()).0.contains("with 3"));
            play("no items", open, false, Order::default()).0
        };
        play("party of 2 or less", 1, false, Order::default());
        play("no items", 3, false, Order { party: Some(3), ..Order::default() });
        assert!(play("no items", 3, false, Order::default()).0.contains("with 3"), "a party that was named stays");
        assert_eq!([before(3), before(2), before(1)], [1, 2, 1].map(|n| format!("2 450 900 departed with {n} and Miyuki")), "the next quest has the own party again, unless another one was turned to");
        assert_eq!(play("party of 3 or less (companion included)", 1, false, Order::default()).0, "2 450 900 departed with 3 and Miyuki", "with the companion, not the stronger one that fits only without");
        // The same quest again keeps it: it may not have departed.
        play("party of 2 or less", 1, false, Order::default());
        assert!(play("party of 2 or less", 3, false, Order { anyway: true, ..Order::default() }).0.contains("with 3"));
        // Who can do what is asked for comes before the stronger ones, as far as the menus are known.
        let menus = HashMap::from([("Edgar 900", "Auto Crossbow Damage all enemies mp 3"), ("Xiao 900", "Kick Damage all enemies mp 9"), ("Cecil 900", "Cure Restore HP for one ally mp 3 white 1")].map(|(u, s)| (u.to_string(), skills(&items(&["mp 9", s])))));
        std::fs::write(cached(KEPT), menus_text(&menus)).unwrap();
        assert!(play("use magic\nparty of 2 or less", 1, false, Order::default()).0.contains("with 2"));
        let mut thieves = menus.clone();
        thieves.insert("Cecil 900".into(), skills(&items(&["mp 9", "Steal Steal an item from one enemy mp 4"])));
        std::fs::write(cached(KEPT), menus_text(&thieves)).unwrap();
        assert!(play("party of 2 or less", 1, false, Order { steal: true, ..Order::default() }).0.contains("with 2"), "nor without a thief when one is wanted");
        std::fs::remove_file(cached(KEPT)).unwrap();
        // With the companion each of them is too large, without it two fit.
        assert_eq!(play("party of 2 or less (companion included)", 1, false, Order::default()).0, "2 450 900 departed with 3");
        assert_eq!(play("miyuki in party (companion included)", 4, false, Order::default()).1, 0, "the companion is the one that is asked for");
    }

    #[test]
    fn an_item_that_is_out_of_view_is_not_taken_for_a_like_one() {
        let battle = "WaveBattleScene 900 1600\n1 100 1200 Rain LB0% 9/9 9 cmd=attack\n9 700 1540 auto\n";
        let screen = std::cell::RefCell::new(battle.to_string());
        let (mut s, asked) = crate::fake::game(battle, move |cmd| {
            let menu = |list: &str, rows: &str| format!("BattleItemMenuScene 900 1600{list}\n0 450 200 mp 9\n{rows}");
            match cmd {
                "a" => return menu(" list 300 900", "1 450 400 Turbo Ether x 9\n2 450 1000 Ether x 9\n"),
                c if c.contains("s 100 1200") => *screen.borrow_mut() = menu("", "1 450 400 Turbo Ether x 9\n"),
                c if c.contains("pan 450 1000") => *screen.borrow_mut() = menu("", "1 450 350 Turbo Ether x 9\n2 450 600 Ether x 9\n"),
                c if c.contains("t 450 ") => *screen.borrow_mut() = battle.into(),
                _ => {}
            }
            screen.borrow().clone()
        });
        let team = fighters(&parse_screen(battle));
        assert!(s.item(&team[0], "ether") && asked.borrow().iter().any(|a| a.contains("t 450 600")), "{:?}", asked.borrow());
        // It goes to whom it helps: the row tells that.
        let battle = "WaveBattleScene 900 1600\n1 100 1200 Rain LB0% 1/9 9 cmd=attack\n2 500 1200 Rosa LB0% 0/9 9\n9 700 1540 auto\n";
        let screen = std::cell::RefCell::new(battle.to_string());
        let (mut s, asked) = crate::fake::game(battle, move |cmd| {
            match cmd {
                c if c.contains("s 100 1200") => *screen.borrow_mut() = "BattleItemMenuScene 900 1600\n0 450 200 mp 9\n1 450 400 Phoenix Down Revive one ally from being KO'd x 5\n".into(),
                c if c.contains("t 450 400") => *screen.borrow_mut() = battle.replace("WaveBattle", "BattleItemTargetSelect"),
                c if c.contains("1200;") => *screen.borrow_mut() = battle.into(),
                _ => {}
            }
            screen.borrow().clone()
        });
        let team = fighters(&parse_screen(battle));
        assert!(s.item(&team[0], "phoenix down"));
        let taps: Vec<String> = asked.borrow().iter().filter(|a| a.starts_with("m;t ")).map(|a| a.split(';').nth(1).unwrap().into()).collect();
        assert_eq!(taps, ["t 450 400", "t 500 1200", "t 100 1200"], "who is down, not who lacks HP");
    }

    #[test]
    fn the_party_that_was_asked_for_is_turned_to() {
        let mut words = vec!["Earth", "Shrine", "party", "2"];
        assert_eq!((party_word(&mut words), words), (Some(2), vec!["Earth", "Shrine"]));
        assert_eq!([vec!["Earth"], vec!["Birthday", "party"], vec!["party", "x"]].map(|mut w| (party_word(&mut w), w.len())), [(None, 1), (None, 2), (None, 2)]);
        let page = items(&["return", "Party 3", "mini_arrow_l", "Edgar lv 60", "mini_arrow_r"]);
        assert_eq!([2, 3, 10].map(|n| turn_party(&page, n)), [Ok(Some("mini_arrow_l")), Ok(None), Ok(Some("mini_arrow_r"))]);
        assert!(turn_party(&items(&["return"]), 2).is_err());
    }

    #[test]
    fn a_plan_tells_of_poison_for_who_has_to_fall_in_a_certain_way() {
        std::fs::write(cached("monsters"), "#ochu\n7 monster Ochu\nL1 hp90 def1 spr1\nL9 hp9000 def1 spr1\n#golem\n8 monster Iron Golem\nL1 hp90 def1 spr1\n").unwrap();
        std::fs::write(cached(KEPT), "").unwrap();
        let goals = ["defeat ochu with a limit burst", "defeat golem with magic", "use magic"].map(String::from);
        let (mut s, _) = crate::fake::game("", |_| panic!("it knows them"));
        assert!(s.poison_of(&goals).is_empty(), "only in FFBE ReVision");
        s.dev = crate::fake::beside(|_| panic!("it knows them"), crate::fake::game("", |_| String::new()).0.dev);
        let told = ["ochu, in its hardest version: poison: takes 900 a turn, a tenth of its HP. By nobody whose skills are known"];
        assert_eq!(s.poison_of(&goals), told, "the other one is not the golem that is asked for");
    }

    #[test]
    fn a_plan_is_only_shown() {
        let page = "MissionChallengeScene 900 1600\n0 90 270 return\n1 450 270 Latius Woods - Central\n2 100 400 mission +selected\n3 450 500 Initial Completion Reward\n4 450 600 Use Blizzard Lapis x 20\n5 450 1500 Next\n";
        let (mut s, asked) = crate::fake::game(page, move |_| page.into());
        s.play(&Order { plan: true, ..Order::default() });
        assert_eq!(*asked.borrow(), ["goals Use Blizzard Lapis x 20"], "nothing is tapped");
    }

    /// The taps of one turn of play against this enemy, whose fight is on.
    fn against(foe: &str, units: &[&str], mut q: Quest, order: &Order) -> (Vec<String>, Quest) {
        let menu = "BattleAbilityMenuScene 900 1600\n0 450 200 mp 60\n1 450 400 Auto Crossbow Damage all enemies mp 3\n2 450 500 Tools Damage all enemies +LB\n3 450 600 Steal Steal an item from one enemy mp 4\n4 450 700 Hellfire Deal fire damage to all Ifrit enemies\n5 450 800 Cura Restore HP for all allies mp 7 white 3\n6 450 900 Raise Revive all KO'd allies mp 9 white 4\n7 450 1000 Banish Light damage to one enemy mp 3 white 2\n8 450 1100 Pray Restore HP for all allies +LB\n9 450 1150 Mugen Damage and poison all enemies +LB\n10 90 1500 list_return\n";
        // The solver answers only where a test gives what earlier blows took.
        let solver = q.rate > 0.0;
        // A swipe to the side opens the menu of a unit, one down makes it guard, a tap on a skill gives it a command,
        // one on the unit lets it act.
        let mut units: Vec<String> = units.iter().map(|u| u.to_string()).collect();
        let foe = std::cell::RefCell::new(foe.to_string());
        let battle = move |units: &[String], burst: bool| {
            if burst {
                foe.replace_with(|f| f.replace("Gol 500/900", "Hornet 90/130").replace("4000/4000", "900/4000").replace("turn 4", "turn 1"));
            }
            let rows: String = units.iter().enumerate().map(|(n, u)| format!("{} {} 1200 {u}\n", n + 1, 100 * (n + 1))).collect();
            format!("WaveBattleScene 900 1600\n0 450 300 {} +target\n{rows}9 700 1540 auto\n", foe.borrow())
        };
        let first = battle(&units, false);
        let state = std::cell::RefCell::new((first.clone(), 0, std::mem::take(&mut units)));
        let (mut s, asked) = crate::fake::game(&first, move |cmd| {
            if cmd.starts_with("ahead;i quest ") {
                return "1 quest Woods\nWoods - North: 5NRG 1 battles\nWoods - South: 5NRG 2 battles\n".into();
            }
            if cmd == "lookup: i monster apatosaurus" {
                return "1 monster Apatosaurus\nL40 hp58000 mp400 atk300 def25 mag245 spr25\n".into();
            }
            if let Some(asked) = cmd.strip_prefix("ahead;taps ").filter(|_| solver) {
                let same = asked.starts_with("same ");
                let asked: Vec<&str> = asked.split(" / ").collect();
                let chain = if asked.len() > 1 { 1.0 + 0.65 * asked.len() as f32 } else { 1.0 };
                let deals = |a: &&str| [("mugen", 5.5), ("tools", 2.2), ("auto crossbow", 1.3), ("unit", 1.0)].iter().find(|k| a.contains(k.0)).map_or(0.0, |k| k.1) * chain;
                let (frames, deals): (String, String) = asked.iter().enumerate().map(|(n, a)| (format!(" @{}", if same { 0 } else { 3 * n }), format!(" {:.2}", deals(a)))).unzip();
                return format!("{}\nx{frames}: 9 hits\ndeals{deals} last @95\n", asked.join(" / "));
            }
            let (screen, open, units) = &mut *state.borrow_mut();
            for c in cmd.split(';') {
                let words: Vec<&str> = c.split(' ').collect();
                match words[..] {
                    ["s", x, _, _, "1350", _] => {
                        let n = x.parse::<usize>().unwrap() / 100 - 1;
                        units[n] = units[n].replace("cmd=attack", "cmd=guard");
                    }
                    ["s", x, "1200", ..] => (*screen, *open) = (menu.into(), x.parse::<usize>().unwrap() / 100 - 1),
                    ["t", "450", skill @ ("400" | "500" | "600" | "700" | "800" | "900" | "1000" | "1100" | "1150")] => {
                        units[*open] = units[*open].replace("cmd=attack", "cmd=ability");
                        *screen = battle(units, ["500", "700"].contains(&skill));
                    }
                    ["t", x, "1200"] => {
                        let n = x.parse::<usize>().unwrap() / 100 - 1;
                        units[n] = units[n].split(" cmd=").next().unwrap().into(); // it has acted
                    }
                    _ if c == "Key(4)" => *screen = battle(units, false),
                    _ => {}
                }
            }
            if screen.starts_with("Wave") { battle(units, false) } else { screen.clone() }
        });
        s.turn(&mut q, order);
        let asked = asked.borrow();
        (asked.iter().flat_map(|a| a.split(';')).filter(|c| ["s ", "t ", "x "].iter().any(|w| c.starts_with(w))).map(String::from).collect(), q)
    }

    #[test]
    fn a_boss_that_has_to_fall_to_a_limit_burst_is_hurt_first() {
        let edgars = ["Edgar LB100% 670/670 30 cmd=attack", "Edgar LB9% 670/670 30 cmd=attack", "Rain LB9% 900/900 9 cmd=attack"];
        let menu = skills(&items(&["mp 99", "Auto Crossbow Damage all enemies mp 3", "Tools Damage all enemies +LB"]));
        let quest = || Quest { menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Rain 900".into(), vec![])]), ..Quest::new("", vec!["defeat golem with a limit burst".into()]) };
        let turn = |foe: &str| against(foe, &edgars, quest(), &Order::default());
        let (taps, q) = turn("Golem 9000/10000");
        assert_eq!(taps, ["s 300 1200 300 1350 200", "s 100 1200 350 1200 200", "t 450 400", "s 200 1200 450 1200 200", "t 450 400", "x 100 1200 0 200 1200 0 300 1200 0"], "a volley on one frame, the gauge is kept");
        assert_eq!((q.struck, q.wants[0].left), (Some(("golem".into(), 9000, 1)), 1));
        let (taps, _) = turn("Golem 4000/10000");
        assert_eq!(taps[..3], ["s 100 1200 350 1200 200", "t 450 500", "x 100 1200 0"], "now the burst");
        // One that poisons would take it from the others: only when it surely ends it.
        let poison = |hp: u32| {
            let menu = skills(&items(&["mp 99", "Bio Blaster Damage and poison all enemies mp 3", "Tools Damage and chance of poisoning all enemies +LB"]));
            let q = Quest { menus: HashMap::from([("Edgar 670".to_string(), menu), ("Rain 900".into(), vec![])]), ..quest() };
            // Whether the menu of an Edgar is opened for it.
            against(&format!("Golem {hp}/10000"), &edgars, q, &Order::default()).0.iter().any(|t| t.contains(" 350 1200 ") || t.contains(" 450 1200 "))
        };
        assert_eq!([9000, 4000, 1500].map(poison), [false, false, true]);
        // Two units of one name: the one without MP attacks, the other has a command.
        let two = ["Edgar LB9% 670/670 30 cmd=attack", "Edgar LB9% 670/670 2 cmd=attack"];
        assert_eq!(against("Golem 50000/50000", &two, quest(), &Order::default()).0.last().unwrap(), "x 200 1200 0 100 1200 0", "the attacks stand first");
        // Without such skills two attack, until it is known what that takes.
        let plain = |took| Quest { took, menus: HashMap::from([("Edgar 670".to_string(), menu[1..].to_vec()), ("Rain 900".into(), vec![])]), ..Quest::new("", vec!["defeat golem with a limit burst".into()]) };
        let turn = |took| against("Golem 9000/10000", &["Edgar LB9% 670/670 30 cmd=attack", edgars[1], edgars[2]], plain(took), &Order::default()).0;
        assert_eq!((turn([0, 0]).len(), turn([0, 0])[0].as_str(), turn([0, 300])), (2, "s 300 1200 300 1350 200", vec!["x 100 1200 0 200 1200 2 300 1200 4".into()]));
        // A strong skill is no part of a volley: this unit is one of the two that only attack.
        let strong = Quest { menus: HashMap::from([("Edgar 670".to_string(), skills(&items(&["mp 99", "Chainsaw Damage all enemies mp 12", "Tools Damage all enemies +LB"]))), ("Rain 900".into(), vec![])]), ..quest() };
        let (taps, q) = against("Golem 9000/10000", &["Edgar LB9% 670/670 30 cmd=attack", "Edgar LB9% 670/670 30", edgars[2]], strong, &Order::default());
        assert_eq!((taps, q.struck), (["s 300 1200 300 1350 200", "x 100 1200 0 300 1200 0"].map(String::from).to_vec(), None), "Rain is none of the two weakest, though one of them has acted; and a part of the party tells nothing");
        // Nor is any skill of the companion, the strongest unit.
        std::fs::write(cached("companion"), "Mams\nMiyuki").unwrap();
        let helped = Quest { menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Mams 900".into(), menu.clone())]), ..quest() };
        let taps = against("Golem 9000/10000", &[edgars[1], "Mams LB9% 900/900 30 cmd=attack"], helped, &Order::default()).0;
        assert_eq!(taps, ["s 200 1200 200 1350 200", "s 100 1200 350 1200 200", "t 450 400", "x 100 1200 0 200 1200 0"]);
        // It guards also when all the others strike, unless the enemy is very far from its end.
        let with = |foe: &str| against(foe, &[edgars[1], "Mams LB9% 900/900 30 cmd=attack"], Quest { menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Mams 900".into(), vec![])]), ..quest() }, &Order::default()).0[0].clone();
        assert_eq!([with("Golem 30000/30000"), with("Golem 90000/90000")], ["s 200 1200 200 1350 200", "s 100 1200 350 1200 200"]);
        // Nobody is left when all did something for the objectives.
        let busy = Quest { waves: Some(1), menus: HashMap::from([("Edgar 670".to_string(), menu.clone())]), ..Quest::new("", vec!["use 3 or more limit bursts".into()]) };
        assert_eq!(against("Golem 90000/90000", &edgars[..1], busy, &Order::default()).0.last().unwrap(), "x 100 1200 0", "no empty command");
        // More bursts are asked for than the one that ends it: they come while it is far from its end.
        let turn = |hp: u32| {
            let q = quest();
            let q = Quest { wants: [q.wants.clone(), vec![Want { need: Need::LimitBurst, left: 2 }]].concat(), ..q };
            let (taps, q) = against(&format!("Golem {hp}/10000"), &edgars, q, &Order::default());
            (taps.contains(&"t 450 500".to_string()), q.wants[1].left)
        };
        assert_eq!([turn(9000), turn(4000)], [(true, 1), (true, 1)]);
        // In the last wave they come with the one that ends it, also one that only heals; with too few it waits.
        let last = |rosa: u32| {
            let heals = skills(&items(&["mp 99", "Pray Restore HP for all allies +LB"]));
            let q = Quest { waves: Some(1), menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Rosa 800".into(), heals)]), ..Quest::new("", vec!["defeat golem with a limit burst".into(), "use 2 or more limit bursts".into()]) };
            let units = ["Edgar LB100% 670/670 30 cmd=attack", &format!("Rosa LB{rosa}% 500/800 30 cmd=attack")];
            let (taps, q) = against("Golem 4000/10000", &units, q, &Order::default());
            (taps, q.wants.iter().map(|w| w.left).collect::<Vec<_>>(), q.careful)
        };
        // One that is weak is ended by the burst that there is: plain attacks could take it too.
        let weak = Quest { waves: Some(1), menus: HashMap::from([("Edgar 670".to_string(), menu.clone())]), ..Quest::new("", vec!["defeat golem with a limit burst".into(), "use 2 or more limit bursts".into()]) };
        assert!(against("Golem 1500/10000", &edgars[..2], weak, &Order::default()).0.contains(&"t 450 500".to_string()));
        let half = |foe: &str| {
            let q = Quest { waves: Some(1), menus: HashMap::from([("Edgar 670".to_string(), menu.clone())]), ..Quest::new("", vec!["defeat golem with a limit burst".into(), "use 2 or more limit bursts".into()]) };
            against(foe, &[edgars[0], edgars[0]], q, &Order::default()).0.iter().filter(|t| *t == "t 450 500").count()
        };
        assert_eq!([half("Golem 90000/90000"), half("Golem 5000/10000"), half("Golem 4000/10000")], [1, 0, 2], "one may come early, but none alone when it could end it");
        let (taps, left, careful) = last(9);
        assert!(!taps.contains(&"t 450 500".to_string()) && left == [1, 2] && careful == 1, "{taps:?}");
        let (taps, left, _) = last(100);
        assert_eq!((&taps[1..4], &taps[4], left), (&["t 450 500", "s 200 1200 450 1200 200", "t 450 1100"].map(String::from)[..], &"x 100 1200 0 200 1200 0".to_string(), vec![1, 0]));
        // One who heals with a spell in this turn is missed for them: they wait.
        let healer = skills(&items(&["mp 99", "Pray Restore HP for all allies +LB", "Cura Restore HP for all allies mp 7 white 3"]));
        let q = Quest { waves: Some(1), menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Rosa 800".into(), healer)]), ..Quest::new("", vec!["defeat golem with a limit burst".into(), "use 2 or more limit bursts".into()]) };
        let taps = against("Golem 4000/10000", &["Edgar LB100% 670/670 30 cmd=attack", "Rosa LB100% 500/800 30 cmd=attack"], q, &Order::default()).0;
        assert!(taps[1] == "t 450 800" && !taps.contains(&"t 450 500".to_string()), "{taps:?}");
        // A burst that heals counts for the objective.
        let healer = skills(&items(&["mp 99", "Pray Restore HP for all allies +LB"]));
        let q = Quest { menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Rosa 800".into(), healer)]), ..Quest::new("", vec!["defeat golem with a limit burst".into(), "use a limit burst".into()]) };
        let (taps, q) = against("Golem 9000/10000", &["Edgar LB9% 670/670 30 cmd=attack", "Rosa LB100% 500/800 30 cmd=attack"], q, &Order::default());
        assert!(taps.contains(&"t 450 1100".to_string()) && q.wants[1].left == 0, "{taps:?}");
        // A mage takes the spell that does not poison, however weak.
        let mage = skills(&items(&["mp 99", "Biora Dark damage and poison all enemies mp 12 black 5", "Banish Light damage to one enemy mp 3 white 2"]));
        let spell = |hp: u32| {
            let q = Quest { menus: HashMap::from([("Terra 670".to_string(), mage.clone())]), ..Quest::new("", vec!["defeat golem with magic".into()]) };
            against(&format!("Golem {hp}/10000"), &["Terra LB9% 670/670 30 cmd=attack"], q, &Order::default()).0
        };
        assert_eq!(spell(4000)[1], "t 450 1000");
        // Before it comes one burst is used, though two gauges are full: the other one ends it.
        let bursts = |goal: &str| {
            let q = quest();
            let q = Quest { wants: [q.wants.clone(), Quest::new("", vec![goal.into()]).wants].concat(), ..q };
            against("Hornet 90/130", &[edgars[0], edgars[0], edgars[2]], q, &Order::default()).0.iter().filter(|t| *t == "t 450 500").count()
        };
        assert_eq!(["use 2 or more limit bursts", "use a limit burst"].map(bursts), [1, 0]);
        assert!(!against("Golem 9000/10000", &edgars, quest(), &Order::default()).0.contains(&"t 450 500".to_string()));
        // A blow on all would bring down another one that has to fall in its own way.
        let both = Quest { menus: HashMap::from([("Edgar 670".to_string(), menu.clone())]), ..Quest::new("", vec!["defeat golem with a limit burst".into(), "defeat doga with a limit burst".into()]) };
        let taps = against("Golem 9000/10000 +target\n8 700 300 Doga 1500/9000", &edgars[1..2], both, &Order::default()).0;
        assert_eq!(taps, ["t 100 1200"]);
        let taken = Quest { struck: Some(("golem".into(), 9000, 1)), ..quest() };
        assert_eq!(against("Golem 8000/10000", &edgars, taken, &Order::default()).1.took, [0, 1000]);
        let gone = Quest { struck: Some(("doga".into(), 9000, 1)), ..quest() };
        assert_eq!(against("Golem 8000/10000", &edgars, gone, &Order::default()).1.took, [0, 0], "another enemy");
    }

    /// Apatosaurus (2026-12-30): five bursts went off one by one without a chain and left it a quarter of its HP. Then the
    /// party guarded for turns, and the full gauge of the companion stayed unused.
    #[test]
    fn full_bursts_end_a_boss_together_as_soon_as_they_surely_can() {
        std::fs::write(cached("companion"), "Mams\nMiyuki").unwrap();
        std::fs::write(cached("strength"), "400 90 80").unwrap();
        let menu = |rows: &[&str]| skills(&items(&[&["mp 99"], rows].concat()));
        let turn_for = |goals: &[&str], hp: u32, edgar: u32, mams: u32, rate: f32, gentle: u32| {
            let edgars = menu(&["Auto Crossbow Damage all enemies mp 3", "Tools Damage all enemies +LB"]);
            let menus = HashMap::from([("Santa 1958".to_string(), menu(&["Banish Light damage to one enemy mp 3 white 2"])), ("Edgar 1996".into(), edgars), ("Shantotto 1668".into(), menu(&["Tools Damage all enemies +LB"])), ("Mams 2928".into(), menu(&["Mugen Damage and poison all enemies +LB"]))]);
            let q = Quest { menus, kind: "apatosaurus".into(), rate, waves: Some(1), took: [14_423, 9991], gentle, ..Quest::new("", goals.iter().map(|g| g.to_string()).collect()) };
            let edgar = format!("Edgar LB{edgar}% 1784/1996 77 cmd=attack");
            let shantotto = edgar.replace("Edgar", "Shantotto").replace("1784/1996", "1323/1668");
            let units = ["Santa LB17% 1715/1958 149 cmd=attack", &edgar, &shantotto, &edgar, &edgar, &format!("Mams LB{mams}% 2928/2928 90 cmd=attack")];
            against(&format!("Apatosaurus {hp}/58000"), &units, q, &Order::default())
        };
        const BURST: &str = "defeat apatosaurus with a limit burst";
        let turn = |hp, edgar, mams, rate, gentle| turn_for(&[BURST], hp, edgar, mams, rate, gentle);
        let count = |taps: &[String], what: &str| taps.iter().filter(|t| *t == what).count();
        // Turn 4: four full gauges. All commands first, then one volley on the frames of the solver.
        let (taps, q) = turn(24_684, 100, 17, 1157.0, 0);
        assert_eq!((count(&taps, "t 450 500"), taps.iter().map(String::as_str).filter(|t| t.starts_with("x ")).collect::<Vec<_>>()), (4, vec!["x 200 1200 0 300 1200 3 400 1200 6 500 1200 9"]));
        assert!(taps.iter().position(|t| t.starts_with("x ")) > taps.iter().rposition(|t| t == "t 450 500"));
        assert_eq!(q.aim.map(|a| (a.who, a.hp, a.helper)), Some(("apatosaurus".into(), 24_684, 0.0)));
        // If they do not surely end it, it is hurt first, with the crossbows of all on the frames of the solver.
        let (taps, q) = turn(24_684, 100, 17, 700.0, 0);
        assert_eq!((count(&taps, "t 450 500"), count(&taps, "t 450 400"), taps.last().unwrap().as_str()), (0, 3, "x 100 1200 0 300 1200 0 600 1200 0 200 1200 0 400 1200 0 500 1200 0"));
        assert_eq!((q.took, q.gentle), ([14_423, 9991], 0));
        // At full HP everybody strikes, though all gauges together would do: that fills them too.
        assert_eq!(turn(58_000, 17, 25, 1157.0, 0).1.struck.map(|s| s.2), Some(0));
        // Turns 5 to 8: empty gauges are filled by such volleys, as long as it stands them.
        for hp in [14_498, 14_222, 13_808, 13_402] {
            let (taps, q) = turn(hp, 17, 25, 1157.0, 0);
            assert_eq!((count(&taps, "t 450 400"), q.gentle), (3, 0), "{hp}");
        }
        // Then with a part of one, but only for three turns.
        let part = |gentle| {
            let (taps, q) = turn(9000, 17, 25, 1157.0, gentle);
            (count(&taps, "t 450 400"), q.gentle)
        };
        assert_eq!([part(0), part(2), part(3)], [(2, 1), (2, 3), (3, 4)]);
        // A full gauge that may not do is tried before a volley ends it, and when none is left to fill, there is no hurry.
        let (taps, _) = turn(9000, 100, 17, 300.0, 3);
        assert_eq!((count(&taps, "t 450 500"), count(&taps, "t 450 400")), (4, 0));
        std::fs::write(cached("strength"), "10 10 10").unwrap();
        let (taps, _) = turn(9000, 100, 100, 200.0, 3);
        assert_eq!((count(&taps, "t 450 500"), count(&taps, "t 450 1150")), (4, 0), "the poison would take what they leave");
        let (taps, q) = turn_for(&[BURST, "use no more than 1 limit bursts"], 9000, 100, 100, 300.0, 2);
        assert_eq!((count(&taps, "t 450 500"), count(&taps, "t 450 400"), q.gentle), (0, 2, 2));
        std::fs::write(cached("strength"), "400 90 80").unwrap();
        assert_eq!(turn(24_684, 17, 25, 1157.0, 3).1.gentle, 0, "it stands a volley again, or it is another one");
        // The weakest of them, though a stronger one stands before them.
        let strong = Quest { menus: HashMap::from([("Kefka 3000".to_string(), menu(&["Auto Crossbow Damage all enemies mp 3"])), ("Edgar 670".into(), menu(&["Auto Crossbow Damage all enemies mp 3", "Tools Damage all enemies +LB"]))]), took: [0, 1000], ..Quest::new("", vec!["defeat golem with a limit burst".into()]) };
        let (taps, _) = against("Golem 1000/10000", &["Kefka LB9% 3000/3000 30 cmd=attack", "Edgar LB9% 670/670 30 cmd=attack"], strong, &Order::default());
        assert_eq!((taps[0].as_str(), count(&taps, "t 450 400")), ("s 100 1200 100 1350 200", 1), "Kefka guards");
        // Not while more is to be done in the last wave.
        let (taps, q) = turn_for(&[BURST, "use magic 9 times"], 9000, 17, 25, 1157.0, 3);
        assert_eq!((count(&taps, "t 450 400"), q.gentle), (0, 3), "only the weakest unit strikes");
        // One burst does for both of these, and it is not waited for for ever.
        let (taps, q) = turn_for(&[BURST, "use a limit burst"], 9000, 17, 25, 1157.0, 2);
        assert_eq!((count(&taps, "t 450 400"), q.gentle, q.careful), (2, 3, 0));
        // One gauge that would end it waits for the others that are asked for.
        let (taps, _) = turn_for(&[BURST, "use 3 or more limit bursts"], 13_145, 25, 100, 1157.0, 0);
        assert_eq!(count(&taps, "t 450 1150"), 0, "{taps:?}");
        let (taps, q) = turn_for(&[BURST, "use 3 or more limit bursts"], 24_684, 100, 17, 1157.0, 0);
        assert_eq!((count(&taps, "t 450 500"), q.wants.iter().map(|w| w.left).sum::<u32>()), (4, 1), "the kill is not seen here");
        // Turn 9: the companion alone surely ends it, though its burst poisons.
        let (taps, q) = turn(13_145, 25, 100, 1157.0, 2);
        assert_eq!((count(&taps, "t 450 1150"), count(&taps, "x 600 1200 0"), count(&taps, "t 450 400")), (1, 1, 0), "{taps:?}");
        assert_eq!(q.aim.map(|a| (a.own, a.helper)), Some((0.0, 5.5)));
        // No more of them than an objective allows, the strongest.
        let few = |rate| {
            let (taps, q) = turn_for(&[BURST, "use no more than 1 limit bursts"], 13_145, 100, 100, rate, 0);
            (count(&taps, "t 450 500"), count(&taps, "t 450 1150"), q.spent)
        };
        assert_eq!(few(1157.0), (0, 1, 1));
        assert_eq!(few(0.0), (1, 0, 1), "also while nothing is known, and then none that poisons");
        let (taps, _) = turn_for(&[BURST, "use no more than 1 limit bursts"], 24_684, 100, 17, 1157.0, 0);
        assert_eq!(count(&taps, "t 450 500"), 0, "one of them would leave it alive");
        // And no more than it takes, when another one has to fall to them too.
        let (taps, _) = turn_for(&[BURST, "defeat doga with a limit burst"], 11_000, 100, 17, 1157.0, 0);
        assert_eq!(count(&taps, "t 450 500"), 3);
        // Before a blow has shown what the own units take, the strength of the companion alone tells nothing about them.
        let (taps, q) = turn(2000, 100, 17, 0.0, 0);
        assert_eq!((count(&taps, "t 450 500"), q.reach), (4, None));
        // Without it they end it as well: then the poison stays away.
        let (taps, _) = turn(24_684, 100, 100, 1157.0, 0);
        assert_eq!((count(&taps, "t 450 500"), count(&taps, "t 450 1150")), (4, 0));
    }

    #[test]
    fn what_counts_for_objectives_is_tapped_before_the_first_hit() {
        let asked = |goals: &[&str], second: &str| {
            let (s, asked) = crate::fake::game("", |_| String::new());
            let team = fighters(&items(&["Edgar LB100% 670/670 30 cmd=attack", "Rosa LB100% 800/800 30 cmd=attack"]));
            let (tools, other) = (skill("Tools Damage all enemies +LB").unwrap(), skill(second).unwrap());
            s.solve(&Quest::new("", goals.iter().map(|g| g.to_string()).collect()), &team, &[(0, Some(&tools)), (1, Some(&other))], false);
            let close = asked.borrow()[0].starts_with("ahead;taps close row tools");
            close
        };
        let (fire, burst) = ("Fire Fire damage to one enemy mp 3 black 1", "Ruin Impulse Damage all enemies +LB");
        assert!(asked(&["use a limit burst", "use black magic"], fire) && asked(&["defeat golem with a limit burst", "use black magic"], fire), "the spell could come too late");
        assert!(asked(&["use 2 limit bursts"], burst) && !asked(&["use a limit burst"], burst) && !asked(&["defeat golem with a limit burst"], burst));
    }

    #[test]
    fn a_weapon_in_each_hand_counts_twice_but_not_for_a_limit_burst() {
        let dealt = |row: &str, last: u32| {
            let screen = "WaveBattleScene 900 1600\n0 450 300 Golem 900/900 +target\n1 100 1200 Edgar LB100% 670/670 30 cmd=attack\n";
            let (mut s, _) = crate::fake::game(screen, move |cmd| match cmd {
                "hits" => format!("@30-{last} 500, 9 hit frames, most 90 @30\n"),
                _ if cmd.starts_with("ahead;taps") => "1 abi A\nx @0: 9 hits\ndeals 2.50 last @95\n".into(),
                _ => screen.into(),
            });
            let (mut q, items) = (Quest::new("", Vec::new()), parse_screen(screen));
            let skill = skill(row).unwrap();
            assert!(s.fire(&mut q, &fighters(&items), &[(0, Some(&skill))], &[], enemies(&items).first(), false));
            q.aim.unwrap().own
        };
        let (skill, burst) = ("Auto Crossbow Damage all enemies mp 3", "Tools Damage all enemies +LB");
        assert_eq!([dealt(skill, 97), dealt(skill, 150), dealt(burst, 150)], [2.5, 5.0, 2.5]);
        assert_eq!(dealt(skill, 400), 2.5, "a counter or poison, long after it");
    }

    #[test]
    fn a_turn_learns_from_the_blow_before_it() {
        let menus = HashMap::from([("Edgar 670".to_string(), skills(&items(&["mp 99", "Auto Crossbow Damage all enemies mp 3", "Tools Damage all enemies +LB"])))]);
        let aim = Some(salvo::Aim { who: "golem".into(), hp: 9900, own: 4.0, helper: 0.0, burst: false });
        let q = Quest { menus, aim, ..Quest::new("", vec!["defeat golem with a limit burst".into()]) };
        assert_eq!(against("Golem 9000/10000", &["Edgar LB9% 670/670 30 cmd=attack"], q, &Order::default()).1.rate, 225.0);
    }

    #[test]
    fn a_blow_tells_what_the_next_one_takes() {
        let foe = |hp: u32| enemies(&items(&[&*format!("Golem {hp}/9000 +target")]));
        let q = |rate, helper, own, companion| Quest { kind: "golem".into(), rate, helper, aim: Some(salvo::Aim { who: "golem".into(), hp: 9000, own, helper: companion, burst: false }), ..Quest::new("", vec![]) };
        let learned = |mut q: Quest, hp| {
            q.learn(&foe(hp));
            (q.rate, q.helper, q.aim.is_some())
        };
        let proves = |rate: f32, own: f32, companion: f32| {
            let mut q = q(rate, None, own, companion);
            q.aim.as_mut().unwrap().burst = true;
            q.learn(&foe(7000));
            q.proven
        };
        assert_eq!([proves(100.0, 4.0, 0.0), proves(100.0, 4.0, 2.0), proves(100.0, 0.0, 2.0), proves(0.0, 4.0, 2.0)], [true, true, false, false], "only what tells about the own units");
        assert_eq!(learned(q(0.0, None, 4.0, 0.0), 7000), (500.0, None, false));
        assert_eq!(learned(q(300.0, Some(0.0), 0.0, 2.0), 7000), (300.0, Some(1000.0), false));
        assert_eq!(learned(q(100.0, Some(300.0), 4.0, 2.0), 7000), (200.0, Some(600.0), false), "both took twice as much");
        assert_eq!(learned(q(0.0, Some(300.0), 4.0, 2.0), 7000), (350.0, Some(300.0), false), "600 were of the companion");
        assert_eq!(learned(Quest { proven: true, ..q(100.0, None, 4.0, 0.0) }, 7000), (100.0, None, false), "a limit burst has told it");
        assert_eq!(learned(q(100.0, Some(0.0), 4.0, 0.0), 7000), (500.0, Some(0.0), false));
        assert_eq!(learned(Quest { kind: "doga".into(), proven: true, ..q(100.0, Some(9.0), 4.0, 0.0) }, 7000), (500.0, None, false), "of another enemy");
        assert_eq!(learned(q(0.0, Some(9.0), 0.0, 0.0), 7000), (0.0, Some(9.0), false), "bursts that only heal");
        assert_eq!(learned(q(100.0, None, 4.0, 0.0), 9000), (100.0, None, false), "it was healed, or it is another one");
    }

    #[test]
    fn an_esper_brings_an_enemy_down_when_its_gauge_is_full() {
        let menu = skills(&items(&["mp 99", "Auto Crossbow Damage all enemies mp 3", "Hellfire Deal fire damage to all Ifrit enemies"]));
        let turn = |orbs: u32, hp: u32| {
            let q = Quest { menus: HashMap::from([("Edgar 670".to_string(), menu.clone())]), ..Quest::new("", vec!["defeat golem with an esper".into()]) };
            let foe = format!("Golem {hp}/10000 +target\n8 450 250 evoke gauge {orbs}/10");
            against(&foe, &["Edgar LB9% 670/670 30 cmd=attack", "Edgar LB9% 670/670 30 cmd=attack"], q, &Order::default()).0
        };
        let volley = ["s 100 1200 350 1200 200", "t 450 400", "s 200 1200 450 1200 200", "t 450 400", "x 100 1200 0 200 1200 45"];
        assert_eq!(turn(4, 4000), volley, "each hit fills the gauge");
        assert_eq!(turn(10, 6000), volley, "too much HP");
        assert_eq!(turn(10, 4000)[..3], ["s 200 1200 450 1200 200", "t 450 700", "t 200 1200"]);
        // The evocation that is asked for too brings it down by the way.
        let q = Quest { menus: HashMap::from([("Edgar 670".to_string(), menu.clone())]), ..Quest::new("", vec!["evoke an esper".into(), "defeat gol with an esper".into()]) };
        let foe = "Gol 500/900 +target\n8 450 250 evoke gauge 10/10";
        assert_eq!(against(foe, &["Edgar LB9% 670/670 30 cmd=attack"], q, &Order::default()).1.wants.iter().map(|w| w.left).collect::<Vec<_>>(), [0, 0]);
        // Too much HP, or not here yet: the gauge is kept for it, and filled before it comes.
        let both = |foe: &str, orbs: u32| {
            let q = Quest { menus: HashMap::from([("Edgar 670".to_string(), menu.clone())]), ..Quest::new("", vec!["evoke an esper".into(), "defeat golem with an esper".into()]) };
            against(&format!("{foe} +target\n8 450 250 evoke gauge {orbs}/10"), &["Edgar LB9% 670/670 30 cmd=attack"], q, &Order::default()).0.contains(&"t 450 700".to_string())
        };
        assert_eq!([both("Golem 9000/10000", 10), both("Hornet 90/130", 10), both("Golem 4000/10000", 10)], [false, false, true]);
        let early = Quest { menus: HashMap::from([("Edgar 670".to_string(), menu.clone())]), ..Quest::new("", vec!["defeat golem with an esper".into()]) };
        assert_eq!(against("Hornet 90/130 +target\n8 450 250 evoke gauge 4/10", &["Edgar LB9% 670/670 30 cmd=attack", "Edgar LB9% 670/670 30 cmd=attack"], early, &Order::default()).0, volley);
        // The only holder does what else is asked for as long as the last wave waits; a burst on a weak enemy is over.
        let one = |goal: &str, hp: u32| {
            let q = Quest { waves: Some(1), menus: HashMap::from([("Edgar 670".to_string(), [&menu[..], &skills(&items(&["mp 99", "Steal Steal an item from one enemy mp 4"]))].concat())]), ..Quest::new("", vec!["defeat golem with an esper".into(), goal.into()]) };
            against(&format!("Golem {hp}/10000 +target\n8 450 250 evoke gauge 10/10"), &["Edgar LB9% 670/670 30 cmd=attack"], q, &Order::default()).0[1].clone()
        };
        assert_eq!([one("use steal", 4000), one("use a limit burst", 1500)], ["t 450 600", "t 450 700"]);
        // The only holder heals until the esper can bring the end.
        let holder = skills(&items(&["mp 99", "Hellfire Deal fire damage to all Ifrit enemies", "Cura Restore HP for all allies mp 7 white 3"]));
        let opens = |orbs: u32, hp: u32| {
            let q = Quest { menus: HashMap::from([("Rosa 900".to_string(), holder.clone()), ("Rain 900".into(), vec![])]), ..Quest::new("", vec!["defeat golem with an esper".into()]) };
            let foe = format!("Golem {hp}/10000 +target\n8 450 250 evoke gauge {orbs}/10");
            against(&foe, &["Rosa LB9% 900/900 30 cmd=attack", "Rain LB9% 500/900 9 cmd=attack"], q, &Order::default()).0.contains(&"s 100 1200 350 1200 200".to_string())
        };
        assert_eq!([opens(4, 4000), opens(10, 9000)], [true, true]);
        // The companion does not help to fill the gauge when that could bring it down.
        let helped = |hp: u32| {
            let menus = ["Edgar 670", "Mams 900"].map(|u| (u.to_string(), menu.clone())).into();
            std::fs::write(cached("companion"), "Mams\nMiyuki").unwrap();
            let q = Quest { menus, ..Quest::new("", vec!["defeat golem with an esper".into()]) };
            against(&format!("Golem {hp}/30000 +target\n8 450 250 evoke gauge 6/10"), &["Edgar LB9% 670/670 30 cmd=attack", "Mams LB9% 900/900 30 cmd=attack"], q, &Order::default()).0.contains(&"s 200 1200 200 1350 200".to_string())
        };
        assert_eq!([helped(7000), helped(29_000)], [true, false]);
        // So does the only one with magic while the last wave waits for something else, and it revives.
        let mage = skills(&items(&["mp 99", "Banish Light damage to one enemy mp 3 white 2", "Cura Restore HP for all allies mp 7 white 3", "Raise Revive all KO'd allies mp 9 white 4"]));
        let first = |waves: u32, hp: u32| {
            let burst = skills(&items(&["mp 99", "Tools Damage all enemies +LB"]));
            let q = Quest { fresh: true, waves: Some(waves), menus: HashMap::from([("Rosa 900".to_string(), mage.clone()), ("Rain 900".into(), burst)]), ..Quest::new("", vec!["defeat golem with magic".into(), "use a limit burst".into()]) };
            let taps = against("Golem 4000/10000", &["Rosa LB9% 900/900 30 cmd=attack", &format!("Rain LB9% {hp}/900 9{}", if hp > 0 { " cmd=attack" } else { "" })], q, &Order { anyway: true, ..Order::default() }).0;
            taps[1].clone()
        };
        assert_eq!([first(1, 500), first(2, 500), first(1, 0), first(2, 0)], ["t 450 800", "t 450 1000", "t 450 900", "t 450 1000"]);
        // The last wave has to stand until the rest is done, for some turns.
        let turn = |waves: u32, careful: u32| {
            let q = Quest { waves: Some(waves), careful, menus: HashMap::from([("Edgar 670".to_string(), [&menu[..], &skills(&items(&["mp 99", "Tools Damage all enemies +LB"]))].concat())]), ..Quest::new("", vec!["defeat golem with an esper".into(), "use a limit burst".into()]) };
            let (taps, q) = against("Golem 4000/10000 +target\n8 450 250 evoke gauge 10/10", &["Edgar LB9% 670/670 30 cmd=attack"], q, &Order::default());
            (taps.contains(&"t 450 700".to_string()), q.careful)
        };
        assert_eq!([turn(1, 0), turn(2, 0), turn(1, 20)], [(false, 1), (true, 0), (true, 20)]);
        assert!(How::Burst.meets(&Need::LimitBurst) && !How::Magic.meets(&Need::LimitBurst), "what the end itself does is not waited for");
        assert!(How::Esper.meets(&Need::Evoke("".into())) && !How::Esper.meets(&Need::Evoke("siren".into())) && !How::Magic.meets(&Need::Magic("white".into())));
    }

    #[test]
    fn the_last_wave_waits_for_what_is_still_to_be_done() {
        let units = ["Edgar LB9% 670/670 30 cmd=attack", "Rain LB9% 900/900 9 cmd=attack"];
        let menu = skills(&items(&["mp 99", "Auto Crossbow Damage all enemies mp 3", "Tools Damage all enemies +LB"]));
        let turn = |waves: u32, foe: &str| {
            let q = Quest { waves: Some(waves), menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Rain 900".into(), vec![])]), ..Quest::new("", vec!["use a limit burst".into()]) };
            against(foe, &units, q, &Order::default())
        };
        assert_eq!(turn(1, "Hornet 90/130").0, ["t 100 1200", "s 200 1200 200 1350 200", "t 200 1200"], "only the weakest strikes");
        assert!([2, 0].iter().all(|n| turn(*n, "Hornet 90/130").0.last().unwrap().starts_with("x ")), "not the last one, or not known");
        assert_eq!(turn(1, "Ochu 4000/4000").0.last().unwrap(), "x 100 1200 0 200 1200 0");
        let (boss, q) = turn(1, "Ochu 90000/90000");
        assert!(!boss.iter().any(|t| t.contains(" 1350 ")) && boss.last().unwrap().starts_with("x "), "nobody guards against one that stands for long: {boss:?}");
        assert_eq!((q.careful, q.struck), (0, Some(("ochu".into(), 90_000, 0))));
        // When no list told how many waves there are, the tables do.
        let asks = |name: &str| {
            let q = Quest { menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Rain 900".into(), vec![])]), ..Quest::new(name, vec!["use a limit burst".into()]) };
            let (_, q) = against("Hornet 90/130", &units, q, &Order::default());
            (q.waves, q.careful)
        };
        assert_eq!(["Woods - North", "Woods - South", "Woods"].map(asks), [(Some(1), 1), (Some(2), 0), (Some(0), 0)]);
        // Its MP are gone, so the objective stays open: a full gauge is not spent on the boss.
        let q = |waves| Quest { waves: Some(waves), menus: HashMap::from([("Edgar 670".to_string(), menu.clone())]), ..Quest::new("", vec!["use auto crossbow".into()]) };
        let bursts = |waves| against("Ochu 90000/90000", &["Edgar LB100% 670/670 1 cmd=attack"], q(waves), &Order::default()).0.contains(&"t 450 500".to_string());
        assert_eq!([bursts(1), bursts(2)], [false, true]);
        let tired = Quest { waves: Some(1), careful: 20, menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Rain 900".into(), vec![])]), ..Quest::new("", vec!["use a limit burst".into()]) };
        assert!(against("Hornet 90/130", &units, tired, &Order::default()).0.last().unwrap().starts_with("x "), "not for ever");
        // Nothing waits for an item that the party does not have, but it is not done either.
        let q = Quest { waves: Some(1), menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Rain 900".into(), vec![])]), ..Quest::new("", vec!["use an item".into()]) };
        let (taps, q) = against("Hornet 90/130", &units, q, &Order { anyway: true, ..Order::default() });
        assert!(taps.last().unwrap().starts_with("x ") && q.careful == 0 && q.wants[0].left == 1, "{taps:?}");
        // The esper (it takes most of these 4000 HP) comes first: what is left then counts for the blow.
        let q = Quest { waves: Some(1), menus: HashMap::from([("Edgar 670".to_string(), [menu.clone(), skills(&items(&["mp 99", "Hellfire Deal fire damage to all Ifrit enemies"]))].concat())]), ..Quest::new("", vec!["evoke ifrit".into(), "use a limit burst".into()]) };
        let taps = against("Ochu 4000/4000\n8 450 250 evoke gauge 10/10", &[units[0], units[0]], q, &Order::default()).0;
        assert_eq!(taps[1..], ["t 450 700", "t 200 1200", "t 100 1200"], "no volley any more");
        // Of two bursts the first could end the wave: they wait for each other, and come on one frame.
        let two = |gauges: [u32; 2]| {
            let q = Quest { waves: Some(1), menus: HashMap::from([("Edgar 670".to_string(), menu.clone())]), ..Quest::new("", vec!["use 2 or more limit bursts".into()]) };
            let units = gauges.map(|lb| format!("Edgar LB{lb}% 670/670 30 cmd=attack"));
            let (taps, q) = against("Ochu 4000/4000", &units.each_ref().map(|u| u.as_str()), q, &Order::default());
            (taps, q.wants[0].left)
        };
        let (first, second) = (["s 100 1200 350 1200 200", "t 450 400"], ["s 200 1200 450 1200 200", "t 450 400"]);
        assert_eq!(two([100, 9]), ([&first[..], &second, &["x 100 1200 0 200 1200 0"]].concat().iter().map(|t| t.to_string()).collect(), 2), "a volley fills the other gauge");
        let (taps, left) = two([100, 100]);
        assert_eq!((taps.iter().filter(|t| *t == "t 450 500").count(), taps.last().unwrap().as_str(), left), (2, "x 200 1200 0 100 1200 0", 0));
        // Of two spells the one that does not poison, though it costs more.
        let spells = skills(&items(&["mp 99", "Bio Dark damage and poison one enemy mp 2 black 2", "Banish Light damage to one enemy mp 3 white 2"]));
        let q = Quest { waves: Some(1), menus: HashMap::from([("Rosa 800".to_string(), spells)]), ..Quest::new("", vec!["use magic 2 or more times".into()]) };
        assert_eq!(against("Ochu 4000/4000", &["Rosa LB9% 800/800 30 cmd=attack"], q, &Order::default()).0[1], "t 450 1000");
        // Nor by another mage beside the one who has it.
        let bio = skills(&items(&["mp 99", "Bio Dark damage and poison one enemy mp 2 black 2"]));
        let light = skills(&items(&["mp 99", "Banish Light damage to one enemy mp 3 white 2"]));
        let q = Quest { waves: Some(1), menus: HashMap::from([("Terra 700".to_string(), bio), ("Rosa 800".into(), light)]), ..Quest::new("", vec!["use magic 3 or more times".into()]) };
        let taps = against("Ochu 4000/4000", &["Terra LB9% 700/700 30 cmd=attack", "Rosa LB9% 800/800 30 cmd=attack"], q, &Order::default()).0;
        assert!(taps[0] == "s 200 1200 450 1200 200" && !taps.contains(&"s 100 1200 350 1200 200".to_string()), "{taps:?}");
        // What nobody can do at all is no reason to poison.
        let mixed = skills(&items(&["mp 99", "Bio Dark damage and poison one enemy mp 2 black 2"]));
        let light = skills(&items(&["mp 99", "Banish Light damage to one enemy mp 3 white 2"]));
        let q = Quest { fresh: true, waves: Some(1), menus: HashMap::from([("Terra 700".to_string(), mixed), ("Rosa 800".into(), light)]), ..Quest::new("", vec!["use magic 3 or more times".into(), "use green magic".into()]) };
        let taps = against("Ochu 4000/4000", &["Terra LB9% 700/700 30 cmd=attack", "Rosa LB9% 800/800 30 cmd=attack"], q, &Order { anyway: true, ..Order::default() }).0;
        assert!(taps.contains(&"s 200 1200 450 1200 200".to_string()) && !taps.contains(&"s 100 1200 350 1200 200".to_string()), "{taps:?}");
        // Also beside an enemy that has to fall in its own way, when there is no other.
        let spells = skills(&items(&["mp 99", "Bio Dark damage and poison one enemy mp 2 black 2"]));
        let q = Quest { waves: Some(1), menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Rosa 800".into(), spells)]), ..Quest::new("", vec!["use black magic".into(), "defeat ochu with a limit burst".into()]) };
        let taps = against("Ochu 4000/4000", &["Edgar LB9% 670/670 30 cmd=attack", "Rosa LB9% 800/800 30 cmd=attack"], q, &Order::default()).0;
        assert_eq!(taps[0], "s 200 1200 450 1200 200", "Rosa opens her menu: {taps:?}");
        // A burst that poisons does not count beside an enemy that has to fall to magic: the other one is not held for it.
        let mugen = skills(&items(&["mp 99", "Mugen Damage and chance of poisoning all enemies +LB"]));
        let q = Quest { waves: Some(1), menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Miyuki 800".into(), mugen), ("Rosa 800".into(), skills(&items(&["mp 99", "Banish Light damage to one enemy mp 3 white 2"])))]), ..Quest::new("", vec!["use 2 or more limit bursts".into(), "defeat ochu with magic".into()]) };
        let taps = against("Ochu 4000/4000", &["Edgar LB100% 670/670 30 cmd=attack", "Miyuki LB100% 800/800 30 cmd=attack", "Rosa LB9% 800/800 30 cmd=attack"], q, &Order::default()).0;
        assert!(taps.contains(&"t 450 500".to_string()), "{taps:?}");
        // When one of two full gauges has something else to do, the other one waits too.
        let both = skills(&items(&["mp 99", "Pray Restore HP for all allies +LB", "Banish Light damage to one enemy mp 3 white 2"]));
        let q = Quest { waves: Some(1), menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Rosa 800".into(), both)]), ..Quest::new("", vec!["use 2 or more limit bursts".into(), "use magic".into(), "deal light damage to an enemy".into()]) };
        let (taps, q) = against("Ochu 4000/4000", &["Edgar LB100% 670/670 30 cmd=attack", "Rosa LB100% 800/800 30 cmd=attack"], q, &Order::default());
        assert!(taps[1] == "t 450 1000" && !taps.contains(&"t 450 500".to_string()) && q.wants[0].left == 2, "{taps:?}");
        // More than all of them together have is not waited for, and a spell that is asked for too comes with them.
        let all = |goals: &[&str]| {
            let spells = skills(&items(&["mp 99", "Banish Light damage to one enemy mp 3 white 2"]));
            let q = Quest { waves: Some(1), menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Rosa 800".into(), spells)]), ..Quest::new("", goals.iter().map(|g| g.to_string()).collect()) };
            against("Ochu 4000/4000", &["Edgar LB100% 670/670 30 cmd=attack", "Edgar LB100% 670/670 30 cmd=attack", "Rosa LB100% 800/800 30 cmd=attack"], q, &Order::default()).0.pop().unwrap()
        };
        assert_eq!(all(&["use 3 or more limit bursts"]).matches(" 1200 0").count(), 2);
        assert_eq!(all(&["use 2 or more limit bursts", "use magic"]).matches(" 1200 0").count(), 3);
        // The burst ends the wave: what comes then is for the next call.
        let q = Quest { menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Rain 900".into(), vec![])]), ..Quest::new("", vec!["use a limit burst".into()]) };
        let (taps, q) = against("turn 4\n8 450 300 Hornet 90/130", &["Edgar LB100% 670/670 30 cmd=attack", units[1]], q, &Order::default());
        assert_eq!((taps, q.wave, q.last), (["s 100 1200 350 1200 200", "t 450 500", "x 100 1200 0"].map(String::from).to_vec(), 1, 4));
        // What a volley took counts: this one would not stand the next.
        let q = |took| Quest { waves: Some(1), took: [0, took], menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Rain 900".into(), vec![])]), ..Quest::new("", vec!["use a limit burst".into()]) };
        assert_eq!([2000, 3300].map(|took| against("Ochu 4000/9000", &units, q(took), &Order::default()).0.last().unwrap().starts_with("x ")), [true, false]);
        // The damage to an enemy that nobody aims at tells nothing.
        let q = || Quest { waves: Some(1), menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Rain 900".into(), vec![])]), ..Quest::new("", vec!["use a limit burst".into()]) };
        assert_eq!(against("Ochu 90000/90000\n8 700 300 Hornet 90/130", &units, q(), &Order::default()).1.struck, None);
        assert_eq!(against("Hornet 90/130\n8 700 300 Ochu 90000/90000", &units, q(), &Order::default()).1.struck, Some(("ochu".into(), 90_000, 0)));
        // For an esper its gauge is filled, and somebody who needs it is healed.
        let menus = HashMap::from([("Edgar 670".to_string(), [menu.clone(), skills(&items(&["mp 99", "Hellfire Deal fire damage to all Ifrit enemies"]))].concat()), ("Rain 900".into(), vec![])]);
        let q = Quest { waves: Some(1), menus: menus.clone(), ..Quest::new("", vec!["evoke ifrit".into()]) };
        assert_eq!(against("Ochu 90000/90000", &units, q, &Order::default()).1.struck, None, "it tells nothing about ordinary turns");
        let q = Quest { waves: Some(1), menus, ..Quest::new("", vec!["evoke ifrit".into()]) };
        assert_eq!(against("Ochu 4000/4000", &units, q, &Order::default()).0.last().unwrap(), "x 100 1200 0 200 1200 45");
        let cura = skills(&items(&["mp 99", "Cura Restore HP for all allies mp 7 white 3"]));
        let q = Quest { waves: Some(1), menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Rosa 900".into(), cura)]), ..Quest::new("", vec!["use a limit burst".into()]) };
        let taps = against("Ochu 4000/4000", &["Edgar LB9% 300/670 30 cmd=attack", "Rosa LB9% 900/900 9 cmd=attack"], q, &Order::default()).0;
        assert_eq!(taps[0], "s 200 1200 450 1200 200", "Rosa opens her menu first: {taps:?}");
    }

    #[test]
    fn a_thief_steals_once_in_each_wave_and_the_companion_goes_first_when_confusion_is_about() {
        let units = ["Edgar LB9% 670/670 30 cmd=attack", "Mams LB9% 900/900 9 cmd=attack"];
        let menu = skills(&items(&["mp 99", "Steal Steal an item from one enemy mp 4"]));
        let quest = |stolen, goals: &[&str]| Quest { stolen, confuses: true, menus: HashMap::from([("Edgar 670".to_string(), menu.clone()), ("Mams 900".into(), vec![])]), ..Quest::new("", goals.iter().map(|g| g.to_string()).collect()) };
        let order = Order { steal: true, ..Order::default() };
        let (taps, q) = against("Hornet 90/130", &units, quest(0, &["use steal"]), &order);
        assert_eq!(q.wants[0].left, 0, "it counts for an objective too");
        assert_eq!((&taps[..3], q.stolen), (&["s 100 1200 350 1200 200".to_string(), "t 450 600".into(), "t 100 1200".into()][..], 1));
        std::fs::write(cached("companion"), "Mams\nMiyuki").unwrap();
        let taps = against("Hornet 90/130", &units, quest(1, &[]), &order).0;
        assert_eq!(taps, ["x 200 1200 0 100 1200 60"]);
        let seen = |ill: &str| against("Hornet 90/130", &["Edgar LB9% 670/670 30 cmd=attack", &format!("Mams LB9% 900/900 {ill}9")], Quest { confuses: false, ..quest(1, &[]) }, &Order::default()).1.confuses;
        assert_eq!([seen("confusion 2t "), seen("poison ")], [true, false]);
        let without = Quest { menus: ["Edgar 670", "Mams 900"].map(|u| (u.to_string(), Vec::new())).into(), ..Quest::new("", Vec::new()) };
        assert!(against("Hornet 90/130", &units, without, &order).1.no_thief, "it says that nobody can");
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
        assert_eq!(["Rain\nKefka", "Half\nKefka", ""].map(|kept| helper_at(&team, kept)), [Some(2), None, None]);
        assert_eq!(units(&team.iter().collect::<Vec<_>>(), "Rain\nKefka"), ["Rain", "Alice Half-Nightmare", "Kefka"], "a player with the name of a unit");
        assert_eq!(fighters(&items(&["Rain LB9% 9/9 9 cmd=attack", "Fina LB9% 9/9 9 cmd=guard"])).iter().map(|f| f.strikes).collect::<Vec<_>>(), [true, false]);
    }

    #[test]
    fn an_esper_is_evoked_when_its_gauge_is_full() {
        let menu = |l: &[&str]| skills(&items(&[&["Anet 9/9", "Kefka", "mp 99"], l, &["list_return"]].concat()));
        let menus: HashMap<String, Vec<Skill>> = [
            ("Kefka 1756", menu(&["Wings of Ruin Damage all enemies +LB", "~Lunatic Voice (can't evoke) Deal water damage and put all Siren enemies to sleep", "Biora Dark damage and poison all enemies mp 12 black 5", "Drain Drain HP from one enemy mp 5 black 4"])),
            ("Miyuki 1681", menu(&["Mugen Damage all enemies +LB", "Hellfire Deal fire damage to all Ifrit enemies", "Hide Allow caster to escape battle for a set number of turns mp 0"])),
            ("Rain 2200", menu(&["Hellfire Deal fire damage to all Ifrit enemies"])),
        ].map(|(n, m)| (n.to_string(), m)).into();
        let team = fighters(&items(&["Kefka LB100% 1756/1756 90 cmd=attack", "Miyuki LB100% 1681/1681 90 cmd=attack", "Rain LB0% 2200/2200 90 cmd=attack"]));
        let evoke = |who: &str| Want { need: Need::Evoke(who.into()), left: 1 };
        assert_eq!(skill("Lunatic Voice Deal water damage and put all Siren enemies to sleep").as_ref(), Some(&menus["Kefka 1756"][1]), "the same when it can be evoked");
        assert_eq!(plan(&[evoke("siren")], &team, &menus, &[]), [(0, 1)]);
        assert_eq!(plan(&[evoke("ifrit")], &team[..2], &menus, &[]), [(1, 1)]);
        assert_eq!(impossible(&[evoke("golem")], &team, &menus, &[]), Some(&evoke("golem")));
        let fills = |orbs: u32, w: Want| filling(orbs, &[w], &team, &menus, &[]);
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
        assert!(party_fits(&helped, "party of 2 or less", false) && !party_fits(&helped, "party of 1 or less", false) && !party_fits(&helped, "party of 3 or more", false));
        let five = items(&["Rain lv 60", "Kefka lv 61", "Edgar lv 60", "Edgar lv 40", "Cecil lv 9", "Companion", "Lan 200"]);
        assert!(!party_fits(&five, "party of 5 or less", false) && party_fits(&five, "party of 5 or less", true), "a sixth one");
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
    fn play_presses_onward_to_the_enemies_that_it_senses() {
        let map = |text: &str| format!("MapScene 900 1600\n0 450 1200 »{text}\n1 300 1400 Yes\n2 600 1400 No\n");
        let list = "DungeonScene 900 1600\n0 450 500 ★0/3 Earth Shrine - Exit energy 5 battles 3 difficulty 10\n1 90 270 return\n";
        for (text, leaves) in [("You sense enemies ahead. Press onward?", false), ("Abandon exploration and return to the<br>map?", true)] {
            let (mut s, asked) = crate::fake::script(&map(text), &[list]);
            if leaves {
                s.leave();
            } else {
                s.one(&Order::default(), &[], Some(Quest::new("", Vec::new())));
            }
            assert!(asked.borrow()[0].contains("t 300 1400"), "{text}");
        }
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
        assert_eq!(impossible(&[fire.clone(), white.clone()], &team[..2], &menus, &[]), Some(&white), "nobody has white magic");
        assert_eq!(impossible(&[fire], &team[..2], &menus, &[]), None);
        assert_eq!(impossible(&[white], &team, &menus, &[]), None, "the menu of Cecil is not known yet");
        let kill = |how| want(Need::Kill("siren".into(), how), 1);
        assert_eq!(impossible(&[kill(How::Burst), kill(How::Magic)], &team[..2], &menus, &[]), None);
        let two = [want(Need::Kill("unei".into(), How::Burst), 1), want(Need::Kill("doga".into(), How::Magic), 1)];
        let next = |wants: &[Want], foes: &[&str]| {
            let (kill, prey) = hunted(wants, enemies(&items(foes)));
            (kill.map(|k| k.0), prey.map(|e| e.name))
        };
        assert_eq!(next(&two, &["Doga 500/500", "Hornet 9/9"]), (Some("doga".into()), Some("doga".into())), "the one that is here");
        assert_eq!(next(&two, &["Hornet 9/9"]), (Some("unei".into()), None));
        assert_eq!(next(&two[..0], &["Doga 500/500"]), (None, None));
        let area = |foes: &[&str]| far(&two, &enemies(&items(foes)), &team, [0, 0]);
        assert!(area(&["Doga 50000/60000", "Hornet 9/9"]) && area(&["Hornet 9/9"]));
        assert!(!area(&["Doga 300/9000"]) && !area(&["Doga 50000/60000", "Unei 300/9000"]), "each of them counts");
        assert_eq!([only(&team, &menus, Some(How::Burst), &[]), only(&team, &menus, Some(How::Magic), &[]), only(&team, &menus, None, &[])], [Some(0), None, None], "one gauge is full, two have spells");
        let healer = HashMap::from([("Cecil 9".to_string(), menu(&["Moon's Protection Boost DEF and SPR for all allies +LB", "Blizzard Ice damage to one enemy mp 9 black 1"]))]);
        assert_eq!(impossible(&[kill(How::Burst)], &team[2..], &healer, &[]), Some(&kill(How::Burst)), "a limit burst that does not strike");
        assert_eq!(impossible(&[kill(How::Magic)], &team[2..], &healer, &[]), Some(&kill(How::Magic)), "5 MP are too few");
    }
}
