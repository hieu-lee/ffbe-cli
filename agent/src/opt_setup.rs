//! Evaluate shared leaders, fields, elemental setups and single-target support.
use super::*;

#[derive(Clone, Default, PartialEq)]
pub(super) struct Aura {
    pub(super) lead: [i32; 6],
    pub(super) stats: [i32; 4],
    pub(super) kp: [i32; 12],
    pub(super) km: [i32; 12],
    pub(super) lb: i32,
    pub(super) amp: [i32; 8],
    pub(super) field: [i32; 8],
    pub(super) magic: [i32; 8],
    pub(super) imperil: [i32; 8],
    pub(super) enemy: [i32; 8],
    pub(super) weapon: [i32; 16],
    pub(super) party: u8,
    pub(super) imbues: Vec<(u8, bool)>,
}

pub(super) fn elements(bits: u8) -> String {
    if bits == 0 {
        return "none".into();
    }
    ELEM.iter().enumerate().filter(|(i, _)| bits & (1 << i) != 0).map(|(_, v)| *v).collect::<Vec<_>>().join("+")
}

impl Request {
    pub(super) fn element_score(&self, a: &Attack, weapon: u8, p: &Plan) -> Option<(u8, f64)> {
        let b = &self.aura;
        let physical = matches!(a.class, 1 | 3);
        let inherent = a.elements.bytes().filter(u8::is_ascii_digit).fold(0u8, |m, e| m | 1 << (e - b'0'));
        let mut best = None;
        let mut test = |mask: u8| {
            if p.element.is_some_and(|e| mask != 1 << e) {
                return;
            }
            let mut amp = 0.;
            let mut resist = 0;
            let mut left = mask;
            while left != 0 {
                let i = left.trailing_zeros() as usize;
                left &= left - 1;
                let f = match a.class {
                    4 => 0,
                    2 => b.magic[i],
                    _ => b.field[i],
                };
                amp += a.amps[i].max(b.amp[i].max(self.amp) as f64) + if a.evo || a.class == 4 { 0. } else { f.max(self.field) as f64 };
                resist += b.imperil[i] + b.enemy[i] - p.resist[i];
            }
            let n = mask.count_ones().max(1) as f64;
            let mult = up(amp / n) * up(resist as f64 / n).max(0.) * if mask & p.dv != 0 { 1.1 } else { 1. };
            if best.is_none_or(|(_, v)| mult > v) {
                best = Some((mask, mult))
            }
        };
        if physical {
            let core = inherent | weapon;
            test(core | b.party);
            // A single cast can grant several inseparable elements. A cleanse
            // can erase a party imbue, but never weapon or innate elements.
            for &(mask, clears) in &b.imbues {
                test(core | b.party | mask);
                if clears {
                    test(core | mask)
                }
            }
        } else {
            test(inherent)
        }
        best
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct EffectRow {
    pub(super) source: usize,
    pub(super) kind: &'static str,
    pub(super) who: &'static str,
    pub(super) name: &'static str,
    pub(super) v: [i32; 16],
}

fn raise(a: &mut [i32], b: &[i32]) {
    for (x, y) in a.iter_mut().zip(b) {
        *x = (*x).max(*y)
    }
}
impl EffectRow {
    pub(super) fn mask(&self) -> u8 {
        (0..8).filter(|&i| self.v[i] > 0).fold(0, |m, i| m | 1 << i)
    }
    fn apply(&self, b: &mut Aura) {
        let v = &self.v;
        match self.kind {
            "stat" => raise(&mut b.stats, v),
            "kp" => raise(&mut b.kp, v),
            "km" => raise(&mut b.km, v),
            "amp" => raise(&mut b.amp, v),
            "lbdmg" => b.lb = b.lb.max(v[0]),
            "weapon" => raise(&mut b.weapon, v),
            "imperil" => raise(&mut b.imperil, v),
            "imbue" => b.imbues.push((self.mask(), self.who.ends_with('c'))),
            "ifield" => raise(&mut b.enemy, v),
            "field" => {
                raise(&mut b.field, v);
                raise(&mut b.magic, v)
            }
            "mm" => raise(&mut b.magic, v),
            "pm" => raise(&mut b.field, v),
            _ => {}
        }
    }
    pub(super) fn label(&self) -> String {
        format!("{} {}", self.source + 1, self.name)
    }
}

#[derive(Default)]
pub(super) struct Kit {
    pub(super) ally: Vec<EffectRow>,
    pub(super) enemy: Vec<EffectRow>,
    pub(super) party: Vec<EffectRow>,
    pub(super) targets: BTreeMap<(usize, &'static str), Vec<EffectRow>>,
    pub(super) mirrors: Vec<String>,
    pub(super) sources: Vec<EffectRow>,
}
pub(super) fn support(ids: &[&str], p: &mut Plan) -> Kit {
    let mirror = ids.iter().position(|id| matches!(*id, "401016307" | "401008107" | "820990407"));
    let mut kit = Kit::default();
    let mut copies = Vec::new();
    for line in include_str!("support.tsv").lines() {
        let (id, s) = line.split_once('\t').unwrap();
        let Some(source) = ids.iter().position(|x| *x == id) else { continue };
        let mut cols = s.split('\t');
        let (kind, who) = (cols.next().unwrap(), cols.next().unwrap());
        let row = EffectRow { source, kind, who, v: array(cols.next().unwrap()), name: cols.next().unwrap() };
        kit.sources.push(row);
        match kind {
            "field" | "pm" | "mm" => kit.ally.push(row),
            "ifield" => kit.enemy.push(row),
            "imbue" if who.starts_with('a') => kit.party.push(row),
            "weapon" | "imperil" => {
                for s in &mut p.slots {
                    row.apply(&mut s.aura)
                }
            }
            _ => {
                let share = matches!(kind, "stat" | "kp" | "km") && mirror.is_some() && !who.starts_with(['a', 't']);
                if share {
                    copies.push(row);
                    if who.starts_with('s') {
                        row.apply(&mut p.slots[source].aura);
                    }
                } else if who.starts_with(['o', 'x']) {
                    if !who.contains('1') {
                        kit.targets.entry((source, row.name)).or_default().push(row)
                    }
                } else {
                    for (i, s) in p.slots.iter_mut().enumerate() {
                        if who.starts_with('a') || who.starts_with('s') && source == i || who.starts_with('t') && source != i {
                            row.apply(&mut s.aura)
                        }
                    }
                }
            }
        }
    }
    // Resolve direct party buffs first. Only report casts that actually raise a
    // relevant stat or killer beyond those buffs (not every weaker source).
    copies.sort_by_key(|r| std::cmp::Reverse(*r.v.iter().max().unwrap()));
    let mut used = HashSet::new();
    for row in copies {
        let mut useful = false;
        for s in &mut p.slots {
            let a = &s.aura;
            useful |= match row.kind {
                "stat" => (0..4).any(|j| row.v[j] > a.stats[j].max(s.buff)),
                "kp" => p.races.iter().any(|&r| row.v[r] > a.kp[r].max(s.killer)),
                _ => p.races.iter().any(|&r| row.v[r] > a.km[r].max(s.killer)),
            };
            row.apply(&mut s.aura);
        }
        if useful && used.insert((row.source, row.name)) {
            let x = mirror.unwrap();
            // Projection excludes Xon. A one-turn buff must first be copied
            // from somebody else so that Xon also keeps it for his own burst.
            let donor = if row.who.contains('1') {
                let eligible = |&i: &usize| i != x && (i != row.source || !row.who.starts_with('x'));
                let i = ids.iter().position(|id| *id == "401016727").filter(eligible).or_else(|| (0..ids.len()).find(eligible)).unwrap();
                format!("→{} copy", i + 1)
            } else {
                String::new()
            };
            let action = match (ids[x], !donor.is_empty() || row.who.starts_with('s') && row.source != x) {
                ("820990407", true) => "Borrowed Cheer→Share the Spoils +2",
                ("820990407", false) => "Share the Spoils +2",
                ("401008107", true) => "Critical Mirror→Projected Mirror",
                (_, true) => "Fatal Mirror→Projected Mirror",
                _ => "Projected Mirror",
            };
            kit.mirrors.push(format!("{}{donor}→{} {action}", row.label(), x + 1))
        }
    }
    kit
}

pub(super) fn leaders(db: &Db, ids: &[&str]) -> Vec<Vec<[i32; 6]>> {
    let units: Vec<_> = ids.iter().map(|id| db.mst("UNIT", "3HriTp6B").get(id)).collect();
    units
        .iter()
        .map(|l| {
            let ls = db.mst("LEADER_SKILL", "Uv6Rj1b0").get(&col(l, "Uv6Rj1b0"));
            let fx = db.mst("ABILITY", "Ga5V42LZ").get(&col(&ls, "Ga5V42LZ"));
            units
                .iter()
                .map(|u| leader_bonus(&col(&ls, "SVT5aU9n"), &col(&fx, "2kq0BpnD"), &col(&fx, "Ha9G5sCS"), &list(u, "GPUkhv72")))
                .collect()
        })
        .collect()
}

// A targeted cast can have several effects. Keep them on the same recipient.
// Within each small group, evaluate all subsets per recipient, then partition
// the casts across members. Leaving a cast unused is always legal.
fn target_group(
    slots: &mut [Request],
    casts: &[&[EffectRow]],
    estimate: &impl Fn(usize, &Request) -> f64,
    weights: &mut [f64],
    targets: &mut Vec<String>,
) {
    let end = 1 << casts.len();
    let mut dp = [(f64::NEG_INFINITY, [0u8; 6]); 16];
    dp[0].0 = 0.;
    let apply = |i, mask: usize, s: &mut Request| {
        for (j, rows) in casts.iter().enumerate() {
            if mask & (1 << j) == 0 {
                continue;
            }
            for x in *rows {
                if !x.who.starts_with('x') || x.source != i {
                    x.apply(&mut s.aura)
                }
            }
        }
    };
    for (i, s) in slots.iter_mut().enumerate() {
        let mut gain = [0.; 16];
        for (mask, g) in gain.iter_mut().enumerate().take(end).skip(1) {
            let before = s.aura.clone();
            apply(i, mask, s);
            *g = estimate(i, s) - weights[i];
            s.aura = before;
        }
        for union in (1..end).rev() {
            let mut subset = union;
            while subset > 0 {
                let (base, mut assignment) = dp[union ^ subset];
                if base + gain[subset] > dp[union].0 {
                    assignment[i] = subset as u8;
                    dp[union] = (base + gain[subset], assignment);
                }
                subset = (subset - 1) & union;
            }
        }
    }
    let mut best = 0;
    for mask in 1..end {
        if dp[mask].0 > dp[best].0 || dp[mask].0 == dp[best].0 && mask.count_ones() < best.count_ones() {
            best = mask;
        }
    }
    for (i, s) in slots.iter_mut().enumerate() {
        let mask = dp[best].1[i] as usize;
        if mask == 0 {
            continue;
        }
        apply(i, mask, s);
        weights[i] = estimate(i, s);
        for (j, rows) in casts.iter().enumerate() {
            if mask & (1 << j) != 0 {
                targets.push(format!("{}→{}", rows[0].label(), i + 1));
            }
        }
    }
}

pub(super) fn configure(
    p: &Plan,
    kit: &Kit,
    leaders: &[Vec<[i32; 6]>],
    forms: &[Vec<Form>],
    stock: &Stock,
    team: Option<&[Build]>,
) -> (Plan, String, Vec<usize>, f64) {
    let samples: Vec<Vec<_>> = forms
        .iter()
        .enumerate()
        .map(|(i, fs)| {
            let g = stock.gear(team.map_or([0; 13], |t| t[i].set));
            fs.iter()
                .enumerate()
                .filter(|(j, _)| team.is_none_or(|t| t[i].form == *j))
                .map(|(_, f)| (f, g, totals(&f.unit, &g, stock.skills)))
                .collect()
        })
        .collect();
    let estimate =
        |i: usize, r: &Request| samples[i].iter().filter_map(|(f, g, t)| f.score(t, g, p, r)).map(|s| s.damage).fold(0., f64::max);
    let mut best = -1.;
    let targets: Vec<_> = kit.targets.values().map(Vec::as_slice).collect();
    // Give every member every targeted cast for a cheap upper bound.
    let mut ceiling = p.clone();
    for (i, s) in ceiling.slots.iter_mut().enumerate() {
        for &rows in &targets {
            for x in rows {
                if !x.who.starts_with('x') || x.source != i {
                    x.apply(&mut s.aura)
                }
            }
        }
    }
    let mut chosen = p.clone();
    let mut setup = String::new();
    let mut ally = vec![EffectRow::default()];
    ally.extend(&kit.ally);
    let mut enemy = vec![EffectRow::default()];
    enemy.extend(&kit.enemy);
    let mut party = vec![EffectRow::default()];
    party.extend(&kit.party);
    if let Some(e) = p.element {
        party.retain(|r| r.mask() == 1 << e);
        if party.is_empty() {
            let mut x = EffectRow { name: "external imbue", ..Default::default() };
            x.v[e] = 1;
            party.push(x)
        }
    }
    let mut seen = HashSet::new();
    party.retain(|r| seen.insert(r.mask()));
    for (leader, bonus) in leaders.iter().enumerate() {
        if p.leader != usize::MAX && leader != p.leader {
            continue;
        }
        if p.leader == usize::MAX
            && leaders.iter().enumerate().any(|(j, other)| {
                (j < leader || other != bonus) && other.iter().flatten().zip(bonus.iter().flatten()).all(|(a, b)| a >= b)
            })
        {
            continue;
        }
        for a in &ally {
            for b in &enemy {
                for imbue in &party {
                    let covers = |x: &EffectRow, z: &EffectRow| x.source == z.source && x.name == z.name;
                    if !covers(a, b) && kit.enemy.iter().any(|x| covers(x, a)) && kit.ally.iter().any(|x| covers(x, b)) {
                        continue;
                    }
                    let install = |i: usize, s: &mut Request| {
                        s.aura.lead = bonus[i];
                        s.aura.party = imbue.mask();
                        a.apply(&mut s.aura);
                        b.apply(&mut s.aura);
                    };
                    let bound = ceiling
                        .slots
                        .iter()
                        .enumerate()
                        .map(|(i, s)| {
                            let mut slot = s.clone();
                            install(i, &mut slot);
                            estimate(i, &slot)
                        })
                        .sum::<f64>();
                    if bound <= best {
                        continue;
                    }
                    let mut trial = p.clone();
                    trial.leader = leader;
                    for (i, s) in trial.slots.iter_mut().enumerate() {
                        install(i, s)
                    }
                    let mut weights: Vec<_> = trial.slots.iter().enumerate().map(|(i, s)| estimate(i, s)).collect();
                    let mut actions_for_targets = Vec::new();
                    for group in targets.chunks(4) {
                        target_group(&mut trial.slots, group, &estimate, &mut weights, &mut actions_for_targets);
                    }
                    let total = weights.iter().sum::<f64>();
                    if total > best {
                        best = total;
                        chosen = trial;
                        let mut actions = vec![];
                        for (tag, row) in [("imbue", imbue), ("ally", a), ("enemy", b)] {
                            if !row.name.is_empty() {
                                let from = if row.name == "external imbue" { row.name.into() } else { row.label() };
                                actions.push(format!("{tag} {from}"))
                            }
                        }
                        actions.extend(actions_for_targets);
                        setup = actions.join("; ");
                    }
                }
            }
        }
    }
    let mut order = vec![];
    if team.is_none() {
        order.extend(0..forms.len());
        let values: Vec<_> = chosen.slots.iter().enumerate().map(|(i, r)| estimate(i, r)).collect();
        order.sort_by(|&i, &j| values[j].total_cmp(&values[i]));
    }
    (chosen, setup, order, best)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stronger_single_target_buff_frees_the_first_for_another_member() {
        // A broad 200% buff gains most on A. A later fire-only 300% buff
        // makes that first pick redundant. The broad cast belongs on B.
        let mut p = parse("human a/b/c/d/e").unwrap();
        let broad = EffectRow { kind: "amp", name: "broad", v: [200; 16], ..Default::default() };
        let mut fire = EffectRow { kind: "amp", name: "fire", ..Default::default() };
        fire.v[0] = 300;
        let mut weights = vec![0.; 5];
        let mut out = vec![];
        target_group(
            &mut p.slots,
            &[&[broad], &[fire]],
            &|i, s| match i {
                0 => s.aura.amp[0] as f64 * 2.,
                1 => s.aura.amp[1] as f64,
                _ => 0.,
            },
            &mut weights,
            &mut out,
        );
        assert_eq!(weights, [600., 200., 0., 0., 0.]);
        assert_eq!(out, ["1 fire→1", "1 broad→2"]);
    }
}
