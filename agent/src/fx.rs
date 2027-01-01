//! Skill effects as text: a small interpreter for the game's own explain templates
//! (`F_TEXT_PROCESS_*TYPE_EXPLAIN_LONG`), with shorter templates for the common effect types.

use crate::data::{field, Db, BAD, ELEM, EQUIP, ROLE, TRIBE};
use std::fmt::Write as _;

/// Short templates in the game's template language, by (passive, effect type). Extra tags:
/// `dmg` damage, `st` stat list, `turns`, `x` percent as multiplier, `equips`, `kill`, `who`.
const SHORT: &[(bool, &[&str], &str)] = &[
    (false, &["1"], "<dmg mod=7 mul=6><if cond=param;8/ne/0> acc+<param index=8>%</if>"),
    (false, &["15"], "<dmg mod=6><if cond=param;7/ne/0> acc+<param index=7>%</if>"),
    (false, &["21"], "<dmg mod=3> ignore <param index=4 fmt=abs>% DEF"),
    (false, &["70"], "<dmg mod=3> ignore <param index=4 fmt=abs>% SPR"),
    (false, &["102"], "<if1 cond=param;4/eq/blank><dmg by=DEF mod=3></if1><if1 cond=param;4/ne/blank>cast <param index=4>/turn of: <cats index=1><if2 cond=param;2/ne/0> + <skill_list index=2></if2><if2 cond=param;3/ne/0> except <skill_list index=3></if2></if1>"),
    (false, &["53"], "<if1 cond=param;4/eq/blank>hide <param index=1><if2 cond=param;1/ne/param;2>-<param index=2></if2>t</if1><if1 cond=param;4/ne/blank>cast <param index=1>/turn of: <skill_list index=4></if1>"),
    (false, &["103"], "<dmg by=SPR mod=3>"),
    (false, &["40"], "<dmg> ATK x<calc form=param;9/200>/MAG x<calc form=param;10/200>"),
    (false, &["72"], "<dmg mod=3 add=4> +<x index=4>/use, <param index=6 sub=1> times max"),
    (false, &["126"], "<if cond=param;1/gt/1><stat index=1>-based </if><dmg mod=4 add=5> +<x index=5>/use, <param index=7 sub=1> times max"),
    (false, &["134"], "jump <dmg mod=5> after <param index=3><if cond=param;3/ne/param;4>-<param index=4></if>t on trigger"),
    // Few parameters: casts of a magic school, else a jump.
    (false, &["52"], "<if1 cond=param;5/eq/blank>cast <param index=2>/turn of: <if2 cond=param;1/eq/0>white/black/green magic</if2><if2 cond=param;1/gt/0><cats index=1 swap=1></if2></if1><if1 cond=param;5/ne/blank>jump <dmg mod=5> after <param index=3><if2 cond=param;3/ne/param;4>-<param index=4></if2>t</if1>"),
    (false, &["41"], "fixed <param index=1> <dmg>"),
    (false, &["2"], "HP+<param index=3> +<x index=4> MAG/SPR"),
    (false, &["8", "30"], "<if cond=ty/eq/8>H</if><if cond=ty/eq/30>M</if>P regen <calc form=param;3/param;4 var=1><calc form=var;1+0><if cond=param;1/ne/0> +x<calc form=param;1/param;4 var=1><calc form=var;1/100> MAG/SPR</if><turns index=4>"),
    (false, &["16"], "HP+<param index=1>"),
    (false, &["17"], "MP+<param index=1>"),
    (false, &["65"], "<if cond=param;1/ne/0>HP+<param index=1></if> <if cond=param;2/ne/0>MP+<param index=2></if>"),
    (false, &["64"], "<if cond=param;1/ne/0>HP+<param index=1>%</if> <if cond=param;2/ne/0>MP+<param index=2>%</if>"),
    (false, &["4"], "revive <param index=1>% HP"),
    (false, &["27"], "reraise <param index=1>% HP<turns index=2>"),
    (false, &["3", "24"], "<st list=0;0;1;2;3;4><turns index=5><if cond=ty/eq/3><if1 cond=param;7/eq/1>*</if1></if>"),
    (false, &["33"], "<resist_elem list=1;1/2;2/3;3/4;4/5;5/6;6/7;7/8;8> res<turns index=10>"),
    (false, &["7"], "<resist_badstate list=1;1/2;2/3;3/4;4/5;5/6;6/7;7/8;8> res<turns index=10>"),
    (false, &["6"], "inflict <atk_badstate list=1;1/2;2/3;3/4;4/5;5/6;6/7;7/8;8>"),
    (false, &["88"], "inflict <atk_badstate list=9;1><turns index=2>"),
    (false, &["60"], "inflict <atk_badstate list=10;2><turns index=1>"),
    (false, &["89"], "<st list=0;0;1;2;3;4> <resist_badstate list=9;5/10;6> break/stop/charm res<turns index=7>"),
    (false, &["163"], "<equips index=1> res -<param index=2><if cond=param;2/ne/param;3>-<param index=3></if>%<turns index=5>"),
    (false, &["92", "93"], "<killt p=1><if cond=ty/eq/92>phys</if><if cond=ty/eq/93>mag</if> killer<turns index=9>"),
    (false, &["153", "154"], "<killt p=1 n=6>less <if cond=ty/eq/153>phys</if><if cond=ty/eq/154>mag</if> dmg taken<turns index=8>"),
    (false, &["95"], "imbue phys <flags><turns index=9>"),
    (false, &["149"], "<elems index=2> dmg (LB/<if cond=param;1/eq/0>abi</if><if cond=param;1/eq/1>magic</if>)<turns index=4><if cond=param;5/eq/0>*</if>"),
    (false, &["141"], "dispel <buffs index=1>"),
    (false, &["59"], "dispel<if cond=param;1/eq/1> buffs</if><if cond=param;1/eq/2> debuffs/stop/charm/berserk</if><if cond=param;1/eq/0> buffs and debuffs</if><if cond=param;2/gt/0>, <param index=2> max</if>"),
    (false, &["125"], "LB<if cond=param;1/lt/10000>+<param index=1 fmt=abs><if1 cond=param;1/ne/param;2>-<param index=2 fmt=abs></if1></if><if cond=param;1/ge/10000> full</if>"),
    (false, &["32"], "evoke gauge+<param index=1><if cond=param;1/ne/param;2>-<param index=2></if>"),
    (false, &["63"], "LB fill rate+<param index=1>%<turns index=2>"),
    (false, &["120"], "LB dmg+<param index=1>%<turns index=2><if cond=param;4/eq/0>*</if>"),
    (false, &["87"], "calls allies"),
    (false, &["101"], "dmg taken-<param index=1>%<turns index=2><if cond=param;4/eq/0>*</if>"),
    (false, &["18"], "phys dmg taken-<param index=1>%<turns index=2><if cond=param;4/eq/0>*</if>"),
    (false, &["19"], "mag dmg taken-<param index=1>%<turns index=2><if cond=param;4/eq/0>*</if>"),
    (false, &["127"], "barrier <param index=1><turns index=2>"),
    (false, &["61"], "draw attacks+<param index=1>%<turns index=2>"),
    (false, &["54"], "mirage <param index=1 fmt=abs> hit<turns index=2>"),
    (false, &["136", "171"], "<if cond=ty/eq/171>LB </if>mod+<x index=4><turns index=5><who>"),
    (false, &["130"], "<ability index=1> [every <param index=3 param_div=: div_index=1 add=1>t<if cond=div_param;3;:;1/ne/div_param;3;:;2><if1 cond=div_param;3;:;2/eq/0>, not at start</if1><if1 cond=div_param;3;:;2/ne/0>, first after <param index=3 param_div=: div_index=2 add=1>t</if1></if>]"),
    (false, &["157"], "<ability index=1> [<param index=4>/battle]"),
    (false, &["132"], "after <param index=3>t<if cond=param;4/ne/100> <param index=4>%</if>: <ability index=1>"),
    (false, &["100"], "unlock<turns index=4><if1 cond=param;3/gt/0><if2 cond=param;3/lt/100> <param index=3>x</if2></if1>: <skill_list index=2>"),
    (false, &["1006"], "unlock<turns index=1>: <skill_list index=2>"),
    (false, &["98"], "<if1 cond=param;2/ne/sid>unlock<turns index=5>: <ability index=2></if1><if1 cond=param;2/eq/sid>cast <param index=1>/turn of: <skill_list index=4></if1>"),
    (false, &["168"], "<if1 cond=param;5/ne/sid>unlock<turns index=7>: <ability index=5></if1><if1 cond=param;5/eq/sid>cast <param index=4>/turn of: <cats index=1><if2 cond=param;2/ne/0> + <skill_list index=2></if2></if1>"),
    (false, &["97"], "<if1 cond=param;3/ne/sid>unlock<turns index=4>: <ability index=3></if1><if1 cond=param;3/eq/sid>cast <param index=2>/turn of: <if2 cond=param;1/eq/0>white/black/green magic</if2><if2 cond=param;1/gt/0><cats index=1 swap=1></if2></if1>"),
    (false, &["9"], "<param index=1><if cond=param;1/ne/param;2>-<param index=2></if>% of current HP as <dmg> dmg"),
    (false, &["26"], "HP+<param index=1><if cond=param;1/ne/param;2>-<param index=2></if>%<if cond=param;3/ne/100> <param index=3>% chance</if>"),
    (false, &["1015"], "<if cond=param;1/ne/0>morale+<param index=1></if><if cond=param;2/ne/0> morale+<param index=2> per <roles index=3><if1 cond=param;3/eq/0><if2 cond=param;5/ne/0><tribes index=5></if2> unit</if1></if>"),
    (false, &["1014"], "<if cond=param;4/ne/0><calc form=param;4/param;5>/battle</if><if cond=param;5/gt/1>, needs <param index=5> charges</if><if cond=param;6/ne/0>, recharges</if>"),
    (false, &["1016"], "<if cond=param;3/ne/param;2><morale index=3></if> <dmg mod=1> +<x index=4> per <param index=5>% morale <if cond=param;7/eq/0>away from</if><if cond=param;7/eq/1>above</if><if cond=param;7/eq/2>below</if> 100, max <param index=6>%"),
    (false, &["162"], "<if cond=param;1/ne/0>phys acc<signed index=1>% </if><if cond=param;2/ne/0>mag acc<signed index=2>%</if><turns index=3><if cond=param;5/eq/0>*</if>"),
    (false, &["42"], "<dmg mod=5> each, <param index=3><if cond=param;3/ne/param;4>-<param index=4></if> attacks"),
    (false, &["58"], "sing<turns index=5>: <st list=0;0;1;2;3;4>"),
    (false, &["99"], "<ability index=6>; combo after <skill_list index=2>: <ability index=4>"),
    (false, &["160"], "field <field_effect_link index=1>"),
    (true, &["1", "1001"], "<st list=5;6;1;2;3;4>"),
    (true, &["89"], "<st list=5;6;1;2;3;4 fixed=1>"),
    (true, &["3"], "<resist_elem list=1;1/2;2/3;3/4;4/5;5/6;6/7;7/8;8> res"),
    (true, &["2"], "<resist_badstate list=1;1/2;2/3;3/4;4/5;5/6;6/7;7/8;8> res"),
    (true, &["55"], "<st list=0;0;1;2;3;4> <resist_badstate list=9;5/10;6> break/stop/charm res"),
    (true, &["6"], "<if cond=param;8/gt/0>2-handed </if><equip index=1>: <st list=6;7;2;3;4;5>"),
    (true, &["11"], "<kill t=1 p=2 m=3>"),
    (true, &["75"], "<equips index=1>: <kill t=2 p=3 m=4>"),
    (true, &["98"], "<if cond=param;1/ne/0><equips index=1>: </if>chain cap+<param index=2>%"),
    (true, &["99"], "one <equips index=3>: gear <stat index=1>+<param index=2>%"),
    (true, &["13", "70"], "<if cond=param;3/eq/0>one 1-handed weapon</if><if cond=param;3/eq/1>one 2-handed weapon</if><if cond=param;3/ge/2>one weapon</if>: gear <if cond=ty/eq/13>ATK</if><if cond=ty/eq/70>MAG</if>+<param index=1>%<if cond=param;2/gt/0> acc+<param index=2>%</if>"),
    (true, &["69"], "two weapons: gear <stat index=1>+<param index=2>%"),
    (true, &["10003"], "one <if cond=param;7/ne/1>1-handed </if>weapon: gear <st list=1;2;3;5;4;6>"),
    (true, &["68"], "LB dmg+<param index=1>%"),
    (true, &["32"], "MP+<param index=1>%/t"),
    (true, &["33"], "LB+<param index=1>/t"),
    (true, &["31"], "LB fill rate+<param index=1>%"),
    (true, &["22"], "phys evade+<param index=1>%"),
    (true, &["54"], "mag evade+<param index=2>%"),
    (true, &["17"], "jump dmg+<param index=1>%"),
    (true, &["24"], "draw attacks+<param index=1>%"),
    (true, &["25"], "draw attacks-<param index=1>%"),
    (true, &["84"], "chain dmg+<param index=1>%"),
    (true, &["85"], "elem chain dmg+<param index=1>%"),
    (true, &["56", "35"], "battle start/revive/shift: <ability index=1>"),
    (true, &["103"], "battle start: <ability index=1>"),
    (true, &["66"], "turn start<if cond=param;2/ne/100> <param index=2>%</if>: <ability index=1>"),
    (true, &["49", "50"], "counter <if cond=ty/eq/49>phys</if><if cond=ty/eq/50>mag</if> <param index=1>%<if cond=param;4/ne/0> <param index=4>/t</if><if cond=param;3/ne/0>: <ability index=3></if>"),
    (true, &["12"], "counter phys <param index=1>%<if cond=param;3/ne/0> <param index=3>/t</if>"),
    (true, &["51"], "survive KO <param index=2>% <param index=4>x if HP><param index=1>%"),
    (true, &["100"], "<if cond=param;4/ne/0><equip index=4>: </if>normal attack becomes: <ability index=1>"),
    (true, &["72"], "LB becomes: <ability index=1>"),
    (true, &["73"], "mod+<x index=4><who>"),
    (true, &["53"], "cast <param index=1>/turn of: <skill_list index=4>"),
    (true, &["102"], "cast <param index=4>/turn of: <cats index=1><if cond=param;2/ne/0> + <skill_list index=2></if><if cond=param;3/ne/0> except <skill_list index=3></if>"),
    (true, &["52"], "cast <param index=2>/turn of: <if cond=param;1/eq/0>white/black/green magic</if><if cond=param;1/gt/0><cats index=1 swap=1></if>"),
    (true, &["10007"], "<skill_list index=1> when morale <if cond=param;3/eq/0><</if><if cond=param;3/ne/0>></if><param index=2>%"),
    (true, &["63"], "stats from <if cond=param;7/ne/0><beast index=7></if><if cond=param;7/eq/0>espers</if>: <st list=5;6;1;2;3;4>"),
    (true, &["21", "64"], "<if cond=param;2/ne/0><beast index=2> </if><if cond=ty/eq/21>evoked esper</if><if cond=ty/eq/64>evoke</if> dmg+<param index=1>%"),
    (true, &["105"], "<kill t=1 p=2 m=2> (raises the cap)"),
    (true, &["14"], "dual wield<if cond=param;1/ne/none> <equips index=1 sep=,></if>"),
    (true, &["5"], "can equip <equip index=1>"),
];

/// Wordy phrases of the game's templates and their short form, applied in order.
const SHRINK: &[(&str, &str)] = &[
    ("\u{2019}", "'"),
    ("Active until KO'd", "until KO"),
    ("*Activates one time each regardless of equipment conditions.", ""),
    ("The following ability effects are activated", ""),
    ("Status Ailment Removal", "cure"),
    ("Cures:", ""),
    (" (Up to a maximum of )", ""),
    ("Simultaneous Casting", "Multicast"),
    ("*Not dispellable.", "*"),
    ("*Not dispellable", "*"),
    (", caster's", ":"),
    ("When HP is", "HP"),
    (" will be boosted by ", " +"),
    ("*Activates only when armed with a one-handed weapon with the other hand empty.", ""),
    (" for 2 turns", " 2t"),
    (" turn(s)", "t"),
    (" time(s)", "x"),
];

/// What a boost of param 3 applies to: effect types of the boosted skills.
const TYPES: &[(&str, &str)] = &[
    ("1", "ATK"), ("15", "MAG"), ("21", "ignore-DEF"), ("22", "ATK killer"), ("23", "MAG killer"), ("40", "hybrid"),
    ("52", "jump"), ("134", "jump"), ("70", "ignore-SPR"), ("72", "MAG ramping"), ("126", "ATK ramping"),
    ("102", "DEF"), ("103", "SPR"), ("124", "evoke"), ("1016", "morale"),
];

const STAT: [&str; 6] = ["HP", "MP", "ATK", "DEF", "MAG", "SPR"];

/// Effect target by the (scope, count) codes of a skill.
fn target(scope: &str, count: &str) -> &'static str {
    match (scope, count) {
        ("1", "1") => "1 enemy",
        ("1", "2") => "enemies",
        ("1", "3") => "random enemy",
        ("2", "1") => "1 ally",
        ("2", "2") => "allies",
        ("2", "3") => "random ally",
        ("5", "1") => "other ally",
        ("5", _) => "other allies",
        ("6", "1") => "anyone",
        ("4" | "6", _) => "everyone",
        _ => "self",
    }
}

/// "1.50" -> "1.5", "30.00" -> "30".
fn num(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn val(s: &str) -> f64 {
    s.trim().parse().unwrap_or(f64::NAN)
}

/// One effect of one skill while its template is rendered.
struct Fx<'a> {
    db: &'a Db,
    /// The ids of other skills in it are those of monsters.
    monster: bool,
    /// Id of the skill, its effect type, params, damage class (1 phys, 2 mag, 3 hybrid), hits.
    sid: &'a str,
    ty: &'a str,
    p: Vec<&'a str>,
    class: &'a str,
    elem: &'a str,
    hits: usize,
    depth: u8,
    refs: &'a mut Vec<String>,
    vars: [f64; 10],
}

impl Fx<'_> {
    fn param(&self, i: &str) -> &str {
        i.parse::<usize>().ok().and_then(|i| self.p.get(i.wrapping_sub(1))).copied().unwrap_or("0")
    }

    /// An operand of a condition or formula: a literal, `param;N[;separator;K]`, `cnt;N;sep`, ...
    fn operand(&self, s: &str) -> String {
        let v: Vec<&str> = s.split(';').collect();
        let arg = |i: usize| v.get(i).copied().unwrap_or("");
        let nth = |p: &str, sep: &str, k: &str| p.split(sep).nth(val(k) as usize - 1).unwrap_or("").to_string();
        match v[0] {
            "param" | "div_param" if v.len() >= 4 => nth(self.param(arg(1)), arg(2), arg(3)),
            "param" | "div_param" | "adr" => self.param(v[v.len() - 1]).to_string(),
            "cnt" => self.param(arg(1)).matches(arg(2)).count().to_string(),
            "var" => num(self.vars[val(arg(1)) as usize % 10]),
            "atk_type" => self.class.into(),
            "atk_elem" => names(self.elem, &ELEM).len().to_string(),
            "sid" => self.sid.into(),
            "ty" => self.ty.into(),
            _ => s.into(),
        }
    }

    fn cond(&self, c: &str) -> bool {
        let v: Vec<&str> = c.split('/').collect();
        let any = |hit: fn(f64) -> bool| (val(v[1]) as usize..=val(v[2]) as usize).any(|i| hit(val(self.param(&i.to_string()))));
        match (v[0], v.len()) {
            ("plus", 3) => any(|x| x > 0.0),
            ("minus", 3) => any(|x| x < 0.0),
            (_, 3) => {
                if v[2] == "blank" {
                    let i = v[0].trim_start_matches("param;").parse().unwrap_or(0);
                    return (self.p.len() < i) == (v[1] == "eq");
                }
                let a = self.operand(v[0]);
                let same = |b: &str| a == b || val(&a) == val(b);
                let list = v[2].starts_with(|c: char| c.is_ascii_digit()) && v[2].contains(';');
                let b = if list { String::new() } else { self.operand(v[2]) };
                match v[1] {
                    "eq" if list => v[2].split(';').any(same),
                    "eq" => same(&b),
                    "ne" => !same(&b),
                    "gt" => val(&a) > val(&b),
                    "ge" => val(&a) >= val(&b),
                    "lt" => val(&a) < val(&b),
                    "le" => val(&a) <= val(&b),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// `A op B op C`, evaluated left to right.
    fn calc(&self, form: &str) -> f64 {
        let (mut acc, mut op, mut start) = (0.0, '+', 0);
        for (i, c) in form.char_indices().chain([(form.len(), '=')]) {
            if i > start && "+-*/=".contains(c) {
                let v = val(&self.operand(&form[start..i]));
                match op {
                    '+' => acc += v,
                    '-' => acc -= v,
                    '*' => acc *= v,
                    _ => acc /= v,
                }
                (op, start) = (c, i + 1);
            }
        }
        acc
    }

    fn skill_name(&mut self, id: &str) -> String {
        if !self.monster {
            return self.db.skill_name(id);
        }
        // `monster::habits` reads the tables with the names, for all `refs`.
        self.refs.push(id.to_string());
        format!("#{id}#")
    }

    /// Names of the skills in an `&` list; `follow` also queues them for their own line.
    fn skills(&mut self, ids: &str, follow: bool) -> String {
        let mut v: Vec<String> = Vec::new();
        for id in ids.split('&').filter(|x| !matches!(*x, "" | "0")) {
            let n = self.skill_name(id);
            if !v.contains(&n) {
                v.push(n);
            }
            if follow && !self.monster {
                self.refs.push(id.to_string());
            }
        }
        v.join(", ")
    }

    /// Render a template into `o`.
    fn render(&mut self, mut t: &str, o: &mut String) {
        while let Some(i) = t.find('<') {
            o.push_str(&t[..i]);
            let Some(end) = t[i..].find('>').map(|e| i + e) else {
                t = &t[i..]; // a plain "<"
                break;
            };
            let tag = &t[i + 1..end];
            t = &t[end + 1..];
            let (name, rest) = tag.split_once(' ').unwrap_or((tag, ""));
            let attr = |k: &str| rest.split(' ').find_map(|a| a.strip_prefix(k)?.strip_prefix('=')).unwrap_or("");
            // A block: <if3 cond=..>..</if3>; gray text is a footnote.
            let footnote = name == "color=195:195:195";
            if footnote || name.starts_with("if") || name.starts_with("sgIf") {
                let close = if footnote { "</color>".into() } else { format!("</{name}>") };
                let (body, next) = t.split_once(&close).unwrap_or((t, ""));
                t = next;
                if !footnote && self.cond(attr("cond")) {
                    self.render(body, o);
                }
                continue;
            }
            self.tag(name, &attr, o);
        }
        o.push_str(t);
    }

    fn tag<'t>(&mut self, name: &str, attr: &dyn Fn(&str) -> &'t str, o: &mut String) {
        let mut v = self.param(attr("index")).to_string();
        if !attr("div_index").is_empty() {
            v = v.split(attr("param_div")).nth(val(attr("div_index")) as usize - 1).unwrap_or("").to_string();
        }
        // "elem;param/elem;param" -> "fire+50% ice-20%".
        let pairs = |f: &Self, names: &[&str]| {
            let mut s: Vec<String> = Vec::new();
            for (n, p) in attr("list").split('/').filter_map(|x| x.split_once(';')) {
                let p = val(f.param(p));
                if p != 0.0 {
                    s.push(format!("{}{:+}%", names.get(val(n) as usize - 1).unwrap_or(&"?"), p));
                }
            }
            s.join(" ")
        };
        match name {
            "br" | "hr" | "t" => o.push('\n'),
            "param" if val(&v).is_nan() => o.push_str(&v),
            "param" => {
                let max = if attr("max").is_empty() { f64::MAX } else { val(attr("max")) };
                let mut x = val(&v).min(max);
                x += val(attr("add")).max(0.0) - val(attr("sub")).max(0.0);
                o.push_str(&num(if attr("fmt") == "abs" { x.abs() } else { x }));
            }
            "calc" => {
                let x = self.calc(attr("form"));
                match attr("var") {
                    "" if x.is_nan() => {}
                    "" => o.push_str(&num(x)),
                    i => self.vars[val(i) as usize % 10] = x,
                }
            }
            "signed" => o.push_str(&format!("{:+}", val(&v))),
            "roles" if v == "0" => {}
            "roles" => o.push_str(&v.split('&').map(|r| lookup_id(ROLE, r)).collect::<Vec<_>>().join("/")),
            "tribes" => o.push_str(&v.split('&').map(|t| lookup(&TRIBE, t)).collect::<Vec<_>>().join("/")),
            "morale" => o.push_str(["ATK/MAG-based", "ATK-based", "DEF-based", "MAG-based", "SPR-based"].get(val(&v) as usize).unwrap_or(&"")),
            "x" => o.push_str(&format!("x{}", num(val(&v) / 100.0))),
            "dmg" => {
                let by = if attr("by").is_empty() { String::new() } else { format!("{} ", attr("by")) };
                let mut x = val(self.param(attr("mod")));
                if !attr("add").is_empty() {
                    x += val(self.param(attr("add")));
                }
                if !attr("mul").is_empty() && val(self.param(attr("mul"))) != 0.0 {
                    x *= val(self.param(attr("mul"))) / 100.0;
                }
                let _ = write!(o, "{by}{}", self.class_name());
                if !attr("mod").is_empty() {
                    let _ = write!(o, " x{}", num(x / 100.0));
                }
                self.elem(o);
            }
            "atk_type" => o.push_str(self.class_name()),
            "atk_elem" => self.elem(o),
            "turns" => match val(&v) as i32 {
                0 => {}
                1..=99 => o.push_str(&format!(" {v}t")),
                _ => o.push_str(" until KO"),
            },
            "st" => {
                let pct = if attr("fixed").is_empty() { "%" } else { "" };
                let mut s: Vec<(String, Vec<&str>)> = Vec::new();
                for (n, i) in STAT.iter().zip(attr("list").split(';')) {
                    let x = val(self.param(i));
                    if i != "0" && x != 0.0 && !x.is_nan() {
                        // Stats with the same value share it: "ATK/DEF+20%".
                        let x = format!("{x:+}{pct}");
                        match s.iter_mut().find(|g| g.0 == x) {
                            Some(g) => g.1.push(n),
                            None => s.push((x, vec![n])),
                        }
                    }
                }
                let s: Vec<String> = s.iter().map(|(x, n)| format!("{}{x}", n.join("/"))).collect();
                o.push_str(&s.join(" "));
            }
            "status" => o.push_str(lookup(&STAT[2..], attr("index"))),
            "stat" => o.push_str(lookup(&STAT[2..], &v)),
            "tribe" => o.push_str(lookup(&TRIBE, &v)),
            "badstate" => o.push_str(lookup(&BAD, &v)),
            "equip" => o.push_str(lookup_id(EQUIP, &v)),
            "equips" => {
                let sep = if attr("sep").is_empty() { "&" } else { attr("sep") };
                let w: Vec<&str> = v.split(sep).map(|x| lookup_id(EQUIP, x)).collect();
                o.push_str(&if w.len() >= 15 { "weapon".into() } else { w.join("/") });
            }
            // Skill categories; some effect types number black magic before white.
            "cats" => {
                let names = if attr("swap").is_empty() { ["white magic", "black magic", "green magic", "blue magic", "abilities"] } else { ["black magic", "white magic", "green magic", "blue magic", "abilities"] };
                o.push_str(&v.split('&').map(|c| lookup(&names, c)).collect::<Vec<_>>().join("/"));
            }
            // Killers: parallel `&` lists of tribe, physical % and magic %.
            "kill" => {
                let [t, p, m] = ["t", "p", "m"].map(|k| self.param(attr(k)).split('&').map(String::from).collect::<Vec<_>>());
                let mut groups: Vec<(String, Vec<&str>)> = Vec::new();
                for (i, t) in t.iter().enumerate() {
                    let at = |l: &[String]| l.get(i).filter(|x| *x != "0").cloned();
                    let what = match (at(&p), at(&m)) {
                        (Some(p), Some(m)) if p == m => format!("+{p}%"),
                        (p, m) => [(p, "phys"), (m, "mag")].iter().filter_map(|(x, k)| Some(format!(" {k}+{}%", x.as_ref()?))).collect(),
                    };
                    match groups.iter_mut().find(|g| g.0 == what) {
                        Some(g) => g.1.push(lookup(&TRIBE, t)),
                        None => groups.push((what, vec![lookup(&TRIBE, t)])),
                    }
                }
                let s: Vec<String> = groups.iter().map(|(w, t)| format!("{} killer{w}", if t.len() == TRIBE.len() { "all".into() } else { t.join("/") })).collect();
                o.push_str(&s.join(" "));
            }
            // "tribe&percent" params; tribe 0 = all.
            "killt" => {
                let n = if attr("n").is_empty() { 8 } else { val(attr("n")) as usize };
                for (t, x) in self.p.iter().take(n).filter_map(|x| x.split_once('&')) {
                    let _ = write!(o, "{}+{x}% ", if t == "0" { "all" } else { lookup(&TRIBE, t) });
                }
            }
            "flags" => o.push_str(&names(&self.p[..self.p.len().min(8)].join(","), &ELEM).join("/")),
            "elems" => o.push_str(&percents(&v.replace('&', ","), &ELEM)),
            "resist_elem" => o.push_str(&pairs(self, &ELEM)),
            "resist_badstate" | "atk_badstate" => o.push_str(&pairs(self, &BAD)),
            "who" => {
                let class = lookup(&["phys abilities", "mag abilities", "hybrid abilities", "other abilities"], self.param("2")).to_string();
                let types: Vec<&str> = self.param("3").split('&').map(|t| TYPES.iter().find(|x| x.0 == t).map_or("", |x| x.1)).filter(|x| !x.is_empty()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
                let ids = self.param("1").to_string();
                let s = [self.skills(&ids, false), class, types.join("/")].into_iter().find(|s| !s.is_empty() && s != "?");
                let _ = write!(o, " for {}", s.unwrap_or_else(|| "all".into()));
            }
            // A delayed effect can start itself again.
            "ability" if v == self.sid => o.push_str("repeats"),
            "ability" if self.monster => o.push_str(&self.skill_name(&v)),
            "ability" => o.push_str(&skill(self.db, &v, self.depth + 1, self.refs)),
            "ability_name" => o.push_str(&self.skill_name(&v)),
            "ability_name_link" | "skill_list" => {
                let s = self.skills(&v, true);
                o.push_str(&s);
            }
            "field_effect_link" => o.push_str(&field_effect(self.db, &v)),
            "beast" => o.push_str(&self.db.name("esper", &v)),
            "item" => o.push_str(&self.db.name("item", &v)),
            "sg_unit_series" => o.push_str(&self.db.name("unit", &v)),
            "equip_item" => o.push_str(&self.db.name("gear", &v)),
            "buffs" => o.push_str(&buffs(&v)),
            // Styling (color, font, arg) and closing tags.
            _ => {}
        }
    }

    fn class_name(&self) -> &'static str {
        lookup(&["phys", "mag", "hybrid", "fixed"], self.class)
    }

    /// " ice 8hit"
    fn elem(&self, o: &mut String) {
        let e = names(self.elem, &ELEM).join("/");
        if !e.is_empty() {
            let _ = write!(o, " {e}");
        }
        if self.hits > 1 {
            let _ = write!(o, " {}hit", self.hits);
        }
    }
}

/// Name number `n` (1-based) of a list.
fn lookup<'a>(names: &[&'a str], n: &str) -> &'a str {
    n.parse::<usize>().ok().and_then(|i| names.get(i.wrapping_sub(1))).copied().unwrap_or("?")
}

fn lookup_id(names: &[(&str, &'static str)], id: &str) -> &'static str {
    names.iter().find(|n| n.0 == id).map_or("?", |n| n.1)
}

/// Names of the non-zero entries of a csv.
pub fn names<'a>(csv: &str, names: &[&'a str]) -> Vec<&'a str> {
    csv.split(',').zip(names).filter(|(v, _)| val(v) != 0.0 && !val(v).is_nan()).map(|(_, n)| *n).collect()
}

/// Non-zero entries of a csv of percentages: "ice+30% dark-50%".
pub fn percents(csv: &str, names: &[&str]) -> String {
    let nz = csv.split(',').zip(names).filter(|(v, _)| val(v) != 0.0 && !val(v).is_nan());
    nz.map(|(v, n)| format!("{n}{:+}%", val(v))).collect::<Vec<_>>().join(" ")
}

/// Buff ids that a dispel removes: "ATK/DEF up, ice/dark res down".
fn buffs(ids: &str) -> String {
    const GROUPS: &[(usize, &[&str], &str)] = &[
        (1, &["ATK", "DEF", "MAG", "SPR"], " up"), (5, &["ATK", "DEF", "MAG", "SPR"], " down"), (9, &ELEM, " res up"),
        (17, &ELEM, " res down"), (27, &ELEM, " imbue"),
    ];
    let ids: Vec<usize> = ids.split('&').filter_map(|x| x.parse().ok()).collect();
    let mut out: Vec<String> = Vec::new();
    for (first, names, what) in GROUPS {
        let n: Vec<&str> = names.iter().enumerate().filter(|(i, _)| ids.contains(&(first + i))).map(|(_, n)| *n).collect();
        if !n.is_empty() {
            out.push(format!("{}{what}", if n.len() == 8 { "elem".into() } else { n.join("/") }));
        }
    }
    let known = |x: &usize| GROUPS.iter().any(|(first, names, _)| (*first..first + names.len()).contains(x));
    if !ids.iter().all(known) {
        out.push("other effects".into());
    }
    out.join(", ")
}

/// Area effect: its text, plus the numbers when the text has none.
fn field_effect(db: &Db, id: &str) -> String {
    let text = db.text("FIELD_EFFECT_EXPLAIN_LONG", "FIELD_EFFECT_EXPLAIN_LONG_", id);
    let row = db.mst("FIELD_EFFECT", "Kj4V1iGe").get(id);
    let mut o = strip(&text);
    if !o.contains(|c: char| c.is_ascii_digit()) {
        for p in field(&row, "Ha9G5sCS").unwrap_or_default().split('@') {
            let v: Vec<&str> = p.split(',').map(|x| x.split('&').find(|x| *x != "0").unwrap_or("0")).collect();
            let s = percents(&v.join(","), if v.len() == 4 { &STAT[2..] } else { &ELEM });
            if !s.is_empty() && !o.contains(&s) {
                let _ = write!(o, " ({s})");
            }
        }
    }
    let turns = field(&row, "k6Y8ysMA").unwrap_or_default();
    if val(&turns) > 0.0 {
        let _ = write!(o, " {turns}t");
    }
    o
}

/// Text without `<tags>`.
pub fn strip(s: &str) -> String {
    let mut o = String::new();
    for part in s.split('<') {
        o.push_str(if o.is_empty() && !s.starts_with('<') { part } else { part.split_once('>').map_or(part, |x| x.1) });
    }
    o
}

/// Join the lines of a rendered template; drop empty ones and zero values ("ATK: 0%").
fn tidy(s: &str) -> String {
    let mut s = s.to_string();
    for (from, to) in SHRINK {
        s = s.replace(from, to);
    }
    let mut o = String::new();
    for l in s.split('\n') {
        let l = l.split_whitespace().collect::<Vec<_>>().join(" ");
        if l.is_empty() || l.ends_with(": 0%") || l.ends_with(": 0") || STAT.iter().any(|s| l.strip_suffix(':') == Some(s)) {
            continue;
        }
        if !o.is_empty() {
            o.push_str(if o.ends_with([':', ']', ',']) { " " } else { ", " });
        }
        o.push_str(&l);
    }
    o.trim_end_matches([':', ' ']).to_string()
}

/// Conditions and costs in the skill's own columns.
fn terms(db: &Db, row: &str) -> (String, String) {
    let f = |k| field(row, k).unwrap_or_default();
    let mut cost: Vec<String> = Vec::new();
    match f("6X0fxsdw").as_str() {
        "" => {}
        c => cost.push(format!("{} magic", lookup(&["white", "black", "green", "blue"], c))),
    }
    let mp = f("8cY9hejo");
    if !matches!(mp.as_str(), "" | "0") {
        cost.push(format!("{mp}MP"));
    }
    if let Some((k, n)) = f("Q9uV5zqc").split_once(':') {
        cost.push(format!("{n}{}", if k == "1" { "evoke" } else { "LB" }));
    }
    let mut only: Vec<String> = Vec::new();
    // The units that it works for: rules, or unit ids (of each form of a unit).
    let owner = f("6p90IFnC");
    match owner.strip_prefix("2@") {
        Some(rules) => only.extend(rules.split(',').map(|r| db.rule(r))),
        None => {
            // Some ids are of units that this game does not have; those have no name.
            for name in owner.split(',').map(|u| db.name("unit", u.trim())).filter(|n| !n.chars().all(|c| c.is_ascii_digit())) {
                if !only.contains(&name) {
                    only.push(name);
                }
            }
            if only.is_empty() && !owner.is_empty() {
                only.push("units not in this game".into());
            }
        }
    }
    // "6@21:id@1" = with that gear; "8@id@1" = with that esper.
    for c in f("t5Q4wZ7v").split(',') {
        let v: Vec<&str> = c.split('@').collect();
        match (v[0], v.get(1).and_then(|x| x.split_once(':'))) {
            ("6", Some((kind, id))) => only.push(db.goods_name(kind, id)),
            ("8", _) => only.push(db.name("esper", v[1])),
            _ => {}
        }
    }
    only.dedup();
    let only = if only.is_empty() { String::new() } else { format!(" (only with {})", only.join("/")) };
    (cost.join(" "), only)
}

/// What a skill (ability, magic or limit burst) does, on one line. Skills it unlocks are
/// added to `refs`.
pub fn skill(db: &Db, id: &str, depth: u8, refs: &mut Vec<String>) -> String {
    if depth > 4 {
        refs.push(id.to_string());
        return db.skill_name(id);
    }
    let Some((kind, row)) = db.skill_row(id) else { return db.skill_name(id) };
    let f = |k: &str| field(&row, k).unwrap_or_default();
    let (cost, only) = terms(db, &row);
    let mut o = cost;
    let mut params = f("Ha9G5sCS");
    let mut levels: Vec<(u32, String, String)> = Vec::new();
    if kind == "lb" {
        // Damage and cost at the highest LB level.
        let level = |l: &String| (val(&field(l, "7wV3QZ80").unwrap_or_default()) as u32, field(l, "7LIoPpG9").unwrap_or_default(), field(l, "Ha9G5sCS").unwrap_or_default());
        levels.extend(db.mst("LIMITBURST_LV", "PR2HIc71").rows("PR2HIc71", id).iter().map(level));
        levels.sort();
        if let Some((_, cost, p)) = levels.last() {
            params = p.clone();
            let _ = write!(o, "{cost}LB");
        }
    }
    let show = |params: &str, refs: &mut Vec<String>| effects(db, id, kind, &|k| if k == "Ha9G5sCS" { params.to_string() } else { f(k) }, depth, refs);
    let fx = show(&params, refs);
    // What it does at the levels where a unit starts and where one that is not awakened ends.
    let max = levels.last().map_or(0, |l| l.0);
    levels.retain(|l| l.0 == max || l.0 == 1 || l.0 == 40);
    levels.iter_mut().for_each(|l| l.2 = if l.0 == max { fx.clone() } else { show(&l.2, &mut Vec::new()) });
    let weaker = lb_levels(&levels);
    // A wrapper has the cost of the skill in it.
    if o.is_empty() || fx.starts_with(&o) {
        o = fx;
    } else if !fx.is_empty() {
        let _ = write!(o, "; {fx}");
    }
    for l in db.mst("CHAIN_FAMILY_DETAIL", "ULAYukCb").all(id) {
        let family = format!("; chain {}", db.text("CHAIN_FAMILY_NAME", "MST_CHAIN_FAMILY_NAME_", &field(&l, "wNqUFdyn").unwrap_or_default()));
        if !o.contains(&family) {
            o.push_str(&family);
        }
    }
    o + &weaker + &only
}

/// One effect of a skill that deals damage: how many times ATK²/DEF, and how many times MAG²/SPR; its elements. `other`: it
/// comes from DEF or SPR of the unit instead of ATK or MAG.
#[derive(Debug, PartialEq)]
pub struct Blow { pub atk: f32, pub mag: f32, pub elems: Vec<usize>, pub other: bool }

impl Blow {
    /// About how many times ATK²/DEF. Of a hybrid the two halves are not alike, so it counts as one of them, which is careful.
    pub fn times(&self) -> f32 {
        if self.atk > 0.0 && self.mag > 0.0 { (self.atk + self.mag) / 2.0 } else { self.atk + self.mag }
    }
}

/// What a skill deals, from its line: 1.87 times ATK²/DEF for "enemies: phys x1.4 7hit ignore 25% DEF". A limit burst counts as
/// at its first level, as nobody knows here how far it is; where the line does not tell that, as about two thirds.
pub fn blows(line: &str) -> Vec<Blow> {
    let number = |s: &str| s[..s.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(s.len())].parse::<f32>().ok();
    let (line, levels) = line.split_once("; L1:").unwrap_or((line, ""));
    let first = levels.split(' ').find_map(|w| number(w.strip_prefix('x')?));
    let element = |e: &str| ELEM.iter().position(|n| *n == e);
    let one = |effect: &str| {
        let after = |word: &str| number(effect.split_once(word)?.1);
        // The number that stands first, and what it is of ATK and of MAG: half of "hybrid x2" each, and "ATK x1/MAG x1" is halved already.
        let hybrid = || after("hybrid x").map(|x| (x, x / 2.0, x / 2.0)).or_else(|| Some((after(" ATK x")?, after(" ATK x")?, after("/MAG x")?)));
        // "[MAG-Based] mag Damage: 80, HP Absorption: 30% of damage dealt"
        let drains = |word: &str| after(word).map(|x| x / 100.0);
        let (told, atk, mag) = after("phys x").or_else(|| drains(" phys Damage: ")).map(|x| (x, x, 0.0))
            .or_else(|| after("mag x").or_else(|| drains(" mag Damage: ")).map(|x| (x, 0.0, x))).or_else(hybrid)?;
        let other = ["DEF phys", "SPR mag", "DEF-based", "SPR-based"].iter().any(|w| effect.contains(w));
        // "phys x1 each, 4 attacks", "4-6 attacks"
        let count = effect.split_once(" each, ").and_then(|e| e.1.split(' ').next()).map_or(1.0, |n| {
            let (least, most) = n.split_once('-').unwrap_or((n, n));
            number(least).zip(number(most)).map_or(1.0, |(a, b)| (a + b) / 2.0)
        });
        let ignored = effect.split_once(" ignore ").and_then(|i| number(i.1)).unwrap_or(0.0).min(99.0);
        let elems = effect.split(' ').find_map(|w| w.split('/').map(element).collect::<Option<Vec<_>>>()).unwrap_or_default();
        Some((told, Blow { atk: atk * count / (1.0 - ignored / 100.0), mag: mag * count / (1.0 - ignored / 100.0), elems, other }))
    };
    // What it unlocks can stand there with its whole line ("unlock 3t: 20MP; enemies: ..") or only by its name, and what comes in
    // a later turn with its line.
    let whole = |e: &str| e.split_once("unlock ").and_then(|u| u.1.split_once(": ")).is_some_and(|(_, skill)| {
        let cost = skill.trim_start_matches(|c: char| c.is_ascii_digit());
        skill.contains(": ") || cost != skill && ["MP", "LB"].iter().any(|k| cost.starts_with(k))
    });
    let now = line.split("; ").take_while(|e| !whole(e) && !e.contains("after "));
    let mut all: Vec<(f32, Blow)> = now.filter_map(one).collect();
    let grown = first.zip(all.first()).map_or(if levels.contains("other effects") { 0.65 } else { 1.0 }, |(first, now)| first / now.0);
    all.iter_mut().for_each(|b| (b.1.atk, b.1.mag) = (b.1.atk * grown, b.1.mag * grown));
    all.into_iter().map(|b| b.1).collect()
}

/// "; L1: 12900LB x150, L40: x150" = cost and damage of a limit burst at the levels (level, cost,
/// effects) before the last one, as far as they differ from it: the words of the effects that are
/// others there, of more than three only the damage ("x500 other effects").
fn lb_levels(levels: &[(u32, String, String)]) -> String {
    let Some(((_, cost, fx), before)) = levels.split_last() else { return String::new() };
    let top: Vec<&str> = fx.split(' ').collect();
    let mut o = String::new();
    for (level, c, fx) in before {
        let words: Vec<&str> = fx.split(' ').collect();
        let mut other: Vec<&str> = words.iter().zip(&top).filter(|(a, b)| a != b).map(|x| *x.0).collect();
        let c = if c == cost { String::new() } else { format!(" {c}LB") };
        let mut more = "";
        if words.len() != top.len() {
            // Not word against word: nothing to compare.
            (other, more) = (Vec::new(), " other effects");
        } else if other.len() > 3 {
            other.retain(|w| w.strip_prefix('x').is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit())));
            more = " other effects";
        }
        let less = other.iter().map(|w| format!(" {}", w.trim_end_matches(';'))).collect::<String>() + more;
        if !(less.is_empty() && c.is_empty()) {
            let _ = write!(o, "{}L{level}:{c}{less}", if o.is_empty() { "; " } else { ", " });
        }
    }
    o
}

/// The effects of a skill whose fields `f` gives, with their targets. In those of a monster's
/// skill `#id#` stands for the name of another one.
pub fn effects(db: &Db, id: &str, kind: &str, f: &dyn Fn(&str) -> String, depth: u8, refs: &mut Vec<String>) -> String {
    let passive = f("KosY4a18") == "1";
    let (types, elem, class) = (f("2kq0BpnD"), f("Jn6BbR2P"), f("Isb1GDe2"));
    let (params, scope, count, frames) = (f("Ha9G5sCS"), f("a4hXTIm0"), f("oPD4yL58"), f("a9DvZ70c"));
    let nth = |s: &str, i: usize| s.split('@').nth(i).or(s.split('@').next_back()).unwrap_or("").to_string();
    let (mut last, mut unknown) = ("", types.is_empty());
    let mut fx: Vec<String> = Vec::new();
    for (i, ty) in types.split('@').enumerate().filter(|x| !x.1.is_empty()) {
        let p = nth(&params, i);
        let hits = nth(&frames, i);
        let mut x = Fx {
            db, monster: kind == "monster", sid: id, ty, class: &class, elem: &elem, depth, refs, vars: [0.0; 10],
            p: p.split(',').collect(),
            hits: hits.split('-').filter(|x| !x.is_empty()).count(),
        };
        let mut s = String::new();
        let short = SHORT.iter().find(|t| t.0 == passive && t.1.contains(&ty));
        match short {
            Some(t) => x.render(t.2, &mut s),
            None => {
                let t = db.effect(passive, ty);
                unknown |= t.is_empty();
                // The game has no words for some effects of monsters.
                if t.is_empty() && x.monster { s.push('?') } else { x.render(&t, &mut s) }
            }
        }
        let s = tidy(&s);
        if s.is_empty() {
            continue; // an effect with zero params: animation only
        }
        let to = target(&nth(&scope, i), &nth(&count, i));
        // A wrapper of another skill shows that skill's own targets.
        let wrapper = short.is_some_and(|t| t.2.starts_with("<ability"));
        fx.push(if passive || wrapper || last == to { s } else { format!("{to}: {s}") });
        if !wrapper {
            last = to;
        }
    }
    // The texts are those of the player's skills.
    if kind != "monster" && (unknown || fx.is_empty()) {
        let text = strip(&db.skill_text(id));
        if !text.is_empty() && !text.contains("Refer to long") {
            fx.push(text);
        }
    }
    fx.join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fx<'a>(db: &'a Db, refs: &'a mut Vec<String>, params: &'a str) -> Fx<'a> {
        Fx { db, monster: false, sid: "7", ty: "1", p: params.split(',').collect(), class: "1", elem: "0,1,0,0,0,0,0,0", hits: 8, depth: 0, refs, vars: [0.0; 10] }
    }

    fn show(params: &str, template: &str) -> String {
        let (db, mut refs, mut o) = (Db::new(String::new()), Vec::new(), String::new());
        fx(&db, &mut refs, params).render(template, &mut o);
        tidy(&o)
    }

    #[test]
    fn the_power_of_a_skill_is_read_from_its_line() {
        let round = |line| (blows(line).iter().map(|b| b.atk + b.mag).sum::<f32>() * 100.0).round() / 100.0;
        assert_eq!(round("3MP; enemies: phys x1.3 5hit"), 1.3);
        assert_eq!(round("12MP; enemies: phys x1.4 7hit ignore 25% DEF"), 1.87);
        assert_eq!(round("1200LB; 1 enemy: phys x2.9 12hit; L1: x2.2"), 2.2);
        assert_eq!(round("1400LB; enemies: phys x3.35 12hit; inflict poison+59%; L1: 1300LB x2.4 poison+40%"), 2.4);
        assert_eq!(round("9MP; 1 enemy: phys x1 fire; mag x2 ice"), 3.0);
        assert_eq!(blows("9MP; 1 enemy: hybrid 9hit ATK x0.6/MAG x0.6"), [Blow { atk: 0.6, mag: 0.6, elems: vec![], other: false }], "120% in the tables");
        assert_eq!(blows("900LB; 1 enemy: hybrid ATK x2/MAG x3; L1: x1/MAG x1.5"), [Blow { atk: 1.0, mag: 1.5, elems: vec![], other: false }]);
        assert_eq!(blows("9MP; 1 enemy: hybrid x2"), [Blow { atk: 1.0, mag: 1.0, elems: vec![], other: false }]);
        assert_eq!(round("900LB; 1 enemy: phys x2 9hit; L1: other effects"), 1.3);
        assert_eq!(round("7MP; allies: HP+600"), 0.0);
        assert_eq!(blows("5MP; 1 enemy: [MAG-Based] mag Damage: 80, HP Absorption: 30% of damage dealt"), [Blow { atk: 0.0, mag: 0.8, elems: vec![], other: false }]);
        assert_eq!(round("12MP; 1 enemy: phys x1.4; [ATK-Based] phys Damage: 80, HP Absorption: 30% of damage dealt"), 2.2);
        assert_eq!(round("10MP; 1 enemy: [MAG-Based] MP Damage (mag): 30, MP Absorption: 30% of damage dealt"), 0.0);
        let burst = blows("1200LB; enemies: mag x3 ice/lightning; fire-20% res 3t; L1: x2");
        assert_eq!(burst, [Blow { atk: 0.0, mag: 2.0, elems: vec![1, 2], other: false }]);
        assert_eq!([round("16MP; enemies: phys x1 each, 4 attacks"), round("16MP; enemies: phys x1.2 each, 4-6 attacks")], [4.0, 6.0]);
        assert_eq!(blows("9MP; 1 enemy: DEF phys x3"), [Blow { atk: 3.0, mag: 0.0, elems: vec![], other: true }]);
        assert_eq!(blows("9MP; 1 enemy: fixed 9999 fixed"), []);
        assert_eq!(blows("9MP; 1 enemy: phys x1.5 3hit"), [Blow { atk: 1.5, mag: 0.0, elems: vec![], other: false }]);
        assert_eq!(round("9MP; enemies: phys x3; self: unlock 3t: 20MP; enemies: phys x10"), 3.0);
        assert_eq!(round("9MP; enemies: phys x3; self: unlock 3t: enemies: phys x10"), 3.0);
        assert_eq!(round("9MP; self: unlock 3t: Secret Edge; 1 enemy: phys x5"), 5.0);
        assert_eq!([Blow { atk: 1.5, mag: 1.5, elems: vec![], other: false }, Blow { atk: 0.0, mag: 2.0, elems: vec![], other: false }].map(|b| b.times()), [1.5, 2.0]);
    }

    #[test]
    fn templates_follow_conditions_lists_and_formulas() {
        let t = "<color=default>Regen</color>:<if1 cond=param;2/lt/100><if2 cond=param;2/ge/0> for <param index=2> turn(s)</if2></if1><if cond=param;2/eq/-1> forever</if><br>Per turn: <calc form=param;1/param;2><hr><color=195:195:195>*note</color>";
        assert_eq!(show("300,3", t), "Regen: for 3t, Per turn: 100");
        assert_eq!(show("300,-1", t), "Regen: forever, Per turn: -300");
        assert_eq!(show("5&9", "<if cond=cnt;1;&/gt/0><param index=1 param_div=& div_index=2></if><if cond=cnt;1;&/gt/1>no</if>"), "9");
        assert_eq!(show("7", "<if cond=adr;1/eq/sid>self</if>"), "self");
        assert_eq!(show("0,11", "<equip index=1>, <equips index=2>"), "any weapon, instrument");
        assert_eq!(show("4", "<if cond=param;3/ne/blank>x</if><calc form=param;1-1 var=1><calc form=var;1*param;1>"), "12");
        assert_eq!(show("0,20", "ATK: <param index=1>%<t>DEF: <param index=2>%"), "DEF: 20%");
    }

    #[test]
    fn a_limit_burst_says_how_weak_its_low_levels_are() {
        let l = |rows: &[(u32, &str, &str)]| lb_levels(&rows.iter().map(|r| (r.0, r.1.to_string(), r.2.to_string())).collect::<Vec<_>>());
        let kuja = [(1, "12900", "DEF-87% 4t; mag x150 fire 24hit"), (40, "9000", "DEF-87% 4t; mag x150 fire 24hit"), (50, "9000", "DEF-87% 4t; mag x1100 fire 24hit")];
        assert_eq!(l(&kuja), "; L1: 12900LB x150, L40: x150");
        assert_eq!(l(&kuja[..2]), "; L1: 12900LB", "the damage does not grow before level 40");
        assert_eq!(l(&[(1, "6000", "allies: HP+2000; DEF+50% 3t"), (20, "6000", "allies: HP+3000; DEF+50% 3t")]), "; L1: HP+2000");
        assert_eq!(l(&[(1, "6000", "DEF-50% 3t; phys x300 9hit"), (25, "6000", "DEF-74% 3t; phys x540 9hit")]), "; L1: DEF-50% x300");
        assert_eq!(l(&[(1, "6000", "ATK-55% DEF-45% SPR-35% 3t; phys x500 xyz"), (20, "6000", "ATK-74% DEF-64% SPR-54% 3t; phys x1450 xyz")]), "; L1: x500 other effects");
        assert_eq!(l(&[(1, "6000", "phys x300"), (25, "6000", "phys x540 9hit")]), "; L1: other effects");
        assert_eq!(l(&[]), "");
    }

    #[test]
    fn a_limit_burst_is_shown_at_its_highest_level_and_the_first() {
        let g = crate::data::tests::game("lb-levels");
        g.write("data/static/mst_decoded/F_LIMITBURST_MST.ndjson", "{\"PR2HIc71\":\"900\",\"KosY4a18\":\"2\",\"a4hXTIm0\":\"1\",\"oPD4yL58\":\"1\",\"Jn6BbR2P\":\"1,0,0,0,0,0,0,0\",\"Isb1GDe2\":\"2\",\"2kq0BpnD\":\"1\",\"Ha9G5sCS\":\"0,0,0,0,0,0,100,0\",\"a9DvZ70c\":\"4:50:2:2-8:50:2:2\"}\n");
        // Not in order, and level 2 is of no interest.
        let level = |n: u32, cost: u32, damage: u32| format!("{{\"PR2HIc71\":\"900\",\"7wV3QZ80\":\"{n}\",\"7LIoPpG9\":\"{cost}\",\"Ha9G5sCS\":\"0,0,0,0,0,0,{damage},0\"}}\n");
        g.write("data/static/mst_decoded/F_LIMITBURST_LV_MST.ndjson", &[level(50, 9000, 110000), level(1, 12900, 15000), level(2, 12800, 16000), level(40, 9000, 15000)].concat());
        let db = Db::new(g.to_string());
        assert_eq!(skill(&db, "900", 0, &mut Vec::new()), "9000LB; 1 enemy: mag x1100 fire 2hit; L1: 12900LB x150, L40: x150");
    }

    #[test]
    fn short_templates_are_dense() {
        let t = |p, ty: &str| SHORT.iter().find(|t| t.0 == p && t.1.contains(&ty)).unwrap().2;
        assert_eq!(show("0,0,0,0,0,0,40000,0", t(false, "1")), "phys x400 ice 8hit");
        assert_eq!(show("0,-130,0,0,0,0,0,0,1,3", t(false, "33")), "ice-130% res 3t");
        assert_eq!(show("200,60,0,60,60,60,0", t(true, "1")), "HP/MP/DEF/SPR+60% ATK+200%");
        assert_eq!(show("4&5,100&100,100&0", t(true, "11")), "demon killer+100% human killer phys+100%");
        assert_eq!(show("0,0,900,0,0,0", t(true, "89")), "MAG+900");
        assert_eq!(show("3,5", t(false, "53")), "hide 3-5t");
        assert_eq!(show("2,503330,-1,220700&220710,1", t(false, "53")), "cast 2/turn of: 220700, 220710");
        assert_eq!(show("0,0,1,1,180", t(false, "52")), "jump phys x1.8 ice 8hit after 1t");
        assert_eq!(show("2,3,504220", t(false, "52")), "cast 3/turn of: white magic");
        assert!(show("0,50,0", t(true, "10007")).ends_with("when morale <50%"));
    }

    #[test]
    fn conditions_name_the_gear_or_esper() {
        let g = crate::data::tests::game("terms");
        g.write("data/static/text_decoded/F_TEXT_BEAST_NAME.ndjson", "{\"key\":\"MST_BEAST_NAME_1\",\"v\":[\"Siren\"]}\n");
        let only = |row: &str| terms(&Db::new(g.to_string()), row).1;
        assert_eq!(only(r#"{"t5Q4wZ7v":"8@1@1"}"#), " (only with Siren)");
        // Unit ids: the forms of a unit share its name.
        g.write("data/static/text_decoded/F_TEXT_UNITS_NAME.ndjson", "{\"key\":\"MST_UNIT_NAME_71\",\"v\":[\"Rain\"]}\n{\"key\":\"MST_UNIT_NAME_72\",\"v\":[\"Lid\"]}\n{\"key\":\"MST_UNIT_NAME_73\",\"v\":[\"Rain\"]}\n");
        assert_eq!(only(r#"{"6p90IFnC":"71,72, 73,74"}"#), " (only with Rain/Lid)");
        assert_eq!(only(r#"{"6p90IFnC":"74, 75"}"#), " (only with units not in this game)");
        assert_eq!(only(r#"{"6p90IFnC":""}"#), "");
    }

    #[test]
    fn strips_tags() {
        assert_eq!(strip("Fire <color=0:255:0>4000</color> up"), "Fire 4000 up");
        assert_eq!(strip("<b>x</b>"), "x");
    }
}
