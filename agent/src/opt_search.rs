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
    req: Request,
    form: &'a Form,
    stock: &'a Stock<'a>,
    choices: [Vec<usize>; 13],
    unlock: Vec<(usize, i32)>,
    prepared: Prepared<'a>,
    cache: HashMap<[u16; 13], Option<Score>>,
}

impl<'a> Search<'a> {
    fn new(plan: &'a Plan, slot: usize, form: &'a Form, p: &'a Stock, fixed: &[[usize; 2]]) -> Self {
        let req = plan.slots[slot].clone();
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
            if let Some(&x) = j.checked_sub(6).and_then(|l| fixed[slot].get(l)).filter(|&&x| x != 0) {
                return vec![x];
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
                if fixed.iter().flatten().any(|&x| x == idx + 1) {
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
    fn support(&mut self, aura: &Aura) {
        if self.req.aura != *aura {
            self.req.aura.clone_from(aura);
            self.cache.clear();
        }
    }

    fn evaluate(&mut self, mut k: Set) -> Option<Score> {
        k[4..6].sort_unstable();
        k[8..12].sort_unstable();
        // The table is keyed by inventory indices, not game master IDs.
        let compact = self.stock.items.len() <= u16::MAX as usize;
        let key = k.map(|x| x as u16);
        if let Some(&s) = self.cache.get(&key) {
            return s;
        }
        let p = self.stock;
        let u = &self.form.unit;
        let g = p.gear(k);
        if !p.legal(&k) || g[1].is_some() && g[0].is_some_and(|w| w.two_handed) || g[1].is_some_and(|w| w.kind == HAND) && g[0].is_none()
        {
            return None;
        }
        if !self.unlock.is_empty() && g[..6].iter().flatten().any(|i| !u.equips.contains(&i.cat) && !can_wear(u, i, &g, p.skills)) {
            return None;
        }
        let t = self.prepared.totals(u, &k, &g);
        let s = if t.overarmed { None } else { self.form.score(&t, &g, self.plan, &self.req) };
        if self.cache.len() >= 8192 {
            self.cache.clear();
        }
        if compact {
            self.cache.insert(key, s);
        }
        s
    }
    fn improve(&mut self, mut k: Set, left: &[i32], rng: &mut Rng) -> (Set, Score) {
        for j in [6, 7] {
            if self.choices[j].len() == 1 {
                k[j] = self.choices[j][0]
            }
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

// Exact team assignment for one slot with all other slots fixed. Each physical
// copy may extend a subset of members once. Descending masks prevent reuse.
fn assignment(offers: &[(usize, [Option<Score>; 6])], n: usize) -> [usize; 6] {
    let mut dp = [None; 64];
    dp[0] = Some((Score::default(), [0; 6]));
    let full = (1usize << n) - 1;
    for &(item, scores) in offers {
        for mask in (0..full).rev() {
            let Some((sum, set)) = dp[mask] else { continue };
            let mut remaining = full ^ mask;
            while remaining != 0 {
                let i = remaining.trailing_zeros() as usize;
                remaining &= remaining - 1;
                let Some(s) = scores[i] else { continue };
                let total = sum.add(s);
                let next = &mut dp[mask | 1 << i];
                if next.is_none_or(|(best, _)| total.better(best)) {
                    let mut new = set;
                    new[i] = item;
                    *next = Some((total, new));
                }
            }
        }
    }
    dp[full].expect("current gear is feasible").1
}

fn allocate(search: &mut [Vec<Search>], team: &mut [Build], left: &mut [i32], slot: usize) {
    let n = team.len();
    for b in team.iter() {
        left[b.set[slot]] += 1
    }
    let mut available = BTreeMap::new();
    let mut ranked = Vec::new();
    for (i, b) in team.iter().enumerate() {
        let s = &mut search[i][b.form];
        ranked.clear();
        for j in 0..s.choices[slot].len() {
            let item = s.choices[slot][j];
            if left[item] <= 0 {
                continue;
            }
            let mut trial = b.set;
            trial[slot] = item;
            if let Some(score) = s.evaluate(trial) {
                ranked.push((item, score))
            }
        }
        // At most n-1 better copies can be taken by the other members.
        ranked.sort_by(|(_, a), (_, b)| a.miss.cmp(&b.miss).then_with(|| b.value().total_cmp(&a.value())));
        let mut copies = 0;
        for &(item, score) in &ranked {
            available.entry(item).or_insert([None; 6])[i] = Some(score);
            copies += left[item] as usize;
            if copies >= n {
                break;
            }
        }
    }
    let offers: Vec<_> =
        available.into_iter().flat_map(|(item, s)| std::iter::repeat_n((item, s), n.min(left[item] as usize))).collect();
    let selected = assignment(&offers, n);
    for (i, b) in team.iter_mut().enumerate() {
        b.set[slot] = selected[i];
        left[selected[i]] -= 1;
        b.score = search[i][b.form].evaluate(b.set).unwrap();
    }
}

// Individually losing moves can pay off together, e.g. moving TDH to an
// accessory while replacing a materia with a killer. Keep a small shortlist.
fn pairs(s: &mut Search, b: &mut Build, left: &mut [i32]) {
    let mut prior = Vec::new();
    let mut options = Vec::new();
    let mut best = *b;
    for slot in 0..13 {
        options.clear();
        for j in 0..s.choices[slot].len() {
            let item = s.choices[slot][j];
            if item == b.set[slot] || left[item] <= 0 {
                continue;
            }
            let mut set = b.set;
            set[slot] = item;
            let Some(score) = s.evaluate(set) else { continue };
            if score.better(best.score) {
                best = Build { set, score, ..*b }
            }
            options.push((item, score));
        }
        options.sort_by(|(_, a), (_, b)| a.miss.cmp(&b.miss).then_with(|| b.value().total_cmp(&a.value())));
        options.truncate(4);
        for &(other, y) in &prior {
            for &(x, _) in &options {
                if x == y && left[x] < 2 {
                    continue;
                }
                let mut set = b.set;
                set[slot] = x;
                set[other] = y;
                if let Some(score) = s.evaluate(set) {
                    if score.better(best.score) {
                        best = Build { set, score, ..*b }
                    }
                }
            }
        }
        prior.extend(options.iter().map(|&(item, _)| (slot, item)));
    }
    for &x in &b.set {
        left[x] += 1
    }
    for &x in &best.set {
        left[x] -= 1
    }
    *b = best;
}

fn refine(search: &mut [Vec<Search>], team: &mut [Build], stock: &Stock) {
    let mut left = stock.count.clone();
    // Empty slots never compete.
    left[0] = (team.len() * 13 + 1) as i32;
    for b in team.iter() {
        for &x in &b.set {
            left[x] -= 1
        }
    }
    for round in 0..2 {
        let old: Vec<_> = team.iter().map(|b| b.set).collect();
        for slot in 0..13 {
            allocate(search, team, &mut left, slot)
        }
        if round == 0 {
            for (i, b) in team.iter_mut().enumerate() {
                pairs(&mut search[i][b.form], b, &mut left);
            }
        }
        if team.iter().map(|b| b.set).eq(old) {
            break;
        }
    }
}

fn seed(all: &mut [Vec<Search>], stock: &Stock, order: &[usize], rng: &mut Rng) -> Vec<Build> {
    let mut left = stock.count.clone();
    let mut team = vec![Build::default(); order.len()];
    for &i in order {
        let mut choice = Build { score: Score { miss: i32::MAX, ..Default::default() }, ..Default::default() };
        for (form, s) in all[i].iter_mut().enumerate() {
            let (set, score) = s.improve([0; 13], &left, rng);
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
    exchanges(all, &mut team);
    for &i in order.iter().rev() {
        let b = &mut team[i];
        for &x in &b.set {
            if x != 0 {
                left[x] += 1
            }
        }
        (b.set, b.score) = all[i][b.form].improve(b.set, &left, rng);
        for &x in &b.set {
            if x != 0 {
                left[x] -= 1
            }
        }
    }
    team
}

fn solvers<'a>(plan: &'a Plan, forms: &'a [Vec<Form>], stock: &'a Stock, fixed: &[[usize; 2]]) -> Vec<Vec<Search<'a>>> {
    forms.iter().enumerate().map(|(i, fs)| fs.iter().map(|f| Search::new(plan, i, f, stock, fixed)).collect()).collect()
}

pub(super) fn search(
    plan: &Plan,
    forms: &[Vec<Form>],
    stock: &Stock,
    fixed: &[[usize; 2]],
    mut order: Vec<usize>,
    mut rescore: impl FnMut(&[Build]) -> (Plan, String, f64),
) -> (Vec<Build>, Plan, String) {
    let mut rng = Rng(1729);
    let mut all = solvers(plan, forms, stock, fixed);
    let mut winner = None;
    let mut best = Score { miss: i32::MAX, ..Score::default() };
    let mut consider = |team: &[Build]| {
        let miss = team.iter().map(|b| b.score.miss).sum();
        if miss <= best.miss {
            let (chosen, setup, damage) = rescore(team);
            let score = Score { miss, damage, ..Score::default() };
            if score.better(best) {
                winner = Some((team.to_vec(), chosen.clone(), setup));
                best = score;
            }
            return (best.miss, Some(chosen));
        }
        (best.miss, None)
    };
    // Preserve the best fully equipped team *after* leader and support
    // selection, including the seed if subsequent slot changes score worse.
    for run in 0..plan.runs {
        if run > 0 {
            rng.shuffle(&mut order)
        }
        if run % 2 == 0 {
            order.sort_by_key(|&i| std::cmp::Reverse(plan.slots[i].min.len()))
        }
        let mut team = seed(&mut all, stock, &order, &mut rng);
        let (_, updated) = consider(&team);
        // Retune gear for the actual leader and target allocation. Restore the
        // original search objective before generating the next independent seed.
        if let Some(updated) = updated {
            for (i, b) in team.iter_mut().enumerate() {
                let s = &mut all[i][b.form];
                s.support(&updated.slots[i].aura);
                b.score = s.evaluate(b.set).unwrap();
            }
        }
        refine(&mut all, &mut team, stock);
        for (i, b) in team.iter().enumerate() {
            all[i][b.form].support(&plan.slots[i].aura);
        }
        let (deficit, _) = consider(&team);
        if run == 0 && deficit > 0 {
            // A tighter target can dislodge a locally attractive combination.
            // Only seed with it. Always score and refine with the actual limits.
            let mut strict = plan.clone();
            let mut changed = false;
            for s in &mut strict.slots {
                for (&stat, min) in &mut s.min {
                    if stat < AILS && *min > 0 && *min % 10 != 0 {
                        *min = (*min + 9) / 10 * 10;
                        changed = true;
                    }
                }
            }
            if !changed {
                continue;
            }
            let mut other = solvers(&strict, forms, stock, fixed);
            let mut priority = order.clone();
            let mut retry = Rng(1729);
            for attempt in 0..2 {
                if attempt > 0 {
                    retry.shuffle(&mut priority)
                }
                let mut alternate = seed(&mut other, stock, &priority, &mut retry);
                refine(&mut other, &mut alternate, stock);
                for (i, b) in alternate.iter_mut().enumerate() {
                    b.score = all[i][b.form].evaluate(b.set).unwrap();
                }
                consider(&alternate);
                refine(&mut all, &mut alternate, stock);
                if consider(&alternate).0 == 0 {
                    break;
                }
            }
        }
    }
    winner.expect("at least one search run")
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
    // Only the active dynamic skills and their dependencies affect this subtotal.
    // Reuse it across different cards, materia and accessories with the same effects.
    contexts: HashMap<Context, (Totals, i32)>,
}

#[derive(Hash, PartialEq, Eq)]
struct Context {
    skills: Vec<usize>,
    equipment: [i32; 6],
    esper: i32,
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
        Self { skills, sources, contexts: HashMap::new() }
    }
    pub(super) fn totals(&mut self, u: &Unit, k: &Set, g: &[Option<&Item>]) -> Totals {
        let mut v = vec![0; N];
        let mut used = Vec::new();
        let mut active = Vec::with_capacity(16);
        let mut exact = false;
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
                    active.push(j);
                    exact |= s.dynamic.iter().any(|(ty, _)| *ty == 74);
                }
            }
        }
        // Hands affect weapon elements, handedness and dual wield. Elsewhere
        // categories suffice unless a passive checks specific item IDs (74).
        let key = Context {
            skills: active,
            equipment: std::array::from_fn(|i| g[i].map_or(0, |x| if i < 2 || exact { x.mst } else { x.cat })),
            esper: g[7].map_or(0, |x| x.mst),
        };
        if self.contexts.len() >= 512 {
            self.contexts.clear();
        }
        let (base, unarmed) = self.contexts.entry(key).or_insert_with_key(|key| {
            let fx: Vec<_> = key
                .skills
                .iter()
                .map(|&id| {
                    let s = &self.skills[id];
                    (s.id, s.dynamic.as_slice())
                })
                .collect();
            passive_totals(u, g, &fx, false)
        });
        for (x, y) in v.iter_mut().zip(&base.v) {
            *x += *y;
        }
        let t = Totals { v, overarmed: base.overarmed, chain_cap: base.chain_cap, ..Default::default() };
        finish(u, g, t, *unarmed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_way_transfer_beats_every_pair_swap() {
        let s = |damage| Some(Score { damage, ..Score::default() });
        // Each member has an 8, can upgrade to a 10, and cannot equip the third.
        let offers = [
            (1, [s(8.), None, s(10.), None, None, None]),
            (2, [s(10.), s(8.), None, None, None, None]),
            (3, [None, s(10.), s(8.), None, None, None]),
        ];
        assert_eq!(assignment(&offers, 3), [2, 3, 1, 0, 0, 0]);
    }

    #[test]
    fn matching_agrees_with_exhaustive_search() {
        fn oracle(offers: &[[Option<Score>; 6]], used: usize, i: usize, n: usize) -> Option<Score> {
            if i == n {
                return Some(Score::default());
            }
            let mut best = None;
            for (j, r) in offers.iter().enumerate() {
                if used & (1 << j) != 0 {
                    continue;
                }
                let Some(score) = r[i] else { continue };
                if let Some(tail) = oracle(offers, used | 1 << j, i + 1, n) {
                    let sum = score.add(tail);
                    if best.is_none_or(|old| sum.better(old)) {
                        best = Some(sum)
                    }
                }
            }
            best
        }
        let mut rng = Rng(17);
        for n in [5, 6] {
            for _ in 0..20 {
                let mut offers = vec![];
                for item in 0..n + 1 {
                    let mut values = [1, 2, 3, 4, 5, 6];
                    rng.shuffle(&mut values);
                    offers.push(std::array::from_fn(|i| {
                        (item == i || values[i] != 2).then_some(Score {
                            miss: i32::from(values[i] == 6),
                            damage: values[i] as f64,
                            ..Score::default()
                        })
                    }));
                }
                let expected = oracle(&offers, 0, 0, n).unwrap();
                let chosen = assignment(&offers.iter().copied().enumerate().collect::<Vec<_>>(), n);
                let mut actual = Score::default();
                for (i, &item) in chosen[..n].iter().enumerate() {
                    assert!(!chosen[..i].contains(&item));
                    actual = actual.add(offers[item][i].unwrap());
                }
                assert_eq!((actual.miss, actual.damage), (expected.miss, expected.damage));
            }
        }
    }
}
