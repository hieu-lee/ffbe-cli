//! Unit lookup from the game's decoded master tables (NDJSON with obfuscated keys).

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

fn root() -> String {
    let cmd = std::fs::read("/proc/self/cmdline").unwrap_or_default();
    let pkg = String::from_utf8_lossy(cmd.split(|&b| b == 0).next().unwrap_or_default()).into_owned();
    format!("/data/data/{pkg}/files/exvius/data/static")
}

/// Value of a top-level JSON string field (`"k":"v"` or `"k": "v"`), unescaped.
fn field(line: &str, key: &str) -> Option<String> {
    let i = line.find(&format!("\"{key}\""))? + key.len() + 2;
    let rest = line[i..].trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('[').map_or(rest, str::trim_start).strip_prefix('"')?;
    let (mut out, mut it) = (String::new(), rest.chars());
    while let Some(c) = it.next() {
        match c {
            '"' => return Some(out.replace("<br>", " ")),
            '\\' => match it.next()? {
                'n' => out.push(' '),
                'u' => {
                    let hex = |it: &mut std::str::Chars| u32::from_str_radix(&it.take(4).collect::<String>(), 16).ok();
                    let mut c = hex(&mut it)?;
                    // UTF-16 surrogate pair: "\uD83D\uDE00".
                    if (0xD800..0xDC00).contains(&c) && it.next() == Some('\\') && it.next() == Some('u') {
                        c = 0x10000 + ((c - 0xD800) << 10) + hex(&mut it)?.wrapping_sub(0xDC00);
                    }
                    out.push(char::from_u32(c).unwrap_or('?'));
                }
                c => out.push(c),
            },
            c => out.push(c),
        }
    }
    None
}

fn lines(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// English texts `MST_<kind>_<id>` for the wanted ids, from one text table.
fn texts(root: &str, table: &str, kind: &str, ids: &HashSet<String>) -> HashMap<String, String> {
    let prefix = format!("MST_{kind}_");
    let mut m = HashMap::new();
    for l in lines(&format!("{root}/text_decoded/{table}.ndjson")).lines().filter(|l| l.contains(&prefix)) {
        if let Some(id) = field(l, "key").and_then(|k| k.strip_prefix(&prefix).map(str::to_string)) {
            if ids.contains(&id) {
                m.insert(id, field(l, "v").unwrap_or_default());
            }
        }
    }
    m
}

/// Display name for a battle sprite file: "monster_anime_1090010" -> "foe Hornet",
/// "unit_anime_100000202" -> "ally Lasswell" (names cached after the first load).
static NAMES: std::sync::Mutex<Option<HashMap<String, String>>> = std::sync::Mutex::new(None);

/// Free the name cache (when this agent is replaced).
pub fn clear() {
    *NAMES.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub fn sprite_name(stem: &str) -> Option<String> {
    let id = stem.strip_prefix("monster_anime_").or_else(|| stem.strip_prefix("unit_anime_"))?;
    let mut guard = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    let names = guard.get_or_insert_with(|| {
        let r = root();
        let mut m = HashMap::new();
        for (table, kind, cut) in [("F_TEXT_MONSTER_NAME", "MST_MONSTER_NAME_", 2), ("F_TEXT_UNITS_NAME", "MST_UNIT_NAME_", 0)] {
            for l in lines(&format!("{r}/text_decoded/{table}.ndjson")).lines() {
                let (Some(k), Some(v)) = (field(l, "key"), field(l, "v")) else { continue };
                if let Some(id) = k.strip_prefix(kind).filter(|id| id.len() > cut) {
                    let side = if cut > 0 { "foe" } else { "ally" };
                    m.entry(id[..id.len() - cut].to_string()).or_insert(format!("{side} {v}"));
                }
            }
        }
        m
    });
    names.get(id).cloned()
}

/// `u <name substring | unit id>`: the best match's stats, LB and learned abilities, plus
/// the other matches' ids.
pub fn unit(q: &str) -> String {
    let r = root();
    let names = lines(&format!("{r}/text_decoded/F_TEXT_UNITS_NAME.ndjson"));
    if names.is_empty() {
        return format!("!no unit data under {r}\n");
    }
    let ql = q.to_lowercase();
    let mut ids: Vec<(String, String)> = Vec::new();
    for l in names.lines() {
        let (Some(k), Some(n)) = (field(l, "key"), field(l, "v")) else { continue };
        let id = k.trim_start_matches("MST_UNIT_NAME_").to_string();
        if id == q || n.to_lowercase().contains(&ql) {
            ids.push((id, n));
        }
    }
    // Prefer exact names, then the highest rarity form (largest id within a series).
    ids.sort_by_key(|(id, n)| (n.to_lowercase() != ql, std::cmp::Reverse(id.clone())));
    let mut seen = HashSet::new();
    ids.retain(|(id, n)| seen.insert(n.clone()) || id == q);
    let Some((id, name)) = ids.first().cloned() else { return "!no unit\n".into() };
    let mut o = String::new();
    if ids.len() > 1 {
        let others: Vec<String> = ids[1..].iter().take(8).map(|(id, n)| format!("{id} {n}")).collect();
        let _ = writeln!(o, "also: {}", others.join(", "));
    }
    let mst = lines(&format!("{r}/mst_decoded/F_UNIT_MST.ndjson"));
    let u = mst.lines().find(|l| field(l, "3HriTp6B").as_deref() == Some(id.as_str())).unwrap_or("");
    let series = field(u, "woghJa61").unwrap_or_default();
    let mut learn: Vec<(u32, bool, String)> = Vec::new();
    for l in lines(&format!("{r}/mst_decoded/F_UNIT_SERIES_LV_ACQUIRE_MST.ndjson")).lines() {
        if series.is_empty() || field(l, "woghJa61").as_deref() != Some(series.as_str()) {
            continue;
        }
        let lv = field(l, "7wV3QZ80").and_then(|v| v.parse().ok()).unwrap_or(0);
        for (k, magic) in [("1Zsh27mS", false), ("i6kc1jN0", true)] {
            for a in field(l, k).unwrap_or_default().split(',').filter(|x| !x.is_empty()) {
                learn.push((lv, magic, a.to_string()));
            }
        }
    }
    learn.sort();
    learn.dedup();
    let set = |magic: bool| learn.iter().filter(|x| x.1 == magic).map(|x| x.2.clone()).collect::<HashSet<_>>();
    let (abil, mag, me) = (set(false), set(true), HashSet::from([id.clone()]));
    let (an, ad) = (texts(&r, "F_TEXT_ABILITY_NAME", "ABILITY_NAME", &abil), texts(&r, "F_TEXT_ABILITY_EXPLAIN_SHORT", "ABILITY_SHORTDESCRIPTION", &abil));
    let (mn, md) = (texts(&r, "F_TEXT_MAGIC_NAME", "MAGIC_NAME", &mag), texts(&r, "F_TEXT_MAGIC_EXPLAIN_SHORT", "MAGIC_SHORTDESCRIPTION", &mag));
    let (ln, ld) = (texts(&r, "F_TEXT_LIMIT_BURST_NAME", "LIMITBURST_NAME", &me), texts(&r, "F_TEXT_LIMIT_BURST_DES", "LIMITBURST_DESCRIPTION", &me));
    let max = |k: &str| field(u, k).and_then(|v| v.split(',').nth(1).map(str::to_string)).unwrap_or_default();
    let _ = writeln!(
        o,
        "{id} {name} {}* hp{} mp{} atk{} def{} mag{} spr{}",
        field(u, "9fW0TePj").unwrap_or_default(),
        max("em5hx4FX"), max("L0MX7edB"), max("o7Ynu1XP"), max("6tyb58Kc"), max("Y9H6TWnv"), max("sa8Ewx3H")
    );
    if let Some(n) = ln.get(&id) {
        let _ = writeln!(o, "LB {n}: {}", ld.get(&id).map_or("", String::as_str));
    }
    for (lv, magic, a) in learn {
        let (n, d) = if magic { (mn.get(&a), md.get(&a)) } else { (an.get(&a), ad.get(&a)) };
        if let Some(n) = n {
            let _ = writeln!(o, "L{lv} {n}: {}", d.map_or("", String::as_str));
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::field;

    #[test]
    fn reads_string_fields_and_first_array_item() {
        assert_eq!(field(r#"{"key": "MST_UNIT_NAME_1", "v": ["Rain ★", "x"]}"#, "v").as_deref(), Some("Rain ★"));
        assert_eq!(field(r#"{"3HriTp6B":"401013307","G4L0YIB2":"Paladin \"S\""}"#, "G4L0YIB2").as_deref(), Some("Paladin \"S\""));
        assert_eq!(field(r#"{"a":"1"}"#, "b"), None);
        assert_eq!(field(r#"{"v":["\uD83D\uDE00 x"]}"#, "v").as_deref(), Some("😀 x"));
    }
}
