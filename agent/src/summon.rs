//! Summon banners and events: the offline server's own JSON files ("rules"), not master tables.

use crate::data::{elements, fit, members, part, top, Db};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Read;
use std::process::{Command, Stdio};

/// A rule file as a stream: a plain copy under `rules/` (host), else from the game's asset pack.
pub fn rules(root: &str, file: &str) -> Box<dyn Read> {
    if let Ok(f) = std::fs::File::open(format!("{root}/rules/{file}")) {
        return Box::new(f);
    }
    struct Unzip(std::process::Child);
    impl Read for Unzip {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            self.0.stdout.as_mut().map_or(Ok(0), |o| o.read(b))
        }
    }
    impl Drop for Unzip {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let pack = format!("{root}/data/static/client/game-assets.apk");
    let child = Command::new("/system/bin/unzip").args(["-p", &pack, &format!("assets/rules/{file}")]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    child.map_or(Box::new(std::io::empty()) as Box<dyn Read>, |c| Box::new(Unzip(c)))
}

pub fn rule_text(db: &Db, file: &str) -> String {
    let mut s = String::new();
    let _ = rules(&db.root, file).read_to_string(&mut s);
    s
}

/// What the banner index says about one banner.
#[derive(Clone)]
struct Banner {
    id: String,
    name: String,
    /// Listed inside this banner's page.
    under: Option<String>,
    featured: Vec<String>,
    /// Price of one summon, or of each step.
    price: String,
    /// Closing date, when the banner is closed.
    closed: String,
    /// Its entry in the summon screen's season menu, and its tab.
    season: String,
    tab: String,
}

/// The banner index of a game directory; read once, because unpacking it takes long.
static INDEX: std::sync::Mutex<Option<(String, Vec<Banner>)>> = std::sync::Mutex::new(None);

pub fn clear() {
    *INDEX.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// The day `days` after 1970-01-01 as "YYYY-MM-DD".
fn date(days: i64) -> String {
    let z = days + 719468;
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{m:02}-{:02}", yoe + z.div_euclid(146097) * 400 + (m <= 2) as i64, doy - (153 * mp + 2) / 5 + 1)
}

/// The end of a closed time window; "" when it is open now.
fn closed(b: &str) -> String {
    let w = part(part(b, "schedule"), "window");
    let days = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86400);
    let (now, day) = (date(days as i64), |k| top(w, k).unwrap_or_default().chars().take(10).collect::<String>());
    match (day("from"), day("to")) {
        (from, _) if from > now => format!("opens {from}"),
        (_, to) if !to.is_empty() && to < now => format!("closed {to}"),
        _ => String::new(),
    }
}

fn index(db: &Db) -> Vec<Banner> {
    with_index(db, |v| v.to_vec())
}

fn with_index<T>(db: &Db, f: impl FnOnce(&[Banner]) -> T) -> T {
    let mut guard = INDEX.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, v)) = guard.as_ref().filter(|x| x.0 == db.root) {
        return f(v);
    }
    let text = rule_text(db, "summon/index.json");
    let seasons: HashMap<String, String> = elements(&text, "groups").into_iter().flat_map(|g| {
        let label = top(g, "label").unwrap_or_default();
        ids(part(g, "ids")).into_iter().map(move |id| (id, label.clone()))
    }).collect();
    let v: Vec<Banner> = elements(&text, "banners").into_iter().filter_map(|b| {
        let steps = members(part(b, "steps"));
        let price = |o: &str| format!("{}{}", cost(db, part(o, "cost")), top(o, "draws").filter(|d| d != "1").map_or(String::new(), |d| format!("/{d}")));
        let price = if steps.is_empty() { price(b) } else { format!("{} steps {}", steps.len(), steps.iter().map(|s| price(s)).collect::<Vec<_>>().join(", ")) };
        let id = top(b, "id")?;
        Some(Banner {
            tab: top(b, "tab").unwrap_or_default(),
            season: seasons.get(&id).cloned().unwrap_or_default(),
            id, name: top(b, "name")?, under: top(b, "unified_under"),
            featured: ids(part(b, "preview_units")),
            price, closed: closed(b),
        })
    }).collect();
    let t = f(&v);
    *guard = Some((db.root.clone(), v));
    t
}

/// Name of a banner.
pub fn name(db: &Db, id: &str) -> Option<String> {
    with_index(db, |v| Some(v.iter().find(|b| b.id == id)?.name.clone()))
}

/// (id, name, entry of the season menu, tab) of the listed banner that a name or id fits best,
/// open ones first. A banner without an entry is on the page of another one.
pub fn listed(db: &Db, want: &str) -> Option<[String; 4]> {
    let want = want.trim().to_lowercase();
    with_index(db, |v| {
        let b = v.iter().filter_map(|b| Some((if b.id == want { 0 } else { fit(&b.name, &want)? }, b))).min_by_key(|(level, b)| (*level, !b.closed.is_empty()))?.1;
        let b = v.iter().find(|o| Some(&o.id) == b.under.as_ref()).unwrap_or(b);
        Some([&b.id, &b.name, &b.season, &b.tab].map(String::clone))
    })
}

/// (id, name) of every banner.
pub fn banners(db: &Db) -> Vec<(String, String)> {
    index(db).into_iter().map(|b| (b.id, b.name)).collect()
}

fn describe(b: &Banner) -> String {
    let closed = if b.closed.is_empty() { String::new() } else { format!(" {}", b.closed) };
    format!("{} {} ({}{closed})", b.id, b.name, b.price)
}

/// Banners that feature a unit, given all ids of the unit; open ones first.
pub fn featuring(db: &Db, ids: &[String]) -> Vec<String> {
    let mut v: Vec<Banner> = index(db).into_iter().filter(|b| b.featured.iter().any(|f| ids.contains(f))).collect();
    v.sort_by_key(|b| !b.closed.is_empty());
    v.iter().map(describe).collect()
}

/// Banners that feature one of the units and give an item as a bonus. Reads their full files.
pub fn giving(db: &Db, units: &[String], item: &str) -> Vec<String> {
    let of = |b: &&Banner| b.featured.iter().any(|f| units.contains(f));
    let gives = |b: &&Banner| bonuses(&rule_text(db, &format!("summon/full/{}.json", b.id))).contains(&item.to_string());
    index(db).iter().filter(of).take(8).filter(gives).map(describe).collect()
}

/// The exchange pages that are always open and take one of these things ("kind:id") or sell it:
/// (page, what it sells for them) and the offers for them.
pub fn permanent(db: &Db, wanted: &[String]) -> (Vec<(String, Vec<String>)>, Vec<String>) {
    let text = rule_text(db, "content/permanent_shops.json");
    let (mut buys, mut from) = (Vec::new(), Vec::new());
    for shop in elements(&text, "shops") {
        let currency = members(part(shop, "currency")).iter().map(|c| c.trim_matches('"')).collect::<Vec<_>>().join(":");
        let name = top(shop, "name").unwrap_or_default();
        let reset = match top(shop, "reset_months").as_deref() {
            None => String::new(),
            Some("1") => " a month".into(),
            Some(n) => format!(" in {n} months"),
        };
        let mut offers = Vec::new();
        for product in elements(shop, "products") {
            let (reward, price) = (top(product, "reward").unwrap_or_default(), top(product, "price").unwrap_or_default());
            // Limits nobody reaches are none.
            let max = top(product, "limit").filter(|l| l.len() < 6).map_or(String::new(), |l| format!(" (max {l}{each})", each = if part(product, "reset_daily") == "true" { " a day" } else { &reset }));
            if wanted.contains(&currency) {
                // A recipe is often named like the thing it makes.
                let goods: Vec<String> = reward.split(',').map(|g| format!("{}{}", if g.starts_with("60:") { "recipe " } else { "" }, db.goods(g))).collect();
                offers.push(format!("{} {price}{max}", goods.join(" + ")));
            }
            let set = match reward.split(',').count() {
                1 => String::new(),
                n => format!(" in a set of {n}"),
            };
            for v in reward.split(',').map(|g| g.split(':').collect::<Vec<_>>()).filter(|v| v.len() > 2 && wanted.contains(&format!("{}:{}", v[0], v[1]))) {
                let n = if v[2] == "1" { String::new() } else { format!("x{} ", v[2]) };
                let pays = db.goods(&currency);
                // Several pages take lapis; any other currency has one page, which shows its name.
                let page = if currency.starts_with("50:") { format!(" at {name}") } else { String::new() };
                let offer = format!("{n}for {price} {pays}{max}{page}{set}");
                if !from.contains(&offer) {
                    from.push(offer);
                }
            }
        }
        if !offers.is_empty() {
            buys.push((name, offers));
        }
    }
    (buys, from)
}

/// Ids in all bonus lists of a banner file.
fn bonuses(text: &str) -> Vec<String> {
    let lists = text.match_indices("\"bonus_rewards\"").map(|(i, _)| elements(&text[i..], "bonus_rewards"));
    lists.flatten().filter_map(|g| top(g, "id")).collect()
}

/// (area id, name) of every event.
pub fn events(db: &Db) -> Vec<(String, String)> {
    let text = rule_text(db, "event_archive.json");
    elements(&text, "events").into_iter().filter_map(|e| Some((top(e, "area")?, top(e, "name")?))).collect()
}

/// Group in the event menu, quests, and the raid summon of an event.
pub fn event(db: &Db, id: &str) -> Vec<String> {
    let text = rule_text(db, "event_archive.json");
    let Some(e) = elements(&text, "events").into_iter().find(|e| top(e, "area").as_deref() == Some(id)) else { return Vec::new() };
    let place = [top(e, "kind"), top(e, "group"), top(e, "release").map(|d| format!("first run {d}")), Some("open".into())];
    let mut v = vec![place.into_iter().flatten().collect::<Vec<_>>().join("; ")];
    let quests: Vec<String> = members(part(e, "dungeons")).iter().map(|d| d.trim_matches('"')).map(|d| format!("{d} {}", db.name("quest", d))).collect();
    if !quests.is_empty() {
        v.push(format!("quests: {}", quests.join(", ")));
    }
    let links = rule_text(db, "raid_summon_links.json");
    for l in elements(&links, "links").into_iter().filter(|l| top(l, "event_id").as_deref() == Some(id)) {
        let banner = top(l, "gacha_id").unwrap_or_default();
        v.extend(index(db).iter().filter(|b| b.id == banner).map(|b| format!("raid summon: {}", describe(b))));
    }
    v
}

fn float(json: &str, key: &str) -> f64 {
    part(json, key).parse().unwrap_or(0.0)
}

fn pct(rate: f64) -> String {
    let s = format!("{:.3}", rate * 100.0);
    format!("{}%", s.trim_end_matches('0').trim_end_matches('.'))
}

fn cost(db: &Db, c: &str) -> String {
    let n = top(c, "amount").unwrap_or_default();
    match (top(c, "kind").unwrap_or_default().as_str(), top(c, "item_id")) {
        ("free" | "", _) => "free".into(),
        ("important", Some(i)) => format!("{n} {}", db.name("key", &i)),
        (_, Some(i)) => format!("{n} {}", db.name("item", &i)),
        (k, None) => format!("{n} {}", k.replace('_', " ")),
    }
}

/// `[{"kind":20,"id":1,"count":2}]` as names.
fn goods(db: &Db, list: &str) -> String {
    let one = |g: &&str| {
        let n = top(g, "display_name").unwrap_or_else(|| db.goods_name(&top(g, "kind").unwrap_or_default(), &top(g, "id").unwrap_or_default()));
        match top(g, "count").filter(|c| c != "1") {
            Some(c) => format!("{n} x{c}"),
            None => n,
        }
    };
    members(list).iter().map(one).collect::<Vec<_>>().join(", ")
}

/// One possible result of a summon.
struct Entry {
    rarity: u32,
    rate: f64,
    name: String,
    featured: bool,
}

fn ids(list: &str) -> Vec<String> {
    members(list).iter().map(|u| u.trim_matches('"').to_string()).collect()
}

/// The entries of a pool: a list of `{unit_id | kind+id, rarity, rate}`, or `{"tiers": [..]}`
/// where the featured units of a tier share `featured_share` of its rate, as the server does.
fn entries(db: &Db, pool: &str, featured: &[String]) -> Vec<Entry> {
    let tiers = members(part(pool, "tiers"));
    if tiers.is_empty() {
        return members(pool).iter().filter(|p| p.starts_with('{')).map(|p| {
            let unit = top(p, "unit_id");
            Entry {
                rarity: float(p, "rarity") as u32,
                rate: float(p, "rate"),
                featured: unit.as_ref().is_some_and(|u| featured.contains(u)),
                name: unit.map_or_else(|| goods(db, &format!("[{p}]")), |u| db.name("unit", &u)),
            }
        }).collect();
    }
    let marked = tiers.iter().any(|t| !ids(part(t, "featured")).is_empty());
    let best = tiers.iter().map(|t| float(t, "rarity") as u32).max();
    let several = tiers.iter().filter(|t| Some(float(t, "rarity") as u32) == best).count() > 1;
    let mut v = Vec::new();
    for t in tiers {
        let (rarity, rate) = (float(t, "rarity") as u32, float(t, "rate"));
        // Without marks, the banner's units share half of the best tier; of several best tiers,
        // each has only the units it lists.
        let listed = ids(part(t, "units"));
        let (up, share) = match marked {
            true => (ids(part(t, "featured")), float(t, "featured_share")),
            false if best == Some(rarity) => (featured.iter().filter(|f| !several || listed.contains(f)).cloned().collect(), 0.5),
            false => (Vec::new(), 0.0),
        };
        let mut others: Vec<String> = listed.iter().filter(|u| !up.contains(u)).map(|u| db.name("unit", u)).collect();
        if listed.is_empty() {
            others.push(format!("any base {rarity}* unit"));
        }
        let share = if up.is_empty() { 0.0 } else if others.is_empty() { 1.0 } else { share };
        let each = |rate: f64, n: usize, featured: bool| move |name: String| Entry { rarity, rate: rate / n as f64, name, featured };
        v.extend(up.iter().map(|u| db.name("unit", u)).map(each(rate * share, up.len(), true)));
        let n = others.len();
        v.extend(others.into_iter().map(each(rate * (1.0 - share), n, false)));
    }
    v
}

/// "" for things other than units.
fn rarity(n: u32) -> String {
    match n { 0 => String::new(), 7 => "NV".into(), n => format!("{n}*") }
}

/// Rates of a pool by rarity. Units that share a rate are counted, except featured or few ones.
fn rates(db: &Db, pool: &str, featured: &[String]) -> String {
    let mut v = entries(db, pool, featured);
    v.sort_by(|a, b| b.rarity.cmp(&a.rarity).then(b.featured.cmp(&a.featured)).then(b.rate.total_cmp(&a.rate)));
    let same = |a: &Entry, b: &Entry| a.rarity == b.rarity && a.featured == b.featured && (a.rate - b.rate).abs() < 1e-9;
    let mut out: Vec<String> = Vec::new();
    for r in v.chunk_by(|a, b| a.rarity == b.rarity) {
        let label = if r[0].rarity == 0 { "items".into() } else { rarity(r[0].rarity) };
        let groups: Vec<String> = r.chunk_by(same).map(|g| {
            let each = pct(g[0].rate);
            if g[0].featured || g.len() <= 3 {
                format!("{} {each}", g.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join("/"))
            } else {
                format!("{} others {each}", g.len())
            }
        }).collect();
        out.push(format!("{label} {} ({})", pct(r.iter().map(|e| e.rate).sum()), groups.join(", ")));
    }
    out.join("; ")
}

/// Details of a banner. `full` adds a line per unit of the pool and per prize.
pub fn banner(db: &Db, id: &str, full: bool) -> Vec<String> {
    let text = rule_text(db, &format!("summon/full/{id}.json"));
    let b = text.as_str();
    let featured = ids(part(b, "preview_units"));
    let mut lines = Vec::new();
    let mut seen: Vec<(String, String)> = Vec::new();
    // Draws, cost, bonus, rates of one step or offer; equal rates are written once.
    let mut offer = |label: &str, o: &str, default_pool: &str| {
        let mut l = format!("{label}{} for {}", top(o, "draws").unwrap_or("1".into()), cost(db, part(o, "cost")));
        let bonus = goods(db, part(o, "bonus_rewards"));
        if !bonus.is_empty() {
            let _ = write!(l, " + {bonus}");
        }
        let pool = Some(part(o, "pool")).filter(|p| !p.is_empty()).unwrap_or(default_pool);
        let mut show = |what: &str, pool: &str| {
            let r = rates(db, pool, &featured);
            if r.is_empty() {
                return;
            }
            let _ = match seen.iter().find(|s| s.0 == r) {
                Some(s) => write!(l, "; {what}{}", s.1),
                None => {
                    let name = format!("rates {}", (b'A' + seen.len().min(25) as u8) as char);
                    let w = write!(l, "; {what}{name}: {r}");
                    seen.push((r, name));
                    w
                }
            };
        };
        // Slots with their own rates; the other draws use the pool.
        let slots = members(part(o, "guarantee_slots"));
        let count = |g: &str| float(g, "count").max(1.0);
        let rest = float(o, "draws").max(1.0) - slots.iter().map(|g| count(g)).sum::<f64>();
        if rest > 0.0 {
            show(&if slots.is_empty() { String::new() } else { format!("{rest} with ") }, pool);
        }
        for g in &slots {
            let all = slots.len() == 1 && rest <= 0.0;
            show(&if all { String::new() } else { format!("{} with ", count(g)) }, part(g, "pool"));
        }
        // Printed guarantees hold for the whole step.
        let g = part(o, "guarantee");
        let n = top(g, "count").unwrap_or("1".into());
        let units: Vec<String> = ids(part(g, "any_of")).into_iter().chain(top(g, "unit_id")).map(|u| db.name("unit", &u)).collect();
        match (part(g, "count"), part(g, "pool"), top(g, "rarity")) {
            ("0", ..) => {}
            (_, pool, _) if !pool.is_empty() => show(&format!("{n} guaranteed with "), pool),
            (.., Some(r)) => { let _ = write!(l, "; {n} guaranteed {}", rarity(r.parse().unwrap_or(0))); }
            _ if !units.is_empty() => { let _ = write!(l, "; {n} guaranteed {}", units.join("/")); }
            _ if g.starts_with('"') => { let _ = write!(l, "; guaranteed: {}", g.trim_matches('"')); }
            _ => {}
        }
        lines.push(l);
    };
    let steps = members(part(b, "steps"));
    let pool = part(b, "pool");
    for (i, s) in steps.iter().enumerate() {
        offer(&format!("step {}: ", i + 1), s, pool);
    }
    if steps.is_empty() {
        offer("", b, pool);
        let second = part(b, "secondary_offer");
        if !second.is_empty() {
            offer("", second, pool);
            let free = part(second, "free_offer");
            if let Some(n) = top(second, "paid_before_free") {
                offer(&format!("after {n} of these: "), free, "");
            }
        }
    }
    let prizes = rates(db, part(b, "reward_pool"), &[]);
    if !prizes.is_empty() {
        lines.push(format!("prizes: {prizes}"));
    }
    for (i, x) in members(part(b, "boxes")).iter().enumerate() {
        let mut box_: Vec<(u32, String)> = members(x).iter().map(|p| (float(p, "copies") as u32, goods(db, &format!("[{}]", part(p, "reward"))))).collect();
        box_.sort_by_key(|p| p.0); // the rare things first
        let mut v: Vec<String> = box_.iter().map(|(n, name)| format!("{name} ({n})")).collect();
        if full {
            lines.extend(v.iter().map(|p| format!("box {}: {p}", i + 1)));
            continue;
        }
        let more = v.len().saturating_sub(8);
        v.truncate(8);
        lines.push(format!("box {}: {}{}", i + 1, v.join(", "), if more > 0 { format!(", +{more} more") } else { String::new() }));
    }
    for (key, what) in [("lap_limit", "max laps"), ("purchase_limit", "max summons"), ("daily_limit", "max per day"), ("weekly_limit", "max per week")] {
        if let Some(n) = top(b, key) {
            lines.push(format!("{what} {n}"));
        }
    }
    let all = index(db);
    let this = all.iter().find(|b| b.id == id);
    let mut place = top(b, "season").map_or(String::new(), |s| format!("{s}; "));
    if let Some(d) = top(b, "release") {
        let _ = write!(place, "first run {d}; ");
    }
    place += this.map(|b| b.closed.as_str()).filter(|c| !c.is_empty()).unwrap_or("open");
    if let Some(u) = this.and_then(|b| b.under.as_ref()) {
        let _ = write!(place, "; on the page of banner {u}");
    }
    lines.push(place);
    let related: Vec<String> = all.iter().filter(|b| b.under.as_deref() == Some(id)).map(describe).collect();
    if !related.is_empty() {
        lines.push(format!("same page: {}", related.join(", ")));
    }
    if !part(part(b, "cost"), "item_id").is_empty() {
        let links = rule_text(db, "raid_summon_links.json");
        for l in elements(&links, "links").into_iter().filter(|l| top(l, "gacha_id").as_deref() == Some(id)) {
            lines.push(format!("currency from event {} {}", top(l, "event_id").unwrap_or_default(), top(l, "name").unwrap_or_default()));
        }
    }
    if full {
        let pool = if pool.is_empty() { steps.first().map_or("", |s| part(s, "pool")) } else { pool };
        let prizes = entries(db, part(b, "reward_pool"), &[]);
        lines.extend(entries(db, pool, &featured).iter().chain(&prizes).map(|e| [pct(e.rate), rarity(e.rarity), e.name.clone()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ")));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier_pools_split_the_rate_like_the_server() {
        let db = Db::new(String::new());
        let pool = r#"{"tiers": [{"rarity": 5, "rate": 0.03, "units": ["1", "2", "3", "4", "5"], "featured": ["1"], "featured_share": 0.75}, {"rarity": 4, "rate": 0.97}]}"#;
        assert_eq!(rates(&db, pool, &[]), "5* 3% (1 2.25%, 4 others 0.188%); 4* 97% (any base 4* unit 97%)");
        let unmarked = r#"{"tiers": [{"rarity": 5, "rate": 0.1, "units": ["1", "2"]}]}"#;
        assert_eq!(rates(&db, unmarked, &["2".into()]), "5* 10% (2 5%, 1 5%)");
    }

    #[test]
    fn several_best_tiers_and_guarantees() {
        let pool = r#"{"tiers": [{"rarity": 7, "rate": 0.01, "units": ["1"]}, {"rarity": 7, "rate": 0.02, "units": ["2", "3"]}]}"#;
        assert_eq!(rates(&Db::new(String::new()), pool, &["1".into()]), "NV 3% (1 1%, 2/3 1%)");
        let g = crate::data::tests::game("guarantee");
        let of = |guarantee: &str| {
            g.write("rules/summon/full/5.json", &format!(r#"{{"id": "5", "draws": 16, "pool": [{{"unit_id": "100000202", "rarity": 5, "rate": 1}}], "guarantee": {guarantee}}}"#));
            banner(&Db::new(g.to_string()), "5", false).swap_remove(0)
        };
        let rates = "16 for free; rates A: 5* 100% (Lasswell 100%)";
        assert_eq!(of(r#"{"rarity": 7, "count": 1}"#), format!("{rates}; 1 guaranteed NV"));
        assert_eq!(of(r#"{"unit_id": "100000202", "count": 1}"#), format!("{rates}; 1 guaranteed Lasswell"));
        assert_eq!(of(r#"{"rarity": 5, "pool": [{"unit_id": "100000202", "rarity": 5, "rate": 1}]}"#), format!("{rates}; 1 guaranteed with rates A"));
        assert_eq!(of(r#"{"count": 0}"#), rates);
        let slots = r#"{"rarity": 7, "count": 5}, "guarantee_slots": [{"count": 16, "pool": [{"unit_id": "100000202", "rarity": 5, "rate": 1}]}]"#;
        assert_eq!(of(slots), format!("{rates}; 5 guaranteed NV"));
    }

    #[test]
    fn banners_open_and_close_by_date() {
        assert_eq!([0, 11016, 19782, 19783].map(date), ["1970-01-01", "2000-02-29", "2024-02-29", "2024-03-01"]);
        let state = |from: &str, to: &str| closed(&format!(r#"{{"name": "x", "schedule": {{"window": {{"from": "{from} 08:00:00", "to": "{to} 07:59:59"}}}}}}"#));
        assert_eq!(state("2020-01-01", "2020-02-01"), "closed 2020-02-01");
        assert_eq!(state("2999-01-01", "2999-02-01"), "opens 2999-01-01");
        assert_eq!(state("2020-01-01", "2999-02-01"), "");
        assert_eq!(closed(r#"{"schedule": {"window": {"from": "2020-01-01 08:00:00", "to": null}}}"#), "", "no end");
        assert_eq!(closed(r#"{"schedule": null}"#), "", "always open");
    }

    #[test]
    fn a_banner_is_listed_in_its_season_or_on_the_page_of_another() {
        let g = crate::data::tests::game("listed");
        g.write("rules/summon/index.json", r#"{"banners": [{"id": "7", "name": "Fei Featured Summon", "tab": "limited"}, {"id": "8", "name": "Fei Step-Up", "unified_under": "7"}, {"id": "5", "name": "Lulu Summon", "schedule": {"window": {"from": "2020-01-01", "to": "2020-02-01"}}}, {"id": "6", "name": "Lulu Summon"}], "groups": [{"label": "Season 4", "ids": ["7"]}]}"#);
        let db = Db::new(g.to_string());
        let fei = Some(["7", "Fei Featured Summon", "Season 4", "limited"].map(String::from));
        assert_eq!(listed(&db, " 7"), fei);
        assert_eq!(listed(&db, "Fei Step"), fei);
        assert_eq!(listed(&db, "lulu").map(|b| b[0].clone()), Some("6".into()), "an open one before a closed one");
        assert_eq!(listed(&db, "Rain"), None);
    }

    #[test]
    fn events_without_a_release_and_pools_with_all_kinds() {
        let g = crate::data::tests::game("event");
        g.write("rules/event_archive.json", r#"{"events": [{"area": "1", "name": "A", "kind": "raid", "group": "Raids", "release": ""}, {"area": "2", "name": "B", "kind": "raid", "group": "Raids", "release": "2020-05-01"}]}"#);
        g.write("rules/summon/full/4.json", r#"{"id": "4", "boxes": [[{"reward": {"kind": 20, "id": 202000100, "count": 5}, "copies": 90}, {"reward": {"kind": 20, "id": 202000100, "count": 9}, "copies": 1}]], "reward_pool": [{"kind": 20, "id": 202000100, "count": 1, "rate": 0.25}, {"kind": 20, "id": 202000100, "count": 2, "rate": 0.25}, {"kind": 20, "id": 202000100, "count": 3, "rate": 0.25}, {"kind": 20, "id": 202000100, "count": 4, "rate": 0.25}]}"#);
        g.write("rules/summon/full/3.json", r#"{"id": "3", "pool": [{"unit_id": "100000207", "rarity": 7, "rate": 0.01}, {"unit_id": "100000202", "rarity": 5, "rate": 0.09}, {"kind": 20, "id": 202000100, "count": 2, "rate": 0.9}]}"#);
        let db = Db::new(g.to_string());
        assert_eq!(event(&db, "1"), ["raid; Raids; open"]);
        assert_eq!(event(&db, "2"), ["raid; Raids; first run 2020-05-01; open"]);
        assert_eq!(banner(&db, "3", true), ["1 for free; rates A: NV 1% (Lasswell 1%); 5* 9% (Lasswell 9%); items 90% (Life Orb x2 90%)", "open", "1% NV Lasswell", "9% 5* Lasswell", "90% Life Orb x2"]);
        assert_eq!(banner(&db, "4", true)[1..], ["prizes: items 100% (4 others 25%)", "box 1: Life Orb x9 (1)", "box 1: Life Orb x5 (90)", "open", "25% Life Orb", "25% Life Orb x2", "25% Life Orb x3", "25% Life Orb x4"]);
        assert_eq!(banner(&db, "4", false)[2], "box 1: Life Orb x9 (1), Life Orb x5 (90)");
    }
}
