//! Units of FFBE ReVision: `awaken`, `level`, and for `mon` the stock that lies unused. Its save is not on this PC: the level
//! of each unit and esper is kept from the last page that showed it.

use super::*;

/// A unit or an esper as its page showed it.
#[derive(Clone, Debug, PartialEq)]
struct Known { esper: bool, name: String, level: u32, most: u32 }

const KNOWN: &str = "grown";

/// "Lvl 60 /60" or "lv 60 /60 hp 1703 ..".
pub fn level(label: &str) -> Option<(u32, u32)> {
    let (level, most) = label.strip_prefix("Lvl ").or(label.strip_prefix("lv "))?.split_once('/')?;
    Some((level.trim().parse().ok()?, most.split(' ').next()?.parse().ok()?))
}

fn shown(screen: &str) -> Option<Known> {
    // How the label ends beside which the name stands, and on which side; or the name itself, "No. 178 Miyuki".
    let (esper, beside, side) = match screen.split(' ').next()? {
        "UnitEnhanceMainScene" => (false, "favo", -1),
        "UnitDetailScene" => (false, "unitdetail", -1),
        "BeastDetailScene" => (true, " CP", -1),
        "BeastMixScene" => (true, " CP", 1),
        _ => return None,
    };
    let items = parse_screen(screen);
    let name = items.get(items.iter().position(|i| i.3.ends_with(beside))?.checked_add_signed(side)?)?.3.as_str();
    let name = name.strip_prefix("No. ").and_then(|n| n.split_once(' ')).map_or(name, |n| n.1).to_string();
    let (level, most) = items.iter().find_map(|i| level(&i.3))?;
    Some(Known { esper, name, level, most })
}

fn known() -> Vec<Known> {
    let one = |l: &str| {
        let [kind, level, most, name] = l.splitn(4, ' ').collect::<Vec<_>>()[..] else { return None };
        Some(Known { esper: kind == "esper", name: name.into(), level: level.parse().ok()?, most: most.parse().ok()? })
    };
    std::fs::read_to_string(cached(KNOWN)).unwrap_or_default().lines().filter_map(one).collect()
}

/// Keep what a page shows, the newest first. Of two units with one name the last one that was looked at counts.
pub fn note(screen: &str) {
    let Some(new) = shown(screen) else { return };
    let mut all = known();
    if all.first() == Some(&new) {
        return;
    }
    all.retain(|k| (k.esper, &k.name) != (new.esper, &new.name));
    all.insert(0, new);
    let line = |k: &Known| format!("{} {} {} {}\n", if k.esper { "esper" } else { "unit" }, k.level, k.most, k.name);
    let _ = std::fs::write(cached(KNOWN), all.iter().map(line).collect::<String>());
}

/// What the agent says that the next awakening takes: gil, and of each material how many are there and how many it takes.
#[derive(Debug, PartialEq)]
struct Awakening { gil: u64, goods: Vec<(u32, u32, String)> }

impl Awakening {
    /// None: the unit has no further one.
    fn read(reply: &str) -> Option<Awakening> {
        let gil = reply.lines().find_map(|l| l.strip_prefix("gil ")?.parse().ok())?;
        let goods = |l: &str| {
            let (count, name) = l.split_once(' ')?;
            let (has, takes) = count.split_once('/')?;
            Some((has.parse().ok()?, takes.parse().ok()?, name.to_string()))
        };
        Some(Awakening { gil, goods: reply.lines().filter_map(goods).collect() })
    }
    fn can(&self, gil: u64) -> bool {
        gil >= self.gil && self.goods.iter().all(|(has, takes, _)| has >= takes)
    }
}

/// A unit on its page to enhance.
#[derive(Clone, Debug, PartialEq)]
struct Unit { name: String, stars: String, level: u32, most: u32 }

fn unit(screen: &str) -> Option<Unit> {
    let Known { name, level, most, .. } = shown(screen).filter(|_| screen.starts_with("UnitEnhanceMain"))?;
    Some(Unit { name, stars: parse_screen(screen).into_iter().find(|i| i.3.ends_with('★'))?.3, level, most })
}

/// What a label of the screen says behind this, also one that is off.
fn behind(screen: &str, label: &str) -> Option<String> {
    parse_screen(screen).into_iter().find_map(|i| Some(i.3.trim_start_matches('~').strip_prefix(label)?.trim().to_string()))
}

/// The name and the level that "Edgar lv party 40" asks for.
pub fn wanted(words: &[&str]) -> Result<(String, Option<u32>), String> {
    let words: Vec<&str> = words.iter().flat_map(|w| w.split_whitespace()).collect(); // it may be quoted
    let is = |w: &&str, what: &str| w.eq_ignore_ascii_case(what);
    let end = words.iter().position(|w| is(w, "lv") || is(w, "party")).unwrap_or(words.len());
    let level: Vec<&&str> = words[end..].iter().filter(|w| !is(w, "lv") && !is(w, "party")).collect();
    match (&words[..end], &level[..]) {
        ([], _) => Err("a unit expected".into()),
        (name, []) if end == words.len() => Ok((name.join(" "), None)),
        (name, [level]) if level.parse::<u32>().is_ok() => Ok((name.join(" "), level.parse().ok())),
        _ => Err(format!("'{}': which level has it? As Edgar lv 40", words.join(" "))),
    }
}

/// The level of a unit of this name in a row of the list: "Edgar lv party 40", "Cyan party lv 1". One at the edge lacks it.
pub fn row(label: &str, name: &str) -> Option<Option<u32>> {
    let label = label.trim_start_matches('~');
    let (own, rest) = (label.get(..name.len())?, label.get(name.len()..)?);
    let words: Vec<&str> = rest.split_whitespace().collect();
    let level = words.last().and_then(|w| w.parse().ok());
    let known = |w: &&str| ["lv", "party"].contains(w) || w.parse::<u32>().is_ok();
    (own.eq_ignore_ascii_case(name) && (rest.is_empty() || rest.starts_with(' ')) && words.iter().all(known)).then_some(level)
}

/// Add the next part of a list to what is known of it: the rows that both have come once.
fn append(all: &mut Vec<String>, next: &[String]) {
    let both = (0..=next.len()).rev().find(|n| all.ends_with(&next[..*n])).unwrap_or(0);
    all.extend_from_slice(&next[both..]);
}

const LIST: &str = "UnitEnhanceList";
const PLUS: &str = "Level Up EXP:";

impl Session {
    /// The page to enhance a unit, named as in the list there: "Edgar", or "Edgar lv 40" for one of several.
    fn open_unit(&mut self, words: &[&str]) -> Result<Unit, String> {
        let (name, level) = wanted(words)?;
        self.refresh();
        let right = |u: &Unit| u.name.eq_ignore_ascii_case(&name) && level.is_none_or(|l| l == u.level);
        if let Some(open) = unit(&self.screen).filter(right) {
            return Ok(open);
        }
        // The materials of another unit lie over the choice, and that over the list.
        for _ in 0..3 {
            if self.screen.starts_with("UnitEnhanceMain") {
                self.press("back");
            }
        }
        if !self.screen.starts_with(LIST) {
            self.travel("unit");
            self.press("Enhance/Awaken");
        }
        self.until(|s| s.starts_with(LIST).then_some(())).ok_or("the list of units to enhance does not open")?;
        // At the edge of the list only the name of a row shows, and a tap on that does nothing.
        let fits = |label: &str| row(label, &name).flatten().is_some_and(|l| level.is_none_or(|level| l == level));
        // The memory of the game tells at once that it is the only one: "Edgar lv 40: trust 12.3%".
        let (owned, none) = (self.dev.agent(&format!("bag trust {name}")), format!("no unit '{}' in the list", words.join(" ")));
        if owned.lines().filter_map(|l| l.split_once(": trust ")).filter(|l| fits(l.0)).count() != 1 {
            let all: Vec<String> = self.all_units().into_iter().filter(|l| fits(l)).collect();
            match all.len() {
                0 => return Err(none),
                1 => {}
                _ => return Err(format!("several units fit, open the page of the right one and say it again: {}", all.join(", "))),
            }
        }
        let at = self.find_row(|items| items.iter().find(|i| fits(&i.3)).map(|i| (i.1, i.2)));
        let at = at.ok_or(none)?;
        self.tap(at);
        let opened = self.until(unit).ok_or(format!("the page of {name} does not open"))?;
        if right(&opened) { Ok(opened) } else { Err(format!("the page of {} lv {} opened, not that of {}", opened.name, opened.level, words.join(" "))) }
    }

    /// Scroll the open list by a page; whether it moved.
    fn page(&mut self, how: &str) -> bool {
        let before = self.screen.clone();
        self.scroll(how);
        self.screen != before
    }

    /// A row of the open list, on the screen or anywhere else. A long list draws only the rows near the screen.
    pub fn find_row(&mut self, find: impl Fn(&Items) -> Option<(f32, f32)>) -> Option<(f32, f32)> {
        for how in ["page 1", "page -1"] {
            for _ in 0..100 {
                if let Some(at) = find(&parse_screen(&self.screen)).or_else(|| self.pan_to(&find)) {
                    return Some(at);
                }
                if !self.lists() || !self.page(how) {
                    break;
                }
            }
        }
        None
    }

    /// The units in all rows of the open list.
    pub fn all_units(&mut self) -> Vec<String> {
        self.whole_list(|l| l.contains(" lv ") && l.ends_with(|c: char| c.is_ascii_digit()))
    }

    /// The labels like this in all rows of the open list, from its top.
    pub fn whole_list(&mut self, like: impl Fn(&str) -> bool) -> Vec<String> {
        let here = |s: &Session| s.all_rows().into_iter().map(|i| i.3).filter(|l| like(l)).collect::<Vec<_>>();
        if !self.lists() {
            return here(self);
        }
        let _ = (0..100).all(|_| self.page("page -1"));
        let mut all = here(self);
        for _ in 0..100 {
            if !self.page("page 1") {
                break;
            }
            append(&mut all, &here(self));
        }
        all
    }

    /// What the agent knows of the growth of the unit, to a level.
    fn growth(&self, u: &Unit, to: &str) -> Result<String, String> {
        let reply = self.dev.agent(&format!("grow {} {}{to} / {}", u.level, u.most, u.name));
        if reply.starts_with('!') { Err(reply.trim_start_matches('!').trim().into()) } else { Ok(reply) }
    }

    /// `awaken NAME [go]`
    pub fn awaken(&mut self, words: &[&str]) -> Result<(), String> {
        let name: Vec<&str> = words.iter().copied().filter(|w| *w != "go").collect();
        let u = self.open_unit(&name)?;
        let whose = format!("{} {} lv {}/{}", u.name, u.stars, u.level, u.most);
        let Some(takes) = Awakening::read(&self.growth(&u, "")?) else {
            say(format!("{whose}: no further awakening"));
            return Ok(());
        };
        let list = takes.goods.iter().map(|(has, n, what)| format!("{has}/{n} {what}")).collect::<Vec<_>>().join(", ");
        let missing: Vec<String> = takes.goods.iter().filter(|g| g.0 < g.1).map(|(has, n, what)| format!("{} {what}", n - has)).collect();
        let line = format!("{whose}: {list}, {} gil: {}", takes.gil, if missing.is_empty() { "all materials are there".into() } else { format!("missing: {}", missing.join(", ")) });
        if words.contains(&"go") && !missing.is_empty() {
            return Err(line);
        }
        say(line);
        if !words.contains(&"go") {
            return Ok(());
        }
        let gil = |s: &str| {
            let items = parse_screen(s);
            items.iter().any(|i| i.3 == "Awaken").then(|| items.iter().skip_while(|i| i.3 != "Gil").nth(1)?.3.split_once('/').and_then(|g| mon::number(g.0)))?
        };
        // The page opens as it was left with the last unit: that can be the one with the materials already, where the tab does nothing.
        if gil(&self.screen).is_none() {
            self.press("Awaken Unit/Obtain");
            self.until(|s| behind(s, "Awaken Unit gil").or(gil(s).map(|_| String::new()))).ok_or("the choice of the awakening does not open")?;
            if gil(&self.screen).is_none() {
                self.press("Awaken Unit gil");
            }
        }
        let gil = self.until(gil);
        if gil.ok_or("the page of the awakening does not open")? < takes.gil {
            return Err("too little gil: nothing was done".into());
        }
        self.press("Awaken");
        let question = self.until(|s| s.starts_with("UeClassUpConfirm").then(|| s.to_lowercase())).ok_or("the awakening is not offered")?;
        if question.contains("lapis") || !question.contains("unit awakening will be performed") {
            self.press("Cancel");
            return Err("the game asks something else than usual: nothing was done".into());
        }
        self.press("Awaken");
        for _ in 0..10 {
            if let Some(now) = unit(&self.screen).filter(|now| now.stars != u.stars) {
                say(format!("{} awakened: {} to {}, lv {}/{}", now.name, u.stars, now.stars, now.level, now.most));
                return Ok(());
            }
            if !self.screen.starts_with("UeClassUpConfirm") {
                self.go_on(); // the film
            }
            self.look_again();
        }
        if self.screen.starts_with("UeClassUpConfirm") {
            return Err("the game did not take the yes, nothing was done yet: its question is still open".into());
        }
        Err(format!("the awakening of {} was confirmed, but its page does not show it: see the screen", u.name))
    }

    /// `level NAME [N] [go]`
    pub fn level(&mut self, words: &[&str]) -> Result<(), String> {
        let mut name: Vec<&str> = words.iter().flat_map(|w| w.split_whitespace()).filter(|w| *w != "go").collect();
        let to = name.pop_if(|w| w.parse::<u32>().is_ok()).and_then(|n| n.parse().ok());
        // Of "Edgar lv 40" the number belongs to the name.
        let u = self.open_unit(&name).map_err(|e| if e.contains("which level") { format!("{e}; to raise that one to 60: Edgar lv 40 60") } else { e })?;
        let to = to.unwrap_or(u.most);
        if to <= u.level || to > u.most {
            return Err(format!("{} {} has lv {}/{}", u.name, u.stars, u.level, u.most));
        }
        if behind(&self.screen, PLUS).is_none() {
            self.press("Enhancement");
        }
        let next = self.until(|s| mon::number(&behind(s, PLUS)?)).ok_or("the page does not tell the EXP to the next level")?;
        // What is chosen by now would be confirmed too.
        if parse_screen(&self.screen).iter().any(|i| i.3 == "Confirm") {
            return Err("something is chosen on this page already: leave it with t back, then say it again".into());
        }
        // Fights may have given a part of the next level: only the page knows that.
        let rest = if to == u.level + 1 { "exp 0".into() } else { self.growth(&Unit { level: u.level + 1, ..u.clone() }, &format!(" {to}"))? };
        let takes = next + rest.lines().find_map(|l| l.strip_prefix("exp ")?.parse::<u64>().ok()).ok_or("the tables have no EXP for this unit")?;
        let has = |s: &str| mon::number(behind(s, "Available EXP:")?.rsplit(' ').next()?);
        let has = self.until(has).ok_or("the page does not tell the EXP that is there")?;
        let line = format!("{} {} lv {} to {to}/{}: {takes} EXP, {has} there", u.name, u.stars, u.level, u.most);
        if has < takes {
            return Err(format!("{line}: too little"));
        }
        say(line);
        if !words.contains(&"go") {
            return Ok(());
        }
        let mut now = u.level;
        // A tap that the game has missed is made up for in the next round.
        for _ in 0..3 {
            let plus = parse_screen(&self.screen).into_iter().find(|i| i.3.starts_with(PLUS)).ok_or("the button for a level is not there")?;
            // Each tap is one level.
            let mut left = to - now;
            while left > 0 {
                let part = left.min(40);
                let taps: String = (0..part).map(|n| format!(" {} {} {}", plus.1, plus.2, 6 * n)).collect();
                self.push(Step::Agent(format!("x{taps}")));
                self.flush();
                left -= part;
            }
            self.press("Confirm");
            now = self.until(|s| unit(s).map(|u| u.level).filter(|l| *l > now)).ok_or(format!("the level stays at {now}, it was to be {to}: see the screen"))?;
            if now >= to {
                break;
            }
        }
        say(format!("{}: lv {now}/{}", u.name, u.most));
        Ok(())
    }
}

/// Stock that would make somebody stronger at once: Megacites for an esper below its highest level, and awakenings whose
/// materials are there. `ask`: the agent of the running game, else nothing.
pub fn unused(ask: &dyn Fn(&str) -> String, gil: u64) -> Vec<String> {
    let known = known();
    if known.is_empty() {
        return Vec::new();
    }
    let stock = ask("stock");
    if stock.is_empty() || stock.starts_with('!') {
        return Vec::new();
    }
    let megacites: Vec<(&str, &str)> = stock.lines().filter_map(|l| l.split_once(' ')).filter(|i| i.1.ends_with(" Megacite")).collect();
    let (espers, units): (Vec<Known>, Vec<Known>) = known.into_iter().partition(|k| k.esper);
    let hungry: Vec<&Known> = espers.iter().filter(|e| e.level < e.most && !megacites.is_empty()).collect();
    // One request for all, as each takes its time.
    let about = if hungry.is_empty() { String::new() } else { ask(&hungry.iter().map(|e| format!("i esper {}", e.name)).collect::<Vec<_>>().join(";")) };
    let suits: Vec<(&Known, Vec<String>)> = hungry.into_iter().filter_map(|e| Some((e, esper::suits(&about[about.find(&format!(" esper {}\n", e.name))?..])))).collect();
    let feeds = megacites.iter().filter_map(|(n, stone)| {
        let fit: Vec<String> = suits.iter().filter(|s| s.1.iter().any(|s| s == stone)).map(|(e, _)| format!("{} (lv {}/{})", e.name, e.level, e.most)).collect();
        (!fit.is_empty()).then(|| format!("{n} {stone} for {}", fit.join(" or ")))
    }).collect();
    // A request takes 4,096 bytes.
    let all: Vec<String> = units.iter().take(100).map(|u| format!("{} {} / {}", u.level, u.most, u.name)).collect();
    let replies = if all.is_empty() { String::new() } else { ask(&format!("grow {}", all.join(" | "))) };
    let ready = units.iter().zip(replies.split("--\n")).filter(|(_, r)| Awakening::read(r).is_some_and(|a| a.can(gil)));
    let ready: Vec<String> = ready.map(|(u, _)| format!("{} (lv {}/{})", u.name, u.level, u.most)).collect();
    let line = |list: Vec<String>, what: &str| (!list.is_empty()).then(|| {
        let more = list.len().saturating_sub(5);
        format!("{}{}: {what}", list[..list.len() - more].join(", "), if more > 0 { format!(" and {more} more") } else { String::new() })
    });
    [line(feeds, "ffbe esper feed NAME"), line(ready, "all is there for the next star: ffbe awaken NAME")].into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{game, SAID};
    use std::{cell::RefCell, rc::Rc};

    /// The pages to enhance a unit with what they do.
    struct Pages {
        page: &'static str, name: &'static str, stars: u32, level: u32, chosen: u32, exp: u64, dew: u32, gil: &'static str, misses: u32, asks: &'static str,
        /// How many taps on a level it takes before it takes none, and whether it takes the last yes to an awakening.
        takes: u32, deaf: bool,
        /// Whether the list was gone through by pages.
        paged: bool,
        /// The other rows of the list, and how many of them stand above what the screen shows.
        rows: Vec<&'static str>, above: usize,
        /// It draws only the rows near the screen.
        long: bool,
    }

    const ASKS: &str = "Unit awakening will be performed.";

    impl Pages {
        fn most(&self) -> u32 {
            20 * (self.stars - 1)
        }
        fn list(&self) -> Vec<String> {
            let mut all: Vec<String> = self.rows.iter().map(|r| r.to_string()).collect();
            all.insert(1, format!("Terra lv party {}", self.level));
            all
        }
        fn screen(&self) -> String {
            let unit = [format!("{}★", self.stars), format!("Lvl {} /{}", self.level, self.most())];
            let tabs = ["Enhancement", "Awaken Unit/Obtain", "Ability"];
            let labels: Vec<String> = match self.page {
                "Home" => vec!["unit".into()],
                "UnitTop" => ["Edgar lv 40", "powerup", "Enhance/Awaken"].map(String::from).into(),
                "UnitEnhanceList" => {
                    let mut rows: Vec<String> = self.list().into_iter().skip(self.above).take(5).collect();
                    // The last one is cut off at the edge.
                    if self.above + 5 < self.list().len() {
                        rows[4] = rows[4].split([' ']).take_while(|w| !["lv", "party"].contains(w)).collect::<Vec<_>>().join(" ");
                    }
                    std::iter::once("return".into()).chain(rows).collect()
                }
                "UeClassUpConfirm" => vec!["Unit Awakening Reward".into(), self.asks.into(), "Proceed?".into(), "Cancel".into(), "Awaken".into()],
                "UnitClassupDirection" => vec!["Farplane Dew".into()],
                "UnitEnhanceMain" => {
                    let plus = (self.level < self.most()).then(|| vec![format!("Lvl {} {}", self.level, self.most().min(self.level + self.chosen + 1)), format!("{}Level Up EXP: {}", if self.exp < 21 { "~" } else { "" }, 21 + self.chosen)]);
                    let rest = [plus.unwrap_or_default(), vec![format!("Available EXP: King Metal Minituar {}", self.exp), "Back".into(), if self.chosen > 0 { "Confirm" } else { "~Confirm" }.into()]].concat();
                    [&["Enhance Unit".into(), "back".into(), self.name.into(), "favo".into()], &unit[..], &tabs.map(String::from), &rest].concat()
                }
                "UnitEnhanceMain " => [&["Awaken Unit/Obtain Rewards".into(), "back".into(), self.name.into(), "favo".into()], &unit[..], &tabs.map(String::from), &["Awaken Unit gil Increase parameters".into()]].concat(),
                _ => [&["Awaken Unit".into(), "back".into(), self.name.into(), "favo".into()], &unit[..], &tabs.map(String::from), &["Awakening Materials", "Gil", self.gil, "Farplane Dew", "34/8", "Back", "Awaken"].map(String::from)].concat(),
            };
            format!("{}Scene 900 1600\n", self.page.trim()) + &labels.iter().enumerate().map(|(i, l)| format!("{i} 450 {} {l}\n", 50 * i + 100)).collect::<String>()
        }
        fn tap(&mut self, y: f32) {
            let label = parse_screen(&self.screen()).into_iter().find(|i| i.2 == y).unwrap().3;
            let words: Vec<&str> = label.split(' ').collect();
            match (self.page, words[0]) {
                ("Home", "unit") => self.page = "UnitTop",
                ("UnitTop", "Enhance/Awaken") => self.page = "UnitEnhanceList",
                ("UnitEnhanceList", "Terra") => (self.page, self.name) = ("UnitEnhanceMain", "Terra"),
                ("UnitEnhanceList", _) if label == words[0] => {}
                ("UnitEnhanceList", "Edgar") => (self.page, self.name, self.level) = ("UnitEnhanceMain", "Edgar", words.last().unwrap().parse().unwrap()),
                ("UnitEnhanceMain  ", "back") => self.page = "UnitEnhanceMain ",
                (page, "back") if page.starts_with("UnitEnhanceMain") => self.page = "UnitEnhanceList",
                ("UnitEnhanceMain", "Level") if self.misses > 0 => self.misses -= 1,
                ("UnitEnhanceMain", "Level") if self.takes == 0 => {}
                ("UnitEnhanceMain", "Level") => (self.chosen, self.takes) = (self.chosen + 1, self.takes - 1),
                ("UnitEnhanceMain", "~Confirm") => {}
                ("UnitEnhanceMain", "Confirm") => (self.level, self.chosen, self.exp) = (self.level + self.chosen, 0, self.exp - 100),
                (page, "Enhancement") if page.starts_with("UnitEnhanceMain") => self.page = "UnitEnhanceMain",
                ("UnitEnhanceMain  ", "Awaken") if label == "Awaken Unit/Obtain" => {}
                (page, "Awaken") if label == "Awaken Unit/Obtain" && page.starts_with("UnitEnhanceMain") => self.page = "UnitEnhanceMain ",
                ("UnitEnhanceMain ", "Awaken") if label.starts_with("Awaken Unit gil") => self.page = "UnitEnhanceMain  ",
                ("UnitEnhanceMain  ", "Awaken") if label == "Awaken" => self.page = "UeClassUpConfirm",
                ("UeClassUpConfirm", "Awaken") if self.deaf => {}
                ("UeClassUpConfirm", "Awaken") => (self.page, self.stars) = ("UnitClassupDirection", self.stars + 1),
                ("UeClassUpConfirm", "Cancel") => self.page = "UnitEnhanceMain  ",
                (page, label) => panic!("a tap on '{label}' of {page}"),
            }
        }
        fn answer(&mut self, cmd: &str) -> String {
            if let Some(q) = cmd.strip_prefix("grow ") {
                assert!(q.ends_with(&format!(" / {}", self.name)) && q.contains(&format!(" {}", self.most())), "{q}");
                return match self.stars {
                    _ if q.split(' ').nth(2) != Some("/") => {
                        let n: Vec<u32> = q.split(' ').filter_map(|n| n.parse().ok()).collect();
                        assert_eq!(n[0], self.level + 1, "the page tells the next level");
                        format!("exp {}\n", 1000 * (n[2] - n[0]))
                    }
                    _ if !q.starts_with(&format!("{} ", self.level)) => panic!("{q}"),
                    5 => String::new(),
                    _ => format!("gil 2500\n34/20 Luminous Horn\n{}/8 Farplane Dew\n", self.dew),
                };
            }
            if let Some(name) = cmd.strip_prefix("bag trust ") {
                return self.list().iter().filter_map(|l| Some(format!("{name} lv {}: trust 1.0%\n", row(l, name)??))).collect();
            }
            for step in cmd.split(';') {
                match step.split(' ').collect::<Vec<_>>()[..] {
                    ["t", _, y] => self.tap(y.parse().unwrap()),
                    ["x", ref taps @ ..] if taps.len() > 3 * 40 => panic!("too long"),
                    ["x", ref taps @ ..] => taps.chunks(3).for_each(|t| self.tap(t[1].parse().unwrap())),
                    ["to", "unit"] if self.page.starts_with("UnitEnhance") => panic!("a detour"),
                    ["to", "unit"] => self.page = "UnitTop",
                    ["scene"] => self.page = "UnitEnhanceMain ",
                    ["page", n] => (self.paged, self.above) = (true, if n == "1" { (self.above + 5).min(self.list().len() - 5) } else { self.above.saturating_sub(5) }),
                    // The whole list, also beyond the edge, and to move it.
                    ["a"] if self.page == "UnitEnhanceList" => return format!("UnitEnhanceListScene 900 1600{}\n", if self.long { " list 100 350" } else { "" }) + &self.list().iter().enumerate().filter(|(i, _)| !self.long || (self.above..self.above + 6).contains(i)).map(|(i, l)| format!("{i} 450 {} {l}\n", 150 + 50 * i as i32 - 50 * self.above as i32)).collect::<String>(),
                    ["pan", _, y] if y.parse::<f32>().unwrap() < 150.0 => self.above = self.above.saturating_sub(2),
                    ["pan", ..] => self.above = (self.above + 2).min(self.list().len() - 5),
                    ["m" | "d" | "a", ..] => {}
                    _ => panic!("{step}"),
                }
            }
            self.screen()
        }
    }

    fn terra(change: impl Fn(&mut Pages)) -> (Session, Rc<RefCell<Pages>>) {
        let mut pages = Pages { page: "Home", name: "Terra", gil: "703,648/2,500", rows: vec!["Dark Knight Cecil lv 1", "Edgar lv party 60", "Cyan party lv 1", "Rydia", "Edgar lv 6", "Edgar lv 40"], above: 0, long: false, stars: 4, level: 22, chosen: 0, exp: 600_000, dew: 34, misses: 0, asks: ASKS, takes: 99, deaf: false, paged: false };
        change(&mut pages);
        let (screen, pages) = (pages.screen(), Rc::new(RefCell::new(pages)));
        let of_game = pages.clone();
        (game(&screen, move |cmd| of_game.borrow_mut().answer(cmd)).0, pages)
    }

    #[test]
    fn a_unit_awakens_when_all_is_there_and_go_is_said() {
        let run = |words: &[&str], change: &dyn Fn(&mut Pages)| {
            let (mut s, pages) = terra(change);
            SAID.take();
            let r = s.awaken(words).map(|()| SAID.take());
            let stars = pages.borrow().stars;
            assert_eq!(pages.borrow().page == "UeClassUpConfirm", pages.borrow().deaf, "no question stays open");
            (r, stars)
        };
        let all = "Terra 4★ lv 22/60: 34/20 Luminous Horn, 34/8 Farplane Dew, 2500 gil: all materials are there";
        assert_eq!(run(&["terra"], &|_| ()), (Ok(vec![all.into()]), 4));
        assert_eq!(run(&["Terra", "lv", "party", "22", "go"], &|_| ()), (Ok(vec![all.into(), "Terra awakened: 4★ to 5★, lv 22/80".into()]), 5));
        assert_eq!(run(&["terra", "go"], &|p| p.page = "UnitEnhanceMain  ").1, 5, "its materials were open already");
        let short = "Terra 4★ lv 22/60: 34/20 Luminous Horn, 2/8 Farplane Dew, 2500 gil: missing: 6 Farplane Dew";
        assert_eq!(run(&["terra"], &|p| p.dew = 2), (Ok(vec![short.into()]), 4));
        assert_eq!(run(&["terra", "go"], &|p| p.dew = 2), (Err(short.into()), 4));
        assert_eq!(run(&["terra", "go"], &|p| p.stars = 5), (Ok(vec!["Terra 5★ lv 22/80: no further awakening".into()]), 5));
        assert_eq!(run(&["terra", "go"], &|p| p.gil = "2,499/2,500"), (Err("too little gil: nothing was done".into()), 4));
        assert_eq!(run(&["terra", "go"], &|p| p.deaf = true), (Err("the game did not take the yes, nothing was done yet: its question is still open".into()), 4));
        for asks in ["Unit awakening will be performed for 100 lapis.", "The unit will be released."] {
            assert_eq!(run(&["terra", "go"], &|p| p.asks = asks), (Err("the game asks something else than usual: nothing was done".into()), 4));
        }
    }

    #[test]
    fn a_unit_gets_its_levels_when_go_is_said() {
        let run = |words: &[&str], change: &dyn Fn(&mut Pages)| {
            let (mut s, pages) = terra(change);
            SAID.take();
            let r = s.level(words).map(|()| SAID.take());
            let level = pages.borrow().level;
            (r, level)
        };
        let cost = |to: u32| format!("Terra 4★ lv 22 to {to}/60: {} EXP, 600000 there", 1000 * (to - 23) + 21);
        assert_eq!(run(&["terra"], &|_| ()), (Ok(vec![cost(60)]), 22));
        assert_eq!(run(&["terra", "go"], &|_| ()), (Ok(vec![cost(60), "Terra: lv 60/60".into()]), 60));
        assert_eq!(run(&["terra", "23", "go"], &|p| p.page = "UnitEnhanceMain "), (Ok(vec!["Terra 4★ lv 22 to 23/60: 21 EXP, 600000 there".into(), "Terra: lv 23/60".into()]), 23), "from the choice of the awakening");
        assert_eq!(run(&["terra", "46", "go"], &|_| ()), (Ok(vec![cost(46), "Terra: lv 46/60".into()]), 46));
        assert_eq!(run(&["terra", "46", "go"], &|p| p.misses = 3), (Ok(vec![cost(46), "Terra: lv 46/60".into()]), 46));
        assert_eq!(run(&["terra", "go"], &|p| p.exp = 37_020), (Err("Terra 4★ lv 22 to 60/60: 37021 EXP, 37020 there: too little".into()), 22));
        assert!(run(&["terra", "lv", "22", "go"], &|_| ()).0.unwrap_err().contains("Edgar lv 40 60"));
        assert_eq!(run(&["terra", "lv", "party", "22", "46"], &|_| ()), (Ok(vec![cost(46)]), 22));
        assert_eq!(run(&["terra", "46", "go"], &|p| p.takes = 10), (Err("the level stays at 32, it was to be 46: see the screen".into()), 32));
        assert_eq!(run(&["terra", "23"], &|p| p.exp = 10), (Err("Terra 4★ lv 22 to 23/60: 21 EXP, 10 there: too little".into()), 22), "the button is off");
        assert_eq!(run(&["terra lv 22 46"], &|_| ()), (Ok(vec![cost(46)]), 22), "in quotes");
        assert_eq!(run(&["terra", "61", "go"], &|_| ()).0.unwrap_err(), "Terra 4★ has lv 22/60");
        assert_eq!(run(&["terra", "22", "go"], &|_| ()).0.unwrap_err(), "Terra 4★ has lv 22/60");
        assert_eq!(run(&["terra", "30", "go"], &|p| p.chosen = 1), (Err("something is chosen on this page already: leave it with t back, then say it again".into()), 22));
        let (mut s, pages) = terra(|p| p.level = 1);
        s.level(&["terra", "go"]).unwrap();
        assert_eq!((pages.borrow().level, pages.borrow().exp), (60, 599_900), "confirmed once");
        assert_eq!(run(&["terra", "go"], &|p| p.level = 1), (Ok(vec!["Terra 4★ lv 1 to 60/60: 58021 EXP, 600000 there".into(), "Terra: lv 60/60".into()]), 60), "more taps than one request takes");
    }

    #[test]
    fn the_unit_of_this_name_and_level_is_opened() {
        let open = |s: &mut Session, name: &str| s.open_unit(&name.split(' ').collect::<Vec<_>>()).map(|u| (u.name, u.level));
        let from = |name: &str| open(&mut terra(|_| ()).0, name);
        assert_eq!(from("edgar LV 6"), Ok(("Edgar".into(), 6)), "far down in the list, and not that with level 60");
        assert_eq!(from("Edgar lv 40"), Ok(("Edgar".into(), 40)));
        assert_eq!(from("terra"), Ok(("Terra".into(), 22)));
        assert_eq!(from("Edgar").unwrap_err(), "several units fit, open the page of the right one and say it again: Edgar lv party 60, Edgar lv 6, Edgar lv 40");
        let (mut s, _) = terra(|p| p.rows[3] = "Edgar lv 60");
        assert!(open(&mut s, "Edgar lv 60").unwrap_err().ends_with(": Edgar lv party 60, Edgar lv 60"), "with one level too");
        assert_eq!(from("Cecil").unwrap_err(), "no unit 'Cecil' in the list", "not another one with this word");
        assert_eq!(from("Edgar lv 7").unwrap_err(), "no unit 'Edgar lv 7' in the list");
        assert_eq!(terra(|_| ()).0.open_unit(&["Edgar lv 6"]).map(|u| u.level), Ok(6), "in quotes");
        assert!(from("Edgar lv 40 60").unwrap_err().contains("which level"));
        assert!(from("Edgar lv").unwrap_err().contains("which level") && from("").is_err());
        // Of a long list.
        let far = |name: &str| open(&mut terra(|p| (p.long, p.rows) = (true, [&["Edgar lv 80", "Cyan lv 1"][..], &["Edgar lv 1"], &["Rydia lv 1"; 9], &["Shadow lv 5", "Edgar lv 1"]].concat())).0, name);
        assert_eq!(far("Edgar").unwrap_err(), "several units fit, open the page of the right one and say it again: Edgar lv 80, Edgar lv 1, Edgar lv 1");
        assert_eq!((far("Edgar lv 80"), far("Edgar lv 2").is_err(), far("Edgar lv 1").is_err()), (Ok(("Edgar".into(), 80)), true, true));
        // The only one of this name and level is opened without a way through all pages.
        for (name, paged) in [("Edgar lv 80", false), ("Edgar", true)] {
            let (mut s, pages) = terra(|p| (p.long, p.rows) = (true, [&["Edgar lv 80"][..], &["Edgar lv 1"; 9]].concat()));
            assert_eq!((open(&mut s, name).is_err(), pages.borrow().paged), (paged, paged), "{name}");
        }
        // From the page of a unit.
        let (mut s, pages) = terra(|p| p.page = "UnitEnhanceMain");
        assert_eq!(open(&mut s, "terra"), Ok(("Terra".into(), 22)));
        assert_eq!(open(&mut s, "Edgar lv 60"), Ok(("Edgar".into(), 60)));
        assert_eq!(open(&mut s, "Edgar lv 40"), Ok(("Edgar".into(), 40)), "another one of this name");
        pages.borrow_mut().page = "UnitEnhanceMain  ";
        s.live = false;
        assert_eq!(open(&mut s, "Terra"), Ok(("Terra".into(), 40)), "from its materials back to the list");
        let mut all: Vec<String> = ["A", "B", "B", "C"].map(String::from).into();
        append(&mut all, &["B", "C", "D", "B"].map(String::from));
        append(&mut all, &["D", "B"].map(String::from));
        assert_eq!(all, ["A", "B", "B", "C", "D", "B"]);
        assert_eq!([row("Cyan party lv 1", "cyan"), row("Edgar", "Edgar"), row("Edgar the Great lv 5", "Edgar"), row("Santa Roselia lv 60", "Roselia")], [Some(Some(1)), Some(None), None, None]);
    }

    const PAGES: [&str; 5] = [
        "UnitEnhanceMainScene 900 1600\n0 450 40 Enhance Unit\n1 60 40 back\n2 450 90 Terra\n3 60 90 favo\n4 90 140 4★\n5 300 140 5★\n6 90 200 Lvl 22 /60\n9 90 300 LB Lvl 1 /15\n",
        "UnitDetailScene 900 1600\n0 60 40 return\n1 450 40 No. 178 Miyuki\n2 60 90 unitdetail\n3 90 140 max rarity\n4 90 200 lv 60 /60 hp 1703 22 mp 106 15 atk 143 66 def 92 30 mag 90 13 spr 77 13\n",
        "BeastDetailScene 900 1600\n0 60 40 return\n1 450 40 Shiva\n2 90 140 0 CP\n3 90 200 lv 11/30\n",
        "BeastMixScene 900 1600\n0 60 40 return\n1 450 40 Esper Enhancements\n2 90 140 17 CP\n3 450 140 Ifrit\n8 90 200 lv 30/30 next 0\n",
        "UnitTopScene 900 1600\n0 60 40 Rain lv 9\n",
    ];

    #[test]
    fn stock_for_what_was_seen_is_told() {
        let _ = std::fs::remove_file(cached(KNOWN));
        PAGES.iter().for_each(|p| note(p));
        note(&PAGES[2].replace("11/30", "12/30"));
        note(&PAGES[2].replace("Shiva", "Siren"));
        let is = |esper, name: &str, level, most| Known { esper, name: name.into(), level, most };
        assert_eq!(known(), [is(true, "Siren", 11, 30), is(true, "Shiva", 12, 30), is(true, "Ifrit", 30, 30), is(false, "Miyuki", 60, 60), is(false, "Terra", 22, 60)]);
        let agent = |q: &str| match q {
            "stock" => "2 Black Megacite\n23 Violet Megacite\n8 Red Megacite\n5 Violet Magicite\n",
            "i esper Siren;i esper Shiva" => "1 esper Siren\nEXP and CP x1.5 from Violet Megacite, Blue Megacite\n3 esper Shiva\nEXP and CP x1.5 from Violet Esper Ore, Violet Magicite, Violet Megacite, Violet Supercite\n",
            "grow 60 60 / Miyuki | 22 60 / Terra" => "gil 2500\n34/15 Crimson Tear\n2/8 Farplane Dew\n--\ngil 2500\n32/20 Luminous Horn\n10/10 Sacred Crystal\n",
            _ => panic!("{q}"),
        }.to_string();
        let shiva = "23 Violet Megacite for Siren (lv 11/30) or Shiva (lv 12/30): ffbe esper feed NAME".to_string();
        assert_eq!(unused(&agent, 2500), [shiva.clone(), "Terra (lv 22/60): all is there for the next star: ffbe awaken NAME".into()]);
        assert_eq!(unused(&agent, 2499), [shiva], "the gil is short");
        assert!(unused(&|q| if q == "stock" { "!nogame\n".into() } else { panic!("{q}") }, 9999).is_empty());
        std::fs::remove_file(cached(KNOWN)).unwrap();
        assert!(unused(&|q| panic!("{q}"), 9999).is_empty(), "no page was open yet");
        // Many are named in part. The first one has no further awakening.
        ["A", "B", "C", "D", "E", "F", "G", "H"].iter().rev().for_each(|n| note(&PAGES[0].replace("Terra", n)));
        let many = unused(&|q| if q == "stock" { "5 Potion\n".into() } else { ["", "gil 0\n1/1 Dew\n", "gil 0\n1/1 Dew\n"].join("--\n") + &"--\ngil 0\n1/1 Dew\n".repeat(5) }, 0);
        assert_eq!(many, ["B (lv 22/60), C (lv 22/60), D (lv 22/60), E (lv 22/60), F (lv 22/60) and 2 more: all is there for the next star: ffbe awaken NAME"]);
    }
}
