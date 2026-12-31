//! `gear` and `party`: the units of a party with their gear and espers. Each is changed by its place, 1 to 5 from the left,
//! and checked by its name.

use super::*;

/// The name of the page that is open: "UnitTopScene".
fn page(screen: &str) -> &str {
    screen.split(' ').next().unwrap_or("")
}

/// How the page of a party names it: "Party 3" or "Arena1".
fn party_name(which: &str) -> Result<String, String> {
    let number = |s: &str| s.parse::<u32>().ok().filter(|n| (1..100).contains(n));
    match which.to_lowercase().strip_prefix("arena") {
        Some(n) => Some(format!("Arena{}", if n.is_empty() { "1" } else { n })).filter(|_| n.is_empty() || number(n).is_some()),
        None => number(which).map(|n| format!("Party {n}")),
    }.ok_or(format!("no party '{which}': a number or arena expected"))
}

fn party_number(name: &str) -> Option<u32> {
    name.strip_prefix("Party ").or(name.strip_prefix("Arena"))?.parse().ok()
}

/// The party that is open, and its number.
fn open_party(items: &Items) -> Option<(String, u32)> {
    items.iter().find_map(|i| Some((i.3.clone(), party_number(&i.3)?)))
}

/// A place of the party on its page: who stands there, and the esper below, each with the point to tap.
#[derive(Clone, Debug, PartialEq)]
struct Place { at: (f32, f32), who: Option<(String, u32)>, esper: Option<((f32, f32), String)> }

impl Place {
    fn text(&self) -> String {
        let who = self.who.as_ref().map_or("empty".into(), |(name, level)| format!("{name} lv {level}"));
        self.esper.as_ref().map_or(who.clone(), |e| format!("{who}, {}", e.1))
    }
}

/// "Edgar lv 60", also "~Edgar lv 60", and with the mark of a party "Edgar lv party 60" or "Edgar party lv 60".
fn unit_of(label: &str) -> Option<(String, u32)> {
    let label = label.replacen(" party", "", 1);
    let (name, level) = label.rsplit_once(" lv ")?;
    Some((name.trim_start_matches('~').to_string(), level.parse().ok()?))
}

/// The five places between the arrows of the page.
fn places(screen: &str) -> Option<Vec<Place>> {
    let items = parse_screen(screen);
    let (w, _) = frame(screen).filter(|_| screen.starts_with("UnitTop"))?;
    let y = items.iter().find(|i| i.3 == "mini_arrow_r")?.2;
    let place = |n: usize| {
        let middle = w * (0.1 + 0.1955 * n as f32);
        let here = |from: f32, to: f32| items.iter().filter(move |i| (i.1 - middle).abs() < 0.095 * w && (from..to).contains(&((i.2 - y) / w)));
        let unit = here(-0.1, 0.1).find_map(|i| Some(((i.1, i.2), unit_of(&i.3)?)));
        let empty = || here(-0.2, 0.2).find(|i| i.3 == "empty slot").map(|i| (i.1, i.2));
        let esper = here(0.17, 0.32).find(|i| i.3.starts_with(char::is_alphabetic) && !["lv", "leader"].contains(&i.3.as_str()));
        let (at, who) = unit.map(|(at, who)| (at, Some(who))).or_else(|| Some((empty()?, None)))?;
        Some(Place { at, who, esper: esper.map(|i| ((i.1, i.2), i.3.trim_end_matches(" lv").into())) })
    };
    (0..5).map(place).collect()
}

/// What the game asks before it takes everything off, what it tells about pieces that two units of a party had, and what it asks
/// before it takes something from another unit, or gives a unit a piece twice.
const ALL_OFF: &str = "removed from the unit";
const SAME: &str = "the following equipment has been removed";
const TAKEN: &str = "by the unit above";
const TWICE: &str = "equipping multiples of this item";

const SLOTS: [&str; 6] = ["rhand", "lhand", "head", "body", "acc1", "acc2"];
const STATS: [&str; 6] = ["hp", "mp", "atk", "def", "mag", "spr"];

/// How the page for the best gear names the slots.
fn button_of(slot: &str) -> &str {
    match slot {
        "rhand" => "handr",
        "lhand" => "handl",
        other => other,
    }
}

/// What `gear` does with a place: `how` is a stat, keep, or bare; then single pieces.
#[derive(Clone, Debug, PartialEq)]
struct Order { place: usize, how: String, pieces: Vec<(String, String)> }

/// "3=atk head=Red Cap": a word without "=" goes on with the value before it. The key may be what `keys` takes.
fn pairs<'a>(words: &[&'a str], keys: &dyn Fn(&str) -> bool) -> Result<Vec<(&'a str, String)>, String> {
    let mut all: Vec<(&str, String)> = Vec::new();
    for word in words.iter().flat_map(|w| w.split_whitespace()) {
        match word.split_once('=').filter(|(key, _)| keys(key)) {
            Some((key, value)) => all.push((key, value.into())),
            None if word.contains('=') => return Err(format!("'{word}' is not understood")),
            None => {
                let last = &mut all.last_mut().ok_or(format!("'{word}' does not say for which place"))?.1;
                *last = format!("{last} {word}").trim().into();
            }
        }
    }
    match all.iter().find(|p| p.1.is_empty()) {
        Some((key, _)) => Err(format!("{key}= what?")),
        None => Ok(all),
    }
}

fn place_number(key: &str) -> Option<usize> {
    key.parse().ok().filter(|n| (1..=5).contains(n))
}

fn orders(words: &[&str]) -> Result<Vec<Order>, String> {
    let is_slot = |k: &str| k == "materia" || SLOTS.contains(&k);
    let mut all: Vec<Order> = Vec::new();
    for (key, value) in pairs(words, &|k| place_number(k).is_some() || is_slot(k))? {
        if let Some(place) = place_number(key) {
            if !STATS.contains(&value.as_str()) && !["keep", "bare"].contains(&value.as_str()) {
                return Err(format!("{place}={value}: one of {}, keep, or bare expected", STATS.join(", ")));
            }
            if all.iter().any(|o| o.place == place) {
                return Err(format!("place {place} is named twice"));
            }
            all.push(Order { place, how: value, pieces: Vec::new() });
        } else {
            let pieces = &mut all.last_mut().ok_or(format!("{key}={value}: for which place? As 3=atk {key}={value}"))?.pieces;
            if pieces.iter().any(|p| p.0 == key && (key != "materia" || p.1.eq_ignore_ascii_case(&value))) {
                return Err(format!("{key}={value}: {key} is named twice for one place"));
            }
            pieces.push((key.into(), value));
        }
    }
    Ok(all)
}

/// Name and level on the page of a unit, "No. 178 Miyuki" and "lv 60 /60 hp ..".
fn whose_gear(screen: &str) -> Option<(String, u32)> {
    let items = parse_screen(screen);
    let name = items.iter().find_map(|i| Some(i.3.strip_prefix("No. ")?.split_once(' ')?.1.to_string()))?;
    let level = items.iter().find_map(|i| grow::level(&i.3))?.0;
    Some((name, level)).filter(|_| page(screen).contains("UnitDetail"))
}

/// The rows of gear on the page of a unit by slot, with the point to tap: "head Leather Hat cap DEF +1".
fn worn(screen: &str) -> Vec<(&'static str, (f32, f32), String)> {
    let (mut all, mut acc) = (Vec::new(), ["acc1", "acc2"].into_iter());
    // Also the rows of the list to choose from can say "accessory".
    for i in parse_screen(screen).into_iter().filter(|_| page(screen).contains("UnitDetail")) {
        let first = i.3.split(' ').next().unwrap_or("");
        let slot = match first {
            "bothhand" => Some("rhand"),
            _ if first != "equipment" && i.3.split(' ').any(|w| w == "accessory") => acc.next(),
            _ => SLOTS[..4].iter().copied().find(|s| *s == first && i.3.contains(' ')),
        };
        all.extend(slot.map(|s| (s, (i.1, i.2), i.3)));
    }
    all
}

/// The row of this piece in this slot on the page of a unit, when it is on.
fn wears(screen: &str, slot: &str, name: &str) -> Option<String> {
    worn(screen).into_iter().find(|w| w.0 == slot && name_of(&w.2).eq_ignore_ascii_case(name)).map(|w| w.2)
}

/// "head Leather Hat cap DEF +1" as "Leather Hat DEF +1".
fn piece(row: &str) -> String {
    let words: Vec<&str> = row.split(' ').skip(usize::from(row.starts_with(|c: char| c.is_lowercase()))).collect();
    let stats = words.iter().position(|w| STATS.iter().any(|s| *w == s.to_uppercase())).unwrap_or(words.len());
    let kind = stats.checked_sub(1).filter(|k| *k > 0 && words[*k].chars().all(|c| c.is_ascii_lowercase()));
    words.iter().enumerate().filter(|(i, _)| Some(*i) != kind).map(|w| *w.1).collect::<Vec<_>>().join(" ")
}

/// The name in such a row, without what it gives.
fn name_of(row: &str) -> String {
    let piece = piece(row);
    let end = piece.split(' ').take_while(|w| !STATS.iter().any(|s| *w == s.to_uppercase())).map(|w| w.len() + 1).sum::<usize>();
    let name = piece.get(..end.saturating_sub(1)).unwrap_or(&piece);
    name.strip_suffix(" accessory").unwrap_or(name).to_string()
}

/// Whether a row of the lists is this piece or materia: "Mythril Axe axe Mythril Axe X1 Not equippable. (worn by Edgar)", in
/// another view "Celestite Rod rod MAG +190", or "ATK +10% Boost ATK by 10% X1".
fn is_row_of(label: &str, name: &str, materia: bool) -> bool {
    let begins = |text: &str| text.get(..name.len()).is_some_and(|t| t.eq_ignore_ascii_case(name));
    let Some(rest) = label.get(name.len()..).filter(|_| begins(label)).and_then(|r| r.strip_prefix(' ')) else { return false };
    let (word, after) = rest.split_once(' ').unwrap_or((rest, ""));
    // Its kind, and then its name again, what it gives, or how many there are: else the name goes on.
    let kind = !word.is_empty() && word.chars().all(|c| c.is_ascii_lowercase());
    let rest = if kind { after } else { rest };
    let next = rest.split(' ').next().unwrap_or("");
    let ends = kind && rest.is_empty() || rest.starts_with(WORN.trim_start()) || begins(rest) || STATS.iter().any(|s| *next == s.to_uppercase()) || next.strip_prefix('X').is_some_and(|n| n.parse::<u32>().is_ok());
    (materia || ends) && !label.contains("Not equippable")
}

/// A label without its mark, and whether it is chosen.
fn marked(label: &str) -> (&str, bool) {
    label.strip_suffix(" +selected").map_or((label.trim_end_matches(" +unselected"), false), |l| (l, true))
}

/// What to tap next on the page for the best gear, so that these slots and this stat are chosen and nothing else, above all no
/// materia and no vision card.
fn to_mark(items: &Items, slots: &[&str], stat: &str) -> Option<(f32, f32)> {
    let wrong = |i: &&(usize, f32, f32, String)| {
        let (name, on) = marked(&i.3);
        // Of the stats one is always on: another one goes off by itself.
        if name == stat || slots.contains(&name) { !on } else { on && !STATS.contains(&name) }
    };
    items.iter().find(wrong).map(|i| (i.1, i.2))
}

impl Session {
    /// The page of the units of a party.
    fn open_team(&mut self, which: &str) -> Result<Vec<Place>, String> {
        let wanted = party_name(which)?;
        self.refresh();
        self.back_to_team();
        if !self.screen.starts_with("UnitTop") {
            self.travel("unit");
        }
        // The parties for the arena are behind a button.
        let (other, switch) = if wanted.starts_with("Arena") { ("Party ", "arena_party") } else { ("Arena", "normal_party") };
        let of_team = |s: &str| open_party(&parse_screen(s)).filter(|_| s.starts_with("UnitTop"));
        let open = self.until(of_team).ok_or("the page of the units does not open")?;
        if open.0.starts_with(other) {
            self.press(switch);
            self.until(|s| of_team(s).filter(|p| !p.0.starts_with(other))).ok_or("the other parties do not open")?;
        }
        for _ in 0..30 {
            let (name, number) = open_party(&parse_screen(&self.screen)).ok_or("the page does not tell which party it is")?;
            if name == wanted {
                return self.until(places).ok_or("the page does not show the units".into());
            }
            self.press(if Some(number) < party_number(&wanted) { "mini_arrow_r" } else { "mini_arrow_l" });
            self.until(|s| of_team(s).filter(|p| p.0 != name)).ok_or(format!("the page stays at {name}"))?;
        }
        Err(format!("there is no {wanted}"))
    }

    /// From the pages of a unit back to that of the party.
    fn back_to_team(&mut self) {
        for _ in 0..4 {
            if !["UnitDetail", "UnitMenu", "UnitChange", "BeastChange", "ChangeEquipList", "ChangeMateriaList"].iter().any(|p| page(&self.screen).contains(p)) {
                break;
            }
            self.push(Step::Key(4));
            self.flush();
        }
    }

    fn team(&mut self) -> Result<Vec<Place>, String> {
        self.back_to_team();
        self.until(places).ok_or("the page of the party does not come back".into())
    }

    /// `gear N [PLACE=HOW [SLOT=NAME ..]] ..`
    pub fn gear(&mut self, words: &[&str]) -> Result<(), String> {
        let [which, rest @ ..] = words else { return Err("gear: which party? A number or arena".into()) };
        let mut orders = orders(rest)?;
        let team = self.open_team(which)?;
        if orders.is_empty() {
            orders = (1..=5).filter(|n| team[n - 1].who.is_some()).map(|place| Order { place, how: "keep".into(), pieces: Vec::new() }).collect();
        }
        let who = |place: usize| team[place - 1].who.clone().ok_or(format!("place {place} is empty"));
        orders.iter().try_for_each(|o| who(o.place).map(|_| ()))?;
        let kept: Vec<(String, u32)> = orders.iter().filter(|o| o.how == "keep").filter_map(|o| who(o.place).ok()).collect();
        let named = |o: &Order| format!("{} {}", o.place, team[o.place - 1].who.as_ref().map_or(String::new(), |(name, level)| format!("{name} lv {level}")));
        let told = |o: &Order, e: String| format!("{}: {e}", named(o));
        // First what comes off, so that it is free for all. Then what was named, for all of them: else the best gear of one could
        // be the piece of another.
        let (mut given, mut open) = (Vec::new(), 0);
        for o in orders.iter().filter(|o| o.how == "bare") {
            self.open_gear(&mut open, o.place, &who(o.place)?).and_then(|()| self.strip()).map_err(|e| told(o, e))?;
        }
        for o in orders.iter().filter(|o| !o.pieces.is_empty()) {
            let unit = who(o.place)?;
            self.open_gear(&mut open, o.place, &unit).and_then(|()| self.named_gear(o, &unit, &kept, &mut given)).map_err(|e| told(o, e))?;
        }
        for o in &orders {
            self.open_gear(&mut open, o.place, &who(o.place)?).and_then(|()| self.other_gear(o)).map_err(|e| told(o, e))?;
            let all: Vec<String> = worn(&self.screen).iter().map(|w| piece(&w.2)).collect();
            let stats = parse_screen(&self.screen).into_iter().find_map(|i| Some(i.3.split_once(" hp ")?.1.to_string())).unwrap_or_default();
            say(format!("{}: hp {stats} | {}", named(o), all.join(", ")));
        }
        self.team().map(|_| ())
    }

    /// The page with the gear of a unit of the open party. `open`: the place whose page is open already, 0 for none.
    fn open_gear(&mut self, open: &mut usize, place: usize, unit: &(String, u32)) -> Result<(), String> {
        if std::mem::replace(open, place) == place {
            return Ok(());
        }
        let at = self.team()?[place - 1].at;
        self.tap(at);
        self.until(|s| page(s).contains("UnitMenu").then_some(())).ok_or("its menu does not open")?;
        self.press("equip");
        let shown = self.until(whose_gear).ok_or("its page does not open")?;
        if shown != *unit {
            return Err(format!("the page of {} lv {} opened", shown.0, shown.1));
        }
        self.tab("equipment")
    }

    /// Take everything off, on the page of a unit.
    fn strip(&mut self) -> Result<(), String> {
        self.press("remove_all");
        self.until(|s| page(s).contains("RemoveEquipMenu").then_some(())).ok_or("the choice of what to take off does not open")?;
        self.press("owneqp_remove");
        self.answer(&[ALL_OFF], whose_gear).map(|_| ())
    }

    /// Put on what was named. Who has got a piece by name, `given`, keeps it.
    fn named_gear(&mut self, o: &Order, unit: &(String, u32), kept: &[(String, u32)], given: &mut Vec<(String, (String, u32))>) -> Result<(), String> {
        for (slot, name) in &o.pieces {
            let same = |g: &str| if slot == "materia" { is_row_of(&format!("{g} "), name, true) } else { g.eq_ignore_ascii_case(name) };
            let has_it = given.iter().filter(|g| same(&g.0)).map(|g| g.1.clone());
            let on = self.put_on(slot, name, &kept.iter().cloned().chain(has_it).collect::<Vec<_>>())?;
            given.push((on, unit.clone()));
        }
        Ok(())
    }

    /// The best free gear in all slots for which nothing was named, when a stat was. What was named has to be on in the end.
    fn other_gear(&mut self, o: &Order) -> Result<(), String> {
        if STATS.contains(&o.how.as_str()) {
            let named = |slot: &str| o.pieces.iter().any(|p| p.0 == slot);
            // A weapon for both hands would come off for a piece in the left one.
            let both = named("rhand") && parse_screen(&self.screen).iter().any(|i| i.3.starts_with("bothhand "));
            let slots: Vec<&str> = SLOTS.iter().filter(|s| !named(s) && !(both && **s == "lhand")).map(|s| button_of(s)).collect();
            self.best_gear(&slots, &o.how)?;
        }
        // A weapon for both hands takes the other piece off, and the last piece that allows a unit to wear another one can go.
        match o.pieces.iter().find(|(slot, name)| slot != "materia" && wears(&self.screen, slot, name).is_none()) {
            Some((_, name)) => Err(format!("{name} came off again when the other slots got their gear")),
            None => Ok(()),
        }
    }

    /// A tab on the page of a unit.
    fn tab(&mut self, name: &str) -> Result<(), String> {
        let shows = |s: &str| if name == "ability" { s.contains(" materia ") } else { !worn(s).is_empty() };
        if !shows(&self.screen) {
            self.press(name);
        }
        self.until(|s| shows(s).then_some(())).ok_or(format!("the tab {name} does not open"))
    }

    /// Put on the best free gear for a stat.
    fn best_gear(&mut self, slots: &[&str], stat: &str) -> Result<(), String> {
        self.press("strongest");
        self.until(|s| page(s).contains("EquipStrongest").then_some(())).ok_or("the page for the best gear does not open")?;
        for _ in 0..30 {
            let Some(at) = to_mark(&parse_screen(&self.screen), slots, stat) else { break };
            self.tap(at);
        }
        let items = parse_screen(&self.screen);
        if to_mark(&items, slots, stat).is_some() || !items.iter().any(|i| marked(&i.3) == (stat, true)) {
            self.press("cancel");
            return Err(format!("the page for the best gear does not take {stat}"));
        }
        self.press("decide");
        self.answer(&[TWICE, SAME], whose_gear).map(|_| ())
    }

    /// Until this shows. A question that has one of these words is answered with yes. Any other one is for the player, above
    /// all about lapis, or about a vision card when not everything was to be taken off.
    pub fn answer<T>(&mut self, about: &[&str], shows: impl Fn(&str) -> Option<T>) -> Result<T, String> {
        for _ in 0..12 {
            if let Some(it) = shows(&self.screen) {
                return Ok(it);
            }
            if !["Confirm", "Warning"].iter().any(|p| page(&self.screen).contains(p)) {
                self.look_again();
                continue;
            }
            let words = parse_screen(&self.screen).into_iter().map(|i| i.3).filter(|l| !["~return", "yes", "no"].contains(&l.as_str())).collect::<Vec<_>>().join(" ");
            let lower = words.to_lowercase();
            if !about.iter().any(|a| lower.contains(a)) || lower.contains("lapis") || lower.contains("vision card") && about != [ALL_OFF] {
                return Err(format!("a question that is yours to answer: {words}"));
            }
            if lower.contains(SAME) {
                say(words);
            }
            self.press("yes");
        }
        Err("the page after it does not open: see the screen".into())
    }

    /// Put one piece into a slot; gives its whole name. Tells what came off for it in the other slots.
    fn put_on(&mut self, slot: &str, name: &str, kept: &[(String, u32)]) -> Result<String, String> {
        let materia = slot == "materia";
        let before = worn(&self.screen);
        // The row on the page of the unit, when it is on.
        let on = |s: &str| if materia {
            parse_screen(s).into_iter().find_map(|i| Some(i.3.strip_prefix("materia ")?.to_string()).filter(|m| is_row_of(&format!("{m} "), name, true)))
        } else {
            wears(s, slot, name)
        };
        if materia {
            self.tab("ability")?;
        }
        if on(&self.screen).is_none() {
            let free = || parse_screen(&self.screen).into_iter().find(|i| i.3 == "materia Empty").map(|i| (i.1, i.2));
            let at = if materia { free() } else { before.iter().find(|w| w.0 == slot).map(|w| w.1) };
            self.tap(at.ok_or(format!("it has no free place for {name}"))?);
            self.until(|s| ["ChangeEquipList", "ChangeMateriaList"].iter().any(|p| s.starts_with(p)).then_some(())).ok_or(format!("the list for {slot} does not open"))?;
            // A long list takes its time: a free copy where it opens is enough. The name of a materia may fit several.
            let spare = |l: &String| is_row_of(l, name, false) && !l.contains(WORN);
            let near = if materia { None } else { self.all_rows().into_iter().map(|i| i.3).find(spare) };
            let fits: Vec<String> = near.map_or_else(|| self.whole_list(|l| is_row_of(l, name, materia)), |free| vec![free]);
            // The list does not tell where the name of a materia ends.
            let bare = |l: &String| l.split(WORN).next().and_then(|l| l.rsplit_once(" X")).map_or(l.clone(), |r| r.0.to_string());
            if let Some(other) = fits.iter().find(|l| materia && bare(l) != bare(&fits[0])) {
                return Err(format!("several materia begin with '{name}', say more of its name: {}; {}", bare(&fits[0]), bare(other)));
            }
            // A free one before one that is worn, and last that of somebody who may keep it: the list tells only his name.
            let keeper = |l: &str| kept.iter().any(|k| l.contains(&format!("{WORN}{})", k.0)));
            let best = fits.iter().min_by_key(|l| (l.contains(WORN), keeper(l))).ok_or(format!("there is no {name} that it can wear"))?;
            let at = self.find_row(|items| items.iter().find(|i| i.3 == *best).map(|i| (i.1, i.2))).ok_or(format!("the row of {name} does not come into view"))?;
            self.tap(at);
            let asks = |s: &str| ["Warning", "Confirm"].iter().any(|p| page(s).contains(p));
            self.until(|s| (asks(s) || on(s).is_some()).then_some(())).ok_or(format!("{name} was chosen, but it is not on: see the screen"))?;
            // A second copy is asked about too, maybe before the question whose it is.
            self.answer(&[TWICE], |s| (page(s).contains("Warning") || on(s).is_some()).then_some(()))?;
            let owner = parse_screen(&self.screen).into_iter().find_map(|i| unit_of(&i.3)).filter(|_| page(&self.screen).contains("Warning"));
            if let Some(o) = owner.as_ref().filter(|o| kept.contains(o)) {
                self.press("no");
                return Err(format!("{name} is worn by {}, who keeps it", o.0));
            }
            if owner.is_none() && !kept.is_empty() && page(&self.screen).contains("Warning") && self.screen.to_lowercase().contains(TAKEN) {
                self.press("no");
                return Err(format!("the game does not tell clearly from whom {name} would be taken, and somebody keeps his gear: it stays"));
            }
            self.answer(&[TAKEN, TWICE], &on)?;
            if let Some((who, level)) = owner {
                say(format!("{name} is taken from {who} lv {level}"));
            }
        }
        let name = on(&self.screen).filter(|_| materia).unwrap_or(name.into());
        self.tab("equipment")?;
        let gone = |b: &&(&str, (f32, f32), String)| b.0 != slot && !b.2.ends_with("Empty") && !worn(&self.screen).iter().any(|w| (w.0, &w.2) == (b.0, &b.2));
        let lost: Vec<String> = before.iter().filter(gone).map(|b| piece(&b.2)).collect();
        match (lost.is_empty(), materia) {
            (false, true) => return Err(format!("{name} is on, but this is gone from another slot: {}", lost.join(", "))),
            (false, false) => say(format!("{name} is on, but this is gone from another slot: {}", lost.join(", "))),
            (true, true) => say(format!("{name} is on")),
            (true, false) => {}
        }
        Ok(name)
    }

    /// `party N [PLACE=UNIT[ lv L]] .. [esper PLACE=ESPER ..]`
    pub fn party(&mut self, words: &[&str]) -> Result<(), String> {
        let [which, rest @ ..] = words else { return Err("party: which one? A number or arena".into()) };
        let (units, espers) = rest.split_at(rest.iter().position(|w| *w == "esper").unwrap_or(rest.len()));
        let placed = |words: &[&str]| {
            let all = pairs(words, &|k| place_number(k).is_some())?.into_iter().filter_map(|(place, what)| Some((place_number(place)?, what)));
            Ok::<Vec<(usize, String)>, String>(all.collect())
        };
        let (units, espers) = (placed(units)?, placed(espers.get(1..).unwrap_or(&[]))?);
        for list in [&units, &espers] {
            for (n, (place, twice)) in list.iter().enumerate() {
                if let Some((_, once)) = list[..n].iter().find(|q| q.0 == *place) {
                    return Err(format!("place {place} is named twice: {once} and {twice}"));
                }
            }
        }
        let mut units: Vec<(usize, String, Option<u32>)> = units.iter().map(|(place, unit)| {
            let (name, level) = grow::wanted(&[unit])?;
            Ok((*place, name, level))
        }).collect::<Result<_, String>>()?;
        let mut team = self.open_team(which)?;
        // Who stands on another place of the party is not in the list: first that place is changed.
        let mut waits = 0;
        while !units.is_empty() {
            let (place, name, level) = units.remove(0);
            let is = |p: &Place| p.who.as_ref().is_some_and(|w| w.0.eq_ignore_ascii_case(&name) && level.is_none_or(|l| l == w.1));
            if is(&team[place - 1]) {
                continue;
            }
            match self.put_in(&team, place, &name, level)? {
                Some(new) => (team, waits) = (new, 0),
                None if waits < units.len() && team.iter().any(is) => {
                    units.push((place, name, level));
                    waits += 1;
                }
                None => return Err(format!("no {name}{} in the list for place {place}{}", level.map_or(String::new(), |l| format!(" lv {l}")), if team.iter().any(is) { ": it stands on another place of this party, put somebody else there first" } else { "" })),
            }
        }
        for (place, esper) in espers {
            team = self.put_esper(&team, place, &esper)?;
        }
        say(format!("{}: {}", party_name(which)?, team.iter().enumerate().map(|(i, p)| format!("{} {}", i + 1, p.text())).collect::<Vec<_>>().join("; ")));
        Ok(())
    }

    /// Put a unit on a place, the one with the highest level when none is named. None: it is not in the list.
    fn put_in(&mut self, team: &[Place], place: usize, name: &str, level: Option<u32>) -> Result<Option<Vec<Place>>, String> {
        self.tap(team[place - 1].at);
        let menu = self.until(|s| Some(page(s)).filter(|p| p.contains("UnitMenu") || p.contains("UnitChange")).map(|p| p.contains("UnitMenu")));
        if menu.ok_or(format!("the menu of place {place} does not open"))? {
            self.press("change");
            self.until(|s| page(s).contains("UnitChange").then_some(())).ok_or("the list of units does not open")?;
        }
        let levels = |rows: &[String]| rows.iter().filter_map(|l| l.rsplit(' ').next()?.parse::<u32>().ok()).collect::<Vec<_>>();
        let drawn: Vec<String> = self.all_rows().into_iter().map(|i| i.3).filter(|l| l.contains(" lv ")).collect();
        let best = match level {
            None if !levels(&drawn).is_sorted_by(|a, b| a >= b) => self.all_units().iter().filter_map(|l| grow::row(l, name)?).max(),
            wanted => wanted, // sorted by level: the first one is the best
        };
        let find = |items: &Items| items.iter().find(|i| grow::row(&i.3, name).flatten().is_some_and(|l| best.is_none_or(|b| b == l))).map(|i| (i.1, i.2));
        let Some(at) = self.find_row(find) else {
            self.team()?;
            return Ok(None);
        };
        self.tap(at);
        let stands = |s: &str| places(s).filter(|t| t[place - 1].who.as_ref().is_some_and(|w| w.0.eq_ignore_ascii_case(name) && best.is_none_or(|b| b == w.1)));
        let team = self.answer(&[SAME], stands).map_err(|e| format!("{name} was chosen for place {place}: {e}"))?;
        say(format!("{place} {}: each party keeps its own gear, see gear", team[place - 1].text()));
        Ok(Some(team))
    }

    /// Give the unit on a place this esper.
    fn put_esper(&mut self, team: &[Place], place: usize, esper: &str) -> Result<Vec<Place>, String> {
        let is = |p: &Place| p.esper.as_ref().is_some_and(|e| e.1.rsplit_once(' ').is_some_and(|(name, _)| name.eq_ignore_ascii_case(esper)));
        let here = &team[place - 1];
        if is(here) {
            return Ok(team.to_vec());
        }
        let at = here.esper.as_ref().filter(|_| here.who.is_some()).ok_or(format!("place {place} has no unit for an esper"))?.0;
        self.tap(at);
        self.until(|s| s.starts_with("BeastChange").then_some(())).ok_or("the list of espers does not open")?;
        let name = self.whole_list(|l| l.eq_ignore_ascii_case(esper)).pop().ok_or(format!("you have no esper '{esper}'"))?;
        self.press(&name); // it brings a row in that is cut off at the edge
        self.answer(&[TAKEN], |s| places(s).filter(|t| is(&t[place - 1]))).map_err(|e| format!("{esper} was chosen for place {place}: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{game, SAID};
    use std::{cell::RefCell, rc::Rc};

    type Unit = (&'static str, u32);

    /// The pages of the parties with what they do. Of each unit it knows its pieces by slot, and materia.
    struct Pages {
        page: &'static str, arena: bool, party: u32, team: [Option<Unit>; 5], espers: [Option<&'static str>; 5], place: usize, slot: usize,
        list: Vec<Unit>, gear: HashMap<Unit, [&'static str; 7]>, marks: Vec<&'static str>, asks: Option<(&'static str, Unit)>, sheds: bool, both: bool, wrong: bool, stuck: bool, taps: usize,
        /// What a question of the game says that comes after the next choice, and the page after it.
        question: &'static str, after: &'static str,
        /// What the list of gear shows in place of the pieces, and what was tapped there.
        copies: &'static [&'static str], tapped: String,
    }

    /// What is there, its slot, and what the best gear for a stat is.
    const PIECES: [(&str, usize); 9] = [("Red Cap+ cap HP +5", 2), ("Last Server msword ATK +78", 0), ("Fire Rod rod ATK +14 MAG +26", 0), ("Buckler lshield DEF +31", 1), ("Red Cap cap ATK +5", 2), ("Wizard's Hat cap MAG +6", 2), ("Kenpogi clothes ATK +3", 3), ("Power Wrist accessory ATK +5", 4), ("Cat's Bell accessory MP +20", 5)];
    /// A list that does not close.
    const STUCK: &[&str] = &["Cat's Bell accessory MP +20"];
    const HANDS: [&str; 6] = ["handr", "handl", "head", "body", "acc1", "acc2"];

    impl Pages {
        fn who(&self) -> Unit {
            self.team[self.place].unwrap()
        }
        fn labels(&self) -> Vec<(f32, f32, String)> {
            let row = |labels: Vec<String>| labels.into_iter().enumerate().map(|(i, l)| (450.0, 100.0 + 50.0 * i as f32, l)).collect::<Vec<_>>();
            let words = |w: &[&str]| row(w.iter().map(|w| w.to_string()).collect());
            let shown = |i: usize| self.gear.get(&self.who()).map_or("", |g| g[i]);
            match self.page {
                "UnitTop" => {
                    let mut all = vec![(836.0, 333.0, if self.arena { "normal_party" } else { "arena_party" }.into()), (742.0, 455.0, if self.arena { format!("Arena{}", self.party) } else { format!("Party {}", self.party) }), (15.0, 603.0, "mini_arrow_l".into()), (885.0, 603.0, "mini_arrow_r".into()), (89.0, 729.0, "leader".into())];
                    for i in 0..5 {
                        let x = [97.0, 272.0, 435.0, 624.0, 788.0][i];
                        all.push((x, 620.0, self.team[i].map_or("empty slot".into(), |(n, l)| format!("{n} lv {l}"))));
                        all.push((90.0 + 176.0 * i as f32, 814.0, self.espers[i].map_or("no esper".into(), |e| format!("{e} 18 lv"))));
                    }
                    all
                }
                "UnitMenu" => words(&["return", "Unit Menu", "change", "equip"]),
                "UnitDetail" => row([format!("No. 7 {}", if self.wrong { "Rain" } else { self.who().0 }), format!("lv {} /80 hp 2000 100 atk 90 5", self.who().1), "equipment".into(), "ability".into()].into_iter()
                    .chain(["rhand", "lhand", "head", "body"].iter().enumerate().map(|(i, s)| format!("{} {}", if self.both && i == 0 && !shown(0).is_empty() { "bothhand" } else { s }, if shown(i).is_empty() { "Empty" } else { shown(i) })))
                    .chain((4..6).map(|i| if shown(i).is_empty() { "accessory Empty".into() } else { shown(i).into() }))
                    .chain(["remove_all".into(), "strongest".into()]).collect()),
                "UnitDetail " => row(vec![format!("No. 7 {}", self.who().0), format!("lv {} /80 hp 2000 100 atk 90 5", self.who().1), "equipment".into(), "ability".into(), format!("materia {}", if shown(6).is_empty() { "Empty" } else { shown(6) }), "strongest".into()]),
                "EquipStrongestItemSortFilter" => row(HANDS.iter().chain(&["ability1", "visioncard", "atk", "mag", "fire sword", "cancel", "decide"]).map(|l| if self.marks.contains(l) { format!("{l} +selected") } else { l.to_string() }).collect()),
                "ChangeEquipList" if !self.copies.is_empty() => words(self.copies),
                "ChangeEquipList" => row(PIECES.iter().filter(|p| p.1 == self.slot).map(|p| format!("{0} {1} {0} X1{2}", name_of(p.0), p.0.split(' ').rev().find(|w| w.chars().all(char::is_lowercase)).unwrap(), self.owner(p.0).map_or(String::new(), |o| format!(" (worn by {})", o.0)))).chain(["Mythril Axe axe Mythril Axe X1 Not equippable.".into()]).collect()),
                "ChangeMateriaList" if !self.copies.is_empty() => words(self.copies),
                "ChangeMateriaList" => words(&["ATK +10% Boost ATK by 10% X1", "HP +10% Boost HP by 10% X1", "HP +20% Boost HP by 20% X1 (worn by Xiao)", "HP +20% Boost HP by 20% X2"]),
                "EquipWarning" => row(vec!["~return".into(), format!("{} lv {}{}", self.asks.unwrap().1 .0, if self.stuck { "?" } else { "party " }, self.asks.unwrap().1 .1), "This item is currently equipped by the unit above. Would you still like to equip it to another unit?".into(), "no".into(), "yes".into()]),
                "UnitRemoveEquipMenu" => words(&["Remove All", "owneqp_remove", "cancel"]),
                "Confirm" => words(&["The equipment, abilities, vision card, and skin will be removed from the unit. Continue?", "no", "yes"]),
                "ChoiceConfirm" => words(&["~return", self.question, "no", "yes"]),
                "UnitChange" => row(self.list.iter().filter(|u| !self.team.contains(&Some(**u))).map(|(n, l)| format!("{n} lv {l}")).collect()),
                "Home" => words(&["menu"]),
                "BeastChange" => words(&["Siren", "Ifrit", "~Shiva"]),
                other => panic!("{other}"),
            }
        }
        fn owner(&self, what: &str) -> Option<Unit> {
            self.gear.iter().find(|g| g.1.contains(&what)).map(|g| *g.0)
        }
        /// The page after a choice, or a question before it.
        fn open(&mut self, next: &'static str) {
            (self.page, self.after) = (if self.question.is_empty() { next } else { "ChoiceConfirm" }, next);
        }
        fn screen(&self) -> String {
            let arena = if self.arena && ["UnitMenu", "UnitChange"].contains(&self.page) { "Rb" } else { "" };
            format!("{arena}{}Scene 900 1600\n", self.page.trim()) + &self.labels().iter().enumerate().map(|(i, (x, y, l))| format!("{i} {x} {y} {l}\n")).collect::<String>()
        }
        fn wear(&mut self, slot: usize, what: &'static str) {
            let who = self.who();
            self.gear.values_mut().for_each(|g| if g[slot] == what { g[slot] = "" });
            self.gear.entry(who).or_default()[slot] = what;
        }
        fn tap(&mut self, x: f32, y: f32) {
            self.taps += 1;
            let label = self.labels().into_iter().find(|l| (l.0, l.1) == (x, y)).unwrap().2;
            let word = label.split(' ').next().unwrap().to_string();
            let column = ((x - 90.0) / 176.0).round() as usize;
            match (self.page, word.as_str()) {
                ("UnitTop", "arena_party" | "normal_party") => (self.arena, self.party) = (!self.arena, 1),
                ("UnitTop", "mini_arrow_l") => self.party -= 1,
                ("UnitTop", "mini_arrow_r") => self.party += 1,
                ("UnitTop", _) if y > 800.0 => (self.page, self.place) = ("BeastChange", column),
                ("UnitTop", _) => (self.place, self.page) = (column, if self.team[column].is_some() { "UnitMenu" } else { "UnitChange" }),
                ("UnitMenu", "change") => self.page = "UnitChange",
                ("UnitMenu", "equip") => self.page = "UnitDetail",
                ("UnitDetail", "ability") => self.page = "UnitDetail ",
                ("UnitDetail ", "equipment") => self.page = "UnitDetail",
                ("UnitDetail", "strongest") => self.page = "EquipStrongestItemSortFilter",
                ("UnitDetail", "remove_all") => self.page = "UnitRemoveEquipMenu",
                ("UnitDetail", _) => (self.slot, self.page) = (((y - 300.0) / 50.0) as usize, "ChangeEquipList"),
                ("UnitDetail ", "materia") => self.page = "ChangeMateriaList",
                ("UnitRemoveEquipMenu", "owneqp_remove") => self.page = "Confirm",
                ("ChoiceConfirm", "yes") => (self.page, self.question) = (self.after, ""),
                ("Confirm", "yes") => {
                    let who = self.who();
                    self.gear.remove(&who);
                    self.page = "UnitDetail";
                }
                ("EquipStrongestItemSortFilter", "decide") => {
                    assert!(!self.marks.iter().any(|m| ["ability1", "visioncard", "fire sword"].contains(m)), "{:?}", self.marks);
                    self.open("UnitDetail");
                    let stat = if self.marks.contains(&"atk") { "ATK" } else { "MAG" };
                    if self.both {
                        self.wear(1, "");
                    }
                    let slots: Vec<usize> = (0..6).filter(|i| self.marks.contains(&HANDS[*i])).collect();
                    for slot in slots {
                        let others: Vec<&'static str> = self.gear.iter().filter(|g| *g.0 != self.who()).flat_map(|g| *g.1).collect();
                        if let Some(best) = PIECES.iter().find(|p| p.1 == slot && !others.contains(&p.0) && p.0.contains(stat)) {
                            self.wear(slot, best.0);
                        }
                    }
                }
                ("EquipStrongestItemSortFilter", "cancel") => self.page = "UnitDetail",
                ("EquipStrongestItemSortFilter", _) => {
                    let name = marked(&label).0;
                    if self.stuck && name == "visioncard" {
                        return;
                    }
                    let name = HANDS.into_iter().chain(["ability1", "visioncard", "atk", "mag", "fire sword"]).find(|l| *l == name).unwrap();
                    if ["atk", "mag"].contains(&name) {
                        self.marks.retain(|m| !["atk", "mag"].contains(m));
                        self.marks.push(name);
                    } else if self.marks.contains(&name) {
                        self.marks.retain(|m| *m != name);
                    } else {
                        self.marks.push(name);
                    }
                }
                ("ChangeEquipList", _) if self.copies == STUCK => {}
                ("ChangeEquipList", _) if !self.copies.is_empty() => {
                    (self.tapped, self.page) = (label, "UnitDetail");
                    self.gear.entry(self.team[self.place].unwrap()).or_default()[2] = "Red Cap cap ATK +5"; // one of several
                }
                ("ChangeEquipList", _) => {
                    let what = PIECES.iter().find(|p| label.starts_with(&format!("{} ", name_of(p.0)))).unwrap().0;
                    match self.owner(what) {
                        Some(owner) => {
                            self.asks = Some((what, owner));
                            self.open("EquipWarning");
                        }
                        None => {
                            self.wear(self.slot, what);
                            if self.both && self.slot == 0 {
                                self.wear(1, "");
                            }
                            self.page = "UnitDetail";
                        }
                    }
                }
                ("EquipWarning", "yes") => {
                    self.wear(self.slot, self.asks.unwrap().0);
                    self.page = "UnitDetail";
                }
                ("EquipWarning", "no") => self.page = "ChangeEquipList",
                ("ChangeMateriaList", _) if label.contains(WORN) => (self.asks, self.page) = (Some(("", ("Xiao", 80))), "EquipWarning"),
                ("ChangeMateriaList", _) => {
                    self.wear(6, if word == "ATK" { "ATK +10% Boost ATK by 10%" } else { "HP +10% Boost HP by 10%" });
                    let who = self.who();
                    if self.sheds {
                        self.gear.get_mut(&who).unwrap()[2] = "";
                    }
                    self.page = "UnitDetail ";
                }
                ("UnitChange", _) => {
                    self.team[self.place] = self.list.iter().find(|(n, l)| format!("{n} lv {l}") == label).copied();
                    self.open("UnitTop");
                }
                ("BeastChange", _) if word.starts_with('~') => {}
                ("BeastChange", _) => {
                    let esper = ["Siren", "Ifrit"].into_iter().find(|e| *e == word);
                    self.espers.iter_mut().for_each(|e| if *e == esper { *e = None });
                    self.espers[self.place] = esper;
                    self.open("UnitTop");
                }
                (page, label) => panic!("a tap on '{label}' of {page}"),
            }
        }
        fn answer(&mut self, cmd: &str) -> String {
            for step in cmd.split(';') {
                match step.split(' ').collect::<Vec<_>>()[..] {
                    ["t", x, y] => self.tap(x.parse().unwrap(), y.parse().unwrap()),
                    ["to", "unit"] => self.page = "UnitTop",
                    ["m" | "d" | "a", ..] => {}
                    _ if step == "Key(4)" => self.page = match self.page {
                        "UnitDetail" | "UnitDetail " | "UnitChange" => "UnitMenu",
                        "ChangeEquipList" | "ChangeMateriaList" => "UnitDetail",
                        _ => "UnitTop",
                    },
                    _ => panic!("{step}"),
                }
            }
            self.screen()
        }
    }

    fn parties(change: impl Fn(&mut Pages)) -> (Session, Rc<RefCell<Pages>>) {
        let team = [("Kefka", 80), ("Edgar", 60), ("Edgar", 40), ("Xiao", 80)];
        let mut pages = Pages {
            page: "UnitTop", arena: false, party: 1, team: [Some(team[0]), Some(team[1]), Some(team[2]), Some(team[3]), None], espers: [Some("Siren"), None, None, None, None], place: 0, slot: 0,
            list: [&team[..], &[("Shantotto", 60), ("Edgar", 55), ("Rain", 9), ("Edgar", 1)]].concat(),
            gear: HashMap::from([(team[2], ["Last Server msword ATK +78", "", "", "", "", "", ""]), (team[3], ["", "", "Red Cap+ cap HP +5", "", "", "", ""])]), marks: vec!["handr", "ability1", "visioncard", "mag", "fire sword"], asks: None, sheds: false, both: false, wrong: false, stuck: false, taps: 0, question: "", after: "", copies: &[], tapped: String::new(),
        };
        change(&mut pages);
        let (screen, pages) = (pages.screen(), Rc::new(RefCell::new(pages)));
        let of_game = pages.clone();
        (game(&screen, move |cmd| of_game.borrow_mut().answer(cmd)).0, pages)
    }

    fn told(r: Result<(), String>) -> Result<Vec<String>, String> {
        let said = SAID.take();
        r.map(|()| said)
    }

    #[test]
    fn the_best_free_gear_goes_to_each_place() {
        let (mut s, pages) = parties(|_| ());
        assert_eq!(told(s.gear(&["3", "1=mag", "head=Wizard's", "Hat", "2=atk"])).unwrap(), [
            "1 Kefka lv 80: hp 2000 100 atk 90 5 | Fire Rod ATK +14 MAG +26, Empty, Wizard's Hat MAG +6, Empty, Empty, Empty",
            "2 Edgar lv 60: hp 2000 100 atk 90 5 | Empty, Empty, Red Cap ATK +5, Kenpogi ATK +3, Power Wrist ATK +5, Empty",
        ], "each slot but that of the named piece, and the stat");
        assert_eq!((pages.borrow().page, pages.borrow().party), ("UnitTop", 3));
        assert_eq!(told(s.gear(&["arena", "4=bare", "rhand=Last Server", "materia=ATK +10%"])).unwrap(), ["Last Server is taken from Edgar lv 40", "ATK +10% Boost ATK by 10% is on", "4 Xiao lv 80: hp 2000 100 atk 90 5 | Last Server ATK +78, Empty, Empty, Empty, Empty, Empty"], "the cap is off");
        assert!(pages.borrow().arena && pages.borrow().gear[&("Xiao", 80)][6].starts_with("ATK +10%"));
        let before = pages.borrow().taps;
        told(s.gear(&["arena", "4=keep", "rhand=Last Server", "materia=ATK +10%"])).unwrap();
        assert_eq!(pages.borrow().taps - before, 4, "it is on: the menu, its page, and the two tabs are only looked at");
        let (mut one, pages) = parties(|_| ());
        one.gear(&["1", "2=keep", "head=Red Cap"]).unwrap();
        assert_eq!(pages.borrow().taps, 4, "the menu, its page, the slot, and the piece: the page is opened once");
        SAID.take();
        let said = told(parties(|_| ()).0.gear(&["2", "1=atk", "2=atk", "head=Red Cap"])).unwrap();
        assert_eq!(said.iter().map(|l| l.contains("Red Cap ATK +5")).collect::<Vec<_>>(), [false, true], "named pieces first, nobody loses again what he just got: {said:?}");
        let weaker = told(parties(|_| ()).0.gear(&["1", "1=atk", "head=Wizard's Hat"])).unwrap();
        assert!(weaker[0].contains("Wizard's Hat MAG +6") && weaker[0].contains("Kenpogi"), "the piece that was named stays: {weaker:?}");
        let (mut other, pages) = parties(|p| (p.page, p.party) = ("Home", 3));
        assert_eq!((told(other.gear(&["2"])).unwrap().len(), pages.borrow().party), (4, 2), "from any page, and back to a party before the open one");
        let capped = parties(|p| _ = p.gear.insert(("Xiao", 80), ["", "", "Red Cap cap ATK +5", "", "", "", ""])).0.gear(&["1", "1=atk", "4=bare"]);
        assert!(told(capped).unwrap()[0].contains("Red Cap ATK +5"), "what is taken off is free for all");
        assert!(told(s.gear(&["1", "4=keep", "head=red cap+", "3=keep", "head=Red Cap"])).unwrap().last().unwrap().contains("Edgar lv 40: hp 2000 100 atk 90 5 | Empty, Empty, Red Cap ATK +5"), "not a piece with a like name");
        assert_eq!(told(s.gear(&["1"])).unwrap().len(), 4, "all of a party are shown");
        let freed = told(parties(|p| _ = p.gear.insert(("Xiao", 80), ["", "", "Red Cap cap ATK +5", "", "", "", ""])).0.gear(&["1", "1=keep", "head=Red Cap", "4=bare"])).unwrap();
        assert!(freed[0].contains("1 Kefka lv 80") && freed[0].contains("Red Cap"), "first all that comes off, so nobody is asked: {freed:?}");
        let given = told(parties(|_| ()).0.gear(&["1", "3=atk", "head=Red Cap", "1=keep", "rhand=Last Server"])).unwrap();
        assert_eq!(given[0], "Last Server is taken from Edgar lv 40", "who is not to keep his gear gives it away, all but what was named for him");
        assert!(orders(&["1=atk", "materia=ATK +10%", "materia=HP +10%"]).is_ok(), "several materia");
    }

    #[test]
    fn gear_that_cannot_be_changed_is_told() {
        let no = |words: &[&str], change: &dyn Fn(&mut Pages)| parties(change).0.gear(words).unwrap_err();
        let (mut s, pages) = parties(|_| ());
        assert_eq!(s.gear(&["1", "3=keep", "1=keep", "rhand=Last Server"]).unwrap_err(), "1 Kefka lv 80: Last Server is worn by Edgar, who keeps it");
        assert_eq!(pages.borrow().owner("Last Server msword ATK +78"), Some(("Edgar", 40)), "it stays where it is");
        assert_eq!(pages.borrow().page, "ChangeEquipList", "the question is answered");
        let twice = "Equipping multiples of this item to a unit will not grant any additional effects. Equip?";
        assert_eq!(no(&["1", "3=keep", "1=keep", "rhand=Last Server"], &|p| p.question = twice), "1 Kefka lv 80: Last Server is worn by Edgar, who keeps it", "after another question");
        let (mut s, pages) = parties(|_| ());
        assert_eq!(s.gear(&["1", "1=hp"]).unwrap_err(), "1 Kefka lv 80: the page for the best gear does not take hp");
        assert_eq!(pages.borrow().page, "UnitDetail");
        assert_eq!(no(&["1", "1=atk"], &|p| p.stuck = true), "1 Kefka lv 80: the page for the best gear does not take atk", "never with the vision card");
        assert_eq!(no(&["1", "4=keep", "1=keep", "materia=HP +20%"], &|p| p.copies = &["HP +20% Boost HP by 20% X1 (worn by Xiao)"]), "1 Kefka lv 80: HP +20% is worn by Xiao, who keeps it");
        assert_eq!(no(&["1", "1=atk", "lhand=Buckler"], &|p| p.both = true), "1 Kefka lv 80: Buckler came off again when the other slots got their gear");
        assert_eq!(no(&["1", "1=keep", "lhand=Buckler", "rhand=Fire Rod"], &|p| p.both = true), "1 Kefka lv 80: Buckler came off again when the other slots got their gear");
        let (mut s, pages) = parties(|_| ());
        assert_eq!(s.gear(&["1", "3=bare", "5=atk"]).unwrap_err(), "place 5 is empty");
        assert_eq!(pages.borrow().taps, 0, "nothing has come off before");
        assert_eq!(no(&["1", "1=mag", "materia=HP +10%"], &|p| (p.sheds, p.gear) = (true, HashMap::from([(("Kefka", 80), ["", "", "Red Cap cap ATK +5", "", "", "", ""])]))), "1 Kefka lv 80: HP +10% Boost HP by 10% is on, but this is gone from another slot: Red Cap ATK +5");
        for question in ["Equipping multiples of this item costs 100 lapis. Equip?", "Equipping multiples of this item removes the vision card. Equip?", "Equip these pieces?"] {
            assert!(no(&["1", "1=atk"], &|p| p.question = question).ends_with(&format!("a question that is yours to answer: {question}")));
        }
        assert_eq!(parties(|p| p.question = "Equipping multiples of this item to a unit will not grant any additional effects. Equip?").0.gear(&["1", "1=atk"]), Ok(()));
        assert_eq!(no(&["1", "1=atk", "head=Red Cap", "2=atk", "head=red cap"], &|_| ()), "2 Edgar lv 60: red cap is worn by Kefka, who keeps it", "one piece for two");
        let taps = |copies: &'static [&'static str], words: &[&str]| {
            let (mut s, pages) = parties(|p| p.copies = copies);
            let r = s.gear(words);
            let tapped = pages.borrow().tapped.clone();
            r.map(|()| tapped)
        };
        let (mut s, pages) = parties(|p| p.wrong = true);
        assert_eq!(s.gear(&["1", "3=bare", "1=atk"]).unwrap_err(), "3 Edgar lv 40: the page of Rain lv 40 opened");
        assert_eq!(pages.borrow().owner("Last Server msword ATK +78"), Some(("Edgar", 40)));
        assert_eq!(["Cyan party lv 1", "Cyan lv party 1", "~Cyan lv 1"].map(unit_of), [(); 3].map(|()| Some(("Cyan".into(), 1))));
        let (mut s, pages) = parties(|p| p.stuck = true);
        assert!(s.gear(&["1", "3=keep", "1=keep", "rhand=Last Server"]).unwrap_err().ends_with("it stays"), "a label that is not understood");
        assert_eq!(pages.borrow().page, "ChangeEquipList");
        let (mut s, pages) = parties(|p| (p.both, p.gear) = (true, HashMap::from([(("Kefka", 80), ["", "Buckler lshield DEF +31", "", "", "", "", ""])])));
        SAID.take();
        assert_eq!(told(s.gear(&["1", "1=keep", "rhand=Fire Rod"])).unwrap()[0], "Fire Rod is on, but this is gone from another slot: Buckler DEF +31");
        assert_eq!(pages.borrow().gear[&("Kefka", 80)][1], "");
        s.gear(&["1", "1=atk", "rhand=Fire Rod"]).unwrap();
        assert!(!pages.borrow().marks.contains(&"handl") && pages.borrow().marks.contains(&"body"), "nothing for the left hand beside a weapon for both");
        // Xiao has just got it, by a longer name.
        assert_eq!(no(&["1", "4=atk", "materia=ATK +10%", "1=atk", "materia=ATK"], &|p| {
            p.gear.insert(("Xiao", 80), ["", "", "", "", "", "", "ATK +10% Boost ATK by 10%"]);
            p.copies = &["ATK +10% Boost ATK by 10% X1 (worn by Xiao)"];
        }), "1 Kefka lv 80: ATK is worn by Xiao, who keeps it");
        const WORN_BY: [&str; 2] = ["Red Cap cap Red Cap X1 (worn by Edgar)", "Red Cap cap Red Cap X1 (worn by Xiao)"];
        let keeps = ["1", "1=keep", "head=Red Cap", "2=keep"];
        assert_eq!(taps(&[WORN_BY[1], "Red Cap cap Red Cap X2"], &keeps), Ok("Red Cap cap Red Cap X2".into()), "a free one");
        assert_eq!(taps(&["Red Cap II cap Red Cap II X1", "Red Cap cap Red Cap X2"], &keeps), Ok("Red Cap cap Red Cap X2".into()), "not one with a like name");
        assert_eq!(taps(&WORN_BY, &keeps), Ok(WORN_BY[1].into()), "Edgar keeps his");
        assert_eq!(taps(&WORN_BY, &["1", "2=atk", "head=Red Cap", "1=atk", "head=Red Cap"]), Ok(WORN_BY[1].into()), "Edgar has just got his");
        assert_eq!(no(&["1", "1=keep", "acc1=Cat's Bell"], &|p| p.copies = STUCK), "1 Kefka lv 80: Cat's Bell was chosen, but it is not on: see the screen");
        assert_eq!(no(&["1", "1=keep", "head=Mythril Axe"], &|_| ()), "1 Kefka lv 80: there is no Mythril Axe that it can wear");
        for (words, wrong) in [(&["1", "1=atk", "head=Red Cap", "hand=Buckler"][..], "'hand=Buckler' is not understood"), (&["1", "1=luck"][..], "1=luck: one of"), (&["1", "1=atk", "1=mag"], "named twice"), (&["1", "1=atk", "head=A", "head=B"], "named twice"), (&["1", "1=atk", "materia=A", "materia=a"], "named twice"), (&["1", "1=keep", "materia=HP"], "several materia begin with 'HP', say more of its name: HP +10% Boost HP by 10%; HP +20%"), (&["1", "head=X"], "for which place"), (&["1", "2="], "2= what?"), (&["1", "atk"], "does not say for which place"), (&["x"], "no party 'x'"), (&["arenas"], "no party 'arenas'"), (&[], "which party")] {
            assert!(no(words, &|_| ()).contains(wrong), "{words:?}");
        }
    }

    #[test]
    fn units_and_espers_are_put_on_their_places() {
        let (mut s, pages) = parties(|_| ());
        let said = told(s.party(&["2", "2=shantotto", "5=Edgar", "esper", "2=Siren"])).unwrap();
        assert_eq!(said.last().unwrap(), "Party 2: 1 Kefka lv 80, no esper; 2 Shantotto lv 60, Siren 18; 3 Edgar lv 40, no esper; 4 Xiao lv 80, no esper; 5 Edgar lv 60, no esper");
        assert_eq!(said[1], "5 Edgar lv 60, no esper: each party keeps its own gear, see gear", "the one with the highest level");
        assert_eq!(told(s.party(&["arena", "2=Rain"])).unwrap().last().unwrap().split("; ").nth(1), Some("2 Rain lv 9, Siren 18"));
        s.party(&["arena", "2=Shantotto"]).unwrap();
        SAID.take();
        // Two that change places need a free one first.
        assert_eq!(told(s.party(&["2", "1=Xiao", "4=Rain", "lv", "9"])).unwrap().last().unwrap().split("; ").step_by(3).collect::<Vec<_>>(), ["Party 2: 1 Xiao lv 80, no esper", "4 Rain lv 9, no esper"]);
        let before = pages.borrow().taps;
        s.party(&["2", "1=Xiao", "4=Rain lv 9", "esper", "2=siren"]).unwrap();
        assert_eq!(pages.borrow().taps, before, "nothing to change");
        assert_eq!(s.party(&["2", "1=Rain", "4=Xiao"]).unwrap_err(), "no Xiao in the list for place 4: it stands on another place of this party, put somebody else there first");
        assert_eq!([&["2", "1=Rain", "1=Kefka"][..], &["2", "esper", "1=Siren", "1=Ifrit"]].map(|w| s.party(w).unwrap_err()), ["place 1 is named twice: Rain and Kefka", "place 1 is named twice: Siren and Ifrit"]);
        assert_eq!(s.party(&["2", "1=Edgar lv 7"]).unwrap_err(), "no Edgar lv 7 in the list for place 1");
        assert_eq!(parties(|_| ()).0.party(&["1", "esper", "5=Siren"]).unwrap_err(), "place 5 has no unit for an esper");
        assert_eq!(pages.borrow().page, "UnitTop");
        for (who, wrong) in [("Shiva", "you have no esper 'Shiva'"), ("Sir", "you have no esper 'Sir'")] {
            assert_eq!(s.party(&["2", "esper", &format!("1={who}")]).unwrap_err(), wrong);
        }
        SAID.take();
        let asked = |question: &'static str, words: &[&str]| told(parties(|p| p.question = question).0.party(words));
        assert!(asked("It is carried by the unit above. Would you still like to give it to another unit?", &["1", "esper", "2=Siren"]).unwrap()[0].contains("2 Edgar lv 60, Siren 18"));
        assert!(asked("Is this right?", &["1", "esper", "2=Siren"]).unwrap_err().ends_with("a question that is yours to answer: Is this right?"));
        let same = "The same equipment is equipped on another unit in the party, so the following equipment has been removed: Red Cap";
        assert_eq!(asked(same, &["1", "5=Shantotto"]).unwrap()[0], same);
        let (mut s, _) = parties(|p| p.list.reverse());
        SAID.take();
        assert!(told(s.party(&["1", "1=Edgar"])).unwrap()[0].starts_with("1 Edgar lv 55"), "also in a list with another order");
    }

    #[test]
    fn the_page_of_a_party_is_read() {
        let page = "UnitTopScene 900 1600\n5 742 455 Party 4\n6 48 468 ls None\n7 15 603 mini_arrow_l\n8 97 622 Santa Roselia lv 21\n9 272 633 Miyuki lv 60\n10 435 621 Cecil lv 53\n11 624 588 Kefka lv 77\n12 793 600 empty slot\n13 885 603 mini_arrow_r\n14 89 729 leader\n15 90 814 no esper\n16 265 814 no esper\n17 441 814 no esper\n18 617 823 Siren 1 lv\n19 133 1089 List\n";
        assert_eq!(places(page).unwrap().iter().map(Place::text).collect::<Vec<_>>(), ["Santa Roselia lv 21, no esper", "Miyuki lv 60, no esper", "Cecil lv 53, no esper", "Kefka lv 77, Siren 1", "empty"]);
        assert_eq!(piece("lhand Bronze Shield hshield DEF +36 SPR +10"), "Bronze Shield DEF +36 SPR +10");
        assert_eq!(worn("UnitDetailScene 900 1600\n0 450 300 bothhand Golden Axe axe ATK +90\n1 450 400 head Empty\n").iter().map(|w| w.0).collect::<Vec<_>>(), ["rhand", "head"]);
        assert_eq!(piece("Power Wrist accessory ATK +5"), "Power Wrist ATK +5");
        let rows = ["Red Cap cap Red Cap X1", "Red Cap cap ATK +5", "Red Cap ATK +5 (worn by Rain)", "red cap X2", "Red Cap+ cap Red Cap+ X1", "Red Cap II cap ATK +9", "Red Cap cap Red Cap X1 Not equippable."];
        assert_eq!(rows.map(|r| is_row_of(r, "Red Cap", false)), [true, true, true, true, false, false, false]);
        assert_eq!(["Genji Glove accessory", "Genji Glove accessory (worn by Rain)", "Genji Glove (worn by Rain)", "Genji Glove of Might accessory"].map(|r| is_row_of(r, "Genji Glove", false)), [true, true, true, false]);
        assert_eq!(["3", "arena", "Arena2", "arenas", "0"].map(|w| party_name(w).ok()), [Some("Party 3".into()), Some("Arena1".into()), Some("Arena2".into()), None, None]);
    }
}
