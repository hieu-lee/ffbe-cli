//! `esper`: the espers of FFBE ReVision, whose save is not on this PC: what their pages show, stones for their level, and
//! the way over their boards. CP go only into a node that was named, with the word `go`.

use super::*;

/// What the pages of an esper show of it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Own { level: u32, most: u32, cp: u32 }

impl Own {
    /// Its stars, which its highest level tells.
    fn stars(self) -> usize {
        1 + [40, 60].iter().filter(|m| self.most >= **m).count()
    }
}

/// "lv 11/30 next 0" and "44 CP", or "44 CP +5 +4" while they still count up.
fn own(items: &Items) -> Option<Own> {
    let (level, most) = items.iter().find_map(|i| i.3.strip_prefix("lv ")?.split(' ').next()?.split_once('/'))?;
    Some(Own { level: level.parse().ok()?, most: most.parse().ok()?, cp: items.iter().find_map(|i| i.3.split_once(" CP")?.0.parse().ok())? })
}

/// The stones of the colour of an esper, of what `i esper` tells about it.
pub fn suits(about: &str) -> Vec<String> {
    about.lines().find_map(|l| l.strip_prefix("EXP and CP x1.5 from ")).unwrap_or_default().split(", ").map(String::from).collect()
}

/// Whose page of details this is.
fn whose(screen: &str) -> Option<(String, Own)> {
    let items = parse_screen(screen);
    let cp = items.iter().position(|i| i.3.ends_with(" CP")).filter(|_| screen.starts_with("BeastDetail"))?;
    Some((items.get(cp.checked_sub(1)?)?.3.clone(), own(&items)?))
}

/// The level that the chosen number of stones brings, and the highest one: "Lvl 1 /30 > > 6 /30".
fn reaches(items: &Items) -> Option<(u32, u32)> {
    let (to, most) = items.iter().find_map(|i| i.3.strip_prefix("Lvl ")?.rsplit_once('>'))?.1.split_once('/')?;
    Some((to.trim().parse().ok()?, most.trim().parse().ok()?))
}

/// What a way of the agent costs: "15 CP, in all 15: (0,1) MAG+30 5CP, ..". None: the line says something else.
fn price(way: &str) -> Option<u32> {
    way.split_once(" CP, in all ")?.0.parse().ok()
}

/// The nodes of a way: "(0,1)" and what follows it.
fn nodes(way: &str) -> Vec<(&str, &str)> {
    let is_place = |s: &str| s.split_once(')').and_then(|(at, _)| at.split_once(',')).is_some_and(|(x, y)| [x, y].iter().all(|n| n.parse::<i32>().is_ok()));
    let begins: Vec<usize> = way.match_indices('(').map(|m| m.0).filter(|i| is_place(&way[i + 1..])).chain([way.len()]).collect();
    begins.windows(2).filter_map(|w| way[w[0]..w[1]].trim_end_matches([',', ' ']).split_once(' ')).collect()
}

/// Whether a node of the board, "Fire" for "10CP", is that of the way: "Fire (magic x1.8) 10CP". How the board writes a
/// resistance ("fire+10% res") is not known: its element is enough.
fn same(name: &str, cost: &str, what: &str) -> bool {
    let plain = |s: &str| s.replace(' ', "").to_lowercase();
    let element = what.split_once("% res").and_then(|r| r.0.split_once('+')).map(|r| plain(r.0));
    what.ends_with(&format!(" {cost}")) && (plain(what).starts_with(&plain(name)) || element.is_some_and(|e| plain(name).contains(&e)))
}

/// A place on the board, also without its brackets.
fn place(s: &str) -> Option<String> {
    let (x, y) = s.trim_matches(['(', ')']).split_once(',')?;
    Some(format!("({},{})", x.trim().parse::<i32>().ok()?, y.trim().parse::<i32>().ok()?))
}

type Done = Result<(), String>;

const USE: &str = "esper: feed NAME [STONE] [N], board NAME [NODE] [go], or nothing expected";

impl Session {
    pub fn esper(&mut self, words: &[&str]) -> Done {
        match words {
            [] => self.espers(),
            ["feed", words @ ..] => {
                let (name, suits, rest) = self.whole_name(words)?;
                let (number, stone) = match rest {
                    [stone @ .., n] if n.parse::<u32>().is_ok() => (n.parse().ok(), stone),
                    stone => (None, stone),
                };
                self.feed(&name, &suits, &stone.join(" "), number)
            }
            ["board", words @ ..] => {
                let (name, _, rest) = self.whole_name(words)?;
                let said = |w: &str| rest.contains(&w);
                let node: Vec<&str> = rest.iter().copied().filter(|w| !["go", "allowed"].contains(w)).collect();
                self.board(&name, &node.join(" "), said("go"), said("allowed"))
            }
            _ => Err(USE.into()),
        }
    }

    /// Every esper of the player and the stones for them.
    fn espers(&mut self) -> Done {
        self.to_espers()?;
        let first = parse_screen(&self.screen).into_iter().find(|i| i.3.starts_with(char::is_uppercase) && i.3 != "Espers").ok_or("esper: none shows")?;
        self.tap((first.1, first.2));
        let mut all: Vec<(String, Own)> = vec![self.until(whose).ok_or("esper: no page of an esper opens")?];
        let mut whole = true;
        for _ in 0..40 {
            let (Some(last), Some(next)) = (all.last().cloned(), parse_screen(&self.screen).into_iter().find(|i| i.3 == "mini_arrow_r")) else { break };
            self.tap((next.1, next.2));
            let Some(one) = self.until(|s| whose(s).filter(|o| o.0 != last.0)) else {
                whole = false;
                break;
            };
            if one.0 == all[0].0 {
                break;
            }
            all.push(one);
        }
        all.iter().for_each(|(name, o)| say(format!("{name} {}* lv {}/{}, {} CP", o.stars(), o.level, o.most, o.cp)));
        if !whole {
            say("the page of the next one did not open: there may be more".into());
        }
        let stones: Vec<String> = self.stones()?.iter().map(|(n, name)| format!("{n} {name}")).collect();
        say(format!("stones: {}", if stones.is_empty() { "none".into() } else { stones.join(", ") }));
        Ok(())
    }

    /// The stones that the player has.
    fn stones(&self) -> Result<Vec<(u32, String)>, String> {
        let stock = self.dev.agent("stock");
        if stock.starts_with('!') || stock.is_empty() {
            return Err("esper: the items of the player cannot be read".into());
        }
        Ok(stock.lines().filter_map(|l| l.split_once(' ')).filter(|i| is_stone(i.1)).filter_map(|(n, name)| Some((n.parse().ok()?, name.into()))).collect())
    }

    /// The esper that the words begin with, the stones of its colour, and the other words. CP and stones are not spent on a
    /// name that only looks like it.
    fn whole_name<'a>(&self, words: &'a [&'a str]) -> Result<(String, Vec<String>, &'a [&'a str]), String> {
        let mut like = String::new();
        for n in 1..=words.len().min(2) {
            let asked = words[..n].join(" ").replace(';', " ");
            let about = self.dev.lookup(&format!("i esper {asked}"));
            let Some((_, name)) = about.lines().next().and_then(|l| l.split_once(" esper ")) else { continue };
            if name.eq_ignore_ascii_case(asked.trim()) {
                return Ok((name.into(), suits(&about), &words[n..]));
            }
            like = format!(", but {name}");
        }
        Err(format!("esper: no esper '{}'{like}", words.first().unwrap_or(&"")))
    }

    /// The page with all espers. The pages of one lie over it.
    fn to_espers(&mut self) -> Result<(), String> {
        self.refresh();
        for _ in 0..4 {
            if !self.screen.starts_with("Beast") || self.screen.starts_with("BeastTop") {
                break;
            }
            self.push(Step::Key(4));
            self.flush();
        }
        if !self.screen.starts_with("BeastTop") {
            self.travel("unit");
            self.press("beast");
        }
        self.until(|s| s.starts_with("BeastTop").then_some(())).ok_or("esper: the page of the espers does not open".into())
    }

    /// The page of one esper.
    fn open_esper(&mut self, name: &str) -> Result<Own, String> {
        self.refresh();
        let this = |s: &str| whose(s).filter(|o| o.0 == name).map(|o| o.1);
        // Its board and its stones lie over it.
        if ["BeastBoard", "BeastMixScene"].iter().any(|p| self.screen.starts_with(p)) {
            self.push(Step::Key(4));
            self.flush();
        }
        if this(&self.screen).is_none() {
            self.to_espers()?;
            self.press(name);
        }
        self.until(this).ok_or(format!("esper: the page of {name} does not open: is it yours?"))
    }

    fn feed(&mut self, name: &str, suits: &[String], stone: &str, number: Option<u32>) -> Done {
        let stones = self.stones()?;
        let held = |s: &str| stones.iter().find(|h| h.1.eq_ignore_ascii_case(s));
        let has = || stones.iter().map(|(n, s)| format!("{n} {s}")).collect::<Vec<_>>().join(", ");
        let kinds: Vec<&(u32, String)> = if stone.is_empty() {
            ["megacite", "magicite"].iter().flat_map(|kind| suits.iter().filter(move |s| s.to_lowercase().ends_with(kind))).filter_map(|s| held(s)).collect()
        } else {
            vec![held(stone).ok_or(format!("esper: you have no '{stone}', only: {}", has()))?]
        };
        let Some(first) = kinds.first() else { return Err(format!("esper: no Megacite or Magicite that suits {name}: name one of these, or a Supercite: {}", has())) };
        match number {
            Some(n) if n == 0 || n > first.0 => return Err(format!("esper: 1 to {} of {} can be used", first.0, first.1)),
            None if first.1.ends_with("Ore") => return Err(format!("esper: {} gives CP and no level: say how many of the {}", first.1, first.0)),
            _ => {}
        }
        let mut now = self.open_esper(name)?;
        if now.level == now.most && !first.1.ends_with("Ore") {
            return Err(format!("esper: {name} has its highest level {}: more EXP would be lost", now.most));
        }
        self.press("sumpowerup");
        self.until(ring).ok_or("esper: the page with the stones does not open")?;
        for (_, stone) in kinds.iter().take(if number.is_some() { 1 } else { usize::MAX }) {
            let (n, own) = self.use_stones(stone, number)?;
            say(format!("{name}: {n} {stone} used, lv {} to {}/{}, CP {} to {}", now.level, own.level, own.most, now.cp, own.cp));
            now = own;
            if now.level == now.most {
                break;
            }
        }
        Ok(())
    }

    /// Use stones of a kind: so many, or as many as the highest level takes.
    fn use_stones(&mut self, stone: &str, number: Option<u32>) -> Result<(u32, Own), String> {
        let at = self.turn_to(stone).ok_or(format!("esper: {stone} is not among the stones"))?;
        self.tap(at);
        let held = |s: &str| parse_screen(s).iter().find_map(|i| i.3.strip_prefix("Held ")?.replace(',', "").parse::<u32>().ok());
        let held = self.until(|s| held(s).filter(|_| s.starts_with("BeastMixScrl"))).ok_or(format!("esper: {stone} cannot be chosen"))?;
        // An ore gives CP, of which none are too many.
        let n = match number {
            Some(n) if stone.ends_with("Ore") => n,
            Some(n) => match self.fewest(n)? {
                few if few < n => return Err(format!("esper: nothing was used: {few} {stone} are enough for the highest level")),
                _ => n,
            },
            None => self.fewest(held)?,
        };
        self.number(n);
        self.press("powerup");
        let left = |items: &Items| items.iter().find(|i| crate::stone(&i.3) == stone).and_then(|i| i.3.split(" X").nth(1)?.split(' ').next()?.parse::<u32>().ok());
        let mut seen = None;
        for _ in 0..20 {
            let items = parse_screen(&self.screen);
            if self.screen.starts_with("Confirm") {
                // The game has none here so far.
                let question = items.iter().map(|i| i.3.as_str()).collect::<Vec<_>>().join(" ");
                return Err(format!("esper: a question that is yours to answer, {n} {stone} are chosen: {question}"));
            } else if let Some(own) = own(&items).filter(|_| ring(&self.screen).is_some() && left(&items) == Some(held - n) && !items.iter().any(|i| i.3.contains(" CP +"))) {
                // The level counts up: only what stays is the end.
                if seen == Some(own) {
                    return Ok((n, own));
                }
                seen = Some(own);
                self.look_again();
            } else if let Some((w, h)) = frame(&self.screen).filter(|_| !self.screen.starts_with("Beast")) {
                self.tap((0.5 * w, 0.75 * h)); // the show of the new level
            } else {
                self.look_again();
            }
        }
        Err(format!("esper: {n} {stone} were chosen, but the page does not show them as used: see the screen"))
    }

    fn number(&mut self, n: u32) {
        self.push(Step::Agent(format!("num {n}")));
        self.flush();
    }

    /// The fewest stones, of so many, that bring the highest level, else all of these.
    fn fewest(&mut self, most: u32) -> Result<u32, String> {
        let enough_with = |s: &mut Session, n: u32| {
            s.number(n);
            reaches(&parse_screen(&s.screen)).map(|(to, highest)| to >= highest).ok_or("esper: the page does not tell what the stones bring")
        };
        if !enough_with(self, most)? {
            return Ok(most);
        }
        let (mut few, mut enough) = (0, most);
        while enough - few > 1 {
            let n = (few + enough) / 2;
            if enough_with(self, n)? { enough = n } else { few = n }
        }
        Ok(enough)
    }

    fn board(&mut self, name: &str, node: &str, go: bool, allowed: bool) -> Done {
        if go && node.is_empty() {
            return Err("esper: CP are only spent on a node that is named: board NAME NODE go".into());
        }
        if go && name == "Lakshmi" && !allowed {
            return Err("esper: the CP of Lakshmi are only spent when the user has said so for this node: then add the word allowed".into());
        }
        let own = self.open_esper(name)?;
        let stats = parse_screen(&self.screen).into_iter().find(|i| i.3.starts_with("hp ")).map_or(String::new(), |i| i.3);
        self.press("sumboard");
        self.until(|s| (s.starts_with("BeastBoard") && s.contains(" (")).then_some(())).ok_or("esper: its board does not open")?;
        let rows = self.all_rows();
        let taken: String = rows.iter().filter(|i| i.3.ends_with(" +taken")).filter_map(|i| i.3.split(' ').next().map(String::from)).collect();
        let ways = |s: &Session, goal: &str| {
            let goal = if goal.is_empty() { String::new() } else { format!(" / {}", goal.replace(';', " ")) };
            let reply = s.dev.lookup(&format!("board {} {} {taken} / {name}{goal}", own.stars(), own.cp));
            if reply.starts_with('!') || reply.is_empty() { Err(format!("esper: {}", reply.trim_start_matches('!').trim())) } else { Ok(reply.lines().map(String::from).collect::<Vec<_>>()) }
        };
        if node.is_empty() {
            let stat = |s: &str| stats.split(' ').skip_while(|w| *w != s).nth(1).and_then(|n| n.parse::<u32>().ok());
            let main = if stat("mag") > stat("atk") { "mag+" } else { "atk+" };
            let all = ways(self, "")?;
            say(format!("{name} lv {}/{}: {}", own.level, own.most, all[0]));
            for (title, found) in [("killer", ways(self, "killer")?), (main, ways(self, main)?), ("all", all)] {
                found[1..].iter().take(4).for_each(|l| say(format!("{title}: {}", if price(l).is_some() { l } else { "nothing is left" })));
                if found.len() > 5 {
                    say(format!("{title}: {} more ways", found.len() - 5));
                }
            }
            return Ok(());
        }
        // A whole name goes before a part of one. CP are not spent on a part: it could be another node, when the one that was
        // named is taken.
        let mut found = ways(self, &format!("={}", place(node).unwrap_or(node.into())))?;
        if !go && place(node).is_none() && found.get(1).is_none_or(|l| price(l).is_none()) {
            found = ways(self, node)?;
        }
        if found.get(1).is_none_or(|l| price(l).is_none()) {
            return Err(format!("esper: nothing named '{node}' is left on the board of {name}: {}", found[0]));
        }
        if !go {
            found.into_iter().for_each(say);
            return Ok(());
        }
        let [_, way] = &found[..] else { return Err(format!("esper: which one? Name its place, as (0,1):\n{}", found[1..].join("\n"))) };
        if nodes(way).iter().any(|n| n.1.contains("CP from ")) {
            return Err(format!("esper: nothing was spent: {name} has {} star(s): {way}", own.stars()));
        }
        if price(way).is_none_or(|cost| cost > own.cp) {
            return Err(format!("esper: nothing was spent: {name} has {} CP: {way}", own.cp));
        }
        // The board is compared with the whole way before the first CP is spent.
        let mut path: Vec<(String, String, String)> = Vec::new();
        for (at, what) in nodes(way) {
            let label = rows.iter().find_map(|i| i.3.strip_prefix(at)).unwrap_or("nothing").trim();
            // "MAG+30 5CP"
            let (node, cost) = label.rsplit_once(' ').filter(|n| same(n.0, n.1, what)).ok_or(format!("esper: nothing was spent: at {at} the board has '{label}', and the way '{what}'"))?;
            path.push((at.into(), node.into(), cost.trim_end_matches("CP").into()));
        }
        for (at, node, cost) in &path {
            let line = self.learn(at, node, cost)?;
            say(format!("{name}: {line}"));
        }
        Ok(())
    }

    /// Learn the node at a place of the open board.
    fn learn(&mut self, at: &str, name: &str, cost: &str) -> Result<String, String> {
        let here = |items: &Items| items.iter().find(|i| i.3.split(' ').next() == Some(at)).map(|i| (i.1, i.2));
        let point = here(&parse_screen(&self.screen)).or_else(|| self.pan_to(here)).ok_or(format!("esper: {at} is not on the board"))?;
        self.tap(point);
        let asks = |s: &str| s.starts_with("Confirm").then(|| parse_screen(s).into_iter().map(|i| i.3).collect::<Vec<_>>().join(" "));
        let question = self.until(asks).ok_or(format!("esper: {at} does not ask to be learned"))?;
        if !question.contains(&format!("Spend {cost} esper skill points to learn {name}?")) {
            self.press("no");
            return Err(format!("esper: {at} asks something else, which was answered with no: {question}"));
        }
        self.press("yes");
        let taken = format!("{at} {name} +taken");
        let cp = self.until(|s| {
            let items = parse_screen(s);
            items.iter().any(|i| i.3 == taken).then(|| items.iter().find_map(|i| i.3.strip_suffix(" CP").map(String::from)))?
        });
        Ok(format!("{name} learned for {cost} CP, {} CP left", cp.ok_or(format!("esper: yes was said to {at} {name}, but the board does not show it as taken: see the screen"))?))
    }

    fn press(&mut self, label: &str) {
        let at = self.button(label);
        self.tap(at);
    }
    fn look_again(&mut self) {
        let out = self.dev.agent("d 300 1500");
        self.accept(out);
    }
    /// What the screen shows, as soon as it does: a page can open late.
    fn until<T>(&mut self, shows: impl Fn(&str) -> Option<T>) -> Option<T> {
        for _ in 0..8 {
            if let Some(it) = shows(&self.screen) {
                return Some(it);
            }
            self.look_again();
        }
        shows(&self.screen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{game, SAID};
    use std::{cell::RefCell, rc::Rc};

    /// The pages of the espers with what they do. It answers in the words of the agent.
    #[derive(Default)]
    struct Pages {
        page: &'static str, name: &'static str, level: u32, cp: i32, taken: Vec<&'static str>, node: &'static str,
        /// The stones that are held, which of them is in the middle, and how many are chosen.
        stones: Vec<(&'static str, u32)>, middle: usize, number: u32,
        /// The last question for a way, and a node that lies outside of the screen.
        asked: String, hidden: &'static str,
        /// The level still counts up; and what the game has not shown so far.
        rising: bool, asks: bool, stuck: bool, refuses: bool, costs_more: bool,
    }

    const NODES: [(&str, i32); 3] = [("(0,1) MAG+30", 5), ("(1,2) Fire", 10), ("(-1,0) Barfire", 5)];

    impl Pages {
        fn screen(&self) -> String {
            let (cp, lv) = (format!("{} CP{}", self.cp, if self.rising { " +5 +4" } else { "" }), format!("lv {}/30", self.level - u32::from(self.rising)));
            let stone = |i: usize| self.stones.get((self.middle + self.stones.len() + i - 1) % self.stones.len().max(1)).map_or(String::new(), |(name, n)| format!("{name} X{n} EXP x1.5"));
            let to = 30.min(self.level + 5 * self.number);
            let labels: Vec<String> = match self.page {
                "Home" => vec!["unit".into()],
                "UnitTop" => vec!["beast".into()],
                "BeastTop" => ["return", "Espers", "Siren", "Ifrit", "Lakshmi", "lv 7", &lv, "~Ramuh"].map(String::from).into(),
                "BeastDetail" => vec!["return".into(), self.name.into(), cp, lv, "mini_arrow_r".into(), "hp 1500 mp 1800 atk 1000 def 1200 mag 1500 spr 1500".into(), "sumpowerup".into(), "sumboard".into()],
                "BeastMix" => return format!("BeastMixScene 900 1600\n0 200 100 {cp}\n1 200 150 Ifrit\n2 32 1410 arrow_large_l\n3 143 1410 {}\n4 450 1477 {}\n5 756 1410 {}\n6 867 1410 arrow_large_r\n7 200 200 {lv} next 21\n", stone(0), stone(1), stone(2)),
                "BeastMixScrl" => {
                    let brings = if self.stones[self.middle].0.ends_with("Ore") { "Total Obtainable 1 5 CP".into() } else { format!("Lvl {} /30 > > {to} /30", self.level) };
                    vec![cp, format!("Held {}", self.stones[self.middle].1), brings, "powerup".into(), format!("{lv} next 21")]
                }
                "BeastBoard" => ["return".into(), self.name.into(), cp].into_iter().chain(NODES.iter().filter(|n| n.0 != self.hidden).map(|(n, c)| if self.taken.contains(n) { format!("{n} +taken") } else { format!("{n} {c}CP") })).collect(),
                _ => {
                    let (name, cost) = NODES.iter().find(|n| n.0 == self.node).unwrap();
                    let cost = cost + i32::from(self.costs_more);
                    vec!["Ifrit".into(), format!("Spend {cost} esper skill points to learn {}?", name.split(' ').nth(1).unwrap()), "no".into(), "yes".into()]
                }
            };
            format!("{}Scene 900 1600\n", self.page) + &labels.iter().enumerate().map(|(i, l)| format!("{i} 450 {} {l}\n", 100 * i + 100)).collect::<String>()
        }
        fn tap(&mut self, at: (f32, f32)) {
            let label = parse_screen(&self.screen()).into_iter().find(|i| i.1 == at.0 && (i.2 - at.1).abs() < 70.0).map_or(String::new(), |i| i.3);
            match (self.page, label.as_str()) {
                ("UnitTop", "beast") => self.page = "BeastTop",
                ("BeastTop", "Ifrit") => (self.page, self.name) = ("BeastDetail", "Ifrit"),
                ("BeastTop", "Lakshmi") => (self.page, self.name) = ("BeastDetail", "Lakshmi"),
                ("BeastTop", "Siren") => (self.page, self.name) = ("BeastDetail", "Siren"),
                ("BeastDetail", "mini_arrow_r") if self.stuck => {}
                ("BeastDetail", "mini_arrow_r") => self.name = if self.name == "Siren" { "Ifrit" } else { "Siren" },
                ("BeastDetail", "sumpowerup") => self.page = "BeastMix",
                ("BeastDetail", "sumboard") => self.page = "BeastBoard",
                ("BeastMix", "arrow_large_l") => self.middle = (self.middle + 1) % self.stones.len(),
                ("BeastMix", "arrow_large_r") => self.middle = (self.middle + self.stones.len() - 1) % self.stones.len(),
                ("BeastMix", l) if l.starts_with(self.stones[self.middle].0) => (self.page, self.number) = ("BeastMixScrl", 1),
                ("BeastMixScrl", "powerup") if self.refuses => self.page = "BeastMix",
                ("BeastMixScrl", "powerup") if self.asks => (self.page, self.node) = ("Confirm", NODES[0].0),
                ("BeastMixScrl", "powerup") => {
                    (self.page, self.rising, self.cp) = ("BeastMix", true, self.cp + 50);
                    self.stones[self.middle].1 -= self.number;
                    if !self.stones[self.middle].0.ends_with("Ore") {
                        self.level = 30.min(self.level + 5 * self.number);
                    }
                }
                ("BeastBoard", l) => (self.page, self.node) = ("Confirm", NODES.iter().find(|n| l.starts_with(n.0)).unwrap().0),
                ("Confirm", "yes") if self.refuses => self.page = "BeastBoard",
                ("Confirm", "yes") => {
                    self.page = "BeastBoard";
                    self.cp -= NODES.iter().find(|n| n.0 == self.node).unwrap().1;
                    self.taken.push(self.node);
                }
                ("Confirm", "no") => self.page = "BeastBoard",
                (page, label) => panic!("a tap on '{label}' of {page} at {at:?}"),
            }
        }
        fn answer(&mut self, cmd: &str) -> String {
            match cmd {
                "stock" => return "42 Mystic Ore\n".to_string() + &self.stones.iter().map(|(name, n)| format!("{n} {name}\n")).collect::<String>(),
                "lookup: i esper sylphid" | "lookup: i esper tetra" | "lookup: i esper tetra sylphid" => return "20 esper Tetra Sylphid\n".into(),
                "lookup: i esper ifrit" => return "2 esper Ifrit\nEXP and CP x1.5 from Red Esper Ore, Red Magicite, Red Megacite, Red Supercite\n".into(),
                "lookup: i esper lakshmi" => return "11 esper Lakshmi\n".into(),
                _ if cmd.starts_with("lookup: i esper ") => return "!no match\n".into(),
                _ => {}
            }
            if let Some(q) = cmd.strip_prefix("lookup: board ") {
                self.asked = q.into();
                let (own, goal) = q.split_once(&format!(" / {}", self.name)).unwrap();
                return format!("1* with {} CP left; taken: nothing\n{}", own.split(' ').nth(1).unwrap(), match goal.trim_start_matches(" / ") {
                    "=fire" => "15 CP, in all 15: (0,1) MAG+30 5CP, (1,2) Fire (magic x1.8) 10CP\n",
                    "=barfire" | "=(-1,0)" => "5 CP, in all 5: (-1,0) Barfire 5CP\n",
                    "=shifted" => "5 CP, in all 5: (0,1) ATK+30 5CP\n",
                    "=two" => "5 CP, in all 5: (-1,0) Two 5CP\n5 CP, in all 10: (1,0) Two 5CP\n",
                    "=star" => "35 CP, in all 35: (-1,0) Barfire 5CP, (-2,0) Star 30CP from 2*\n",
                    "fir" => "5 CP, in all 5: (-1,0) Barfire 5CP\n15 CP, in all 20: (0,1) MAG+30 5CP, (1,2) Fire (magic x1.8) 10CP\n",
                    goal => return format!("1* with 5 CP left; taken: nothing\nno node with '{goal}' is left\n"),
                });
            }
            self.rising = false; // it was seen once
            for step in cmd.split(';') {
                let words: Vec<&str> = step.split(' ').collect();
                match words[..] {
                    ["t", x, y] => self.tap((x.parse().unwrap(), y.parse().unwrap())),
                    ["num", n] => self.number = n.parse().unwrap(),
                    ["to", "unit"] => self.page = "UnitTop",
                    // The whole board, also what lies outside of the screen, and to drag it there.
                    ["a"] => return Pages { hidden: "", taken: self.taken.clone(), stones: self.stones.clone(), asked: String::new(), ..*self }.screen(),
                    ["pan", ..] => self.hidden = "",
                    ["m" | "d", ..] => {}
                    _ if step == "Key(4)" => self.page = if self.page == "BeastDetail" { "BeastTop" } else { "BeastDetail" },
                    _ => panic!("{step}"),
                }
            }
            self.screen()
        }
    }

    /// What it said, or the error.
    fn told(s: &mut Session, words: &[&str]) -> Result<Vec<String>, String> {
        SAID.take();
        s.esper(words).map(|()| SAID.take())
    }

    const STONES: [(&str, u32); 4] = [("Magicite Shard", 19), ("Red Magicite", 3), ("Red Megacite", 8), ("Red Supercite", 1)];

    fn at(page: &'static str, level: u32, cp: i32) -> (Session, Rc<RefCell<Pages>>) {
        play(Pages { page, level, cp, stones: STONES.into(), ..Pages::default() })
    }

    fn play(pages: Pages) -> (Session, Rc<RefCell<Pages>>) {
        let pages = Rc::new(RefCell::new(Pages { name: "Ifrit", ..pages }));
        let (screen, of_game) = (pages.borrow().screen(), pages.clone());
        (game(&screen, move |cmd| of_game.borrow_mut().answer(cmd)).0, pages)
    }

    #[test]
    fn stones_of_its_colour_raise_an_esper_and_no_more_than_it_takes() {
        let (mut s, pages) = at("Home", 11, 7);
        assert_eq!(told(&mut s, &["feed", "ifrit"]).unwrap(), ["Ifrit: 4 Red Megacite used, lv 11 to 30/30, CP 7 to 57"]);
        assert_eq!(pages.borrow().stones[2].1, 4);
        assert_eq!(told(&mut s, &["feed", "ifrit"]).unwrap_err(), "esper: Ifrit has its highest level 30: more EXP would be lost");
        let feed = |level, words: &[&str]| told(&mut at("BeastTop", level, 0).0, &[&["feed", "ifrit"], words].concat());
        assert_eq!(feed(1, &["red", "megacite", "2"]).unwrap(), ["Ifrit: 2 Red Megacite used, lv 1 to 11/30, CP 0 to 50"]);
        assert_eq!(feed(21, &["red megacite", "3"]).unwrap_err(), "esper: nothing was used: 2 Red Megacite are enough for the highest level");
        assert_eq!(feed(1, &["Red Megacite", "9"]).unwrap_err(), "esper: 1 to 8 of Red Megacite can be used");
        assert_eq!(feed(1, &["Blue Megacite"]).unwrap_err(), "esper: you have no 'Blue Megacite', only: 19 Magicite Shard, 3 Red Magicite, 8 Red Megacite, 1 Red Supercite");
        let with = |stones: &[(&'static str, u32)], asks| play(Pages { page: "BeastTop", level: 1, stones: stones.into(), asks, ..Pages::default() });
        let (mut s, pages) = with(&[("Red Magicite", 3), ("Magicite", 9), ("Red Megacite", 2), ("Red Esper Ore", 4), ("Red Supercite", 5)], false);
        assert_eq!(told(&mut s, &["feed", "ifrit"]).unwrap(), ["Ifrit: 2 Red Megacite used, lv 1 to 11/30, CP 0 to 50", "Ifrit: 3 Red Magicite used, lv 11 to 26/30, CP 50 to 100"], "all of its colour, and nothing else");
        assert_eq!(told(&mut s, &["feed", "ifrit", "red", "esper", "ore", "3"]).unwrap(), ["Ifrit: 3 Red Esper Ore used, lv 26 to 26/30, CP 100 to 150"]);
        assert!(told(&mut s, &["feed", "ifrit", "red", "esper", "ore"]).unwrap_err().contains("say how many"));
        assert_eq!(pages.borrow().stones.iter().map(|s| s.1).collect::<Vec<_>>(), [0, 9, 0, 1, 5], "a Supercite only when it is named");
        let (mut s, pages) = with(&[("Red Megacite", 8)], true);
        assert!(told(&mut s, &["feed", "ifrit"]).unwrap_err().contains("yours to answer, 6 Red Megacite are chosen: Ifrit Spend 5"));
        assert_eq!((pages.borrow().page, pages.borrow().cp), ("Confirm", 0), "no answer to what is not known");
        let mut s = play(Pages { page: "BeastTop", level: 1, stones: STONES.into(), refuses: true, ..Pages::default() }).0;
        assert_eq!(told(&mut s, &["feed", "ifrit", "red", "megacite", "2"]).unwrap_err(), "esper: 2 Red Megacite were chosen, but the page does not show them as used: see the screen");
    }

    #[test]
    fn a_node_is_learned_with_its_way_only_when_it_is_named_and_with_go() {
        let board = |cp, words: &[&str]| {
            let (mut s, pages) = at("BeastTop", 11, cp);
            let said = told(&mut s, &[&["board"], words].concat());
            let paid = cp - pages.borrow().cp;
            (said, paid)
        };
        assert_eq!(board(20, &["ifrit", "fire", "go"]), (Ok(vec!["Ifrit: MAG+30 learned for 5 CP, 15 CP left".into(), "Ifrit: Fire learned for 10 CP, 5 CP left".into()]), 15));
        assert_eq!(board(20, &["ifrit", "-1,0", "go"]).0.unwrap(), ["Ifrit: Barfire learned for 5 CP, 15 CP left"]);
        let (said, _) = board(20, &["ifrit", "fir"]);
        assert_eq!(said.unwrap().len(), 3, "a part of a name finds more");
        let no = |cp, words: &[&str]| {
            let (said, paid) = board(cp, words);
            assert_eq!(paid, 0, "{words:?}");
            said.unwrap_err()
        };
        assert_eq!(no(20, &["ifrit", "fir", "go"]), "esper: nothing named 'fir' is left on the board of Ifrit: 1* with 5 CP left; taken: nothing", "a part is not enough to spend CP");
        assert!(no(20, &["ifrit", "0,1", "go"]).starts_with("esper: nothing named '0,1' is left"));
        assert_eq!(no(14, &["ifrit", "fire", "go"]), "esper: nothing was spent: Ifrit has 14 CP: 15 CP, in all 15: (0,1) MAG+30 5CP, (1,2) Fire (magic x1.8) 10CP");
        assert!(no(50, &["ifrit", "star", "go"]).starts_with("esper: nothing was spent: Ifrit has 1 star"));
        assert!(no(50, &["ifrit", "two", "go"]).starts_with("esper: which one?"));
        assert!(no(50, &["lakshmi", "cure", "go"]).contains("when the user has said so"));
        assert_eq!(board(50, &["lakshmi", "barfire", "go", "allowed"]).0.unwrap(), ["Lakshmi: Barfire learned for 5 CP, 45 CP left"]);
        assert_eq!(no(50, &["ifrid"]), "esper: no esper 'ifrid'");
        assert_eq!(no(50, &["sylphid", "cure", "go"]), "esper: no esper 'sylphid', but Tetra Sylphid", "only its whole name");
        assert_eq!(no(50, &["tetra", "sylphid", "go"]), "esper: CP are only spent on a node that is named: board NAME NODE go");
        assert_eq!(board(50, &["ifrit"]).0.unwrap(), [
            "Ifrit lv 11/30: 1* with 5 CP left; taken: nothing",
            "killer: nothing is left", "mag+: nothing is left", "all: nothing is left",
        ]);
    }

    #[test]
    fn what_does_not_go_as_it_should_ends_the_way_over_the_board() {
        let ifrit = |pages: Pages| play(Pages { page: "BeastTop", level: 11, cp: 20, ..pages });
        let (mut s, pages) = ifrit(Pages { costs_more: true, ..Pages::default() });
        let said = told(&mut s, &["board", "ifrit", "fire", "go"]).unwrap_err();
        assert_eq!(said, "esper: (0,1) asks something else, which was answered with no: Ifrit Spend 6 esper skill points to learn MAG+30? no yes");
        assert_eq!((pages.borrow().page, pages.borrow().cp), ("BeastBoard", 20));
        let (mut s, _) = ifrit(Pages { refuses: true, ..Pages::default() });
        assert!(told(&mut s, &["board", "ifrit", "fire", "go"]).unwrap_err().contains("yes was said to (0,1) MAG+30, but"));
        assert!(SAID.take().is_empty());
        // From the page of another esper.
        let (mut s, pages) = ifrit(Pages::default());
        told(&mut s, &["board", "lakshmi", "barfire"]).unwrap();
        told(&mut s, &["board", "ifrit", "barfire", "go"]).unwrap();
        assert_eq!((pages.borrow().name, pages.borrow().cp), ("Ifrit", 15));
        told(&mut s, &["board", "ifrit", "0,1"]).unwrap_err();
        assert_eq!(pages.borrow().asked, "1 15 (-1,0) / Ifrit / =(0,1)", "what is taken by now");
        let (mut far, pages) = ifrit(Pages { hidden: "(-1,0) Barfire", ..Pages::default() });
        assert_eq!(told(&mut far, &["board", "ifrit", "barfire", "go"]).unwrap(), ["Ifrit: Barfire learned for 5 CP, 15 CP left"], "it lay outside of the screen");
        assert_eq!((pages.borrow().hidden, &pages.borrow().taken), ("", &vec!["(-1,0) Barfire"]));
        // The way has another node there than the board.
        let two = told(&mut s, &["board", "ifrit", "shifted", "go"]).unwrap_err();
        assert_eq!((two.as_str(), pages.borrow().cp), ("esper: nothing was spent: at (0,1) the board has 'MAG+30 5CP', and the way 'ATK+30 5CP'", 15));
    }

    #[test]
    fn all_espers_are_told_with_the_stones() {
        let all = told(&mut at("BeastTop", 11, 7).0, &[]).unwrap();
        assert_eq!(all, ["Siren 1* lv 11/30, 7 CP", "Ifrit 1* lv 11/30, 7 CP", "stones: 19 Magicite Shard, 3 Red Magicite, 8 Red Megacite, 1 Red Supercite"]);
        let some = told(&mut play(Pages { page: "BeastTop", stuck: true, level: 1, stones: STONES.into(), ..Pages::default() }).0, &[]).unwrap();
        assert_eq!(some[1], "the page of the next one did not open: there may be more");
    }

    #[test]
    fn a_way_is_read_with_its_places() {
        let way = "80 CP, in all 80: (-1,0) Fire 5CP, (-3,-3) Plant Killer (plant killer phys+50%) 30CP from 2*, (5,4) X [Stat Break I] (beast killer+10% (raises the cap)) 350CP";
        assert_eq!(nodes(way).iter().map(|n| n.0).collect::<Vec<_>>(), ["(-1,0)", "(-3,-3)", "(5,4)"]);
        assert_eq!(nodes(way)[0].1, "Fire 5CP");
        assert_eq!((place("-1,0"), place("(2, 3)"), place("fire")), (Some("(-1,0)".into()), Some("(2,3)".into()), None));
        assert!(same("Fire RES 10%", "90CP", "fire+10% res 90CP") && !same("Ice RES 10%", "90CP", "fire+10% res 90CP"));
        assert!(same("Fire", "5CP", "Fire (black magic 3MP; 1 enemy: mag x1.2 fire) 5CP") && !same("Fire", "5CP", "Fire 15CP") && !same("MAG+30", "5CP", "ATK+30 5CP"));
        assert_eq!([30, 40, 60].map(|most| Own { level: 1, most, cp: 0 }.stars()), [1, 2, 3]);
    }
}
