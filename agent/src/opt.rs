//! Read-only team search. The baked rows are unit mechanics, never player inventory.
use super::*;
#[path = "opt_search.rs"]
mod gear;
#[path = "opt_setup.rs"]
mod setup;
#[cfg(test)]
#[path = "opt_tests.rs"]
mod tests;
use gear::{search, Build, Prepared};
use setup::{configure, elements, leaders, support, Aura};

const HELP: &str = "opt race[,race,race]|all Unit / Unit / Unit / Unit / Unit [/ Unit]
max units, owned items. Auto leader. +enemy-fire=80 +dv=ice +charm +fire=100 apply to all, +2:petrify +3:ice=50 +4:esper=Golem +4:card=NAME by slot
+2:support (beyond its minimums this slot only gets gear that the others leave)
+element=ice (pure), +leader=1, +buff=0 +killer=0 +lb=0 +amp=0 +field=0 +weapon=0 (percent, last six also by slot)
+2:form=shift|base|slb +2:move=substring +runs=1..24
";
const CATALOG: &str = include_str!("bursts.tsv");

#[derive(Clone)]
struct Request {
    aura: Aura,
    name: String,
    min: BTreeMap<usize, i32>,
    esper: Option<String>,
    card: Option<String>,
    support: bool,
    form: Option<String>,
    attack: Option<String>,
    buff: i32,
    killer: i32,
    lb: i32,
    amp: i32,
    field: i32,
    weapon: i32,
}

#[derive(Clone)]
struct Plan {
    resist: [i32; 8],
    dv: u8,
    slots: Vec<Request>,
    races: Vec<usize>,
    element: Option<usize>,
    leader: usize,
    runs: usize,
}

fn parse(q: &str) -> Result<Plan, String> {
    let (races, rest) = q.split_once(char::is_whitespace).ok_or(HELP)?;
    let all = TRIBE.join(",");
    let (races, most) = if races == "all" { (all.as_str(), TRIBE.len()) } else { (races, 3) };
    let mut known = Vec::new();
    for race in races.split(',') {
        let r = TRIBE.iter().position(|&n| n == race).ok_or_else(|| format!("race {race}? {all} or all"))?;
        if known.contains(&r) || known.len() == most {
            return Err("need 1-3 distinct races, or all".into());
        }
        known.push(r);
    }
    let mut args = rest.split(" +");
    let team = args.next().unwrap();
    let names: Vec<_> = if !team.contains('/') && team.split_whitespace().all(|n| n.parse::<u64>().is_ok()) {
        team.split_whitespace().collect()
    } else {
        team.split('/').collect()
    };
    let slots: Vec<_> = names
        .into_iter()
        .map(|s| Request {
            aura: Aura::default(),
            name: s.trim().to_string(),
            min: BTreeMap::new(),
            esper: None,
            card: None,
            support: false,
            form: None,
            attack: None,
            buff: 0,
            killer: 0,
            lb: 0,
            amp: 0,
            field: 0,
            weapon: 0,
        })
        .collect();
    let count = slots.len();
    if !(5..=6).contains(&count) || slots.iter().any(|s| s.name.is_empty()) {
        return Err(HELP.into());
    }
    let mut p = Plan { resist: [0; 8], dv: 0, slots, races: known, element: None, leader: usize::MAX, runs: 3 };
    let mut seen = HashSet::new();
    let mut opts = Vec::new();
    for arg in args.map(str::trim) {
        let err = || format!("bad option +{arg}");
        let (key, value) = arg.split_once('=').map_or((arg, None), |(k, v)| (k, Some(v.trim())));
        let (slot, key) = if let Some((i, k)) = key.split_once(':') {
            (i.parse::<usize>().ok().filter(|i| (1..=count).contains(i)).ok_or_else(err)?, k)
        } else {
            (0, key)
        };
        if !seen.insert((slot, key)) || value == Some("") {
            return Err(err());
        }
        let number = || value.and_then(|v| v.parse::<usize>().ok()).ok_or_else(err);
        match (slot, key) {
            (0, "runs") if (1..=24).contains(&number()?) => p.runs = number()?,
            (0, "leader") if (1..=count).contains(&number()?) => p.leader = number()? - 1,
            (0, "dv") => p.dv = 1 << ELEM.iter().position(|&e| Some(e) == value).ok_or_else(err)?,
            (0, "element") => p.element = Some(ELEM.iter().position(|&e| Some(e) == value).ok_or_else(err)?),
            (0, x) if x.starts_with("enemy-") => {
                let i = ELEM.iter().position(|&e| e == &x[6..]).ok_or_else(err)?;
                p.resist[i] = value.and_then(|v| v.parse().ok()).filter(|v| (-1000..=1000).contains(v)).ok_or_else(err)?;
            }
            _ => opts.push((slot, key, value, arg)),
        }
    }
    opts.sort_by_key(|o| o.0);
    for (slot, key, value, arg) in opts {
        let err = || format!("bad option +{arg}");
        let number = || value.and_then(|v| v.parse::<i32>().ok()).filter(|i| (0..=5000).contains(i)).ok_or_else(err);
        for (i, s) in p.slots.iter_mut().enumerate().filter(|(i, _)| slot == 0 || *i + 1 == slot) {
            match key {
                "esper" if slot > 0 => s.esper = Some(value.ok_or_else(err)?.into()),
                "card" if slot > 0 => s.card = Some(value.ok_or_else(err)?.into()),
                "support" if slot > 0 && value.is_none() => s.support = true,
                "move" if slot > 0 => s.attack = Some(value.ok_or_else(err)?.into()),
                "form" if slot > 0 && matches!(value, Some("base" | "shift" | "slb")) => s.form = value.map(String::from),
                "buff" => s.buff = number()?,
                "killer" => s.killer = number()?,
                "lb" => s.lb = number()?,
                "amp" => s.amp = number()?,
                "field" => s.field = number()?,
                "weapon" => s.weapon = number()?,
                _ => {
                    let (stat, n) = if let Some(j) = ELEM.iter().position(|&x| x == key) {
                        (RES + j, value.and_then(|v| v.parse().ok()).filter(|v| (-1000..=1000).contains(v)).ok_or_else(err)?)
                    } else {
                        let j = BAD.iter().position(|&x| x == key).ok_or_else(err)?;
                        (AILS + j, if value.is_some() { number()? } else { 100 })
                    };
                    if stat >= AILS && n > 100 {
                        return Err(format!("slot {}: {key} cap 100", i + 1));
                    }
                    s.min.entry(stat).and_modify(|v| *v = (*v).max(n)).or_insert(n);
                }
            }
        }
    }
    Ok(p)
}

struct Attack {
    name: &'static str,
    kind: &'static str,
    stat: usize,
    second: Option<usize>,
    class: i32,
    evo: bool,
    skill: bool,
    double: bool,
    power: f64,
    mp: f64,
    jump_share: f64,
    lb: f64,
    summon: f64,
    buffs: [f64; 2],
    focus: [f64; 2],
    killer: f64,
    elements: &'static str,
    amps: [f64; 8],
}

impl Attack {
    fn read(text: &'static str, kind: &'static str) -> Self {
        let (values, name) = text.split_once(' ').unwrap();
        let a: Vec<_> = values.split(',').collect();
        let n = |i: usize| a[i].parse::<f64>().unwrap();
        Self {
            name,
            kind,
            stat: n(1) as usize,
            second: a[2].parse().ok(),
            class: n(3) as i32,
            evo: n(4) > 0.,
            skill: n(5) > 0.,
            double: n(6) > 0.,
            power: n(0),
            mp: n(7),
            jump_share: n(8),
            lb: n(9),
            summon: n(10),
            buffs: [n(11), n(12)],
            focus: [n(13), n(14)],
            killer: n(15),
            elements: a[16],
            amps: std::array::from_fn(|i| n(i + 17)),
        }
    }
}

struct Form {
    unit: Unit,
    attacks: Vec<Attack>,
}

fn resolve(name: &str) -> Result<Vec<&'static str>, String> {
    let mut found = BTreeMap::new();
    for line in CATALOG.lines() {
        let mut row = line.split('\t');
        let id = row.next().unwrap();
        let n = row.next().unwrap();
        if id == name || n.to_lowercase().contains(name) {
            found.entry(id).or_insert((n, Vec::new())).1.push(line);
        }
    }
    if found.values().any(|(n, _)| n.to_lowercase() == name) {
        found.retain(|_, (n, _)| n.to_lowercase() == name);
    }
    if found.len() != 1 {
        return Err(format!(
            "unit {name}? {}",
            found.iter().take(6).map(|(id, (n, _))| format!("{id} {n}")).collect::<Vec<_>>().join(", ")
        ));
    }
    Ok(found.pop_first().unwrap().1 .1)
}

fn forms(w: &World, rows: &[&'static str], req: &Request, element: Option<usize>) -> Result<Vec<Form>, String> {
    let mut out: Vec<Form> = Vec::new();
    let mut has_attack = false;
    for line in rows {
        let a: Vec<_> = line.split('\t').collect();
        let kind = a[3];
        let mut moves = Vec::new();
        for text in &a[7..] {
            has_attack = true;
            let m = Attack::read(text, kind);
            if req.form.as_ref().is_some_and(|s| s != kind) || req.attack.as_ref().is_some_and(|s| !m.name.to_lowercase().contains(s)) {
                continue;
            }
            if element.is_some_and(|e| m.elements != "*" && m.elements != e.to_string()) {
                continue;
            }
            moves.push(m)
        }
        if kind == "slb" {
            out[0].attacks.extend(moves);
            continue;
        }
        let row = w.db.mst("UNIT", "3HriTp6B").get(a[2]);
        if row.is_empty() {
            return Err(format!("missing unit {}", a[2]));
        }
        let mut unit = Unit::from_row(&row, a[2], a[1].into(), int(a[4]), array(a[5]), false);
        if unit.materia > 5 {
            return Err(format!("unsupported slots for {}", a[1]));
        }
        unit.skills = a[6].split(',').filter(|v| !v.is_empty()).map(String::from).collect();
        out.push(Form { unit, attacks: moves });
    }
    if !has_attack && req.attack.is_none() && req.form.is_none() {
        out[0].attacks.push(Attack::read("1,0,-1,1,0,1,0,0,0,0,0,0,0,0,0,0,*,0,0,0,0,0,0,0,0 basic attack estimate", "base"));
    }
    out.retain(|f| !f.attacks.is_empty());
    if out.is_empty() {
        return Err(format!("no matching burst for {}", req.name));
    }
    Ok(out)
}

type Set = [usize; 13];
struct Stock<'a> {
    items: Vec<&'a Item>,
    count: Vec<i32>,
    limits: Vec<Vec<(usize, usize)>>,
    skills: &'a Skills,
}

impl<'a> Stock<'a> {
    fn new(w: &'a World, inventory: HashMap<Key<'a>, (i32, Vec<String>)>) -> Self {
        let mut groups: HashMap<i32, Vec<_>> = HashMap::new();
        let mut group = 0;
        w.db.mst("MATERIA_LIMIT", "H5jBL0Vf").each(|l| {
            group += 1;
            for id in ints(&col(l, "H5jBL0Vf"), ',') {
                groups.entry(id).or_default().push((group, int(&col(l, "cNSmWmn1")) as usize));
            }
        });
        let mut p = Stock { items: vec![], count: vec![0], limits: vec![vec![]], skills: &w.skills };
        let mut cards = HashMap::new();
        let mut keys: Vec<_> = inventory.into_iter().collect();
        keys.sort_unstable_by_key(|(k, _)| *k);
        for (key, (qty, _)) in keys {
            let Some(i) = w.items.get(&key) else { continue };
            if qty <= 0 || i.name.is_empty() || i.kind == 0 {
                continue;
            }
            if i.kind == CARD {
                if let Some(&idx) = cards.get(&(i.mst, &i.name)) {
                    p.count[idx] += 1;
                    continue;
                }
                cards.insert((i.mst, &i.name), p.count.len());
            }
            p.limits.push(groups.get(&i.mst).cloned().unwrap_or_default());
            p.items.push(i);
            p.count.push(qty);
        }
        p
    }
    /// Take one copy of an item out for one slot, as an item of its own.
    fn reserve(&mut self, n: usize) -> usize {
        self.count[n] -= 1;
        self.items.push(self.items[n - 1]);
        self.limits.push(self.limits[n].clone());
        self.count.push(1);
        self.items.len()
    }
    fn get(&self, n: usize) -> Option<&'a Item> {
        n.checked_sub(1).map(|i| self.items[i])
    }
    fn gear(&self, set: Set) -> [Option<&'a Item>; 13] {
        set.map(|i| self.get(i))
    }
    fn legal(&self, set: &Set) -> bool {
        for &id in &set[8..] {
            for &(group, limit) in &self.limits[id] {
                if set[8..].iter().filter(|&&n| self.limits[n].contains(&(group, limit))).count() > limit {
                    return false;
                }
            }
        }
        true
    }
}

#[derive(Clone, Copy, Default, Debug)]
struct Score {
    miss: i32,
    damage: f64,
    extra: f64,
    attack: usize,
    elements: u8,
}
impl Score {
    fn value(self) -> f64 {
        self.damage + self.extra
    }
    fn better(self, old: Self) -> bool {
        self.miss < old.miss || self.miss == old.miss && self.value() > old.value()
    }
    fn add(self, b: Self) -> Self {
        Self { miss: self.miss + b.miss, damage: self.damage + b.damage, extra: self.extra + b.extra, ..Self::default() }
    }
}

fn chain(t: &Totals, u: &Unit) -> f64 {
    4. + capped(t, CHAIN, u) as f64 / 100.
}
fn killer(t: &Totals, a: &Attack, r: usize) -> f64 {
    let value = |i: usize| t.v[i + r].min(300) as f64;
    let damage = match a.class {
        2 => value(KM),
        _ => value(KP),
    };
    damage + if a.skill { 0. } else { t.v[KL + r] as f64 }
}
fn up(p: f64) -> f64 {
    1. + p / 100.
}

impl Form {
    fn score(&self, t: &Totals, g: &[Option<&Item>], plan: &Plan, req: &Request) -> Option<Score> {
        let u = &self.unit;
        let v = |i| capped(t, i, u);
        let miss = req.min.iter().map(|(&i, &min)| (min - v(i)).max(0)).sum();
        let weapons = || g[..2].iter().flatten().filter(|i| i.kind == HAND);
        let dual = weapons().count() == 2;
        let variance = weapons()
            .map(|i| {
                let a = ints(&i.variance, '-');
                if a.len() == 2 {
                    (a[0] + a[1]) as f64 / 200.
                } else {
                    1.
                }
            })
            .sum::<f64>()
            .max(1.)
            / if dual { 2. } else { 1. };
        let mut types = 0;
        let mut weapon = 0.;
        for i in weapons() {
            for (e, &n) in i.elem.iter().enumerate() {
                if n != 0 {
                    types |= 1 << e
                }
            }
            weapon += req.aura.weapon[i.cat as usize - 1] as f64;
        }
        if dual {
            weapon /= 2.
        }
        let mut best = None;
        for (attack, a) in self.attacks.iter().enumerate() {
            if matches!(a.class, 1 | 3)
                && plan.element.is_some_and(|e| weapons().any(|i| i.elem.iter().enumerate().any(|(j, &n)| n != 0 && e != j)))
            {
                continue;
            }
            let stat = |s: usize, j: usize| {
                let base = u.base[s] + g[6].map_or(0, |c| c.stats[s]);
                let boost = a.buffs[j].max(req.buff.max(req.aura.stats[s]) as f64) + a.focus[j] + req.aura.lead[s] as f64;
                (v(FIN + s) as f64 + base as f64 * boost / 100.).powi(2)
            };
            let mut power = a.power + a.mp * v(FIN + 5) as f64;
            if a.double && !dual {
                power /= 2.;
            }
            let mut damage = stat(a.stat, 0);
            if let Some(s) = a.second {
                damage = (damage + stat(s, 1)) / 2.;
            }
            damage *= power * up(u.lv as f64) * 0.925 * variance * chain(t, u) / 1e15;
            if !a.skill {
                damage *= up(v(ONE + 6) as f64 + a.lb.max(req.lb.max(req.aura.lb) as f64))
            }
            if a.jump_share > 0. {
                damage *= up(v(ONE + 10) as f64 * a.jump_share)
            }
            if a.evo {
                damage *= up(v(ONE + 12) as f64) * up(v(ONE + 11).min(300) as f64 + a.summon);
            } else if a.class != 4 {
                let bonus = plan
                    .races
                    .iter()
                    .map(|&r| {
                        let p = req.aura.kp[r];
                        let m = req.aura.km[r];
                        let active = match a.class {
                            2 => m,
                            _ => p,
                        };
                        killer(t, a, r) + a.killer.max(req.killer.max(active) as f64)
                    })
                    .sum::<f64>()
                    / plan.races.len() as f64;
                damage *= up(bonus);
            }
            let Some((elements, mult)) = req.element_score(a, types, plan) else { continue };
            damage *= mult * up(weapon.max(req.weapon as f64));
            if req.support {
                damage *= 1e-6
            }
            // Growth only affects the ramp, not a capped hit. Use it to break close ties.
            let extra = damage
                * ((v(CHAIN + 1) + v(CHAIN + 2)) as f64 * 0.000004
                    + v(ESP + a.stat) as f64 * 0.000002
                    + (0..4).map(v).sum::<i32>() as f64 * 0.0000001);
            let s = Score { miss, damage, extra, attack, elements };
            if best.is_none_or(|old| s.better(old)) {
                best = Some(s)
            }
        }
        best
    }
}

fn run(root: &str, q: &str) -> Result<String, String> {
    let mut p = parse(&q.to_lowercase())?;
    let rows: Vec<_> = p.slots.iter().map(|s| resolve(&s.name)).collect::<Result<_, _>>()?;
    let ids: Vec<_> = rows.iter().map(|v| v[0].split('\t').next().unwrap()).collect();
    if ids.iter().collect::<HashSet<_>>().len() != ids.len() {
        return Err("duplicate unit".into());
    }
    let save = std::fs::read_to_string(format!("{root}/state/campaign.json")).map_err(|_| "no save")?;
    let db = Db::new(root.into());
    let mut w = World::new(&db, &save, deck(&save, None).unwrap());
    let forms: Vec<_> = rows.iter().zip(&p.slots).map(|(r, s)| forms(&w, r, s, p.element)).collect::<Result<_, _>>()?;
    let inv = w.inventory();
    w.load_items(&inv.keys().copied().collect());
    w.load_skills(forms.iter().flatten().map(|f| &f.unit));
    let mut stock = Stock::new(&w, inv);
    // The card and the esper that a slot has to wear, 0 = free.
    let mut fixed = vec![[0; 2]; ids.len()];
    for (i, r) in p.slots.iter().enumerate() {
        for (j, (kind, what, name)) in [(CARD, "card", &r.card), (ESPER, "esper", &r.esper)].into_iter().enumerate() {
            let Some(name) = name else { continue };
            // The name of an item ends with its level, that of an esper with its rank and level.
            let split = |a: &Item| a.name.rsplit_once(" lv").map(|(n, lv)| (n.to_lowercase(), int(lv))).unwrap_or_default();
            let found: Vec<_> = (0..stock.items.len())
                .filter(|&x| {
                    let (a, full) = (stock.items[x], split(stock.items[x]).0);
                    let short = if kind == ESPER { full.rsplit_once(' ').map_or("", |v| v.0) } else { &full };
                    a.kind == kind && (a.mst.to_string() == *name || short == name)
                })
                .collect();
            if found.is_empty() {
                return Err(format!("{what} not owned: {name}"));
            }
            let taken = |x| fixed.iter().any(|f| f[j] == x + 1);
            let free = found.into_iter().filter(|&x| stock.count[x + 1] > 0 && !taken(x)).max_by_key(|&x| split(stock.items[x]).1);
            let x = free.ok_or_else(|| format!("duplicate {what} {name}"))?;
            if !forms[i].iter().all(|f| can_wear(&f.unit, stock.items[x], &[], stock.skills)) {
                return Err(format!("slot {} cannot wear {what} {name}", i + 1));
            }
            fixed[i][j] = stock.reserve(x + 1);
        }
    }
    let kit = support(&ids, &mut p);
    let leaders = leaders(&db, &ids);
    let (first, _, order, _) = configure(&p, &kit, &leaders, &forms, &stock, None);
    let (team, chosen, setup) = search(&first, &forms, &stock, &fixed, order, |team| {
        let (chosen, setup, _, damage) = configure(&p, &kit, &leaders, &forms, &stock, Some(team));
        (chosen, setup, damage)
    });
    let mut used = 0u8;
    let mut lines = String::new();
    let mut total = 0.;
    let mut missing = vec![];
    let mut left = stock.count.clone();
    for (i, b) in team.iter().enumerate() {
        let req = &chosen.slots[i];
        let f = &forms[i][b.form];
        let u = &f.unit;
        let g = stock.gear(b.set);
        let t = totals(u, &g, stock.skills);
        let v = |j| capped(&t, j, u);
        for &x in &b.set {
            if x != 0 {
                left[x] -= 1
            }
        }
        if t.overarmed
            || !stock.legal(&b.set)
            || g.iter().flatten().any(|x| !can_wear(u, x, &g, stock.skills))
            || (0..2).any(|j| fixed[i][j] != 0 && fixed[i][j] != b.set[6 + j])
        {
            return Err("invalid assignment".into());
        }
        let mut checks = String::new();
        for (&s, &n) in &req.min {
            if v(s) < n {
                missing.push(format!("{} {} {}/{}", i + 1, stat_name(s), v(s), n))
            }
            let _ = write!(checks, " {}={}", stat_name(s), v(s));
        }
        let fast = Prepared::new(u, &stock).totals(u, &b.set, &g);
        if fast.v != t.v || fast.chain_cap != t.chain_cap {
            return Err(format!("stat mismatch for {}", u.name));
        }
        let score = f.score(&t, &g, &chosen, req).ok_or("no compatible attack")?;
        let a = &f.attacks[score.attack];
        used |= score.elements;
        let mut info = String::new();
        if matches!(a.class, 1 | 3) {
            let diff = score.elements & !req.aura.party;
            if let Some(row) = kit.sources.iter().find(|r| {
                r.source == i
                    && r.kind == "imbue"
                    && r.who.starts_with('s')
                    && r.mask() == diff
                    && (score.elements & req.aura.party == req.aura.party || r.who.ends_with('c'))
                    && a.elements == "*"
            }) {
                let _ = write!(info, " via {}", row.name);
            }
        }
        if a.class == 3 {
            info.push_str(" hybrid");
        }
        for s in [Some(a.stat), a.second].into_iter().flatten() {
            let base = u.base[s] + g[6].map_or(0, |c| c.stats[s]);
            let _ = write!(
                info,
                " {}{}+{}%({}% flat{} eq{} esper{})",
                ST[s],
                v(FIN + s) + base * req.aura.lead[s] / 100,
                a.buffs[usize::from(s != a.stat)].max(req.buff.max(req.aura.stats[s]) as f64),
                v(s),
                v(FLAT + s),
                v(DH + s).max(v(DW + s)),
                v(ESP + s)
            );
        }
        if score.elements != 0 {
            let mut amps = vec![];
            for e in 0..8 {
                if score.elements & (1 << e) == 0 {
                    continue;
                }
                let field = if a.class == 4 || a.evo {
                    0
                } else if a.class == 2 {
                    req.aura.magic[e].max(req.field)
                } else {
                    req.aura.field[e].max(req.field)
                };
                amps.push(format!("{}+{field}", a.amps[e].max(req.aura.amp[e].max(req.amp) as f64)));
            }
            let _ = write!(info, " amp{}", amps.join("/"));
        }
        if a.evo {
            let _ = write!(info, " EVO{}/{}", v(ONE + 12), v(ONE + 11).min(300));
        } else if a.class == 4 {
            info.push_str(" fixed")
        } else {
            for &r in &p.races {
                let active = if a.class == 2 { req.aura.km[r] } else { req.aura.kp[r] };
                let _ = write!(info, " {}{}+{}", TRIBE[r], killer(&t, a, r), a.killer.max(active.max(req.killer) as f64));
            }
        }
        if !a.skill {
            let _ = write!(info, " LB{}+{}", v(ONE + 6), a.lb.max(req.lb.max(req.aura.lb) as f64));
        }
        let _ = writeln!(
            lines,
            "{} {} {} {} {} {:.3}Qa{} x{} ramp{}/{}{} | {}",
            i + 1,
            u.name,
            a.kind,
            a.name,
            elements(score.elements),
            score.damage,
            info,
            chain(&t, u),
            v(CHAIN + 1),
            v(CHAIN + 2),
            checks,
            gear_line(&g[..8 + u.materia])
        );
        total += score.damage;
    }
    if left.iter().any(|&x| x < 0) {
        return Err("stock exceeded".into());
    }
    if !missing.is_empty() {
        return Err(format!("no feasible build found: {}", missing.join(", ")));
    }
    let mut factors = vec![];
    for (e, name) in ELEM.iter().enumerate() {
        if used & (1 << e) == 0 {
            continue;
        }
        let b = &chosen.slots[0].aura;
        let source = kit
            .sources
            .iter()
            .find(|r| r.kind == "imperil" && r.v[e] > 0 && r.v[e] == b.imperil[e])
            .map(|r| r.label())
            .unwrap_or_default();
        factors.push(format!("{name} -{}-{} {source}", b.imperil[e], b.enemy[e]));
    }
    let imperils = factors.join("; ");
    let mirror = if kit.mirrors.is_empty() { String::new() } else { format!("mirror {}\n", kit.mirrors.join("; ")) };
    Ok(format!("max burst index {total:.3}Qa lead {} | {setup}\n{imperils}\n{mirror}{lines}", chosen.leader + 1))
}

pub fn optimize(root: &str, q: &str) -> String {
    if q.is_empty() || q == "help" {
        return HELP.into();
    }
    run(root, q).unwrap_or_else(|e| format!("!opt {e}\n"))
}
