//! Attack chain timing: hit frames of an ability/magic/limit burst/unit row, and the tap
//! offsets that make the hits of 2-6 attackers chain best. Rules read from libgame.so.
//!
//! The game runs one tick per rendered frame (60/s at best) and `speed` ticks per frame at
//! battle speed 1-3. A hit chains when it comes from another unit than the last hit on the same foe, at most
//! 20 ticks after it. It then adds 10% (+20% per shared element, +30% on the same tick).

use crate::data::{self, field};
use crate::fx::Blow;

/// Highest chain bonus in percent. Passives raise it to at most 700; `st` tells a unit's own limit.
const CAP: i32 = 300;
/// Largest distance in ticks between two hits of a chain.
const WINDOW: i32 = 20;
/// Ticks from the start of a spell, or of a skill of a chain family, until its unit begins with its next cast, which then comes as the
/// first one did: 53 later for a unit that stays where it is. (BattleUnit::initAction sets them, BattleUnit::loopAction counts them
/// down and looks for the next of the casts; before it all effects of this one have to be on their way.) After another ability its
/// unit first ends its movements, of which the tables do not tell.
const RECOVERY: i32 = 40;
/// Between two casts of one unit in one turn: "thundaga && drain".
pub const AND: &str = " && ";
/// Limit bursts whose delay was measured in battle, and how many ticks later than its frames say
/// each hits.
const MEASURED: [(&str, i32); 2] = [("207002407", 33), ("100042407", 0)];
/// Effect types that deal damage (F_TEXT_PROCESS_TYPE_EXPLAIN_LONG). Others never chain.
const DAMAGE: [&str; 24] = [
    "1", "10", "15", "21", "22", "23", "25", "40", "41", "42", "43", "70", "72", "81", "102", "103", "105", "112", "113",
    "124", "126", "159", "1007", "1016",
];

/// Takes a share of the HP (Graviga, Heartless Angel): seen in battle at the frame that its row says. Beside real
/// damage it does not count, as that is what a chain is for, nor when the unit or an ally pays it.
const SHARE: &str = "9";

#[derive(Clone, Copy, Debug, PartialEq)]
struct Hit {
    /// Ticks after the first action start.
    tick: i32,
    /// Action start of its cast: decides the order of hits on one tick.
    cast: i32,
    /// Percent of the damage of its effect.
    share: i32,
    /// Bit n = element n (fire, ice, ...).
    elems: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attack {
    hits: Vec<Hit>,
    /// Ticks from the tap to the first action start.
    lead: i32,
    /// Start of the last cast.
    last: i32,
    /// Ticks from that until the unit can begin with another one.
    busy: i32,
    /// `lead` is known. False for jump/warp/dash moves and for limit bursts that nobody measured.
    pub sure: bool,
    /// Tag-team attack (effect 165): the unit chains with itself, and a hit counts as this many.
    tag: i32,
    /// What passives of the unit add to the highest chain bonus ("chaincap" of `st`).
    limit: i32,
    /// How much its multiplier counts for a plan.
    weight: f32,
    /// Of two casts: what each deals is known.
    told: bool,
}

/// Decode a row of F_ABILITY_MST, F_MAGIC_MST, F_LIMITBURST_MST or F_UNIT_MST (normal attack).
/// Weapon elements are not in it. None if the row deals no damage.
pub fn attack(row: &str) -> Option<Attack> {
    let list = |k: &str| field(row, k).unwrap_or_default();
    let (starts, types) = (list("PI18xnkD"), list("2kq0BpnD"));
    let (starts, types): (Vec<_>, Vec<_>) = (starts.split('@').collect(), types.split('@').collect());
    let elems = list("Jn6BbR2P").split(',').take(8).enumerate().fold(0, |m, (i, e)| m | u8::from(e != "0" && !e.is_empty()) << i);
    let tag = types.iter().position(|t| *t == "165").map_or(0, |i| {
        list("Ha9G5sCS").split('@').nth(i).and_then(|p| p.split(',').nth(1)?.parse().ok()).unwrap_or(1)
    });
    let targets = list("a4hXTIm0");
    let targets: Vec<_> = targets.split('@').collect();
    let only_shares = !types.iter().any(|t| DAMAGE.contains(t));
    let deals = |i: usize| types.get(i).is_some_and(|t| DAMAGE.contains(t) || only_shares && *t == SHARE && targets.get(i) == Some(&"1"));
    let mut hits = Vec::new();
    let frames = list("a9DvZ70c");
    // A single list of frames is that of the effect that deals the damage.
    let only = (0..types.len()).find(|i| deals(*i)).filter(|_| !frames.contains('@')).unwrap_or(0);
    for (i, effect) in frames.split('@').enumerate().map(|(i, f)| (i + only, f)) {
        if types.get(i).is_some_and(|t| !t.is_empty()) && !deals(i) {
            continue;
        }
        let start: i32 = starts.get(i).and_then(|s| s.parse().ok()).unwrap_or(0);
        for h in effect.split('-') {
            let mut n = h.split(':').map(|v| v.parse::<i32>().unwrap_or(0));
            let (frame, share) = (n.next().unwrap_or(0), n.next().unwrap_or(0));
            if share > 0 {
                hits.push(Hit { tick: (start - 1).max(0) + frame.max(1), cast: 0, share, elems });
            }
        }
    }
    hits.sort_by_key(|h| h.tick);
    let (lead, sure) = walk(row);
    // A unit row names its limit burst too.
    let burst = field(row, "PR2HIc71").filter(|_| field(row, "3HriTp6B").is_none());
    let late = burst.as_ref().and_then(|id| MEASURED.iter().find(|m| m.0 == id)).map(|m| m.1);
    let (lead, sure) = (lead + late.unwrap_or(0), sure && (burst.is_none() || late.is_some()));
    (!hits.is_empty()).then_some(Attack { hits, lead, last: 0, busy: busy(&starts), sure, tag, limit: 0, weight: 1.0, told: true })
}

/// See `RECOVERY`. `starts`: when each effect of a skill begins.
fn busy(starts: &[&str]) -> i32 {
    starts.iter().filter_map(|s| s.parse::<i32>().ok()).max().map_or(RECOVERY, |last| RECOVERY.max(last + 1))
}

/// A skill as one of two casts of a turn: without a hit when it deals no damage, which then only takes its time.
fn cast(row: &str) -> Option<Attack> {
    attack(row).or_else(|| {
        effect(row)?;
        let (lead, sure) = walk(row);
        Some(Attack { hits: Vec::new(), lead, last: 0, busy: busy(&field(row, "PI18xnkD").unwrap_or_default().split('@').collect::<Vec<_>>()), sure, tag: 0, limit: 0, weight: 1.0, told: true })
    })
}

/// Ticks from the tap to the first action start, and whether that is sure: by the move type of the skill, else of the
/// unit. 12 ticks of walking, none when it stays.
fn walk(row: &str) -> (i32, bool) {
    let mv = field(row, "Af2Pc0Jz").or_else(|| field(row, "rtw4F6hn")).unwrap_or_default();
    match mv.as_str() {
        "1" | "6" => (24, true),
        "2" | "3" => (25, false),
        "5" => (16, false),
        _ => (13, true),
    }
}

/// Effect types that may deal damage, but the row does not tell how: another skill behind a limit of its use, a random
/// power, the MP or the evoke gauge that is left, a part of the own HP, a song; or that deal it in a later turn, as a
/// jump.
const HIDDEN: [&str; 11] = ["13", "29", "39", "52", "99", "130", "131", "134", "157", "169", "1024"];

/// Ticks from the tap until all effects of a skill have come that deals no damage, as a break or a boost.
fn effect(row: &str) -> Option<i32> {
    if field(row, "2kq0BpnD").unwrap_or_default().split('@').any(|t| HIDDEN.contains(&t)) {
        return None;
    }
    let (starts, frames) = (field(row, "PI18xnkD").unwrap_or_default(), field(row, "a9DvZ70c").unwrap_or_default());
    let number = |n: &str| n.parse::<i32>().unwrap_or(0);
    let starts: Vec<i32> = starts.split('@').map(number).collect();
    let last = |f: &str| f.split('-').map(|h| number(h.split(':').next().unwrap_or(""))).max().unwrap_or(0);
    let comes = frames.split('@').enumerate().map(|(i, f)| starts.get(i).copied().unwrap_or(0) + last(f)).max();
    Some(walk(row).0 + comes.unwrap_or(0))
}

/// `taps row TEXT / unit NAME / finish row TEXT .. / row TEXT && row TEXT`: when each unit of a turn is tapped; `&&` stands between two
/// casts of one unit. Attacks with many hits build
/// the chain, and the one with the fewest lands on its top unless another one is marked. What deals no damage comes
/// first, so that a break or a boost counts for all of them. The first line tells what each is, '-' = no attack, '?' = the
/// tables do not tell: it is tapped at once, and nobody waits for it. The last line, "deals 5.61 0 4.20 last @95", tells what
/// comes of each with this chain, in multiples of ATK²/DEF, and when the last hit comes. `taps close ..`: all of them are tapped before the first one hits, as that can
/// end the wave; `taps same ..`: on one frame.
pub fn turn(q: &str, speed: Option<u32>) -> String {
    let (when, q) = [("close ", When::Close), ("same ", When::Same)].into_iter().find_map(|(word, when)| Some((when, q.strip_prefix(word)?))).unwrap_or((When::Best, q));
    let parts = marked(q);
    let (found, others) = known(&parts.iter().map(|p| p.1).collect::<Vec<_>>());
    let marks: Vec<bool> = parts.iter().map(|p| p.0).collect();
    let powers: Vec<f32> = found.iter().map(|f| f.as_ref().map_or(0.0, |f| power(&f.0))).collect();
    order_turn(&found, &marks, &others, &powers, speed.unwrap_or(1), when).0
}

/// `sim def=25 spr=25 res=fire:-20 cal=1.1 / finish atk=212 mag=71 level=60 killer=50 QUERY / ..`: what each of a turn takes
/// from an enemy: "1@251 ~206000304 lb King of Machines 22829"; `~`, `-` and `?` as for `taps`. times=2: it strikes twice. QUERY: as for `taps`, the name of a skill, or "burst UNIT".
/// Damage = ATK² / DEF (or MAG² / SPR) x skill x (1 + level / 100) x killer x resistance x chain, at a mean roll.
pub fn sim(q: &str, speed: Option<u32>) -> String {
    let (target, parts) = q.split_once(" / ").unwrap_or((q, ""));
    let target = values(target).0;
    let parts: Vec<(bool, (Vec<(&str, &str)>, &str))> = marked(parts).into_iter().map(|p| (p.0, values(p.1))).collect();
    let ask = |(_, (v, query)): &(bool, (Vec<(&str, &str)>, &str))| {
        let burst = query.strip_prefix("burst ").and_then(|unit| data::burst(unit, value(v, "level", 1.0) as u32));
        burst.map_or(query.to_string(), |id| format!("lb {id}"))
    };
    let asked: Vec<String> = parts.iter().map(ask).collect();
    let (found, others) = known(&asked.iter().map(String::as_str).collect::<Vec<_>>());
    // Nobody has told the DEF or SPR of the units.
    let ours = |all: Vec<Blow>| if all.iter().any(|b| b.other) { Vec::new() } else { all };
    let blows: Vec<Vec<Blow>> = found.iter().map(|f| f.as_ref().filter(|f| f.1.told).map_or(Vec::new(), |f| ours(blows(&f.0)))).collect();
    let takes = |i: usize| damage(&blows[i], &parts[i].1 .0, &target);
    let marks: Vec<bool> = parts.iter().map(|p| p.0).collect();
    let (_, taps, deals) = order_turn(&found, &marks, &others, &(0..parts.len()).map(takes).collect::<Vec<_>>(), speed.unwrap_or(1), When::Best);
    let line = |i: usize| {
        let name = match (&found[i], others[i]) {
            (Some(f), _) if !blows[i].is_empty() => format!("{}{}", if f.1.sure { "" } else { "~" }, told(&f.0)),
            (None, Some(_)) => format!("- {}", told(&asked[i])),
            _ => format!("? {}", told(&asked[i])),
        };
        format!("{}@{} {name} {:.0}\n", i + 1, taps[i], deals[i])
    };
    (0..parts.len()).map(line).collect()
}

/// What a skill of this unit takes from the target without a chain.
fn damage(blows: &[Blow], unit: &[(&str, &str)], target: &[(&str, &str)]) -> f32 {
    let resists = target.iter().find(|v| v.0 == "res").map_or("", |v| v.1);
    let resist = |what: &str| resists.split(',').find_map(|r| r.split_once(':').filter(|r| r.0 == what)?.1.parse::<f32>().ok()).unwrap_or(0.0);
    // Of several elements the mean counts.
    let left = |elems: &[usize]| 1.0 - if elems.is_empty() { resist("non-elemental") } else { elems.iter().map(|e| resist(data::ELEM[*e])).sum::<f32>() / elems.len() as f32 } / 100.0;
    let one = |stat: &str, against: &str, kind: &str| value(unit, stat, 0.0).powi(2) / value(target, against, 25.0).max(1.0) * (1.0 - resist(kind) / 100.0);
    let (atk, mag) = (one("atk", "def", "phys"), one("mag", "spr", "mag"));
    let all = blows.iter().fold(0.0, |sum, b| sum + (b.atk * atk + b.mag * mag) * left(&b.elems));
    all * (1.0 + value(unit, "level", 1.0) / 100.0) * (1.0 + value(unit, "killer", 0.0) / 100.0) * value(unit, "times", 1.0) * MEAN * value(target, "cal", 1.0)
}

/// The number of a "key=value" word.
fn value(all: &[(&str, &str)], key: &str, default: f32) -> f32 {
    all.iter().find(|v| v.0 == key).and_then(|v| v.1.parse().ok()).unwrap_or(default)
}

/// The "key=value" words at the start, and what stands behind them.
fn values(part: &str) -> (Vec<(&str, &str)>, &str) {
    let (mut all, mut rest) = (Vec::new(), part.trim());
    while let Some(pair) = rest.split(' ').next().and_then(|w| w.split_once('=')) {
        all.push(pair);
        rest = rest.split_once(' ').map_or("", |r| r.1.trim_start());
    }
    (all, rest)
}

/// Damage varies from 85% to 100%.
const MEAN: f32 = 0.925;

/// For each query the attack, or when the last effect comes of a skill that deals no damage. Two casts ("A && B") are one attack
/// with the names of both.
fn known(asked: &[&str]) -> (Vec<Option<(String, Attack)>>, Vec<Option<i32>>) {
    let one = |q: &str| -> (Option<(String, Attack)>, Option<i32>) {
        if let Some((first, second)) = q.split_once(AND) {
            return two(first, second);
        }
        let found = data::attack(q, attack).filter(|f| whole(q, &f.0));
        let other = if found.is_some() || q.starts_with("unit ") { None } else { data::attack(q, effect).map(|e| e.1) };
        match pair(q).filter(|_| found.is_none() && other.is_none()) {
            Some((first, second)) => two(first, second),
            None => (found, other),
        }
    };
    asked.iter().map(|q| one(q)).unzip()
}

/// The names of two casts: "thundara+drain". A skill can have such a name too ("Metsu + Fist"): look for that first. Not
/// the row of a menu, which can have a plus in its text: ".. +lb".
fn pair(name: &str) -> Option<(&str, &str)> {
    let (first, second) = Some(name).filter(|n| !["row ", "unit ", "lb "].iter().any(|kind| n.starts_with(kind)))?.split_once('+')?;
    Some((first.trim(), second.trim())).filter(|both| !both.0.is_empty() && !both.1.is_empty())
}

fn two(first: &str, second: &str) -> (Option<(String, Attack)>, Option<i32>) {
    // With when its last effect comes.
    let read = |row: &str| Some((cast(row)?, effect(row).unwrap_or(0)));
    // Skills that let a unit cast twice do it mostly with spells.
    let skill = |q: &str| Some(q).filter(|q| !q.starts_with("row ")).and_then(|q| data::spell(q, read)).or_else(|| data::attack(q, read));
    let (Some((first, (a, ends))), Some((second, (b, then)))) = (skill(first), skill(second)) else { return (None, None) };
    if a.hits.is_empty() && b.hits.is_empty() {
        return (None, Some(ends.max(a.lead + a.busy + then)));
    }
    // The hits of the stronger one count for more.
    let scaled = |name: &str, attack: &Attack| {
        let power = (power(name) * 100.0).round().max(1.0) as i32;
        Attack { hits: attack.hits.iter().map(|h| Hit { share: h.share * power, ..*h }).collect(), ..attack.clone() }
    };
    let both = scaled(&first, &a).then(&scaled(&second, &b));
    let told = [(&first, &a), (&second, &b)].iter().all(|(name, attack)| attack.hits.is_empty() || !data::blows(name).is_empty());
    let sure = both.sure && data::paced(&first);
    (Some((format!("{first}{AND}{second}"), Attack { sure, told, ..both })), None)
}

/// What the skills of this name deal: see `data::blows`.
fn blows(found: &str) -> Vec<Blow> {
    found.split(AND).flat_map(data::blows).collect()
}

/// That without a unit, in multiples of ATK²/DEF.
fn power(found: &str) -> f32 {
    blows(found).iter().map(Blow::times).sum()
}

/// A name for the player: "20220 magic Thundaga x2", "20100 magic Thundara + 20160 magic Drain".
fn told(found: &str) -> String {
    match found.split_once(AND) {
        Some((a, b)) if a == b => format!("{a} x2"),
        _ => found.replace(AND, " + "),
    }
}

/// Whether what was found for "unit NAME" has just this name: "Dark" is a player, whose companion stands there, and not
/// "8 unit Dark Fina".
fn whole(asked: &str, found: &str) -> bool {
    let name = |s: &str| data::plain(s).replace('/', " ");
    asked.strip_prefix("unit ").is_none_or(|unit| found.split_once(" unit ").is_some_and(|f| name(f.1) == name(unit)))
}

/// Each part, and whether it has to land on the top.
fn marked(q: &str) -> Vec<(bool, &str)> {
    q.split('/').map(str::trim).map(|p| p.strip_prefix("finish ").map_or((false, p), |p| (true, p))).collect()
}

/// The text of `taps`, the taps, and what each deals. `others`: when the last effect of each has come that is no attack; `powers`: what each deals without a chain.
fn order_turn(found: &[Option<(String, Attack)>], marks: &[bool], others: &[Option<i32>], powers: &[f32], speed: u32, when: When) -> (String, Vec<u32>, Vec<f32>) {
    let places: Vec<usize> = (0..found.len()).filter(|i| found[*i].is_some()).collect();
    let mut attacks: Vec<Attack> = found.iter().flatten().map(|a| a.1.clone()).collect();
    let marked = places.iter().position(|i| marks[*i]);
    let few = || (0..attacks.len()).rev().min_by_key(|i| attacks[*i].hits.len());
    let last = marked.or_else(few).filter(|_| attacks.len() > 1);
    if let Some(i) = last {
        attacks[i].weight = 10.0;
    }
    let mut plan = plan(&attacks, speed, when);
    let start = plan.taps.iter().zip(&attacks).map(|(t, a)| *t as i32 + a.lead).min().unwrap_or(0);
    let wait = others.iter().flatten().max().map_or(0, |b| (b + 1 - start).max(0)) as u32;
    let mut taps = vec![0; found.len()];
    places.iter().zip(&plan.taps).for_each(|(i, t)| taps[*i] = t + wait);
    plan.taps = taps;
    let name = |(i, f): (usize, &Option<(String, Attack)>)| f.as_ref().map_or(if others[i].is_some() { "-" } else { "?" }.into(), |(name, a)| {
        format!("{}{}{}", if last.is_some_and(|l| places[l] == i) { "finish " } else { "" }, if a.sure { "" } else { "~" }, told(name))
    });
    let weak = last.is_some_and(|l| attacks[l].crowded() && plan.mults.iter().any(|m| *m > plan.mults[l]));
    let note = if weak { ", the finish gets less: its own hits follow each other, and that breaks a chain" } else { "" };
    let end = places.iter().zip(&attacks).map(|(i, a)| plan.taps[*i] as i32 + a.lead + a.hits.iter().map(|h| h.tick).max().unwrap_or(0)).max().unwrap_or(0);
    let deals: Vec<f32> = powers.iter().enumerate().map(|(i, p)| p * places.iter().position(|n| *n == i).map_or(1.0, |n| plan.mults[n])).collect();
    let told: String = deals.iter().map(|d| format!(" {d:.2}")).collect();
    let text = format!("{}\n{plan}{note}\ndeals{told} last @{end}\n", found.iter().enumerate().map(name).collect::<Vec<_>>().join(" / "));
    (text, plan.taps, deals)
}

impl Attack {
    /// Whether much of it comes on frames that follow each other, as with Mugen, which hits nine times on nine frames: no
    /// other hit fits between them.
    fn crowded(&self) -> bool {
        let close: i32 = self.hits.windows(2).filter(|h| h[1].tick - h[0].tick == 1).map(|h| h[1].share).sum();
        close * 3 > self.hits.iter().map(|h| h.share).sum::<i32>()
    }

    /// Add the next cast of the same unit (dual cast, or the second round of dual wield).
    pub fn then(mut self, next: &Attack) -> Attack {
        let d = self.last + self.busy + next.lead;
        self.hits.extend(next.hits.iter().map(|h| Hit { tick: h.tick + d, cast: h.cast + d, ..*h }));
        self.hits.sort_by_key(|h| h.tick); // a slow spell hits after a quick one that is cast behind it
        Attack { last: d + next.last, busy: next.busy, sure: self.sure && next.sure, ..self }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// Tap tick of each attacker, first tap = 0.
    pub taps: Vec<u32>,
    pub hits: usize,
    /// Longest chain (as the game counts it: the first hit is 0), hits on the tick of the last.
    pub chain: i32,
    pub sparks: usize,
    /// Average damage multiplier of each attacker, weighted by hit share, and the highest one.
    pub mults: Vec<f32>,
    pub peak: f32,
}

/// Play the hits with the given tap ticks. `taps` in the result stays empty.
fn play(attacks: &[Attack], taps: &[i32]) -> Plan {
    let mut all: Vec<(i32, i32, usize, &Hit)> = Vec::new();
    for (u, (a, t)) in attacks.iter().zip(taps).enumerate() {
        all.extend(a.hits.iter().map(|h| (t + a.lead + h.tick, t + a.lead + h.cast, u, h)));
    }
    all.sort_by_key(|h| (h.0, h.1, h.2));
    let (mut chain, mut per, mut last): (i32, i32, Option<(i32, usize, u8)>) = (0, 0, None);
    let mut p = Plan { taps: vec![], hits: all.len(), chain: 0, sparks: 0, mults: vec![], peak: 1.0 };
    let mut sums = vec![(0.0, 0.0); attacks.len()];
    for (tick, _, u, h) in all {
        match last {
            Some((t, by, elems)) if (by != u || attacks[u].tag > 0) && tick - t <= WINDOW => {
                let n = attacks[u].tag.max(1);
                chain += n;
                per += 10 * n + 20 * (elems & h.elems).count_ones() as i32 + 30 * i32::from(tick == t);
                p.sparks += usize::from(tick == t);
            }
            _ => (chain, per) = (0, 0),
        }
        last = Some((tick, u, h.elems));
        let mult = 1.0 + per.min(CAP + attacks[u].limit) as f32 / 100.0;
        p.chain = p.chain.max(chain);
        p.peak = p.peak.max(mult);
        sums[u].0 += mult * h.share as f32;
        sums[u].1 += h.share as f32;
    }
    p.mults = sums.iter().map(|(m, s)| m / s.max(1.0)).collect();
    p
}

/// When the attackers may be tapped.
#[derive(Clone, Copy, PartialEq)]
pub enum When {
    Best,
    /// The last tap comes before the first hit.
    Close,
    /// All on one frame.
    Same,
}

/// Best tap times for the attackers at battle speed 1-3. A tap can arrive one frame early or
/// late, so a time counts with its neighbours.
pub fn plan(attacks: &[Attack], speed: u32, when: When) -> Plan {
    let speed = speed.clamp(1, 3) as i32;
    let mut taps: Vec<i32> = Vec::new();
    let far = |taps: &[i32]| {
        let first = taps.iter().zip(attacks).map(|(t, a)| t + a.lead + a.hits[0].tick).min();
        first <= taps.iter().copied().max()
    };
    let deal = |taps: &[i32]| play(&attacks[..taps.len()], taps).mults.iter().zip(attacks).map(|(m, a)| m * a.weight).sum::<f32>();
    let gain = |taps: &[i32]| if when == When::Close && far(taps) { 0.0 } else { deal(taps) };
    for round in 0..3 {
        for u in 0..attacks.len() {
            if round == 0 {
                taps.push(0);
            }
            if u == 0 || when == When::Same {
                continue;
            }
            let end = |a: &Attack| a.lead + a.hits.iter().map(|h| h.tick).max().unwrap_or(0);
            let reach = attacks.iter().map(end).max().unwrap_or(0) / speed;
            let at = |t: i32| {
                let mut v = taps.clone();
                v[u] = t * speed;
                gain(&v)
            };
            let g: Vec<f32> = (-reach - 1..=reach + 1).map(at).collect();
            let score = |i: usize| g[i - 1] + 2.0 * g[i] + g[i + 1];
            // On a tie the earlier tap wins, so that the turn stays short.
            let best = (1..g.len() - 1).min_by(|&a, &b| score(b).total_cmp(&score(a)).then((a as i32 - reach - 1).abs().cmp(&(b as i32 - reach - 1).abs())));
            taps[u] = (best.unwrap_or(1) as i32 - reach - 1) * speed;
        }
    }
    let first = taps.iter().copied().min().unwrap_or(0);
    let mut p = play(attacks, &taps);
    p.taps = taps.iter().map(|t| (t - first) as u32).collect();
    p
}

impl std::fmt::Display for Plan {
    /// `x @0 @0: 18 hits chain 17 spark 9 x3.27 x3.43 peak x4.00`
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "x")?;
        self.taps.iter().try_for_each(|t| write!(f, " @{t}"))?;
        write!(f, ": {} hits chain {} spark {}", self.hits, self.chain, self.sparks)?;
        self.mults.iter().try_for_each(|m| write!(f, " x{m:.2}"))?;
        write!(f, " peak x{:.2}", self.peak)
    }
}

/// One attack of the command: name, casts, what the unit adds to the highest chain bonus,
/// whether it is the finisher, and the frame of its first hit if that was measured.
fn order(part: &str) -> (&str, usize, i32, bool, Option<i32>) {
    let (part, finish) = part.strip_prefix("finish ").map_or((part, false), |p| (p, true));
    let (part, first) = part.rsplit_once(" @").and_then(|(a, f)| Some((a.trim(), Some(f.parse().ok()?)))).unwrap_or((part, None));
    // Names end in "+1" too; chain limits come in steps of 20 or more.
    let number = |n: &str| n.parse::<i32>().ok().filter(|n| *n >= 20);
    let (part, limit) = part.rsplit_once(" +").and_then(|(a, n)| Some((a.trim(), number(n)?))).unwrap_or((part, 0));
    let (name, n) = part.rsplit_once(" x").and_then(|(a, n)| Some((a, n.parse().ok()?))).unwrap_or((part, 1));
    (name, n, limit, finish, first)
}

/// `chain A / B xN / ...`: the best tap frames for `x`, for abilities, magic, limit bursts, or
/// units (their normal attack) by name or id; "xN" = cast N times in a row, "A + B" = two casts of one unit, "+N" = the unit's
/// chaincap, "finish A" = the attack that has to land on the top of the chain, "@F" = its first
/// hit comes F frames after the tap, as `hits` told.
/// Without a `speed`, as the game does not run, it plans for x1 and says so.
pub fn command(q: &str, speed: Option<u32>) -> String {
    let (mut attacks, mut names) = (Vec::new(), Vec::new());
    for part in q.split('/').map(str::trim) {
        let (name, n, limit, finish, first) = order(part);
        let found = data::attack(name, attack).or_else(|| pair(name).and_then(|(a, b)| two(a, b).0));
        let Some((label, mut one)) = found.map(|f| (told(&f.0), f.1)) else { return format!("!no attack named '{name}'\n") };
        if let Some(f) = first {
            (one.lead, one.sure) = (f - one.hits[0].tick, true);
        }
        names.push(if one.sure { label } else { format!("~{label}") });
        let all = (1..n.clamp(1, 6)).fold(one.clone(), |a, _| a.then(&one));
        attacks.push(Attack { limit: limit.min(400), weight: if finish { 10.0 } else { 1.0 }, ..all });
    }
    if !(2..=6).contains(&attacks.len()) {
        return "!chain: 2 to 6 attacks expected, for example chain bolting strike / 100000202\n".into();
    }
    let note = if speed.is_none() { "planned for speed x1: the speed of the game cannot be read now\n" } else { "" };
    format!("{}\n{}\n{note}", names.join(" / "), plan(&attacks, speed.unwrap_or(1), When::Best))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_attack_that_takes_a_share_of_the_hp_can_finish_a_chain() {
        let angel = attack(r#"{"Ga5V42LZ":"201530","Af2Pc0Jz":"4","a4hXTIm0":"1","2kq0BpnD":"9","PI18xnkD":"150","Ha9G5sCS":"75,75,100","a9DvZ70c":"0:100:2:2"}"#).unwrap();
        assert_eq!((angel.lead + angel.hits[0].tick, angel.sure), (163, true), "frames after its tap");
        let dark_lightning = attack(r#"{"Af2Pc0Jz":"0","a4hXTIm0":"1@1","2kq0BpnD":"15@9","PI18xnkD":"0@0","a9DvZ70c":"150:100:2:2@60:100:2:2"}"#).unwrap();
        assert_eq!(dark_lightning.hits.iter().map(|h| h.tick).collect::<Vec<_>>(), [150], "its damage");
        assert_eq!(attack(r#"{"a4hXTIm0":"5@3","2kq0BpnD":"64@9","PI18xnkD":"0@0","a9DvZ70c":"60:100:2:2@60:100:2:2"}"#), None, "it pays with its own HP");
    }

    #[test]
    fn a_turn_is_summed_from_the_tables() {
        let g = data::tests::game("sim");
        let names = |file: &str, key: &str, rows: &[(&str, &str)]| g.write(&format!("data/static/text_decoded/F_TEXT_{file}.ndjson"), &rows.iter().map(|(id, n)| format!("{{\"key\":\"MST_{key}_{id}\",\"v\":[\"{n}\"]}}\n")).collect::<String>());
        names("UNITS_NAME", "UNIT_NAME", &[("71", "Edgar"), ("72", "Santa Roselia")]);
        names("LIMIT_BURST_NAME", "LIMITBURST_NAME", &[("71", "Tools"), ("72", "Pray")]);
        let row = |id: &str, more: &str| format!("{{{id},\"Af2Pc0Jz\":\"4\",\"PI18xnkD\":\"0\",{more}}}\n");
        let strikes = "\"Isb1GDe2\":\"1\",\"2kq0BpnD\":\"1\",\"a4hXTIm0\":\"1\",\"Ha9G5sCS\":\"0,0,0,0,0,100,200,0\",\"a9DvZ70c\":\"42:100:2:2\"";
        g.write("data/static/mst_decoded/F_UNIT_MST.ndjson", &["71", "72"].map(|n| row(&format!("\"3HriTp6B\":\"{n}\",\"aU3o2D4t\":\"60\",\"PR2HIc71\":\"{n}\""), strikes)).concat());
        let heals = "\"2kq0BpnD\":\"2\",\"a4hXTIm0\":\"2\",\"Ha9G5sCS\":\"0,0,900,100\",\"a9DvZ70c\":\"42:100:2:2\"";
        g.write("data/static/mst_decoded/F_LIMITBURST_MST.ndjson", &[row("\"PR2HIc71\":\"71\"", strikes), row("\"PR2HIc71\":\"72\"", heals)].concat());
        data::tests::ROOT.set(g.to_string());
        let lines = |q: &str| sim(q, None).lines().map(String::from).collect::<Vec<_>>();
        assert_eq!(lines("def=25 spr=25 / level=60 atk=100 mag=9 unit Edgar"), ["1@0 71 unit Edgar 592"]);
        let both = lines("def=25 spr=25 / level=60 atk=100 mag=9 burst Edgar / level=60 atk=100 mag=9 unit Santa Roselia");
        assert_eq!(both, ["1@0 ~71 lb Tools 1184", "2@0 72 unit Santa Roselia 829"], "the second hit on one frame has 40% more");
        let turn = lines("def=25 spr=25 / level=60 atk=100 mag=9 burst Santa Roselia / level=60 atk=100 mag=9 unit Roselia / level=61 atk=100 mag=9 burst Edgar");
        assert_eq!(turn, ["1@0 - lb 72 0", "2@0 ? unit Roselia 0", "3@0 ? burst Edgar 0"], "one that heals does not strike; no such name; no form of this level");
    }

    #[test]
    fn damage_follows_the_formula_of_the_game() {
        let (unit, query) = values("finish=1 level=80 atk=108 mag=168 killer=50 burst Kefka the=Great");
        assert_eq!((unit.len(), query), (5, "burst Kefka the=Great"));
        let takes = |blow: Blow, unit: &str, target: &str| damage(&[blow], &values(unit).0, &values(target).0).round();
        // Kefka against Lopros, 2026-12-30: with a chain of x4 the game showed 21,124.
        let burst = || Blow { atk: 0.0, mag: 2.5, elems: vec![], other: false };
        assert_eq!(takes(burst(), "level=80 atk=108 mag=168", "def=90 spr=25"), 4699.0);
        assert_eq!(takes(burst(), "level=80 atk=108 mag=168 killer=50", "def=90 spr=25 cal=1.2"), 8459.0);
        assert_eq!(takes(burst(), "level=80 atk=108 mag=168 times=2", "spr=25"), 9399.0);
        let fire_ice = |atk| Blow { atk, mag: 0.0, elems: vec![0, 1], other: false };
        assert_eq!(takes(fire_ice(1.0), "level=0 atk=100 mag=1", "def=25 spr=1 res=fire:-50,ice:100,dark:80"), 278.0, "a quarter less");
        assert_eq!(takes(Blow { elems: vec![], ..fire_ice(1.0) }, "level=0 atk=100 mag=1", "def=25 spr=1 res=fire:-50"), 370.0);
        assert_eq!(takes(Blow { elems: vec![], ..fire_ice(1.0) }, "level=0 atk=100 mag=1", "def=25 spr=1 res=non-elemental:95,phys:50,mag:-10"), 9.0);
    }

    #[test]
    fn a_turn_has_its_breaks_first_and_its_strongest_attack_on_the_top() {
        let many = |id: &str| Some((format!("{id} abi Bolting Strike"), get(BOLTING)));
        let one = || Some(("9 unit Cecil".to_string(), attack(&row("4", "0", "0,0,0,0,0,0,0,0", "42:100:2:2")).unwrap()));
        let taps = |found: &[Option<(String, Attack)>], marks: &[bool], others: &[Option<i32>]| {
            let text = order_turn(found, marks, others, &vec![2.0; found.len()], 1, When::Best).0;
            let (names, taps) = text.split_once('\n').unwrap();
            (names.to_string(), taps.split(':').next().unwrap().split(" @").skip(1).map(|t| t.parse().unwrap()).collect::<Vec<i32>>())
        };
        let (names, plain) = taps(&[one(), many("1"), many("2")], &[false; 3], &[None; 3]);
        assert_eq!(names, "finish 9 unit Cecil / 1 abi Bolting Strike / 2 abi Bolting Strike");
        assert!(plain[0] > plain[1] && plain[1].min(plain[2]) == 0, "{plain:?}");
        // A break in between: tapped at once, and the first attack starts when it has come.
        let (names, late) = taps(&[one(), None, many("1"), many("2")], &[false; 4], &[None, Some(100), None, None]);
        assert_eq!((names.as_str(), late), ("finish 9 unit Cecil / - / 1 abi Bolting Strike / 2 abi Bolting Strike", vec![plain[0] + 88, 0, plain[1] + 88, plain[2] + 88]));
        assert_eq!(["Dark", "dark fina", "Dark Fina X"].map(|n| whole(&format!("unit {n}"), "8 unit Dark Fina")), [false, true, false]);
        assert!(whole("unit Alice Half-Nightmare", "7 unit Alice/Half-Nightmare") && whole("row fire fire damage mp 3", "13 abi Fire"));
        assert_eq!(marked("row fire fire damage mp 3 / finish unit Finish Xiao"), [(false, "row fire fire damage mp 3"), (true, "unit Finish Xiao")]);
        // One whose hits come on frames that follow each other cannot stand on the top.
        let burst = Some(("7 lb Mugen".to_string(), attack(&row("4", "0", "0,0,0,0,0,0,0,0", &(42..52).map(|f| format!("{f}:10:2:2")).collect::<Vec<_>>().join("-"))).unwrap()));
        assert!(order_turn(&[burst, many("1"), many("2")], &[true, false, false], &[None; 3], &[1.0; 3], 1, When::Best).0.contains("the finish gets less: its own hits follow each other, and that breaks a chain\n"));
        assert!(!order_turn(&[one(), many("1"), many("2")], &[false; 3], &[None; 3], &[1.0; 3], 1, When::Best).0.contains("less"));
        assert!(!order_turn(&[many("1"), many("2")], &[true, false], &[None; 2], &[1.0; 2], 1, When::Best).0.contains("less"), "a little less for another reason");
        assert!(taps(&[one(), many("1")], &[false, true], &[None; 2]).0.starts_with("9 unit Cecil / finish 1"));
        assert_eq!(taps(&[None, one()], &[false; 2], &[None; 2]), ("? / 9 unit Cecil".into(), vec![0, 0]), "alone it needs no chain");
        // What may end the wave with its first hit comes when all are tapped.
        let long = || Some(("3 lb Tools".to_string(), attack(&row("4", "0", "0,0,0,0,0,0,0,0", "5:14:2:2-20:14:2:2-35:14:2:2-50:14:2:2-65:14:2:2-80:14:2:2-95:14:2:2")).unwrap()));
        let late = |when| {
            let text = order_turn(&[long(), long(), one()], &[false; 3], &[None; 3], &[1.0; 3], 1, when).0;
            text.split(':').next().unwrap().split(" @").skip(1).map(|t| t.parse::<i32>().unwrap()).max().unwrap()
        };
        let first = 13 + 5;
        assert!(late(When::Best) >= first && late(When::Close) < first, "{} {} {first}", late(When::Best), late(When::Close));
        assert_eq!(late(When::Same), 0);
        assert!(order_turn(&[None, one()], &[false; 2], &[None; 2], &[0.0, 1.5], 1, When::Best).0.ends_with("\ndeals 0.00 1.50 last @55\n"));
        assert_eq!(taps(&[None, None], &[false; 2], &[Some(50), None]), ("- / ?".into(), vec![0, 0]));
        assert_eq!(effect(r#"{"Af2Pc0Jz":"4","PI18xnkD":"10@0","a9DvZ70c":"60:100:2:2@40:50:2:2-90:50:2:2"}"#), Some(103));
        assert_eq!(effect("{}"), Some(13));
        assert_eq!(effect(r#"{"2kq0BpnD":"130","a9DvZ70c":"137:100:2:2"}"#), None, "an attack that can be used every three turns");
    }

    const BOLTING: &str = r#"{"Ga5V42LZ":"1","Af2Pc0Jz":"4","PI18xnkD":"0@0","2kq0BpnD":"21@24","Jn6BbR2P":"0,0,0,0,0,0,0,0","a9DvZ70c":"42:7:2:2-48:7:2:2-54:7:2:2-60:7:2:2-66:7:2:2-72:7:2:2-78:7:2:2-84:7:2:2-90:44:2:2@42:100:2:2"}"#;
    const EQUITY: &str = r#"{"Ga5V42LZ":"2","Af2Pc0Jz":"4","PI18xnkD":"0","2kq0BpnD":"21","Jn6BbR2P":"0,0,0,0,0,0,0,0","a9DvZ70c":"70:10:2:2-76:10:2:2-82:10:2:2-88:10:2:2-94:10:2:2-100:10:2:2-106:10:2:2-112:30:2:2"}"#;

    /// Row with one damage effect.
    fn row(mv: &str, start: &str, elems: &str, frames: &str) -> String {
        format!(r#"{{"Af2Pc0Jz":"{mv}","PI18xnkD":"{start}","2kq0BpnD":"1","Jn6BbR2P":"{elems}","a9DvZ70c":"{frames}"}}"#)
    }

    fn get(row: &str) -> Attack {
        attack(row).unwrap()
    }

    #[test]
    fn decodes_damage_frames_only() {
        let a = get(BOLTING);
        assert_eq!(a.hits.iter().map(|h| h.tick).collect::<Vec<_>>(), [42, 48, 54, 60, 66, 72, 78, 84, 90]);
        assert_eq!(a.hits[8].share, 44);
        assert!(a.sure);
        // Frame 0 lands on tick 1; an effect with start frame 40 runs on tick 39.
        assert_eq!(get(&row("4", "40", "0,1,0,0,0,0,0,0", "0:50:2:2-5:50:2:2")).hits.iter().map(|h| (h.tick, h.elems)).collect::<Vec<_>>(), [(40, 2), (44, 2)]);
        assert_eq!(attack(r#"{"2kq0BpnD":"24","a9DvZ70c":"42:100:2:2"}"#), None);
        assert!(!attack(r#"{"PR2HIc71":"100000102","Af2Pc0Jz":"1","2kq0BpnD":"1","a9DvZ70c":"3:20:3:2-59:80:3:2"}"#).unwrap().sure);
        // Normal attack of a unit: its row also names the limit burst.
        assert!(attack(r#"{"3HriTp6B":"100000102","PR2HIc71":"100000102","rtw4F6hn":"1","a9DvZ70c":"15:60:3:2-36:40:3:2"}"#).unwrap().sure);
    }

    #[test]
    fn orders_name_casts_limit_and_finisher() {
        assert_eq!(order("bolting strike x2"), ("bolting strike", 2, 0, false, None));
        assert_eq!(order("finish True Octaslash +200"), ("True Octaslash", 1, 200, true, None));
        assert_eq!(order("finish A x3 +100 @566"), ("A", 3, 100, true, Some(566)));
        assert_eq!(order("True Undermine +1"), ("True Undermine +1", 1, 0, false, None));
    }

    #[test]
    fn a_finisher_lands_on_the_top_of_the_chain() {
        // One list of frames for several effects: the damage is the last one.
        let burst = get(r#"{"PR2HIc71":"207002407","Af2Pc0Jz":"1","2kq0BpnD":"163@24@1","PI18xnkD":"0@0@0","Jn6BbR2P":"0,0,0,0,0,0,0,1","a9DvZ70c":"509:100:2:2"}"#);
        assert_eq!(burst.hits, [Hit { tick: 509, cast: 0, share: 100, elems: 128 }]);
        assert_eq!((burst.lead + 509, burst.sure), (566, true), "measured in battle");
        let twice = get(BOLTING).then(&get(BOLTING));
        let finish = Attack { limit: 200, weight: 10.0, ..burst };
        let p = plan(&[twice.clone(), twice, finish], 1, When::Best);
        assert_eq!((p.mults[2], p.peak), (6.0, 6.0));
        // It is tapped first, because it takes longest.
        assert_eq!(p.taps[2], 0);
        assert!(p.taps[0] > 300);
    }

    #[test]
    fn chain_rules() {
        let hit = |f: &str| get(&row("4", "0", "1,0,0,0,0,0,0,0", f));
        // Hits at 10, 30 (20 later: chains, fire on fire), 51 (21 later: broken).
        let p = play(&[hit("10:50:2:2-51:50:2:2"), hit("30:100:2:2")], &[0, 0]);
        assert_eq!((p.chain, p.mults, p.sparks), (1, vec![1.0, 1.3], 0));
        // Same tick: 10 + 20 element + 30 spark.
        assert_eq!(play(&[hit("10:100:2:2"), hit("10:100:2:2")], &[0, 0]).mults, [1.0, 1.6]);
        // Two hits of one unit in a row restart the chain.
        let p = play(&[hit("10:100:2:2"), hit("12:50:2:2-14:50:2:2")], &[0, 0]);
        assert_eq!(p.mults, [1.0, 1.15]);
        // Cap 300%: hit 11 on, 30% each.
        let many = (0..20).map(|i| format!("{}:5:2:2", 10 + 4 * i)).collect::<Vec<_>>().join("-");
        assert_eq!(play(&[hit(&many), hit(&many)], &[0, 2]).peak, 4.0);
    }

    #[test]
    fn tag_team_chains_alone() {
        let a = get(r#"{"Af2Pc0Jz":"4","PI18xnkD":"0@0","2kq0BpnD":"165@15","Ha9G5sCS":"238676,1,1,1,1,1@0,0,0,0,0,5800,0","a9DvZ70c":"82:100:2:2@12:50:2:2-21:50:2:2"}"#);
        assert_eq!(play(&[a], &[0]).mults, [1.05]);
    }

    #[test]
    fn same_family_taps_together_and_sparks() {
        let p = plan(&[get(BOLTING), get(BOLTING)], 1, When::Best);
        assert_eq!((p.taps, p.hits, p.chain, p.sparks), (vec![0, 0], 18, 17, 9));
    }

    #[test]
    fn walking_unit_is_tapped_11_ticks_earlier() {
        let walk = BOLTING.replace(r#""Af2Pc0Jz":"4""#, r#""Af2Pc0Jz":"1""#);
        assert_eq!(plan(&[get(BOLTING), get(&walk)], 1, When::Best).taps, [11, 0]);
    }

    #[test]
    fn unequal_families_line_up() {
        // The first hits are 28 ticks apart and both have a 6 tick rhythm.
        let p = plan(&[get(BOLTING), get(EQUITY)], 1, When::Best);
        assert_eq!((p.taps, p.hits), (vec![22, 0], 17));
        assert_eq!((p.chain, p.sparks), (16, 8));
    }

    #[test]
    fn second_cast_starts_53_ticks_later() {
        let a = get(BOLTING);
        let two = a.clone().then(&a);
        assert_eq!((two.hits[9].tick, two.hits[17].tick), (95, 143));
        let p = plan(&[two.clone(), two], 1, When::Best);
        assert_eq!((p.taps, p.chain), (vec![0, 0], 35));
    }
    #[test]
    fn two_casts_of_one_unit_count_as_one_attack() {
        let g = data::tests::game("casts");
        let text = |file: &str, key: &str, rows: &[(&str, &str)]| g.write(&format!("data/static/text_decoded/F_TEXT_{file}.ndjson"), &rows.iter().map(|(id, n)| format!("{{\"key\":\"MST_{key}_{id}\",\"v\":[\"{n}\"]}}\n")).collect::<String>());
        text("MAGIC_NAME", "MAGIC_NAME", &[("31", "Thunder"), ("32", "Aero"), ("33", "Cura"), ("34", "Drain"), ("35", "Curse")]);
        text("ABILITY_NAME", "ABILITY_NAME", &[("10", "Thunder"), ("11", "Slow Blade"), ("12", "Slow + Blade")]);
        let magic = |id: &str, kind: &str, power: &str, frames: &str| format!("{{\"QV1HE7Wq\":\"{id}\",\"52KBR9qV\":\"4\",\"8cY9hejo\":\"5\",\"a4hXTIm0\":\"1\",\"oPD4yL58\":\"1\",\"KosY4a18\":\"2\",\"Af2Pc0Jz\":\"0\",\"Isb1GDe2\":\"2\",\"Jn6BbR2P\":\"0,0,0,0,0,0,0,0\",\"2kq0BpnD\":\"{kind}\",\"PI18xnkD\":\"0\",\"Ha9G5sCS\":\"{power}\",\"a9DvZ70c\":\"{frames}\"}}\n");
        g.write("data/static/mst_decoded/F_MAGIC_MST.ndjson", &[
            magic("31", "15", "0,0,0,0,0,200,0", "42:100:2:2"), magic("32", "15", "0,0,0,0,0,100,0", "42:50:2:2-60:50:2:2"), magic("33", "2", "0,0,900,100", "42:100:2:2"),
            magic("34", "25", "30,80,100", "120:100:2:2"), magic("35", "15", "0,0,0,0,0,300,0", "42:100:2:2").replace("\"PI18xnkD\":\"0\"", "\"PI18xnkD\":\"70\""),
        ].concat());
        g.write("data/static/mst_decoded/F_ABILITY_MST.ndjson", &[("10", "9"), ("11", "1"), ("12", "2")].map(|(id, x)| format!("{{\"Ga5V42LZ\":\"{id}\",\"8cY9hejo\":\"5\",\"Af2Pc0Jz\":\"4\",\"a4hXTIm0\":\"1\",\"oPD4yL58\":\"1\",\"KosY4a18\":\"2\",\"Isb1GDe2\":\"1\",\"2kq0BpnD\":\"1\",\"PI18xnkD\":\"0\",\"Ha9G5sCS\":\"0,0,0,0,0,0,{x}00,0\",\"a9DvZ70c\":\"42:100:2:2\"}}\n")).concat());
        data::tests::ROOT.set(g.to_string());
        let lines = |q: &str| turn(q, None).lines().map(String::from).collect::<Vec<_>>();
        // The first hit comes 13 + 42 ticks after the tap, those of the second spell 53 later.
        assert_eq!(lines("thunder && thunder"), ["31 magic Thunder x2", "x @0: 2 hits chain 0 spark 0 x1.00 peak x1.00", "deals 4.00 last @108"], "no ability of this name");
        assert_eq!(lines("thunder && aero")[2], "deals 3.00 last @126");
        assert_eq!(lines("cura && aero")[..3], ["33 magic Cura + 32 magic Aero", "x @0: 2 hits chain 0 spark 0 x1.00 peak x1.00", "deals 1.00 last @126"], "a heal takes its time too");
        assert_eq!((&*lines("aero && cura")[2], &*lines("curse && thunder")[2]), ("deals 1.00 last @73", "deals 5.00 last @139"), "after the second one begins the chain is over; one that starts late holds up the next");
        assert_eq!(known(&["cura && cura", "thunder && nosuch"]), (vec![None, None], vec![Some(53 + 55), None]));
        assert_eq!(lines("finish thunder && thunder / thunder && thunder")[..2], ["finish 31 magic Thunder x2 / 31 magic Thunder x2", "x @2 @0: 4 hits chain 1 spark 0 x1.10 x1.00 peak x1.10"], "each spell of the one chains with one of the other");
        assert_eq!(["thunder + aero", "row royal shock damage all enemies +lb", "unit a+b", "barrage+"].map(pair), [Some(("thunder", "aero")), None, None, None]);
        // The hit of the quick one comes before that of the slow one.
        assert_eq!(known(&["drain && thunder"]).0[0].as_ref().unwrap().1.hits.iter().map(|h| h.tick).collect::<Vec<_>>(), [95, 120]);
        assert!(command("drain + thunder @100 / aero", Some(1)).starts_with("34 magic Drain + 31 magic Thunder / 32 magic Aero\nx @0 @"));
        let sim = |q: &str| sim(&format!("def=25 spr=25 / level=0 atk=10 mag=100 {q}"), None);
        assert_eq!([sim("thunder && aero"), sim("thunder && cura"), sim("cura && cura")], ["1@0 31 magic Thunder + 32 magic Aero 1110\n", "1@0 31 magic Thunder + 33 magic Cura 740\n", "1@0 - cura x2 0\n"]);
        assert_eq!([sim("thunder+aero"), sim("slow + blade")], [sim("thunder && aero"), "1@0 12 abi Slow + Blade 7\n".into()], "a name with a plus is that of one skill");
        assert_eq!([sim("thunder && drain"), sim("thunder && nosuch")], ["1@0 ? thunder + drain 0\n", "1@0 ? thunder + nosuch 0\n"], "these tables do not tell what Drain deals");
        assert!(sim("slow blade && slow blade").starts_with("1@0 ~11 abi Slow Blade x2 "), "nobody knows how long its movements take");
        assert!(sim("10 && 10").starts_with("1@0 10 abi Thunder x2 "), "one of a chain family");
        assert!(command("thunder+thunder / thunder x2", Some(1)).starts_with("31 magic Thunder x2 / 10 abi Thunder\nx @0 @0: 4 hits"));
        assert_eq!(command("thunder + nosuch / aero", Some(1)), "!no attack named 'thunder + nosuch'\n");
    }
}
