//! What makes units and espers of FFBE ReVision stronger and lies unused. Its save is not on this PC: the level of each one
//! is kept from the last page that showed it.

use super::*;

/// A unit or an esper as its page showed it.
#[derive(Clone, Debug, PartialEq)]
struct Known { esper: bool, name: String, level: u32, most: u32 }

const KNOWN: &str = "grown";

/// "Lvl 60 /60" or "lv 60 /60 hp 1703 ..".
fn level(label: &str) -> Option<(u32, u32)> {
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
    [line(feeds, "ffbe esper feed NAME"), line(ready, "all materials for the next awakening are there")].into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(unused(&agent, 2500), [shiva.clone(), "Terra (lv 22/60): all materials for the next awakening are there".into()]);
        assert_eq!(unused(&agent, 2499), [shiva], "the gil is short");
        assert!(unused(&|q| if q == "stock" { "!nogame\n".into() } else { panic!("{q}") }, 9999).is_empty());
        std::fs::remove_file(cached(KNOWN)).unwrap();
        assert!(unused(&|q| panic!("{q}"), 9999).is_empty(), "no page was open yet");
        // Many are named in part. The first one has no further awakening.
        ["A", "B", "C", "D", "E", "F", "G", "H"].iter().rev().for_each(|n| note(&PAGES[0].replace("Terra", n)));
        let many = unused(&|q| if q == "stock" { "5 Potion\n".into() } else { ["", "gil 0\n1/1 Dew\n", "gil 0\n1/1 Dew\n"].join("--\n") + &"--\ngil 0\n1/1 Dew\n".repeat(5) }, 0);
        assert_eq!(many, ["B (lv 22/60), C (lv 22/60), D (lv 22/60), E (lv 22/60), F (lv 22/60) and 2 more: all materials for the next awakening are there"]);
    }
}
