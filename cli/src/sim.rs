//! `sim`: what a turn takes from an enemy, before it is played. The agent does the sum (`sim` there) from the ATK or MAG of
//! each unit, its skill, the DEF and SPR of the enemy, and the chain of the solver. What fights have shown corrects it.

use super::play::plain;
use super::*;

/// An enemy as the tables have it.
#[derive(Debug, PartialEq)]
pub struct Monster { pub name: String, pub hp: u64, def: f32, spr: f32, /** "fire:-20,non-elemental:80,phys:25" */ res: String, /** Its resistance to poison in percent, when the tables tell. */ poison: Option<i32> }

/// The version with this HP of the reply of `i monster`, else the last one, which is the hardest. The tables may only have
/// one of a name that is like it.
fn monster(reply: &str, hp: Option<u64>) -> Option<Monster> {
    let name = reply.lines().find_map(|l| l.split_once(" monster ").filter(|l| l.0.bytes().all(|c| c.is_ascii_digit())))?.1;
    let one = |line: &str| {
        let line = line.strip_prefix('L')?;
        let of = |stat: &str| line.split(' ').find_map(|w| w.strip_prefix(stat)?.parse::<f32>().ok());
        // "res fire-20% non-elemental+80% res poison+100% phys res 25%"
        let percent = |w: &str| w.strip_suffix('%').and_then(|w| w.split_at_checked(w.rfind(['+', '-']).filter(|at| *at > 0)?)).and_then(|(n, v)| Some((n.to_string(), v.parse::<i32>().ok()?)));
        let words: Vec<&str> = line.split(' ').collect();
        let kind = |w: &[&str]| (["phys", "mag"].contains(&w[0]) && w[1] == "res").then(|| Some((w[0].to_string(), w[2].strip_suffix('%')?.parse().ok()?))).flatten();
        let resists: Vec<(String, i32)> = words.iter().filter_map(|w| percent(w)).chain(words.windows(3).filter_map(kind)).collect();
        let res = resists.iter().map(|(n, v)| format!("{n}:{v}")).collect::<Vec<_>>().join(",");
        let hp = line.split(' ').find_map(|w| w.strip_prefix("hp")?.parse().ok())?;
        Some(Monster { name: name.into(), hp, def: of("def")?, spr: of("spr")?, res, poison: Some(resists.iter().find(|r| r.0 == "poison").map_or(0, |r| r.1)) })
    };
    let mut all: Vec<Monster> = reply.lines().filter_map(one).collect();
    let at = all.iter().position(|m| Some(m.hp) == hp).or(all.len().checked_sub(1))?;
    Some(all.swap_remove(at))
}

/// What the page of a unit tells of it: its name and HP, as a battle shows them, and its MP, level, ATK and MAG.
fn unit(screen: &str) -> Option<(String, [u32; 4])> {
    let items = parse_screen(screen);
    let name = items.iter().find_map(|i| i.3.strip_prefix("No. ")?.split_once(' '))?.1;
    let row = items.iter().find(|i| i.3.starts_with("lv ") && i.3.contains(" atk "))?.3.as_str();
    let of = |stat: &str| row.split_once(stat)?.1.split(' ').next()?.parse::<u32>().ok();
    Some((format!("{name} {}", of(" hp ")?), [of(" mp ")?, row.split(' ').nth(1)?.parse().ok()?, of(" atk ")?, of(" mag ")?]))
}

/// Keep it for `sim` and `turn`: a battle does not show ATK.
pub fn note_unit(screen: &str) {
    if let Some((name, [mp, level, atk, mag])) = unit(screen) {
        let kept = std::fs::read_to_string(cached("units")).unwrap_or_default();
        let key = format!("{name} {mp}:");
        let rest: String = kept.lines().filter(|l| !l.starts_with(&key)).map(|l| format!("{l}\n")).collect();
        let _ = std::fs::write(cached("units"), format!("{key} {level} {atk} {mag}\n{rest}"));
    }
}

/// Level, ATK and MAG of the unit that a battle shows with this name and HP, and with so much MP; and whether that is sure. The
/// newest page counts, as an older one is from before a change of the gear. But of `twins`, two such units in one party, it is
/// the weaker one of the two newest.
pub fn strength(name: &str, mp: u32, twins: bool) -> Option<([u32; 3], bool)> {
    let kept = std::fs::read_to_string(cached("units")).unwrap_or_default();
    let one = |l: &str| {
        let (key, stats) = l.split_once(": ")?;
        let (unit, most) = key.rsplit_once(' ')?;
        let stats: Vec<u32> = stats.split(' ').filter_map(|n| n.parse().ok()).collect();
        (unit.eq_ignore_ascii_case(name) && most.parse::<u32>().ok()? >= mp).then_some(<[u32; 3]>::try_from(stats).ok()?)
    };
    let all: Vec<[u32; 3]> = kept.lines().filter_map(one).take(if twins { 2 } else { 1 }).collect();
    Some((*all.iter().min_by_key(|s| s[1].max(s[2]))?, all.len() == 1))
}

/// An enemy of which only the numbers were given.
const NAMELESS: &str = "enemy";

/// Behind the name of an enemy: with a killer that `sim` was told of, which `turn` cannot know.
const KILLER: &str = " with killer";

/// By how much fights took more than the sum tells, and how many of them say so: the mean of the last five with this enemy, as a
/// killer or a break that lasts belongs to it. Else the middle one of the last nine with others. Before the first one it is what a
/// player measured on 2026-12-30.
pub fn calibration(enemy: &str) -> (f32, usize) {
    let (kept, enemy) = (std::fs::read_to_string(cached("calibration")).unwrap_or_default(), plain(enemy));
    let all: Vec<(&str, f32)> = kept.lines().rev().filter_map(|l| l.rsplit_once(' ')).filter_map(|(who, n)| Some((who, n.parse().ok()?))).collect();
    // Those without a name are not one enemy.
    let own: Vec<f32> = all.iter().filter(|c| c.0 == enemy && enemy.strip_suffix(KILLER).unwrap_or(&enemy) != NAMELESS).map(|c| c.1).take(5).collect();
    if !own.is_empty() {
        return (own.iter().sum::<f32>() / own.len() as f32, own.len());
    }
    // What was noted without a word about a killer has it in it.
    let mut any: Vec<f32> = all.iter().filter(|c| enemy.strip_suffix(KILLER) != Some(c.0)).map(|c| c.1).take(9).collect();
    any.sort_by(f32::total_cmp);
    any.get(any.len() / 2).map_or((1.2, 0), |middle| (*middle, any.len()))
}

/// Note what a turn took from this enemy, and what was expected of it with this calibration.
pub fn calibrate(enemy: &str, took: f32, expected: f32, times: f32) {
    let old = std::fs::read_to_string(cached("calibration")).unwrap_or_default();
    let new = (times * took / expected).clamp(0.2, 5.0);
    let _ = std::fs::write(cached("calibration"), format!("{old}{} {new:.3}\n", plain(enemy)));
    let _ = std::fs::remove_file(cached("expected")); // each fight counts once
}

pub fn thousands(n: f32) -> String {
    let digits = format!("{:.0}", n.max(0.0));
    digits.char_indices().map(|(i, c)| if i > 0 && (digits.len() - i).is_multiple_of(3) { format!(",{c}") } else { c.into() }).collect()
}

/// One action: "finish Kefka 168 L80 lb killer=50", "Zidane 200 atk x2".
#[derive(Debug, PartialEq)]
struct Action { finish: bool, unit: String, /** ATK and MAG */ stats: [u32; 2], level: u32, skill: String, more: String }

fn action(text: &str) -> Result<Action, String> {
    let wrong = || format!("sim: UNIT ATK [L60] SKILL expected, for example 'Edgar 212 L60 lb', not '{text}'");
    let (finish, text) = text.strip_prefix("finish ").map_or((false, text), |t| (true, t));
    let (mut more, mut words): (Vec<&str>, Vec<&str>) = text.split_whitespace().partition(|w| w.contains('='));
    if let Some(w) = more.iter().find(|w| !w.strip_prefix("killer=").is_some_and(|n| n.parse::<f32>().is_ok())) {
        return Err(format!("sim: '{w}': an action takes killer=50"));
    }
    if words.last() == Some(&"x2") {
        words.pop();
        more.push("times=2");
    }
    // "212", or "212/71" for a hybrid skill.
    let stats = |w: &str| {
        let (atk, mag) = w.split_once('/').unwrap_or((w, w));
        Some([atk.parse::<u32>().ok()?, mag.parse::<u32>().ok()?])
    };
    let at = words.iter().position(|w| stats(w).is_some()).filter(|at| *at > 0).ok_or_else(wrong)?;
    let level = words.get(at + 1).and_then(|w| w.strip_prefix(['L', 'l'])?.parse().ok());
    let skill = words[at + 1 + usize::from(level.is_some())..].join(" ");
    if skill.is_empty() {
        return Err(wrong());
    }
    Ok(Action { finish, unit: words[..at].join(" "), stats: stats(words[at]).unwrap_or_default(), level: level.unwrap_or(60), skill, more: more.join(" ") })
}

impl Action {
    /// As the agent is asked for it: the skill decides which of ATK and MAG counts.
    fn request(&self) -> String {
        let what = match &*self.skill.to_lowercase() {
            "lb" => format!("burst {}", self.unit),
            "atk" | "attack" => format!("unit {}", self.unit),
            _ => self.skill.clone(),
        };
        // '/' separates the actions: "Alice/Half-Nightmare".
        part(self.finish, [self.level, self.stats[0], self.stats[1]], &format!("{} {}", self.more, what.replace('/', " ")))
    }
}

/// A part of the request for the agent; `stats`: level, ATK, MAG.
pub fn part(finish: bool, [level, atk, mag]: [u32; 3], what: &str) -> String {
    format!("{}level={level} atk={atk} mag={mag} {}", if finish { "finish " } else { "" }, what.trim())
}

/// "-20" lowers a stat by so many percent, "30" is the stat.
fn changed(stat: f32, by: Option<&str>) -> f32 {
    match by.and_then(|b| Some((b, b.parse::<f32>().ok()?))) {
        Some((b, n)) if b.starts_with(['-', '+']) => stat * (1.0 + n / 100.0),
        Some((_, n)) => n,
        None => stat,
    }
}

impl Session {
    /// The tables about an enemy, asked once: with its HP they are those of the right version.
    pub fn monster(&self, name: &str, hp: Option<u64>) -> Option<Monster> {
        let kept = std::fs::read_to_string(cached("monsters")).unwrap_or_default();
        let head = format!("#{}", name.to_lowercase());
        let known: String = kept.lines().skip_while(|l| *l != head).skip(1).take_while(|l| !l.starts_with('#')).map(|l| format!("{l}\n")).collect();
        // That they do not have it counts for an hour: a lookup in the other game can fail, too.
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_secs());
        let missed = known.trim().strip_prefix('!').and_then(|at| at.parse::<u64>().ok());
        if !known.is_empty() && missed.is_none_or(|at| now < at + 3600) {
            return monster(&known, hp);
        }
        let reply = look_up(&*self.dev, "i", &format!("monster {} /hp", name.replace(';', " "))); // all versions
        let found = monster(&reply, hp);
        if !reply.is_empty() && !reply.starts_with("!the lookup failed") {
            let stats: String = reply.lines().filter(|l| l.starts_with('L') || l.contains(" monster ")).map(|l| format!("{l}\n")).collect();
            let rest = kept.replacen(&format!("{head}\n{known}"), "", 1);
            let _ = std::fs::write(cached("monsters"), format!("{rest}{head}\n{}", if found.is_some() { stats } else { format!("!{now}\n") }));
        }
        found
    }

    /// What these actions take from this enemy: the lines of the agent, each with what comes of it, and the sum.
    pub fn summed(&self, m: &Monster, times: f32, actions: &[String]) -> Result<(Vec<String>, f32), String> {
        let request = format!("sim def={} spr={} res={} cal={} / {}", m.def, m.spr, m.res, times, actions.join(" / "));
        let reply = self.dev.lookup(&request);
        let lines: Vec<String> = reply.lines().map(String::from).collect();
        let sum = lines.iter().map(|l| l.rsplit_once(' ')?.1.parse::<f32>().ok()).sum::<Option<f32>>();
        sum.filter(|_| lines.len() == actions.len()).map(|sum| (lines, sum)).ok_or_else(|| format!("sim: {}", reply.trim()))
    }

    /// `sim ENEMY [hp=N] [def=-20] [spr=-20] / ACTION / ..`
    pub fn sim(&self, q: &str) -> Result<Vec<String>, String> {
        if let Some(real) = q.strip_prefix("real ") {
            let took: f32 = real.replace(',', "").trim().parse().map_err(|_| "sim: sim real DAMAGE expected".to_string())?;
            let told = std::fs::read_to_string(cached("expected")).unwrap_or_default();
            let mut told = told.splitn(3, ' ');
            let mut number = || told.next()?.parse::<f32>().ok();
            let (expected, times) = number().zip(number()).filter(|e| e.0 > 0.0).ok_or("sim: no sim before this one")?;
            let enemy = told.next().unwrap_or("");
            calibrate(enemy, took, expected, times);
            return Ok(vec![format!("noted for {enemy}: {} instead of {}, calibration x{:.2}", thousands(took), thousands(expected), calibration(enemy).0)]);
        }
        let _ = std::fs::remove_file(cached("expected"));
        let mut parts = q.split(" / ").map(str::trim);
        let (given, name): (Vec<&str>, Vec<&str>) = parts.next().unwrap_or("").split_whitespace().partition(|w| w.contains('='));
        if let Some(w) = given.iter().find(|w| !w.split_once('=').is_some_and(|(k, v)| k == "hp" && v.parse::<u64>().is_ok() || ["def", "spr"].contains(&k) && v.parse::<f32>().is_ok())) {
            return Err(format!("sim: '{w}': an enemy takes hp=N, def=N and spr=N, or def=-20 for a break"));
        }
        let of = |key: &str| given.iter().find_map(|g| g.strip_prefix(key)?.strip_prefix('='));
        let hp = of("hp").and_then(|h| h.parse::<u64>().ok());
        let known = if name.is_empty() { None } else { self.monster(&name.join(" "), hp) };
        let absolute = |key: &str| of(key).is_some_and(|v| !v.starts_with(['-', '+']));
        let base = known.or_else(|| (hp.is_some() && absolute("def") && absolute("spr")).then(|| Monster { name: if name.is_empty() { NAMELESS.into() } else { name.join(" ") }, hp: 0, def: 0.0, spr: 0.0, res: String::new(), poison: None }));
        let m = base.ok_or_else(|| format!("sim: the tables do not have '{}': give hp=N def=N spr=N", name.join(" ")))?;
        let m = Monster { hp: hp.unwrap_or(m.hp), def: changed(m.def, of("def")), spr: changed(m.spr, of("spr")), ..m };
        let actions: Vec<Action> = parts.map(action).collect::<Result<_, _>>()?;
        let mut out = vec![format!("{} {} HP, DEF {:.0}, SPR {:.0}{}", m.name, thousands(m.hp as f32), m.def, m.spr, if m.res.is_empty() { String::new() } else { format!(", res {}", m.res.replace(':', " ")) })];
        if !actions.is_empty() {
            let noted = m.name.clone() + if actions.iter().any(|a| a.more.contains("killer")) { KILLER } else { "" };
            let times = calibration(&noted);
            let (lines, sum) = self.summed(&m, times.0, &actions.iter().map(Action::request).collect::<Vec<_>>())?;
            for (line, a) in lines.iter().zip(&actions) {
                let (what, takes) = line.rsplit_once(' ').unwrap_or((line, "0"));
                out.push(format!("{} {}: {what} {}", a.unit, if a.stats[0] == a.stats[1] { a.stats[0].to_string() } else { format!("{}/{}", a.stats[0], a.stats[1]) }, thousands(takes.parse().unwrap_or(0.0))));
            }
            let left = m.hp as f32 - sum;
            // Damage varies, and hits can miss their frame.
            let end = if sum * 0.9 >= m.hp as f32 { "it falls".into() } else if left <= 0.0 { "it may fall, not surely".into() } else { format!("{} left, {:.0}%", thousands(left), left * 100.0 / m.hp as f32) };
            out.push(format!("expected {} of {}: {end} (x{:.2} from {})", thousands(sum), thousands(m.hp as f32), times.0, if times.1 > 0 { format!("{} fights", times.1) } else { "notes".into() }));
            if lines.iter().any(|l| l.split(' ').nth(1) == Some("?")) {
                out.push("? = not in the sum: no such name, or the tables do not tell what it deals".into());
            } else {
                let _ = std::fs::write(cached("expected"), format!("{sum} {} {noted}", times.0));
            }
        }
        out.extend(self.poison(&m).filter(|_| self.dev.other().is_some()));
        Ok(out)
    }

    /// Whether poison is worth it in FFBE ReVision, which lets it take a tenth of the HP each turn, also of a boss.
    pub fn poison(&self, m: &Monster) -> Option<String> {
        let poison = m.poison?;
        if poison >= 100 {
            return Some("poison: does not work on it".into());
        }
        let resists = if poison > 0 { format!(", but it resists {poison}%") } else { String::new() };
        let who = play::poisoners();
        Some(format!("poison: takes {} a turn, a tenth of its HP{resists}. By {}", thousands(m.hp as f32 / 10.0), if who.is_empty() { "nobody whose skills are known".into() } else { who.join(", ") }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake;

    const LOPROS: &str = "301 monster Lopros\navian\nL60 hp66000 mp400 atk300 def25 mag245 spr30 res fire-20% non-elemental+80% res poison+30% sleep+100% mag res -10%\nL70 hp90000 mp400 atk300 def40 mag245 spr25\n";

    /// A game that has Lopros, whose agent gives these numbers for the actions.
    fn game(damage: &'static [f32]) -> (Session, fake::Asked) {
        fake::game("", move |cmd| match cmd {
            c if c.starts_with("lookup: i monster lopros") || c.starts_with("lookup: i monster Lopros") => LOPROS.into(),
            c if c.starts_with("lookup: sim ") => damage.iter().enumerate().map(|(n, d)| format!("{}@{n} 7 lb Burst {d}\n", n + 1)).collect(),
            _ => "!no match\n".into(),
        })
    }

    fn forget() {
        for file in ["monsters", "calibration", "expected", "units"] {
            let _ = std::fs::remove_file(cached(file));
        }
    }

    #[test]
    fn a_turn_is_told_before_it_is_played() {
        let (s, asked) = game(&[30_000.0, 26_000.0]);
        forget();
        let told = s.sim("Lopros hp=66000 def=-20 / Santa Roselia 212 lb killer=50 / finish Kefka 168 L80 Fira").unwrap();
        assert_eq!(told, [
            "Lopros 66,000 HP, DEF 20, SPR 30, res fire -20,non-elemental 80,poison 30,sleep 100,mag -10",
            "Santa Roselia 212: 1@0 7 lb Burst 30,000",
            "Kefka 168: 2@1 7 lb Burst 26,000",
            "expected 56,000 of 66,000: 10,000 left, 15% (x1.20 from notes)",
        ]);
        assert_eq!(asked.borrow()[1], "lookup: sim def=20 spr=30 res=fire:-20,non-elemental:80,poison:30,sleep:100,mag:-10 cal=1.2 / level=60 atk=212 mag=212 killer=50 burst Santa Roselia / finish level=80 atk=168 mag=168 Fira");
        // What it took corrects the next one; the tables are not asked again.
        assert_eq!(s.sim("real 70,000").unwrap(), ["noted for Lopros with killer: 70,000 instead of 56,000, calibration x1.50"]);
        assert!(s.sim("real 70,000").is_err(), "once for each");
        s.sim("Lopros / Edgar 1 lb / Edgar 2 lb").unwrap();
        s.sim("Lopros").unwrap();
        assert!(s.sim("real 70,000").is_err(), "the last sim had no turn");
        assert!(s.sim("lopros / Edgar 212 atk").is_err(), "the agent answers for two");
        assert!(asked.borrow().last().unwrap().contains("def=40 spr=25 res= cal=1.5 / level=60 atk=212 mag=212 unit Edgar"), "the hardest one, without its HP: {asked:?}");
        assert_eq!(asked.borrow().iter().filter(|a| a.contains("i monster")).count(), 1);
        assert_eq!(s.sim("hp=900 def=30 spr=30 / Edgar 212 atk / Edgar 9 atk").unwrap()[3], "expected 56,000 of 900: it falls (x1.50 from 1 fights)");
    }

    #[test]
    fn fights_with_an_enemy_correct_its_sums_most() {
        forget();
        assert_eq!(calibration("Lopros"), (1.2, 0));
        [9.0, 1.0, 1.0, 1.0, 1.0, 1.0].iter().for_each(|took| calibrate("Lopros", 1000.0 * took, 1000.0, 1.0));
        assert_eq!(calibration("lopros"), (1.0, 5), "the last five");
        [2.0, 4.0, 4.0].iter().for_each(|took| calibrate("Golem", 1000.0 * took, 1000.0, 1.0));
        assert_eq!(calibration("Io"), (1.0, 9), "the middle one, not a killer against one of them");
        calibrate("Ochu", 1800.0, 1000.0, 1.0);
        assert_eq!((calibration("Ochu"), calibration("Ochu with killer")), ((1.8, 1), (1.0, 9)), "its killer is in it, and would count twice");
        calibrate("Ochu with killer", 1100.0, 1000.0, 1.0);
        assert_eq!((calibration("Ochu").0, calibration("ochu with killer").0), (1.8, 1.1));
        calibrate(NAMELESS, 5000.0, 1000.0, 1.0);
        assert_eq!(calibration(NAMELESS), (1.8, 9), "another one each time");
        calibrate("King\u{2019}s Eye", 2000.0, 1000.0, 1.0);
        assert_eq!(calibration("king's eye"), (2.0, 1));
        calibrate("Io", 9000.0, 10.0, 1.2);
        assert_eq!(calibration("Io"), (5.0, 1), "within reason");
    }

    #[test]
    fn an_enemy_that_the_tables_lack_is_asked_for_once() {
        forget();
        let (s, asked) = game(&[]);
        assert_eq!([s.monster("Nobody", None), s.monster("nobody", Some(9))], [None, None]);
        assert_eq!(asked.borrow().len(), 1);
        std::fs::write(cached("monsters"), "#nobody\n!5\n#io\n9 monster Io\nL1 hp9 def1 spr1\n").unwrap();
        assert_eq!((s.monster("Nobody", None), asked.borrow().len()), (None, 2), "again after an hour");
        assert_eq!(s.monster("Io", None).unwrap().hp, 9, "the others stay");
        forget();
        let (s, asked) = fake::game("", |_| "!the lookup failed: busy\n".into());
        assert_eq!([s.monster("Io", None), s.monster("Io", None)], [None, None]);
        assert_eq!(asked.borrow().len(), 2, "that may be better the next time");
        let (s, _) = fake::game("", |_| "from Exvius Offline, FFBE ReVision may differ:\n7 monster Iron Giant\nL9 hp20000001 mp1 atk1 def3 mag1 spr4\nL9 hp20000003 mp1 atk1 def5 mag1 spr4\n+2 stronger versions\n".into());
        let m = s.monster("Iron", Some(20_000_001)).unwrap();
        assert_eq!((m.name.as_str(), m.hp, m.def), ("Iron Giant", 20_000_001, 3.0), "its own name, and its HP to the last digit");
    }

    #[test]
    fn what_the_tables_do_not_tell_is_not_in_the_sum() {
        forget();
        let (s, _) = fake::game("", |cmd| if cmd.contains("sim") { "1@0 ? Jump 0\n2@0 7 lb Burst 500\n".into() } else { LOPROS.into() });
        let told = s.sim("Lopros / Kain 9 Jump / Zidane 9/20 atk x2").unwrap();
        assert_eq!(told[4], "? = not in the sum: no such name, or the tables do not tell what it deals");
        assert!(told[2].starts_with("Zidane 9/20: 2@0"), "{told:?}");
        assert!(s.sim("real 900").is_err(), "it tells nothing");
        assert_eq!(action("Alice/Half-Nightmare 9 lb").unwrap().request(), "level=60 atk=9 mag=9 burst Alice Half-Nightmare");
        assert_eq!(action("Zidane 9 atk x2").unwrap().request(), "level=60 atk=9 mag=9 times=2 unit Zidane");
    }

    #[test]
    fn what_is_wrong_is_said() {
        let (s, _) = game(&[]);
        forget();
        for (q, error) in [("Nobody / Edgar 9 lb", "do not have 'Nobody'"), ("Lopros / Edgar lb", "'Edgar 212 L60 lb'"), ("Lopros / Edgar 9", "not 'Edgar 9'"), ("Lopros dev=9 / Edgar 9 lb", "'dev=9'"), ("Lopros / Edgar 9 lb elem=x", "'elem=x'"), ("real 9", "no sim before")] {
            assert!(s.sim(q).unwrap_err().contains(error), "{q}: {:?}", s.sim(q));
        }
    }

    #[test]
    fn poison_is_told_for_the_game_where_it_takes_a_tenth() {
        std::fs::write(cached("skill-lists"), "#Edgar 1996\nbio blaster deal dark damage and chance of poisoning all enemies mp 12\npoison poison one enemy mp 4 black 2\n#Rosa 9\npoisona cure poison for one ally mp 3 white 1\n").unwrap();
        let (s, _) = game(&[]);
        let m = |poison| Monster { name: String::new(), hp: 2_000_000, def: 1.0, spr: 1.0, res: String::new(), poison: Some(poison) };
        for (poison, told) in [(0, "poison: takes 200,000 a turn, a tenth of its HP. By Edgar (bio blaster, poison)"), (30, "poison: takes 200,000 a turn, a tenth of its HP, but it resists 30%. By Edgar (bio blaster, poison)"), (100, "poison: does not work on it")] {
            assert_eq!(s.poison(&m(poison)).as_deref(), Some(told));
        }
    }

    #[test]
    fn the_page_of_a_unit_tells_its_strength() {
        forget();
        let page = |hp: u32, mp: u32, atk: u32| format!("UnitDetailScene 900 1600\n0 90 90 No. 178 Edgar\n1 90 200 max rarity\n2 90 300 lv 60 /60 hp {hp} 22 mp {mp} 15 atk {atk} 66 def 92 30 mag 71 13 spr 77 13\n");
        [page(1996, 110, 126), page(1996, 90, 190), page(1996, 90, 200), page(2016, 117, 212)].iter().for_each(|p| game(&[]).0.keep(p));
        game(&[]).0.keep(&page(1996, 300, 999).replace("UnitDetail", "UnitDetailViewer")); // of a unit that is not owned
        assert_eq!(strength("Edgar 2016", 9, true), Some(([60, 212, 71], true)));
        assert_eq!(strength("Edgar 1996", 100, true), Some(([60, 126, 71], true)), "only one of them has so much MP");
        assert_eq!(strength("Edgar 1996", 90, true), Some(([60, 126, 71], false)), "the weaker one of two");
        assert_eq!(strength("Edgar 1996", 90, false), Some(([60, 200, 71], true)), "the page that was open last");
        assert_eq!([strength("Edgar 999", 9, true), strength("Edgar 2016", 118, true)], [None, None]);
        assert_eq!(std::fs::read_to_string(cached("units")).unwrap().lines().count(), 3, "the newer page of one unit counts");
    }
}
