//! Multi-start coordinate search with joint stock and pair exchanges.
use super::*;

#[derive(Clone, Copy, Default)]
pub(super) struct Build {
    pub(super) form: usize,
    pub(super) set: Set,
    score: Score,
}

struct Search<'a> {
    plan: &'a Plan,
    req: &'a Request,
    form: &'a Form,
    stock: &'a Stock<'a>,
    choices: [Vec<usize>; 13],
    unlock: Vec<(usize, i32)>,
    prepared: Prepared<'a>,
    cache: HashMap<Set, Option<Score>>,
}

impl<'a> Search<'a> {
    fn new(plan: &'a Plan, slot: usize, form: &'a Form, p: &'a Stock, fixed: &[usize]) -> Self {
        let req = &plan.slots[slot];
        let u = &form.unit;
        let mut unlock = vec![];
        for (idx, item) in p.items.iter().enumerate().filter(|(_, i)| i.kind == MATERIA && !i.fifth) {
            for s in item.skills.iter().filter_map(|k| p.skills.get(k)).filter(|s| owner_ok(&s.owner, u) && s.cond.is_empty()) {
                for (_, v) in s.fx.iter().filter(|f| f.0 == 5) {
                    let cat = int(v);
                    if !u.equips.contains(&cat) {
                        unlock.push((idx + 1, cat))
                    }
                }
            }
        }
        let choices = std::array::from_fn(|j| {
            if j == 7 && fixed[slot] != 0 {
                return vec![fixed[slot]];
            }
            let mut options = vec![0];
            if j >= 8 + u.materia {
                return options;
            }
            let (kind, fifth) = slot_kind(j);
            for (idx, item) in p.items.iter().enumerate() {
                if !(item.kind == kind || j == 1 && item.kind == HAND && !item.two_handed) || item.fifth != fifth {
                    continue;
                }
                if kind == ESPER && fixed.contains(&(idx + 1)) {
                    continue;
                }
                if !can_wear(u, item, &[], p.skills) && !unlock.iter().any(|&(_, c)| c == item.cat) {
                    continue;
                }
                options.push(idx + 1);
            }
            options
        });
        Self { plan, req, form, stock: p, choices, unlock, prepared: Prepared::new(u, p), cache: HashMap::new() }
    }
    fn evaluate(&mut self, mut k: Set) -> Option<Score> {
        k[4..6].sort_unstable();
        k[8..12].sort_unstable();
        if let Some(&s) = self.cache.get(&k) {
            return s;
        }
        let p = self.stock;
        let u = &self.form.unit;
        let g = p.gear(k);
        if !p.legal(&k) || g[1].is_some() && g[0].is_some_and(|w| w.two_handed) || g[1].is_some_and(|w| w.kind == HAND) && g[0].is_none()
        {
            return None;
        }
        if !self.unlock.is_empty() && g[..6].iter().flatten().any(|i| !can_wear(u, i, &g, p.skills)) {
            return None;
        }
        let t = self.prepared.totals(u, &k, &g);
        let s = if t.overarmed { None } else { self.form.score(&t, &g, self.plan, self.req) };
        if self.cache.len() < 8192 {
            self.cache.insert(k, s);
        }
        s
    }
    fn improve(&mut self, mut k: Set, left: &[i32], rng: &mut Rng) -> (Set, Score) {
        if self.choices[7].len() == 1 {
            k[7] = self.choices[7][0]
        }
        let mut best = self.evaluate(k).expect("initial or previously verified build");
        let mut order = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        for pass in 0..3 {
            let prev = k;
            rng.shuffle(&mut order[2..]);
            if pass == 1 {
                order.swap(0, 1)
            }
            for &j in &order {
                let mut take = k;
                for z in 0..self.choices[j].len() {
                    let x = self.choices[j][z];
                    if x == k[j] || x != 0 && left[x] <= k.iter().filter(|&&v| x == v).count() as i32 {
                        continue;
                    }
                    let mut next = k;
                    next[j] = x;
                    if j == 0 && self.stock.get(x).is_none_or(|a| a.two_handed) {
                        next[1] = 0
                    }
                    let mut consider = |this: &mut Self, set: Set| {
                        if let Some(s) = this.evaluate(set) {
                            if s.better(best) {
                                take = set;
                                best = s
                            }
                        }
                    };
                    if let Some(cat) =
                        self.stock.get(x).filter(|i| i.kind <= 5 && !self.form.unit.equips.contains(&i.cat)).map(|i| i.cat)
                    {
                        for m in 0..self.unlock.len() {
                            let (id, c) = self.unlock[m];
                            if cat != c || left[id] <= 0 || next.contains(&id) {
                                continue;
                            }
                            for a in 8..(8 + self.form.unit.materia).min(12) {
                                let mut paired = next;
                                paired[a] = id;
                                consider(self, paired);
                            }
                        }
                    }
                    consider(self, next);
                }
                k = take;
                if j == 1 && pass == 0 && k[1] == 0 && self.stock.get(k[0]).is_some_and(|w| w.two_handed) {
                    // A two-handed weapon is a local optimum. Cross the empty-hand gap
                    // by trying a legal one-handed pair in a single step.
                    let mut singles: Vec<_> = self.choices[1]
                        .iter()
                        .copied()
                        .filter(|&n| n != 0 && left[n] > 0 && self.stock.get(n).unwrap().kind == HAND)
                        .collect();
                    let stat = self.form.attacks[best.attack].stat;
                    singles.sort_by_key(|&x| std::cmp::Reverse(self.stock.get(x).unwrap().stats[stat]));
                    for (n, &r) in singles.iter().take(8).enumerate() {
                        for &l in singles.iter().skip(n).take(10) {
                            if r == l && left[r] < 2 {
                                continue;
                            }
                            let mut pair = k;
                            pair[0] = r;
                            pair[1] = l;
                            if let Some(s) = self.evaluate(pair) {
                                if s.better(best) {
                                    k = pair;
                                    best = s
                                }
                            }
                        }
                    }
                }
            }
            if k == prev {
                break;
            }
        }
        (k, best)
    }
}

struct Rng(u64);
impl Rng {
    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in 1..items.len() {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            items.swap(i, (self.0 % (i as u64 + 1)) as usize);
        }
    }
}

fn exchanges(search: &mut [Vec<Search>], team: &mut [Build]) {
    for _ in 0..8 {
        let mut pick = None;
        let mut gain = Score::default();
        for i in 0..team.len() {
            for j in i + 1..team.len() {
                let (mut x, mut y) = (team[i], team[j]);
                let old = x.score.add(y.score);
                for a in 0..13 {
                    for b in 0..13 {
                        if x.set[a] == y.set[b]
                            || !search[i][x.form].choices[a].contains(&y.set[b])
                            || !search[j][y.form].choices[b].contains(&x.set[a])
                        {
                            continue;
                        }
                        std::mem::swap(&mut x.set[a], &mut y.set[b]);
                        if let (Some(l), Some(r)) = (search[i][x.form].evaluate(x.set), search[j][y.form].evaluate(y.set)) {
                            let diff = Score {
                                miss: l.miss + r.miss - old.miss,
                                damage: l.value() + r.value() - old.value(),
                                ..Default::default()
                            };
                            if diff.better(gain) {
                                gain = diff;
                                x.score = l;
                                y.score = r;
                                pick = Some((i, j, x, y))
                            }
                        }
                        std::mem::swap(&mut x.set[a], &mut y.set[b]);
                    }
                }
            }
        }
        if let Some((i, j, x, y)) = pick {
            team[i] = x;
            team[j] = y
        } else {
            break;
        }
    }
}

pub(super) fn search(plan: &Plan, forms: &[Vec<Form>], stock: &Stock, fixed: &[usize], mut order: Vec<usize>) -> Vec<Build> {
    let mut rng = Rng(1729);
    let mut all: Vec<Vec<_>> =
        forms.iter().enumerate().map(|(i, forms)| forms.iter().map(|f| Search::new(plan, i, f, stock, fixed)).collect()).collect();

    let mut winner = vec![];
    let mut best = Score { miss: i32::MAX, ..Default::default() };
    for run in 0..plan.runs {
        if run > 0 {
            rng.shuffle(&mut order)
        }
        if run % 2 == 0 {
            order.sort_by_key(|&i| std::cmp::Reverse(plan.slots[i].min.len()))
        }
        let mut left = stock.count.clone();
        let mut team = vec![Build::default(); order.len()];
        for &i in &order {
            let mut choice = Build { score: Score { miss: i32::MAX, ..Default::default() }, ..Default::default() };
            for (form, s) in all[i].iter_mut().enumerate() {
                let (set, score) = s.improve([0; 13], &left, &mut rng);
                if score.better(choice.score) {
                    choice = Build { form, set, score }
                }
            }
            for &x in &choice.set {
                if x != 0 {
                    left[x] -= 1
                }
            }
            team[i] = choice;
        }
        exchanges(&mut all, &mut team);
        for &i in order.iter().rev() {
            let b = &mut team[i];
            for &x in &b.set {
                if x != 0 {
                    left[x] += 1
                }
            }
            (b.set, b.score) = all[i][b.form].improve(b.set, &left, &mut rng);
            for &x in &b.set {
                if x != 0 {
                    left[x] -= 1
                }
            }
        }
        let score = team.iter().fold(Score::default(), |s, b| s.add(b.score));
        if score.better(best) {
            winner = team;
            best = score
        }
    }
    winner
}

// Resolve ownership once per form. Keep conditional gear, dual wield and chain rules
// in the same evaluator as st. The hot loop only adds sparse, already parsed bonuses.
struct Passive<'a> {
    id: &'a str,
    skill: &'a Skill,
    adds: Vec<(usize, i32, Add)>,
    dynamic: Vec<(i32, String)>,
}

pub(super) struct Prepared<'a> {
    skills: Vec<Passive<'a>>,
    sources: Vec<Vec<usize>>,
}

impl<'a> Prepared<'a> {
    pub(super) fn new(u: &'a Unit, p: &Stock<'a>) -> Self {
        let mut skills = vec![];
        let mut seen = HashMap::new();
        let hands = Hands { worn: vec![], right: None, left: None, dual: false };
        let sources = std::iter::once(&u.skills)
            .chain(p.items.iter().map(|item| &item.skills))
            .map(|src| {
                src.iter()
                    .filter_map(|id| {
                        let skill = p.skills.get(id)?;
                        if !owner_ok(&skill.owner, u) {
                            return None;
                        }
                        Some(*seen.entry(id).or_insert_with(|| {
                            let mut adds = vec![];
                            let mut dynamic = vec![];
                            for (ty, params) in &skill.fx {
                                let v = P(params.split(',').collect());
                                for (_, first, n, start, add) in FX.iter().filter(|f| f.0 == *ty) {
                                    for j in 0..*n {
                                        let x = v.n(first + j);
                                        if x != 0 {
                                            adds.push((start + j, x, *add));
                                        }
                                    }
                                }
                                if matches!(ty, 7 | 11 | 105) {
                                    if let Some((Ok(()), values)) = conditional(*ty, &v, u, &hands, 0) {
                                        adds.extend(values.into_iter().filter(|x| x.1 != 0).map(|(i, v)| (i, v, Sum)))
                                    }
                                } else if matches!(
                                    ty,
                                    6 | 13
                                        | 14
                                        | 19
                                        | 21
                                        | 63
                                        | 64
                                        | 69
                                        | 70
                                        | 74
                                        | 75
                                        | 76
                                        | 77
                                        | 81
                                        | 95
                                        | 98
                                        | 99
                                        | 106
                                        | 10003
                                        | 10004
                                ) {
                                    dynamic.push((*ty, params.clone()));
                                }
                            }
                            skills.push(Passive { id, skill, adds, dynamic });
                            skills.len() - 1
                        }))
                    })
                    .collect()
            })
            .collect();
        Self { skills, sources }
    }
    pub(super) fn totals(&self, u: &Unit, k: &Set, g: &[Option<&Item>]) -> Totals {
        let mut v = vec![0; N];
        let mut used = Vec::new();
        let mut fx = Vec::new();
        for &id in std::iter::once(&0).chain(k.iter().filter(|&&i| i != 0)) {
            for &j in &self.sources[id] {
                let s = &self.skills[j];
                if !s.skill.cond.is_empty() && !worn_ok(&s.skill.cond, g) {
                    continue;
                }
                if !s.skill.stacks {
                    if used.contains(&j) {
                        continue;
                    }
                    used.push(j);
                }
                for &(i, n, add) in &s.adds {
                    if add == Sum {
                        v[i] += n
                    } else {
                        v[i] = v[i].max(n)
                    }
                }
                if !s.dynamic.is_empty() {
                    fx.push((s.id, s.dynamic.as_slice()));
                }
            }
        }
        finish(u, g, &fx, v, false)
    }
}
