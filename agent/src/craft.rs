//! The recipes that the player has, what they take, and how much of that is there: from the tables and the memory of the game,
//! so that nobody has to open a page to learn that a material is missing.

use crate::data::{field, Db};
use crate::tour::{bit, long};
use crate::{bag, game_base, host, rd};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

const BOOKS: u64 = 0x3a2c020; // UserRecipeBookInfo::shared()
const BITS: u64 = 0x28; // UserDictionaryBase: a text with a bit for each thing, as of the switches
const TEAM: u64 = 0x3a2b0f8; // UserTeamInfo::shared()
const GIL: u64 = 0x30;

/// What the player has, by kind and number.
type Stock = HashMap<&'static str, BTreeMap<i32, i32>>;

/// `craft`: first "gil N", then a line for each recipe that the player has, its parts with tabs between them: the button and the
/// tab of its list, its name, how many of the thing it makes are there, how many it makes at once, the gil, and "has/needs KIND NAME"
/// of each material, which is used up.
pub fn craft() -> String {
    let Some(base) = game_base() else { return "!nogame\n".into() };
    let (bits, gil) = (long(base + BOOKS + BITS), rd::<i64>(base + TEAM + GIL).unwrap_or(0));
    if bits.is_empty() {
        return bag::NOTHING.into();
    }
    let stock = ["20", "21", "22"].map(|kind| (kind, bag::of_kind(base, kind))).into();
    told(&Db::new(host::package_dir()), &bits, gil, &stock)
}

fn told(db: &Db, bits: &[u8], gil: i64, stock: &Stock) -> String {
    let mut owned = HashSet::new();
    db.mst("RECIPE_BOOK", "staFu8U1").each(|l| {
        // The book has the number of its recipe and its place in the list of all books. (UserRecipeBookInfo::getItemIndex)
        let known = field(l, "gJf3zp8a").and_then(|at| at.parse().ok()).is_some_and(|at| bit(bits, at));
        owned.extend(field(l, "8Qt4Ccew").filter(|_| known));
    });
    let mut out = format!("gil {gil}\n");
    db.mst("RECIPE", "MpNE6gB5").each(|l| {
        let get = |key| field(l, key).unwrap_or_default();
        // A recipe can have a second row for another time: one line is enough.
        if !owned.remove(&get("MpNE6gB5")) {
            return;
        }
        let (kind, id) = (get("gak9Gb3N"), get("6uIYE15X"));
        let has = |kind: &str, id: &str| id.parse().ok().and_then(|id| stock.get(kind)?.get(&id)).copied().unwrap_or(0);
        let one = |m: &str| {
            let [kind, id, needs] = m.split(':').map(str::trim).collect::<Vec<_>>()[..] else { return format!("0/1 ? {m}") };
            format!("{}/{needs} {kind} {}", has(kind, id), db.goods_name(kind, id))
        };
        let materials: Vec<String> = get("HS7V6Ww1").split(',').filter(|m| !m.trim().is_empty()).map(one).collect();
        let (button, tab) = page(db, &kind, &id, !get("SKz5q4NQ").is_empty());
        let _ = writeln!(out, "{button}\t{tab}\t{}\t{}\t{}\t{}\t{}", db.goods_name(&kind, &id), has(&kind, &id), get("Qy5EvcK1"), get("7UR4J2SE"), materials.join("\t"));
    });
    out
}

/// The button of the craft page and the tab behind it where a recipe stands. (ItemSortFilterUtil::getPossesionItemRecipeList,
/// getPossesionEquipRecipeList, getPossesionSkillRecipeList)
fn page(db: &Db, kind: &str, id: &str, awakens: bool) -> (&'static str, &'static str) {
    let get = |table, key, id: &str, what| field(&db.mst(table, key).get(id), what).unwrap_or_default();
    let pick = |tabs: &[&'static str], n: String| n.parse::<usize>().ok().and_then(|n| tabs.get(n.checked_sub(1)?)).copied().unwrap_or("?");
    match kind {
        "20" => ("createitem", pick(&["recovery", "strecovery", "support", "attack", "other"], get("ITEM", "tL6G9egd", id, "2odVXyT8"))),
        _ if awakens => ("strengthen", "?"),
        "21" => {
            let tab = match get("EQUIP_ITEM", "J1YX9kmM", id, "8DZGF4Nn").parse().unwrap_or(0) {
                1..=29 => "weapon",
                30..=59 => "armor",
                60.. => "accessory",
                _ => "?",
            };
            ("createequip", tab)
        }
        "22" => {
            let magic = get("MATERIA", "H5jBL0Vf", id, "GiBvPK84");
            let spell = magic.split(',').next().filter(|m| !m.is_empty());
            ("createability", spell.map_or("special", |m| pick(&["magic_white", "magic_black", "magic_green"], get("MAGIC", "QV1HE7Wq", m, "6X0fxsdw"))))
        }
        _ => ("?", "?"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_recipes_of_the_player_are_told_with_what_is_there() {
        let g = crate::data::tests::game("craft");
        let mst = |f: &str, rows: &str| g.write(&format!("data/static/mst_decoded/F_{f}_MST.ndjson"), &rows.replace('\'', "\""));
        let text = |f: &str, rows: &[(&str, &str)]| g.write(&format!("data/static/text_decoded/F_TEXT_{f}.ndjson"), &rows.iter().map(|(k, v)| format!("{{\"key\":\"MST_{k}\",\"v\":[\"{v}\"]}}\n")).collect::<String>());
        mst("RECIPE_BOOK", "{'staFu8U1':'90','8Qt4Ccew':'90','gJf3zp8a':'5'}\n{'staFu8U1':'91','8Qt4Ccew':'91','gJf3zp8a':'1'}\n{'staFu8U1':'92','8Qt4Ccew':'92','gJf3zp8a':'6'}\n{'staFu8U1':'93','8Qt4Ccew':'93','gJf3zp8a':'7'}\n{'staFu8U1':'94','8Qt4Ccew':'94','gJf3zp8a':'2'}\n{'staFu8U1':'95','8Qt4Ccew':'95','gJf3zp8a':'3'}\n");
        let row = |id: u32, kind: &str, makes: u32, of: &str, base: &str| format!("{{'MpNE6gB5':'{id}','gak9Gb3N':'{kind}','6uIYE15X':'{makes}','Qy5EvcK1':'1','HS7V6Ww1':'{of}','7UR4J2SE':'20','SKz5q4NQ':{base}}}\n");
        mst("RECIPE", &[row(90, "21", 5, "20:2:3", "null"), row(91, "20", 1, "20:2:3, 20:3:1", "null"), row(91, "20", 1, "20:2:9", "null"), row(92, "21", 5, "21:6:1", "null"), row(93, "22", 7, "20:2:1", "null"), row(94, "22", 8, "20:2:1", "null"), row(95, "21", 5, "21:6:1,20:2:1", "'21:6'")].concat());
        mst("ITEM", "{'tL6G9egd':'1','2odVXyT8':'4'}\n");
        mst("EQUIP_ITEM", "{'J1YX9kmM':'5','8DZGF4Nn':'60'}\n");
        mst("MATERIA", "{'H5jBL0Vf':'7','GiBvPK84':'70'}\n{'H5jBL0Vf':'8','GiBvPK84':''}\n");
        mst("MAGIC", "{'QV1HE7Wq':'70','6X0fxsdw':'2'}\n");
        text("ITEM_NAME", &[("ITEM_NAME_1", "Bomb"), ("ITEM_NAME_2", "Ore"), ("ITEM_NAME_3", "Alcryst")]);
        text("ITEM_EQUIP_NAME", &[("EQUIP_ITEM_NAME_5", "Ring"), ("EQUIP_ITEM_NAME_6", "Old Ring")]);
        text("MATERIA_NAME", &[("MATERIA_NAME_7", "Fire"), ("MATERIA_NAME_8", "Steal")]);
        let stock = [("20", [(2, 7), (1, 4)].into()), ("21", [(6, 2)].into())].into();
        // The bits 1, 2, 3, 5 and 7 are set: 0111 0101.
        let told = told(&Db::new(g.to_string()), b"75", 500, &stock);
        assert_eq!(told.lines().collect::<Vec<_>>(), [
            "gil 500",
            "createequip\taccessory\tRing\t0\t1\t20\t7/3 20 Ore",
            "createitem\tattack\tBomb\t4\t1\t20\t7/3 20 Ore\t0/1 20 Alcryst",
            "createability\tmagic_black\tFire\t0\t1\t20\t7/1 20 Ore",
            "createability\tspecial\tSteal\t0\t1\t20\t7/1 20 Ore",
            "strengthen\t?\tRing\t0\t1\t20\t2/1 21 Old Ring\t7/1 20 Ore",
        ]);
    }
}
