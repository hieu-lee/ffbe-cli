use super::*;

fn plan() -> Plan {
    parse("stone,human a/b/c/d/e").unwrap()
}

#[test]
fn syntax_and_limits() {
    let p = parse("stone,human,beast a / b / c / d / e +2:fire=100 +fire=50 +charm +2:esper=golem +enemy-ice=-50").unwrap();
    assert_eq!(p.slots[1].min[&RES], 100);
    assert_eq!(p.slots[4].min[&RES], 50);
    assert_eq!(p.slots[0].min[&(AILS + 9)], 100);
    assert_eq!(p.resist[1], -50);
    for q in [
        "stone a/b/c/d",
        "stone a/b/c/d/e/f/g",
        "stone,human,beast,plant a/b/c/d/e",
        "stone a/b/c/d/e +6:ice=50",
        "stone a/b/c/d/e +fire",
        "stone a/b/c/d/e +stop=101",
        "stone a/b/c/d/e +esper=golem",
        "stone a/b/c/d/e +card=x",
        "stone a/b/c/d/e +1:card",
        "stone a/b/c/d/e +support",
        "stone a/b/c/d/e +1:support=0",
    ] {
        assert!(parse(q).is_err(), "{q}")
    }
}

#[test]
fn xons_copy_stats_and_killers_but_not_amps() {
    for id in ["401016307", "401008107", "820990407"] {
        let mut p = plan();
        p.races = vec![0];
        support(&[id, "810004627", "401016727", "810003827", "100040007"], &mut p);
        let a = &p.slots[4].aura;
        assert_eq!((a.stats, a.kp[0], a.km[0], a.amp[1]), ([1000; 4], 300, 300, 200));
    }
    let mut p = plan();
    support(&["100040007", "810004627", "401016727", "810003827", "100044827"], &mut p);
    assert_eq!(p.slots[0].aura.kp[0], 0);
    assert_eq!(p.slots[0].aura.stats[0], 350);
}

fn attack(name: &str, needle: &str) -> Attack {
    resolve(name)
        .unwrap()
        .into_iter()
        .find_map(|line| {
            let cols: Vec<_> = line.split('\t').collect();
            cols[7..].iter().find(|x| x.contains(needle)).map(|x| Attack::read(x, cols[3]))
        })
        .unwrap()
}
#[test]
fn payoff_by_class() {
    let p = plan();
    let damage = |a: Attack, stat: usize, n: i32| {
        let u = Unit { lv: 120, base: [300; 6], ..Default::default() };
        let mut t = totals(&u, &[None; 13], &Skills::new());
        t.v[stat] += n;
        Form { unit: u, attacks: vec![a] }.score(&t, &[None; 13], &p, &p.slots[0]).unwrap().damage
    };
    let ratio = |name, needle, key, n| damage(attack(name, needle), key, n) / damage(attack(name, needle), key, 0);
    let check = |name, needle, key, n, expected: f64| assert!((ratio(name, needle, key, n) - expected).abs() < 1e-6, "{name} {key}");
    check("210000507", "Ronso Jump", ONE + 10, 100, 1. + 30. / 38.);
    check("210002707", "Ronso Jump+", ONE + 10, 100, 2.);
    check("ultimate regina", "Cannon - Final", ONE + 6, 300, 1.);
    check("ultimate regina", "Cannon - Final", KM + 9, 300, 2.5);
    check("determined dagger", "Lord of Thunder", KM + 9, 300, 1.);
    check("determined dagger", "Lord of Thunder", ONE + 12, 300, 4.);
    check("determined dagger", "Lord of Thunder", ONE + 6, 300, 1.6);
    check("kall", "Isberg", KP + 9, 300, 1.);
    check("kall", "Isberg", KM + 4, 300, 1.);
    check("eldryn", "Chilling Lunge", KP + 9, 300, 2.5);
    check("eldryn", "Chilling Lunge", KM + 9, 300, 1.);
    assert!(ratio("eldryn", "Chilling Lunge", FIN + 2, 300) > 1.);
    assert!(ratio("eldryn", "Chilling Lunge", FIN, 300) > 1.);
}

#[test]
fn element_mix_and_weapon_lock() {
    let mut p = plan();
    let mut req = p.slots[0].clone();
    req.aura.party = 2;
    req.aura.imbues.push((1, false));
    req.aura.amp[1] = 200;
    req.aura.imperil[0] = 220;
    req.aura.imperil[1] = 180;
    let a = attack("dark knight duane", "Cruelty Slave");
    let (mask, mult) = req.element_score(&a, 0, &p).unwrap();
    assert_eq!(elements(mask), "fire+ice");
    assert_eq!(mult, 10.5);
    req.aura.imbues[0].1 = true;
    assert_eq!(req.element_score(&a, 0, &p).unwrap().0, 1);
    req.aura.imbues = vec![(0b10111, false)];
    req.aura.party = 0;
    assert_eq!(req.element_score(&a, 0, &p).unwrap().0, 0b10111);
    p.element = Some(0);
    assert_eq!(req.element_score(&a, 0, &p), None);
    p.element = Some(1);
    assert_eq!(req.element_score(&a, 1, &p), None);
}

#[test]
fn one_turn_prayer_needs_a_donor() {
    let mut p = plan();
    let kit = support(&["100045027", "100044827", "401016307", "401016727", "810005027"], &mut p);
    assert!(kit.mirrors.iter().any(|x| x.contains("Extermination→4 copy→3 Fatal Mirror→Projected Mirror")));
    assert!(p.slots.iter().all(|r| r.aura.stats[0] == 500));
}

#[test]
fn catalog_is_well_formed() {
    let mut names = HashSet::new();
    let mut max_level = HashSet::new();
    for line in CATALOG.lines() {
        let r: Vec<_> = line.split('\t').collect();
        if r[3] == "base" {
            assert!(names.insert(r[0]))
        }
        assert!(names.contains(r[0]));
        assert_eq!(ints(r[5], ',').len(), 6);
        for text in &r[7..] {
            let a = Attack::read(text, r[3]);
            assert!((1..=4).contains(&a.class) && a.stat < 4 && a.second.is_none_or(|s| s < 4));
            if int(r[4]) >= 120 {
                max_level.insert(r[0]);
            }
        }
    }
    assert_eq!(max_level.len(), 839);
    assert_eq!(names.len(), 1243);
}

#[test]
fn optimize_fixture() {
    let root = std::env::temp_dir().join(format!("ffbe-opt-{}", std::process::id()));
    let put = |path: &str, data: &str| {
        let p = root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    };
    let ids = ["810004627", "810003827", "401016307", "401016727", "100040007", "891000001"];
    let mut units = String::new();
    for (i, id) in ids.iter().enumerate() {
        let _ = writeln!(
            units,
            r#"{{"3HriTp6B":"{id}","woghJa61":"{id}","5Mgpv8hJ":"2","9fW0TePj":"7","GPUkhv72":"20","yY7U9TsP":"60","19ykfMgL":"5","Uv6Rj1b0":"{i}"}}"#
        );
    }
    put("data/static/mst_decoded/F_UNIT_MST.ndjson", &units);
    put("data/static/mst_decoded/F_LEADER_SKILL_MST.ndjson", r#"{"Uv6Rj1b0":"5","SVT5aU9n":"20","Ga5V42LZ":"10"}"#);
    put(
        "data/static/mst_decoded/F_ABILITY_MST.ndjson",
        r#"{"Ga5V42LZ":"10","2kq0BpnD":"1001","Ha9G5sCS":"1200,0,1200,0"}
{"Ga5V42LZ":"11","KosY4a18":"1","2kq0BpnD":"89","Ha9G5sCS":"0,0,2000,0","6p90IFnC":"100040007"}"#,
    );
    put(
        "data/static/mst_decoded/F_EQUIP_ITEM_MST.ndjson",
        r#"{"J1YX9kmM":"400000001","znGsI4f8":"5","8DZGF4Nn":"60","hn42BL3Q":"80,0,0,0,0,0,0,0","D9Nb7jgd":"0,0,0,0,0,0,0,100"}
{"J1YX9kmM":"400000002","znGsI4f8":"5","8DZGF4Nn":"60","9NBV1XCS":"1","t42Xb3jV":"11"}"#,
    );
    put("data/static/mst_decoded/F_BEAST_STATUS_MST.ndjson", r#"{"Iwfx42Wo":"1","9fW0TePj":"1","aU3o2D4t":"30"}"#);
    put("data/static/text_decoded/F_TEXT_BEAST_NAME.ndjson", r#"{"key":"MST_BEAST_NAME_1","v":["Siren"]}"#);
    put("data/static/mst_decoded/F_VISION_CARD_MST.ndjson", "{\"5giCMUd2\":\"5\",\"o7Ynu1XP\":\"50,50\"}\n{\"5giCMUd2\":\"6\"}");
    put(
        "data/static/text_decoded/F_TEXT_VISION_CARD_NAME.ndjson",
        "{\"key\":\"MST_VISION_CARD_NAME_5\",\"v\":[\"Plain\"]}\n{\"key\":\"MST_VISION_CARD_NAME_6\",\"v\":[\"Other\"]}",
    );
    let save = r#"{"vision_cards":[{"user_vc_id":"a","vc_id":"5","level":1},{"user_vc_id":"b","vc_id":"5","level":1},{"user_vc_id":"c","vc_id":"6","level":1},{"user_vc_id":"d","vc_id":"6","level":3},{"user_vc_id":"e","vc_id":"6","level":2}],"inventory":{"equipment":[{"item_id":400000001,"count":1},{"item_id":400000002,"count":1}]},"beasts":[{"esper_id":1,"rarity":1,"level":4}]}"#;
    put("state/campaign.json", save);
    let ask = |opts: &str| optimize(root.to_str().unwrap(), &format!("stone {} +runs=2 {opts}", ids.join(" ")));
    let text = ask("+1:petrify +1:fire=80 +3:esper=Siren +element=ice");
    assert!(text.contains("lead 6 "), "{text}");
    assert_eq!(text.matches("400000001").count(), 1);
    assert_eq!(text.matches("400000002").count(), 1);
    assert!(text.lines().any(|l| l.starts_with("3 Phantom") && l.contains("esper Siren 1* lv4")));
    assert!(
        text.lines().any(|l| l.starts_with("5 Ultimate Regina") && l.contains("flat2000") && l.contains("Regina Cannon - Final ice")),
        "{text}"
    );
    assert!(ask("+1:petrify +2:petrify").starts_with("!opt no feasible"));
    assert!(ask("+1:esper=siren +2:esper=1").starts_with("!opt duplicate esper"));
    // A locked card goes to its slot, by name or id, the copy with the highest level first; other copies stay free.
    let card = |text: &str, slot: &str, card: &str| text.lines().any(|l| l.starts_with(slot) && l.contains(&format!("card {card}")));
    let text = ask("+5:card=plain +1:card=6 +2:card=other");
    assert!(card(&text, "5 ", "Plain lv1") && card(&text, "1 ", "Other lv3") && card(&text, "2 ", "Other lv2"), "{text}");
    assert_eq!(text.matches("card Plain").count(), 2, "{text}");
    assert!(ask("+1:card=plain +2:card=5 +3:card=5").starts_with("!opt duplicate card 5"));
    assert!(ask("+1:card=siren").starts_with("!opt card not owned"));
    // Only slot 4 is no support, so it gets the ring that slot 5 has the skill for.
    let text = ask("+1:support +2:support +3:support +5:support +6:support");
    assert!(text.lines().any(|l| l.starts_with("4 Blade") && l.contains("acc 400000002")), "{text}");
    let races = |races: &str| optimize(root.to_str().unwrap(), &format!("{races} {} +runs=1", ids.join(" ")));
    let text = races("all");
    assert!(TRIBE.iter().all(|t| text.contains(&format!(" {t}"))), "{text}");
    assert!(races("stone,human,beast,demon").starts_with("!opt need 1-3"));
    assert!(races("stone,all").starts_with("!opt race all?"));
    put("data/static/mst_decoded/F_UNIT_MST.ndjson", &units.replace("\"5Mgpv8hJ\":\"2\"", "\"5Mgpv8hJ\":\"0\""));
    assert!(ask("+2:card=plain").starts_with("!opt slot 2 cannot wear card plain"), "only Neo Vision units have cards");
    assert_eq!(std::fs::read_to_string(root.join("state/campaign.json")).unwrap(), save);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn conditional_subtotals_distinguish_same_category_items_and_espers() {
    let skill = Skill {
        owner: String::new(),
        cond: String::new(),
        stacks: false,
        fx: vec![(74, "101,100,0,0,0,0,0".into()), (63, "100,0,0,0,0,0,5".into())],
    };
    let skills = HashMap::from([("passive".to_string(), skill)]);
    let u = Unit { base: [100; 6], skills: vec!["passive".to_string()], ..Default::default() };
    let ring = |mst| Item { mst, kind: 5, cat: 60, ..Default::default() };
    let esper = |mst| Item { mst, kind: ESPER, stats: [10000; 6], ..Default::default() };
    let items = [ring(101), ring(102), esper(5), esper(6)];
    let stock = Stock { items: items.iter().collect(), count: vec![1; 5], limits: vec![vec![]; 5], skills: &skills };
    let mut prepared = Prepared::new(&u, &stock);
    for (ring, esper, atk) in [(1, 3, 400), (2, 3, 300), (2, 4, 200), (1, 3, 400)] {
        let mut set = [0; 13];
        set[4] = ring;
        set[7] = esper;
        let g = stock.gear(set);
        let t = prepared.totals(&u, &set, &g);
        assert_eq!(t.v[FIN], atk);
        assert_eq!(t.v, totals(&u, &g, &skills).v);
    }
}
