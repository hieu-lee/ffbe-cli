//! `auto`: the repeat of the game itself. It plays the last turn of the quest again and again, up to 99 times.

use super::*;

/// How the choice ends that repeats the last turn: "(on) Autoplay on Repeat", in one version "(on) on Repeat".
const REPEAT: &str = "on Repeat";

/// What to tap next on the page of the settings so that it is on and repeats.
fn to_switch(items: &Items) -> Option<(f32, f32)> {
    items.iter().find(|i| i.3 == "ON +unselected" || i.3.starts_with("(off) ") && i.3.ends_with(REPEAT)).map(|i| (i.1, i.2))
}

/// Which run is on, of so many: "2/12", or with what lies beside it "27/30 Kunai Rain 1".
fn run_of(items: &Items, runs: u32) -> Option<u32> {
    let one = |i: &(usize, f32, f32, String)| {
        let (run, of) = i.3.split(' ').next()?.split_once('/')?;
        run.parse().ok().filter(|r| of.parse() == Ok(runs) && *r <= runs)
    };
    items.iter().find_map(one)
}

/// What a page of the results tells in its middle column, without its buttons and its title.
fn gains(rows: &Items, width: f32, stage: &str) -> Vec<String> {
    let of_page = |l: &str| ["Next", "Results", "Damage Details", "Repeat"].contains(&l) || l.starts_with(['+', '[', '(', '?', '~']) || l == stage;
    rows.iter().filter(|i| (i.1 - width / 2.0).abs() < 0.08 * width && !of_page(&i.3)).map(|i| i.3.replace(" coin ", " ").replace(" x ", " x")).collect()
}

/// The quest whose page before the departure this is: its name stands over the party, among the buttons there.
fn start_title(items: &Items) -> String {
    let button = |l: &str| ["return", "home", "party_load", "party_save", "function"].contains(&l) || l.starts_with("Party ") || l.starts_with("ls ");
    items.iter().take_while(|i| i.3 != "mini_arrow_l").find(|i| !button(&i.3)).map_or(String::new(), |i| i.3.clone())
}

/// Between two looks at a quest that runs by itself. In tests nothing runs.
fn rest() {
    if !cfg!(test) {
        wait_ms(3000);
    }
}

/// How many looks may show the same: in a battle, and on another page. The results of a run go on by themselves, after the
/// last one they stay.
const STILL: (u32, u32) = (30, 10);
/// How many looks a run can take, about half an hour.
const LONG: u32 = 400;

impl Session {
    /// The whole name of a quest, and the page before its departure is open, with this party and the strongest companion, or
    /// the strongest one of these units with so much ATK (see `companion_of`).
    pub(super) fn ready(&mut self, stage: &str, mut party: Option<u32>, with: &[&str], atk: u32) -> Result<String, String> {
        self.refresh();
        // The page of another quest may be open: only its list, or the way to it, leads to the right one.
        if named(&quests(&self.all_rows()), stage).is_none() {
            self.travel(&format!("quest {stage}"));
        }
        // `to` ends on a page of the quest: a part of a name could be that of another quest, but a number is not.
        let whole = |name: String, title: String| match name.as_str() {
            "" if !fits(stage, &title) && stage.parse::<u32>().is_err() => Err(format!("'{stage}' is not the whole name of a quest: '{title}' is open. Nothing has begun")),
            "" => Ok(title),
            _ => Ok(name),
        };
        let (mut waited, mut turned, mut name, mut first) = (0, 0, String::new(), true);
        for _ in 0..80 {
            let items = parse_screen(&self.screen);
            if !quests(&items).is_empty() {
                let row = named(&quests(&self.all_rows()), stage).cloned().ok_or(format!("the list has no quest '{stage}'"))?;
                let at = self.show(&row.0).ok_or(format!("{} does not come into view", row.1))?;
                name = row.1;
                self.tap(at);
            } else if self.screen.starts_with("MissionChallenge") {
                name = whole(name, page_name(&items))?;
                self.press("Next");
            } else if self.screen.starts_with("SupportSelect") && !(with.is_empty() && atk == 0) {
                let at = self.companion_of(with, atk).ok_or("no such companion with so much ATK in any of the lists: nothing has begun")?;
                self.tap(at);
            } else if let Some(at) = self.screen.starts_with("SupportSelect").then(|| self.companion(None).or_else(|| self.show("Depart without companion"))).flatten() {
                self.tap(at);
            } else if self.screen.starts_with("ReadyForMission") {
                let title = start_title(&items);
                name = whole(name, title.clone())?;
                if title != name {
                    return Err(format!("the page before another quest is open, not that of {name}: {title}. Nothing has begun"));
                }
                if std::mem::take(&mut first) {
                    let before = page_of_party(&items).and_then(|n| Look::back(n, &name));
                    party = party.or(before);
                }
                let Some(arrow) = party.map(|p| turn_party(&items, p)).transpose()?.flatten() else { return Ok(name) };
                turned += 1;
                if turned > 30 {
                    return Err(format!("there is no way to party {}", party.unwrap_or(0)));
                }
                self.press(arrow);
            } else {
                waited += 1;
                if waited > 12 {
                    break;
                }
                self.look_again();
            }
        }
        Err(format!("the way to {stage} ends here: see the screen"))
    }

    /// The strongest companion of these units (none: of any) with at least so much ATK, of the first list that has one. The own
    /// favorites come first.
    fn companion_of(&mut self, units: &[&str], atk: u32) -> Option<(f32, f32)> {
        let listed = |s: &str| s.contains(" spr ").then_some(());
        self.until(listed);
        for list in ["favorite", "enemy1st", "enemy2nd", "event1st", "event2nd"] {
            if parse_screen(&self.screen).iter().any(|i| i.3 == list) {
                self.press(list);
            }
            if listed(&self.screen).is_none() {
                self.look_again(); // it still loads, or nobody is there
            }
            let rows = self.all_rows();
            let fits = |row: &str| helper(&rows, row).is_some_and(|(_, unit)| units.is_empty() || units.iter().any(|u| plain(&unit) == plain(u)));
            let best = rows.iter().filter(|i| i.3.contains(" spr ") && fits(&i.3)).filter_map(|i| Some((attack(&i.3)?, &i.3))).filter(|c| c.0 >= atk).max_by_key(|c| c.0);
            if let Some((_, row)) = best {
                return self.noted_companion(&rows, row);
            }
        }
        None
    }

    /// `auto STAGE N [party P]`
    pub fn auto(&mut self, words: &[&str]) -> Result<(), String> {
        let mut words: Vec<&str> = words.iter().flat_map(|w| w.split_whitespace()).collect();
        let party = party_word(&mut words);
        let runs = words.pop_if(|w| w.parse::<u32>().is_ok()).and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..100).contains(n));
        let (Some(runs), false) = (runs, words.is_empty()) else { return Err("auto STAGE N: a quest and 1 to 99 runs expected".into()) };
        let stage = words.join(" ").replace(';', " "); // ';' separates agent commands
        let stage = self.ready(&stage, party, &[], 0)?;
        self.press("repeatsetting");
        let settings = |s: &str| s.starts_with("MissionRepeatSetting").then_some(());
        self.until(settings).ok_or("the settings of the repeat do not open")?;
        for _ in 0..4 {
            let Some(at) = to_switch(&parse_screen(&self.screen)) else { break };
            self.tap(at);
        }
        self.push(Step::Agent(format!("num {runs}")));
        self.flush();
        let items = parse_screen(&self.screen);
        let has = |label: &str| items.iter().any(|i| i.3 == label);
        let repeats = items.iter().any(|i| i.3.starts_with("(on) ") && i.3.ends_with(REPEAT));
        if !has("ON") || !repeats || !has(&runs.to_string()) {
            return Err("the settings of the repeat do not take this: see the screen. Nothing has begun".into());
        }
        self.press("OK");
        self.until(|s| s.starts_with("ReadyForMission").then_some(())).ok_or("the page before the quest does not come back")?;
        say(format!("{stage}: {runs} runs begin"));
        self.press("departure");
        let begun = Instant::now();
        let end = self.watch(runs);
        let gained = self.gained(&stage);
        let (done, why) = end.map_or_else(|e| (e.0, format!(": {}", e.1)), |n| (n, String::new()));
        say(format!("{stage}: {done} of {runs} runs, {} s", begun.elapsed().as_secs()));
        if !gained.is_empty() {
            say(gained.join(", "));
        }
        if why.is_empty() { Ok(()) } else { Err(format!("the repeat stopped{why}")) }
    }

    /// Wait until the repeat is over: how many runs were done, or also why it stopped.
    fn watch(&mut self, runs: u32) -> Result<u32, (u32, String)> {
        let words = |screen: &str| parse_screen(screen).into_iter().map(|i| i.3).collect::<Vec<_>>();
        let mut run = run_of(&parse_screen(&self.screen), runs).unwrap_or(0);
        // How many looks showed the same, and how many since the last run began.
        let (mut same, mut looks) = (0, 0);
        loop {
            let before = words(&self.screen);
            self.look_again();
            same = if words(&self.screen) == before { same + 1 } else { 0 };
            let items = parse_screen(&self.screen);
            let now = run_of(&items, runs).unwrap_or(run).max(run);
            looks = if now > run { 0 } else { looks + 1 };
            run = now;
            if self.screen.starts_with("BattleGameOver") {
                return Err((run.saturating_sub(1), format!("the battle of run {run} is lost")));
            }
            if results(&self.screen) && (run == runs && same > 1 || same > STILL.1) {
                return if run == runs { Ok(runs) } else { Err((run, "the results stay open".into())) };
            }
            if same > if field(&self.screen) { STILL.0 } else { STILL.1 } || looks > LONG {
                return Err((run.saturating_sub(1), "nothing goes on any more: see the screen".into()));
            }
            rest();
        }
    }

    /// Go through the pages of the results and collect what they tell.
    pub(super) fn gained(&mut self, stage: &str) -> Vec<String> {
        let mut all: Vec<String> = Vec::new();
        for _ in 0..12 {
            let Some(at) = past_results(&self.screen).filter(|_| results(&self.screen) && !self.screen.starts_with("BattleGameOver")) else { break };
            let width = frame(&self.screen).map_or(900.0, |f| f.0);
            for gain in gains(&self.all_rows(), width, stage) {
                if !all.contains(&gain) {
                    all.push(gain);
                }
            }
            self.tap(at);
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{game, SAID};
    use std::{cell::RefCell, rc::Rc};

    /// A quest with its pages up to the departure, and then what comes with each look.
    struct Quest { page: &'static str, party: u32, on: bool, repeats: bool, goals: bool, runs: u32, title: &'static str, show: Vec<String> }

    fn battle(run: &str) -> String {
        format!("WaveBattleScene 900 1600\n0 450 90 {run}\n1 450 200 repeatswitch\n2 450 300 evoke gauge 1/3\n")
    }

    const SUMMARY: &str = "ResultSummaryScene 900 1600\n0 68 77 Results\n1 741 181 Damage Details\n2 450 378 Latius Woods - South\n3 450 400 +3\n4 450 462 Gil coin 511\n5 450 539 Unit EXP 2,300\n6 450 813 Golden Egg x 9\n7 450 891 Life Orb\n8 161 1279 (New Companion) Repeat\n9 739 1285 Terra\n10 450 1391 Next\n";
    const LIST: &str = "DungeonScene 900 1600\n0 90 90 return\n1 450 400 ★3/3 Latius Woods - North energy 7 battles 3 difficulty 24\n2 450 500 ★3/3 Latius Woods - South energy 7 battles 3 difficulty 24\n";

    impl Quest {
        fn screen(&self) -> String {
            let words = |w: &[String]| format!("{}Scene 900 1600\n", self.page) + &w.iter().enumerate().map(|(i, l)| format!("{i} 450 {} {l}\n", 100 * i + 100)).collect::<String>();
            let words = |w: &[&str]| words(&w.iter().map(|w| w.to_string()).collect::<Vec<_>>());
            match self.page {
                "Home" | "NoGoals" => words(&["menu"]),
                "Dungeon" | "Other" => LIST.into(),
                "MissionChallenge" => words(&["Latius Woods - South", "mission +selected", "Next"]),
                "SupportSelect" => "SupportSelectScene 900 1600\n0 107 746 Firion lv 80\n1 450 650 GrumpyTiger 68 friendpoint +5 hp 2825 mp 186 atk 264 def 235 mag 103 spr 143\n2 107 982 lv Miyuki 5\n3 450 887 Moumou 45 friendpoint +5 hp 531 mp 46 atk 34 def 31 mag 39 spr 34\n".into(),
                "ReadyForMission" => words(&["return", "party_load", self.title, "function", &format!("Party {}", self.party), "mini_arrow_l", "mini_arrow_r", "Companion", "repeatsetting", "departure 7"]),
                "MissionRepeatSetting" => words(&["OFF", if self.on { "ON" } else { "ON +unselected" }, &format!("({}) {}{REPEAT}", if self.repeats { "on" } else { "off" }, if self.goals { "Autoplay " } else { "" }), "1Times", &self.runs.to_string(), "99Times", "OK"]),
                _ => self.show[0].clone(),
            }
        }
        fn answer(&mut self, cmd: &str) -> String {
            for step in cmd.split(';') {
                match step.split(' ').collect::<Vec<_>>()[..] {
                    ["t", _, y] => {
                        let y: f32 = y.parse().unwrap();
                        let label = parse_screen(&self.screen()).into_iter().find(|i| i.2 == y).map_or(String::new(), |i| i.3);
                        match (self.page, label.as_str()) {
                            ("Dungeon" | "Other", l) => {
                                assert!(l.contains("South"));
                                self.page = "MissionChallenge";
                            }
                            ("MissionChallenge", "Next") => self.page = "SupportSelect",
                            ("SupportSelect", l) => {
                                assert!(l.starts_with("GrumpyTiger"), "the best one: {l}");
                                self.page = "ReadyForMission";
                            }
                            ("ReadyForMission", "mini_arrow_r") => self.party = 10.min(self.party + 1),
                            ("ReadyForMission", "repeatsetting") => self.page = "MissionRepeatSetting",
                            ("MissionRepeatSetting", "ON +unselected") if self.party == 7 => {}
                            ("MissionRepeatSetting", "ON +unselected") => self.on = true,
                            ("MissionRepeatSetting", l) if l.ends_with(REPEAT) => self.repeats = self.party != 8,
                            ("MissionRepeatSetting", "OK") => self.page = "ReadyForMission",
                            ("ReadyForMission", l) if l.starts_with("departure") => {
                                assert!(self.on && self.repeats && self.runs == 3 && self.party == 6);
                                self.page = "";
                            }
                            ("", "Next" | "") if self.show[0].starts_with("Result") => _ = self.show.remove(0),
                            (page, label) => panic!("a tap on '{label}' of {page}"),
                        }
                    }
                    ["num", _] if self.party == 9 => {}
                    ["num", n] => self.runs = n.parse().unwrap(),
                    // It ends on the page of the quest, not in its list.
                    ["to", "quest", ..] => self.page = if self.goals { "MissionChallenge" } else { "SupportSelect" },
                    // A look: the battles go on, and the results of a run that is not the last. Those of the last stay.
                    ["d", "300", _] if self.page.is_empty() && self.show.len() > 1 && (!self.show[0].starts_with("ResultSummary") || self.show.iter().any(|s| s.starts_with("WaveBattle"))) => _ = self.show.remove(0),
                    ["m" | "d" | "a", ..] => {}
                    _ => panic!("{step}"),
                }
            }
            self.screen()
        }
    }

    fn quest(page: &'static str, show: &[String]) -> Session {
        let quest = Rc::new(RefCell::new(Quest { page, party: 4, on: false, repeats: false, goals: page != "NoGoals", runs: 1, title: if page == "Other" { "Latius Woods - North" } else { "Latius Woods - South" }, show: show.to_vec() }));
        let screen = quest.borrow().screen();
        SAID.take();
        game(&screen, move |cmd| quest.borrow_mut().answer(cmd)).0
    }

    fn told() -> Vec<String> {
        SAID.take().iter().map(|l| l.split(" runs, ").next().unwrap().to_string()).collect()
    }

    const AUTO: [&str; 7] = ["Latius", "Woods", "-", "South", "3", "party", "6"];

    #[test]
    fn the_game_repeats_a_quest_and_what_it_gave_is_told() {
        let runs = [battle("1/3"), SUMMARY.into(), battle("2/3 Kunai Rain 1"), battle("3/3"), "ResultSummaryScene 900 1600\n0 68 77 Results\n1 450 600 Your rank rose to 25 .\n".into(), SUMMARY.into(), LIST.into()];
        for (page, words) in [("Home", &AUTO[..]), ("Dungeon", &AUTO), ("Home", &["1110102", "3", "party", "6"]), ("NoGoals", &AUTO), ("NoGoals", &["1110102", "3", "party", "6"])] {
            quest(page, &runs).auto(words).unwrap();
            assert_eq!(told(), ["Latius Woods - South: 3 runs begin", "Latius Woods - South: 3 of 3", "Your rank rose to 25 ., Gil 511, Unit EXP 2,300, Golden Egg x9, Life Orb"]);
        }
    }

    #[test]
    fn the_party_of_an_earlier_objective_is_not_taken() {
        std::fs::write(cached(TURNED), "6 4 Another Quest").unwrap();
        quest("Home", &[battle("1/3"), battle("3/3"), SUMMARY.into(), LIST.into()]).auto(&AUTO[..5]).unwrap(); // it departs only with 6
    }

    #[test]
    fn why_a_repeat_stopped_is_told() {
        let stops = |show: &[String]| {
            let e = quest("Dungeon", show).auto(&AUTO).unwrap_err();
            (told()[1].clone(), e)
        };
        assert_eq!(stops(&[battle("1/3"), battle("2/3"), SUMMARY.into(), LIST.into()]), ("Latius Woods - South: 2 of 3".into(), "the repeat stopped: the results stay open".into()));
        assert_eq!(stops(&[battle("1/3"), battle("2/3")]), ("Latius Woods - South: 1 of 3".into(), "the repeat stopped: nothing goes on any more: see the screen".into()));
        // Also while its question for lapis is not there yet nothing is tapped.
        for lost in ["0 450 600 Continue for 100 lapis?\n1 450 900 no\n", "0 450 600 battle_result\n"] {
            let lost = format!("BattleGameOverScene 900 1600\n{lost}");
            assert_eq!(stops(&[battle("1/3"), lost]), ("Latius Woods - South: 0 of 3".into(), "the repeat stopped: the battle of run 1 is lost".into()));
        }
        // A long turn shows the same for a while, the results of a run too, and all runs together take many looks.
        let long = |run: &str| (0..250).map(|turn| battle(&format!("{run} Kunai Rain {turn}"))).collect::<Vec<_>>();
        let runs = [vec![battle("1/3"); 20], long("1/3"), vec![SUMMARY.into(); 5], long("2/3"), vec![battle("3/3"), SUMMARY.into(), LIST.into()]].concat();
        quest("Dungeon", &runs).auto(&["Latius;Woods", "-", "South", "3", "party", "6"]).unwrap();
        assert_eq!(told()[1], "Latius Woods - South: 3 of 3");
        // A part of the name is enough for the open list, and the whole one is told.
        quest("Dungeon", &[battle("1/3"), battle("3/3"), SUMMARY.into(), LIST.into()]).auto(&["South", "3", "party", "6"]).unwrap();
        assert_eq!(told()[1], "Latius Woods - South: 3 of 3");
        assert!(quest("NoGoals", &[]).auto(&["Woods", "3"]).unwrap_err().starts_with("'Woods' is not the whole name"), "without a page of its objectives");
        assert_eq!(quest("Home", &[]).auto(&["South", "3"]).unwrap_err(), "'South' is not the whole name of a quest: 'Latius Woods - South' is open. Nothing has begun");
        assert!(quest("Other", &[]).auto(&AUTO).unwrap_err().contains("the page before another quest is open"));
        for (party, what) in [("7", "ON"), ("8", "the choice that repeats"), ("9", "the number")] {
            assert!(quest("Dungeon", &[]).auto(&["South", "3", "party", party]).unwrap_err().ends_with("Nothing has begun"), "the settings do not take {what}");
        }
        assert_eq!(quest("Dungeon", &[]).auto(&["South", "3", "party", "12"]).unwrap_err(), "there is no way to party 12");
        for words in [&["Latius Woods"][..], &["5"], &["Latius", "100"], &[]] {
            assert!(quest("Dungeon", &[]).auto(words).unwrap_err().contains("1 to 99 runs"));
        }
        assert_eq!(run_of(&parse_screen(&battle("evoke gauge 3/3")), 3), None);
    }
}
