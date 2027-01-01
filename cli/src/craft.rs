//! `craft`: what can be made with the recipes of the player, and make it, one recipe after the other without a way back to the page
//! of the crafts between them.

use super::*;
use std::collections::BTreeMap;

/// A material: how many are there, and how many one round takes. `item`: not gear or materia, which somebody may wear.
#[derive(Clone, Debug, PartialEq)]
struct Material { has: u32, needs: u32, item: bool, name: String }

/// A recipe as the agent tells it. `button`, `tab`: where its list is; `makes`: how many come of one round.
#[derive(Clone, Debug, PartialEq)]
struct Recipe { button: String, tab: String, name: String, has: u32, makes: u32, gil: u64, materials: Vec<Material> }

/// What the agent says: the gil, and all recipes.
fn read(reply: &str) -> Option<(u64, Vec<Recipe>)> {
    let gil = reply.lines().next()?.strip_prefix("gil ")?.parse().ok()?;
    let material = |m: &str| {
        let (count, rest) = m.split_once(' ')?;
        let ((has, needs), (kind, name)) = (count.split_once('/')?, rest.split_once(' ')?);
        Some(Material { has: has.parse().ok()?, needs: needs.parse().ok().filter(|n| *n > 0)?, item: kind == "20", name: name.into() })
    };
    let recipe = |l: &str| {
        let [button, tab, name, has, makes, gil, ref materials @ ..] = l.split('\t').collect::<Vec<_>>()[..] else { return None };
        let materials = materials.iter().map(|m| material(m)).collect::<Option<_>>()?;
        Some(Recipe { button: button.into(), tab: tab.into(), name: name.into(), has: has.parse().ok()?, makes: makes.parse().ok()?, gil: gil.parse().unwrap_or(0), materials })
    };
    Some((gil, reply.lines().skip(1).map(recipe).collect::<Option<_>>()?))
}

/// What is there to use up, by name, and the gil.
struct Stock { goods: BTreeMap<String, u32>, gil: u64 }

impl Stock {
    /// `keep`: so many of these stay.
    fn new(recipes: &[Recipe], gil: u64, keep: &[(String, u32)]) -> Stock {
        let kept = |name: &str| keep.iter().filter(|k| k.0.eq_ignore_ascii_case(name)).map(|k| k.1).max().unwrap_or(0);
        Stock { goods: recipes.iter().flat_map(|r| &r.materials).map(|m| (m.name.clone(), m.has.saturating_sub(kept(&m.name)))).collect(), gil }
    }
    fn of(&self, m: &Material) -> u32 {
        self.goods.get(&m.name).copied().unwrap_or(0)
    }
    /// How many rounds of a recipe there is enough for.
    fn rounds(&self, r: &Recipe) -> u32 {
        let gil = self.gil.checked_div(r.gil).unwrap_or(u64::MAX).min(999) as u32;
        r.materials.iter().map(|m| self.of(m) / m.needs).fold(gil, u32::min)
    }
    /// What lacks for so many rounds: "3 Silver Ore (has 2 of 5)".
    fn lacks(&self, r: &Recipe, rounds: u32) -> Vec<String> {
        let line = |has: u64, needs: u64, name: &str| (has < needs).then(|| format!("{} {name} (has {has} of {needs})", needs - has));
        let goods = r.materials.iter().filter_map(|m| line(self.of(m).into(), u64::from(m.needs) * u64::from(rounds), &m.name));
        goods.chain(line(self.gil, r.gil * u64::from(rounds), "gil")).collect()
    }
    fn take(&mut self, r: &Recipe, rounds: u32) {
        for m in &r.materials {
            if let Some(has) = self.goods.get_mut(&m.name) {
                *has = has.saturating_sub(m.needs.saturating_mul(rounds));
            }
        }
        self.gil = self.gil.saturating_sub(r.gil * u64::from(rounds));
    }
}

/// What was asked for: names with how many rounds each (None: as many as there is enough for), and what is to be kept.
#[derive(Debug, PartialEq)]
struct Order { wanted: Vec<(String, Option<u32>)>, keep: Vec<(String, u32)> }

/// "Hyper Wrist 2 Potion max keep Iron Ore=10": a name may stand in one word or in several, so the names of the recipes tell
/// where one ends.
fn order(words: &[&str], recipes: &[Recipe]) -> Result<Order, String> {
    let split = words.iter().position(|w| w.eq_ignore_ascii_case("keep")).unwrap_or(words.len());
    let (mut rest, mut wanted) = (&words[..split], Vec::new());
    while !rest.is_empty() {
        let whole = |n: &usize| recipes.iter().any(|r| r.name.eq_ignore_ascii_case(&rest[..*n].join(" ")));
        let Some(n) = (1..=rest.len()).rev().find(whole) else { return Err(unknown(rest, recipes)) };
        let (name, after) = (rest[..n].join(" "), rest.get(n));
        let count = after.and_then(|w| if w.eq_ignore_ascii_case("max") { Some(None) } else { w.parse().ok().map(Some) });
        if count == Some(Some(0)) {
            return Err(format!("{name} 0: how many?"));
        }
        rest = &rest[n + usize::from(count.is_some())..];
        wanted.push((name, count.unwrap_or(Some(1))));
    }
    let (mut keep, mut name) = (Vec::new(), Vec::new());
    for word in words.get(split + 1..).unwrap_or(&[]) {
        let Some((last, n)) = word.rsplit_once('=') else {
            name.push(*word);
            continue;
        };
        name.push(last);
        let (what, n) = (std::mem::take(&mut name).join(" "), n.parse().map_err(|_| format!("keep {word}: a number expected, as Iron Ore=10"))?);
        // A name that no recipe takes would keep nothing.
        if !recipes.iter().flat_map(|r| &r.materials).any(|m| m.name.eq_ignore_ascii_case(&what)) {
            return Err(format!("keep: none of your recipes takes '{what}'"));
        }
        keep.push((what, n));
    }
    match (&wanted[..], &name[..]) {
        (_, [_, ..]) => Err(format!("keep {}: how many? As Iron Ore=10", name.join(" "))),
        ([], _) => Err("craft NAME [N|max] .. [keep MATERIAL=N ..], or craft list".into()),
        _ => Ok(Order { wanted, keep }),
    }
}

fn unknown(words: &[&str], recipes: &[Recipe]) -> String {
    let like = |w: &&str| recipes.iter().filter(|r| r.name.to_lowercase().contains(&w.to_lowercase())).map(|r| r.name.clone()).collect::<Vec<_>>();
    let near = like(&words[0]);
    format!("no recipe '{}' is yours{}", words.join(" "), if near.is_empty() { String::new() } else { format!("; there is {}", near.join(", ")) })
}

/// The rounds of each recipe in the order in which they are made, those of one list together. An error names all that is missing.
fn plan(order: &Order, recipes: &[Recipe], gil: u64) -> Result<Vec<(Recipe, u32)>, String> {
    let (mut stock, mut plan, mut missing) = (Stock::new(recipes, gil, &order.keep), Vec::<(Recipe, u32)>::new(), Vec::new());
    for (name, count) in &order.wanted {
        let Some(r) = recipes.iter().find(|r| r.name.eq_ignore_ascii_case(name)) else { continue };
        if let Some(gear) = r.materials.iter().find(|m| !m.item) {
            missing.push(format!("{}: it uses up {} {}, which somebody may wear: make it by hand", r.name, gear.needs, gear.name));
            continue;
        }
        let rounds = count.unwrap_or_else(|| stock.rounds(r));
        let lacks = stock.lacks(r, rounds.max(1));
        if lacks.is_empty() {
            stock.take(r, rounds);
            match plan.iter_mut().find(|p| p.0 == *r) {
                Some(twice) => twice.1 += rounds,
                None => plan.push((r.clone(), rounds)),
            }
        } else {
            missing.push(format!("{}{}: missing {}", r.name, if rounds > 1 { format!(" {rounds}") } else { String::new() }, lacks.join(", ")));
        }
    }
    if !missing.is_empty() {
        let kept = if order.keep.is_empty() { "" } else { "; what you keep does not count" };
        return Err(format!("nothing was made: {}{kept}", missing.join("; ")));
    }
    // Each list is opened once.
    let lists: Vec<(String, String)> = plan.iter().map(|(r, _)| (r.button.clone(), r.tab.clone())).collect();
    plan.sort_by_key(|(r, _)| (lists.iter().position(|l| l.0 == r.button), lists.iter().position(|l| (&l.0, &l.1) == (&r.button, &r.tab))));
    Ok(plan)
}

/// `craft list [TEXT]`: what can be made now and how often, then what is missing for the rest.
fn list(recipes: &[Recipe], gil: u64, text: &str) -> Vec<String> {
    let (stock, text) = (Stock::new(recipes, gil, &[]), text.to_lowercase());
    let (mut now, mut later) = (Vec::new(), Vec::new());
    for r in recipes {
        let takes = r.materials.iter().map(|m| format!("{} {}{}", m.needs, m.name, if m.item { "" } else { " (gear or materia)" })).collect::<Vec<_>>().join(", ");
        let name = format!("{} (have {})", r.name, r.has);
        let line = match stock.rounds(r) {
            0 => format!("{name}: missing {}", stock.lacks(r, 1).join(", ")),
            n => format!("{name} x{}: {takes}, {} gil each", n * r.makes, r.gil),
        };
        if [&line, &takes].iter().any(|l| l.to_lowercase().contains(&text)) {
            if stock.rounds(r) > 0 { now.push(line) } else { later.push(line) }
        }
    }
    let part = |head: &str, lines: Vec<String>| if lines.is_empty() { Vec::new() } else { [vec![format!("{head}: {}", lines.len())], lines].concat() };
    [part("can be made now", now), part("not now", later)].concat()
}

/// How the scene of a list begins, behind its button.
fn scene(button: &str) -> &'static str {
    match button {
        "createequip" => "CraftRecipeListEquipScene",
        "createability" => "CraftRecipeListMateriaScene",
        "createitem" => "CraftRecipeListItemScene",
        _ => "?",
    }
}

/// Whether this is the row of a recipe: "NEW Hyper Wrist Held 7 ATK +10".
fn is_row(label: &str, name: &str) -> bool {
    label.trim_start_matches('~').trim_start_matches("NEW ").strip_prefix(name).is_some_and(|rest| rest.starts_with(" Held "))
}

fn tap(at: (f32, f32)) -> String {
    format!("m;t {} {}", at.0, at.1)
}

/// The button with this label, also one with "NEW" on it.
fn button(screen: &str, label: &str) -> Option<(f32, f32)> {
    parse_screen(screen).iter().find(|i| i.3.trim_start_matches("NEW ").trim_end_matches(" +selected") == label).map(|i| (i.1, i.2))
}

fn has(screen: &str, label: &str) -> bool {
    parse_screen(screen).iter().any(|i| i.3 == label)
}

/// How many the page says that were made: "Completed 3 .".
fn made(screen: &str, name: &str) -> Option<u32> {
    let items = parse_screen(screen);
    let here = screen.starts_with("CraftCompScene") && items.iter().any(|i| i.3.strip_prefix("You crafted: ") == Some(name)) && has(screen, "ok");
    items.iter().find_map(|i| i.3.strip_prefix("Completed ")?.split(' ').next()?.parse().ok()).filter(|_| here)
}

impl Session {
    /// `craft list [TEXT]`, or `craft NAME [N|max] .. [keep MATERIAL=N ..]`
    pub fn craft(&mut self, words: &[&str]) -> Result<(), String> {
        let reply = self.dev.agent("craft");
        let (gil, recipes) = read(&reply).ok_or_else(|| reply.trim_start_matches('!').trim().to_string()).map_err(|e| if e.is_empty() { "no reply from agent".into() } else { e })?;
        if let ["list", text @ ..] = words {
            let lines = list(&recipes, gil, &text.join(" "));
            lines.iter().for_each(|l| say(l.clone()));
            return if lines.is_empty() { Err("no recipe of yours has this text".into()) } else { Ok(()) };
        }
        let plan = plan(&order(words, &recipes)?, &recipes, gil)?;
        for (n, (recipe, rounds)) in plan.iter().enumerate() {
            let done = |e: String| if n > 0 { format!("{}: {e} (what stands above was made)", recipe.name) } else { format!("{}: {e}", recipe.name) };
            self.make(recipe, *rounds).map_err(done)?;
        }
        Ok(())
    }

    /// Take these steps, and go on as soon as the screen shows this.
    fn tap_for<T>(&mut self, steps: &str, shows: impl Fn(&str) -> Option<T>) -> Option<T> {
        // The page has to stand still for a shorter time than after another tap, as `until` knows what has to be on it.
        let out = self.dev.agent(&format!("{steps};d 60 6000 1500"));
        (self.ran, self.live) = (true, false);
        self.accept(out);
        self.until(shows)
    }

    /// The list with this recipe, from wherever the player is.
    fn craft_list(&mut self, r: &Recipe) -> Result<(), String> {
        let scene = scene(&r.button);
        self.refresh();
        // From the page of a recipe to its list, and from another list to the page before all of them.
        for _ in 0..3 {
            let Some(back) = button(&self.screen, "return").filter(|_| self.screen.starts_with("CraftRecipe") && !self.screen.starts_with(scene)) else { break };
            let before = self.screen.split(' ').next().unwrap_or("").to_string();
            self.tap_for(&tap(back), |s| (!s.starts_with(&before)).then_some(()));
        }
        if !self.screen.starts_with(scene) {
            if !self.screen.starts_with("CraftTopScene") {
                self.travel("craft");
            }
            let into = self.until(|s| button(s, &r.button)).ok_or("the page of the crafts does not open")?;
            self.tap_for(&tap(into), |s| s.starts_with(scene).then_some(())).ok_or("the list of its recipes does not open")?;
        }
        if !has_tab(&self.screen, &r.tab) {
            let tab = self.until(|s| button(s, &r.tab)).ok_or(format!("the list has no tab {}", r.tab))?;
            self.tap_for(&tap(tab), |s| has_tab(s, &r.tab).then_some(())).ok_or(format!("the tab {} does not open", r.tab))?;
        }
        Ok(())
    }

    fn make(&mut self, r: &Recipe, rounds: u32) -> Result<(), String> {
        self.craft_list(r)?;
        self.find_row(|items| items.iter().find(|i| is_row(&i.3, &r.name)).map(|i| (i.1, i.2))).ok_or("the list does not show it: is a filter on?")?;
        // By its label, as only a part of it can be in sight.
        let label = parse_screen(&self.screen).into_iter().find(|i| is_row(&i.3, &r.name)).map(|i| i.3).ok_or("the list has moved")?;
        let at = self.button(label.trim_start_matches('~'));
        let page = |s: &str| s.starts_with("CraftRecipeConfirmScene").then(|| parse_screen(s)).filter(|items| items.iter().any(|i| i.3 == r.name));
        let create = self.tap_for(&tap(at), |s| page(s).and_then(|_| button(s, "create"))).ok_or("its page does not open, or it cannot be made")?;
        // The number first: when the slider does not take it, nothing is pressed.
        let asks = |s: &str| (s.starts_with("CraftRecipeStartConfirmScene") && has(s, "yes") && has(s, "no")).then(|| s.to_string());
        let question = self.tap_for(&format!("num {rounds};{}", tap(create)), asks).ok_or("the game does not ask whether to begin")?;
        if let Some(e) = unusual(&question, r, rounds) {
            if let Some(no) = button(&question, "no") {
                self.tap_for(&tap(no), |s| (!s.starts_with("CraftRecipeStartConfirmScene")).then_some(()));
            }
            return Err(format!("{e}: nothing was made"));
        }
        let yes = button(&question, "yes").ok_or("no yes")?;
        let n = self.tap_for(&tap(yes), |s| made(s, &r.name)).ok_or("it was confirmed, but the page with the result does not show: look at the screen and at bag")?;
        say(format!("{} x{n} made, {} now", r.name, r.has + n));
        let ok = button(&self.screen, "ok").ok_or("the result has no ok")?;
        self.tap_for(&tap(ok), |s| (!s.starts_with("CraftCompScene")).then_some(()));
        Ok(())
    }
}

fn has_tab(screen: &str, tab: &str) -> bool {
    parse_screen(screen).iter().any(|i| i.3.trim_start_matches("NEW ").strip_suffix(" +selected") == Some(tab))
}

/// Why the question before the start is not the one that was meant: it names all that will be used up.
fn unusual(question: &str, r: &Recipe, rounds: u32) -> Option<String> {
    let items = parse_screen(question);
    if items.iter().any(|i| i.3.to_lowercase().contains("lapis")) {
        return Some("the game asks for lapis".into());
    }
    let uses = |m: &Material| match m.needs * rounds {
        1 => has(question, &m.name),
        n => has(question, &format!("{} x {n}", m.name)),
    };
    let wrong = r.materials.iter().find(|m| !uses(m));
    wrong.map(|m| format!("the game does not ask for {} {}", m.needs * rounds, m.name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{game, SAID};
    use std::cell::RefCell;

    const RECIPES: &str = "gil 9000\n\
        createitem\trecovery\tPotion\t17\t1\t20\t9/1 20 Water Cryst\t30/1 20 Life Orb\n\
        createequip\tarmor\tGolden Vest\t1\t1\t720\t2/1 21 Mythril Plate\t71/10 20 Gold Ore\n\
        createequip\taccessory\tPower Wrist\t11\t1\t40\t26/3 20 Quality Stone\t25/5 20 Iron Ore\n\
        createequip\taccessory\tHyper Wrist\t7\t1\t200\t26/5 20 Quality Stone\t25/8 20 Iron Ore\n\
        createability\tspecial\tSteal\t1\t1\t1000\t44/8 20 Wind Cryst\t0/1 20 Alcryst\n";

    fn planned(words: &str) -> Result<Vec<String>, String> {
        let (gil, recipes) = read(RECIPES).unwrap();
        let words: Vec<&str> = words.split(' ').collect();
        plan(&order(&words, &recipes)?, &recipes, gil).map(|p| p.iter().map(|(r, n)| format!("{} {n}", r.name)).collect())
    }

    #[test]
    fn all_that_is_missing_is_named_before_anything_is_made() {
        assert_eq!(planned("Hyper Wrist 2 potion power wrist").unwrap(), ["Hyper Wrist 2", "Power Wrist 1", "Potion 1"], "those of one list together");
        assert_eq!(planned("Potion 2 Hyper Wrist Potion 3").unwrap(), ["Potion 5", "Hyper Wrist 1"], "all of one thing at once");
        assert_eq!(planned("Hyper Wrist 2 Power Wrist 2 Steal").unwrap_err(), "nothing was made: Power Wrist 2: missing 1 Iron Ore (has 9 of 10); Steal: missing 1 Alcryst (has 0 of 1)");
        assert_eq!(planned("Potion max").unwrap(), ["Potion 9"]);
        assert_eq!(planned("Hyper Wrist max keep Iron Ore=10 Life Orb=3").unwrap(), ["Hyper Wrist 1"]);
        assert_eq!(planned("Hyper Wrist 2 keep Iron Ore=10").unwrap_err(), "nothing was made: Hyper Wrist 2: missing 1 Iron Ore (has 15 of 16); what you keep does not count");
        assert!(planned("Golden Vest").unwrap_err().contains("uses up 1 Mythril Plate, which somebody may wear"));
        assert_eq!(planned("Wrist").unwrap_err(), "no recipe 'Wrist' is yours; there is Power Wrist, Hyper Wrist");
        assert!(planned("Potion 46").unwrap_err().contains("37 Water Cryst (has 9 of 46)"));
        assert!(planned("Potion 0").is_err() && planned("Potion keep Iron Ores=1").is_err() && planned("Potion keep Iron Ore").is_err() && planned("keep Iron Ore=1").is_err());
        assert!(read("gil 1\ncreateitem\tx").is_none());
    }

    #[test]
    fn the_list_tells_what_can_be_made_and_what_is_missing() {
        let (gil, recipes) = read(RECIPES).unwrap();
        assert_eq!(list(&recipes, gil, "wrist"), ["can be made now: 2", "Power Wrist (have 11) x5: 3 Quality Stone, 5 Iron Ore, 40 gil each", "Hyper Wrist (have 7) x3: 5 Quality Stone, 8 Iron Ore, 200 gil each"]);
        assert_eq!(list(&recipes, gil, "alcryst"), ["not now: 1", "Steal (have 1): missing 1 Alcryst (has 0 of 1)"]);
    }

    /// The pages of the crafts as FFBE ReVision showed them; `asks`: one more line in its question. Where each tap goes is its state.
    fn crafts(asks: &'static str) -> impl Fn(&str) -> String {
        let (at, tab, what) = (RefCell::new("CraftTopScene"), RefCell::new("weapon"), RefCell::new((String::new(), 1)));
        let screen = |scene: &str, items: &[String]| format!("{scene} 900 1600\n{}", items.iter().enumerate().map(|(n, l)| format!("{n} {} {} {l}\n", 100 + n, 200 + 50 * n)).collect::<String>());
        let text = |l: &str| l.to_string();
        move |cmd: &str| {
            if cmd == "craft" {
                return RECIPES.into();
            }
            let page = || {
                let (name, n) = what.borrow().clone();
                let takes = match &*name {
                    "Hyper Wrist" => [("Quality Stone", 5), ("Iron Ore", 8)],
                    "Power Wrist" => [("Quality Stone", 3), ("Iron Ore", 5)],
                    _ => [("Water Cryst", 1), ("Life Orb", 1)],
                };
                let takes = takes.map(|(what, of)| if of * n == 1 { text(what) } else { format!("{what} x {}", of * n) });
                match *at.borrow() {
                    "CraftTopScene" => screen("CraftTopScene", &["return", "Craft", "NEW createequip", "createability", "createitem"].map(text)),
                    "CraftRecipeListEquipScene" => {
                        let mut all = vec![text("return"), text("Forge Order HP")];
                        all.extend(["weapon", "armor", "accessory"].map(|t| format!("NEW {t}{}", if t == *tab.borrow() { " +selected" } else { "" })));
                        all.extend(if *tab.borrow() == "accessory" { vec![text("Power Wrist Held 11 ATK +5"), text("NEW Hyper Wrist Held 7 Insufficient Materials ATK +10")] } else { Vec::new() });
                        screen("CraftRecipeListEquipScene", &all)
                    }
                    "CraftRecipeListItemScene" => screen("CraftRecipeListItemScene", &["return", "Synthesize", "recovery +selected", "other", "~Potion Held 17 Restore HP"].map(text)),
                    "CraftRecipeConfirmScene" => screen("CraftRecipeConfirmScene", &[text("~return"), text("Forge"), name, text("accessory Held 7"), text("arrow_large_l"), text("return"), text("create")]),
                    "CraftRecipeStartConfirmScene" => screen("CraftRecipeStartConfirmScene", &[vec![text("Start crafting?")], takes.to_vec(), vec![text(asks), text("no"), text("yes")]].concat()),
                    "CraftCompScene" => screen("CraftCompScene", &[text("~return"), text("Forge"), format!("You crafted: {name}"), format!("Completed {n} ."), name, text("ok")]),
                    other => panic!("{other}"),
                }
            };
            let screen = page();
            for step in cmd.split(';') {
                let words: Vec<&str> = step.split(' ').collect();
                match words[..] {
                    ["num", n] => what.borrow_mut().1 = n.parse().unwrap(),
                    ["t", x, y] => {
                        let label = parse_screen(&screen).into_iter().find(|i| (i.1, i.2) == (x.parse().unwrap(), y.parse().unwrap())).expect("nothing there").3;
                        let list = || if what.borrow().0 == "Potion" { "CraftRecipeListItemScene" } else { "CraftRecipeListEquipScene" };
                        let to = match label.trim_start_matches(['~', 'N', 'E', 'W', ' ']) {
                            "createequip" => "CraftRecipeListEquipScene",
                            "createitem" => "CraftRecipeListItemScene",
                            "return" => if at.borrow().starts_with("CraftRecipeList") { "CraftTopScene" } else { list() },
                            "ok" | "no" => list(),
                            "accessory" => { *tab.borrow_mut() = "accessory"; "CraftRecipeListEquipScene" }
                            row if row.contains(" Held ") => { *what.borrow_mut() = (row.split(" Held ").next().unwrap().into(), 1); "CraftRecipeConfirmScene" }
                            "create" => "CraftRecipeStartConfirmScene",
                            "yes" => "CraftCompScene",
                            other => panic!("tapped {other}"),
                        };
                        *at.borrow_mut() = to;
                    }
                    _ => {}
                }
            }
            page()
        }
    }

    #[test]
    fn two_recipes_of_one_list_are_made_without_a_way_back() {
        SAID.take();
        let (mut s, asked) = game("", crafts("Gil needed 600"));
        s.craft(&["Hyper Wrist", "2", "Power Wrist"]).unwrap();
        assert_eq!(SAID.take(), ["Hyper Wrist x2 made, 9 now", "Power Wrist x1 made, 12 now"]);
        let taps: Vec<String> = asked.borrow().iter().filter(|c| c.contains(";t ")).cloned().collect();
        assert_eq!(taps.len(), 10, "the list, its tab, and four for each recipe: {taps:?}");
        assert!(!asked.borrow().iter().any(|c| c.contains("to craft")), "the page was open already");
        assert!(s.screen.starts_with("CraftRecipeListEquipScene"));
    }

    #[test]
    fn another_list_is_reached_by_the_page_before_all_of_them() {
        SAID.take();
        let (mut s, asked) = game("", crafts(""));
        s.craft(&["Power", "Wrist", "Potion", "Hyper", "Wrist"]).unwrap();
        assert_eq!(SAID.take(), ["Power Wrist x1 made, 12 now", "Hyper Wrist x1 made, 8 now", "Potion x1 made, 18 now"], "the lists are opened once each");
        assert!(!asked.borrow().iter().any(|c| c.contains("to craft")));
        // From the page of a recipe that the player has open.
        let (mut s, _) = game("", crafts(""));
        s.craft_list(&read(RECIPES).unwrap().1[0]).unwrap();
        let row = s.button("Potion");
        s.tap_for(&tap(row), |s| s.starts_with("CraftRecipeConfirmScene").then_some(())).unwrap();
        s.craft(&["Power Wrist"]).unwrap();
        assert!(s.screen.starts_with("CraftRecipeListEquipScene"));
    }

    #[test]
    fn nothing_is_confirmed_when_the_game_asks_for_something_else() {
        let (mut s, asked) = game("", crafts("Use 50 Lapis?"));
        assert_eq!(s.craft(&["Hyper Wrist"]).unwrap_err(), "Hyper Wrist: the game asks for lapis: nothing was made");
        assert!(s.screen.starts_with("CraftRecipeListEquipScene"), "it said no");
        assert!(asked.borrow().iter().any(|c| c.contains("t 104 400")) && !asked.borrow().iter().any(|c| c.contains("t 105 450")), "no, and not yes");
        let (_, recipes) = read(RECIPES).unwrap();
        let question = "CraftRecipeStartConfirmScene 900 1600\n0 1 1 Quality Stone x 5\n1 1 2 Iron Ore x 16\n";
        assert_eq!(unusual(question, &recipes[3], 1).unwrap(), "the game does not ask for 8 Iron Ore");
    }

    #[test]
    fn a_missing_material_ends_it_before_any_tap() {
        let (mut s, asked) = game("", crafts(""));
        assert!(s.craft(&["Steal"]).unwrap_err().contains("missing 1 Alcryst (has 0 of 1)"));
        assert_eq!(*asked.borrow(), ["craft"]);
    }
}
