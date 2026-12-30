//! The tables of FFBE ReVision. That game loads them as encrypted files `Ver12_TK61DudV.dat`, not in the
//! plain form that Exvius Offline has and the data commands read. This writes that form beside them, once
//! for each version of a table.

use aes::cipher::{BlockDecrypt, KeyInit};
use aes::Aes128;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Where the game keeps them, below `files`.
pub const FOLDERS: [&str; 2] = ["mst", "localized_texts/en"];

/// All tables share the vector of the newer form; the older one has none.
const VECTOR: &[u8; 16] = b"dZMjkk8gFDzKHlsx";

/// Name and key of each table by the id in its file name. In the library these stand next to each
/// other: `F_ABILITY_MST\0TK61DudV\04sPQ8aXo\0`.
fn known(library: &[u8]) -> HashMap<&str, (&str, &str)> {
    let word = |w: &&str| w.len() == 8 && w.bytes().all(|c| c.is_ascii_alphanumeric());
    let mut found = HashMap::new();
    for at in memchr::memmem::find_iter(library, b"\0F_") {
        let mut parts = library[at + 1..].splitn(4, |c| *c == 0).map(|p| std::str::from_utf8(p).unwrap_or(""));
        if let (Some(name), Some(id), Some(key)) = (parts.next(), parts.next().filter(word), parts.next().filter(word)) {
            found.insert(id, (name, key));
        }
    }
    found
}

/// One line of a table in the clear, or nothing when it is in the other form.
fn decrypt(aes: &Aes128, vector: Option<&[u8; 16]>, line: &[u8]) -> Option<Vec<u8>> {
    let mut b = STANDARD.decode(line).ok()?;
    let mut before = vector.copied().unwrap_or_default();
    if b.is_empty() || b.len() % 16 != 0 {
        return None;
    }
    for block in b.chunks_exact_mut(16) {
        let now: [u8; 16] = (&*block).try_into().ok()?;
        aes.decrypt_block(block.into());
        if vector.is_some() {
            block.iter_mut().zip(before).for_each(|(x, y)| *x ^= y);
            before = now;
        }
    }
    unpad(&mut b)?;
    if vector.is_some() {
        unpad(&mut b)?; // the newer form is padded twice
    }
    Some(b)
}

fn unpad(b: &mut Vec<u8>) -> Option<()> {
    let n = usize::from(*b.last()?);
    let rest = b.len().checked_sub(n).filter(|_| (1..=16).contains(&n))?;
    if b[rest..].iter().any(|x| usize::from(*x) != n) {
        return None;
    }
    b.truncate(rest);
    Some(())
}

/// The whole table in the form of Exvius Offline. Rows of names are `KEY^English^..`, all others are
/// JSON already.
fn plain(file: &[u8], key: &str) -> Option<String> {
    let mut k = [0; 16];
    k[..8].copy_from_slice(key.as_bytes());
    let aes = Aes128::new(&k.into());
    let lines: Vec<&[u8]> = file.split(|c| *c == b'\n').map(<[u8]>::trim_ascii).filter(|l| !l.is_empty()).collect();
    let vector = [Some(VECTOR), None].into_iter().find(|v| lines.first().is_some_and(|l| decrypt(&aes, *v, l).is_some()))?;
    let mut out = String::with_capacity(file.len());
    for l in lines {
        let row = String::from_utf8(decrypt(&aes, vector, l)?).ok()?;
        for row in row.lines().filter(|r| !r.is_empty()) {
            if row.starts_with(['{', '[']) {
                out += row;
            } else {
                let mut parts = row.split('^').map(quoted);
                let id = parts.next()?;
                out += &format!("{{\"key\":{id},\"v\":[{}]}}", parts.collect::<Vec<_>>().join(","));
            }
            out.push('\n');
        }
    }
    Some(out)
}

fn quoted(s: &str) -> String {
    let mut q = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => q.extend(['\\', c]),
            c if c < ' ' => q += &format!("\\u{:04x}", c as u32),
            c => q.push(c),
        }
    }
    q + "\""
}

/// The newest version of each table in a folder, by id.
fn newest(folder: &Path) -> HashMap<String, (u32, PathBuf)> {
    let mut all: HashMap<String, (u32, PathBuf)> = HashMap::new();
    for f in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        let Some((version, id)) = name.strip_prefix("Ver").and_then(|n| n.strip_suffix(".dat")?.split_once('_')) else { continue };
        let Ok(version) = version.parse() else { continue };
        let at = all.entry(id.into()).or_insert_with(|| (version, f.path()));
        if version >= at.0 {
            *at = (version, f.path());
        }
    }
    all
}

/// Write the tables below `data` that are not there yet in the plain form, or only as an older version.
pub fn prepare(data: &Path) {
    let files = data.join("files");
    let to = files.join("exvius/data/static");
    let sources: Vec<_> = FOLDERS.iter().flat_map(|f| newest(&files.join(f))).collect();
    let time = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let Ok(library) = std::fs::read(data.join("libgame.so")) else { return };
    let known = known(&library);
    let todo: Vec<_> = sources
        .iter()
        .filter_map(|(id, (_, from))| {
            let (name, key) = known.get(id.as_str())?;
            let folder = if name.starts_with("F_TEXT_") { "text_decoded" } else { "mst_decoded" };
            let to = to.join(folder).join(format!("{name}.ndjson"));
            // The plain form has the time of the version that it was made from.
            let made = time(from)?;
            (time(&to) != Some(made)).then_some((from, to, *key, made))
        })
        .collect();
    for f in ["text_decoded", "mst_decoded"] {
        let _ = std::fs::create_dir_all(to.join(f));
    }
    std::thread::scope(|s| {
        for part in 0..4 {
            let todo = &todo;
            s.spawn(move || {
                for (from, to, key, made) in todo.iter().skip(part).step_by(4) {
                    if let Some(text) = std::fs::read(from).ok().and_then(|b| plain(&b, key)) {
                        // Under another name first: a file that is only half there would count as done. Several lookups can do
                        // this at the same time.
                        let new = to.with_extension(format!("new{}", std::process::id()));
                        let write = || {
                            let mut f = std::fs::File::create(&new)?;
                            f.write_all(text.as_bytes())?;
                            f.set_modified(*made)?;
                            drop(f);
                            std::fs::rename(&new, to)
                        };
                        let _ = write();
                    }
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::BlockEncrypt;

    /// A line as the server makes it.
    fn encrypt(key: &str, vector: Option<&[u8; 16]>, row: &str) -> String {
        let mut k = [0; 16];
        k[..8].copy_from_slice(key.as_bytes());
        let aes = Aes128::new(&k.into());
        let mut b = row.as_bytes().to_vec();
        for _ in 0..if vector.is_some() { 2 } else { 1 } {
            let n = 16 - b.len() % 16;
            b.extend(vec![n as u8; n]);
        }
        let mut before = vector.copied().unwrap_or_default();
        for block in b.chunks_exact_mut(16) {
            block.iter_mut().zip(before).for_each(|(x, y)| *x ^= y);
            aes.encrypt_block((&mut *block).into());
            if vector.is_some() {
                before = (&*block).try_into().unwrap();
            }
        }
        STANDARD.encode(b)
    }

    #[test]
    fn tables_of_both_forms_become_plain_and_follow_new_versions() {
        let dir = std::env::temp_dir().join(format!("ffbe-tables-{}", std::process::id()));
        let write = |f: &str, s: &str| {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
        };
        let read = |f: &str| std::fs::read_to_string(dir.join("files/exvius/data/static").join(f)).unwrap_or_default();
        write("libgame.so", "x\x00F_ABILITY_MST\x00TK61DudV\x004sPQ8aXo\x00F_TEXT_ITEM_NAME\x00xDkegMbe\x00B2Ka3kft\x00F_NO\x00short\x00");
        let row = r#"{"Ga5V42LZ":"100010","n":"HP+10%"}"#;
        write("files/mst/Ver9_TK61DudV.dat", "older");
        write("files/mst/Ver12_TK61DudV.dat", &format!("{}\n{}\n", encrypt("4sPQ8aXo", None, row), encrypt("4sPQ8aXo", None, "{}")));
        write("files/localized_texts/en/Ver1_xDkegMbe.dat", &encrypt("B2Ka3kft", Some(VECTOR), "MST_ITEM_NAME_1^The \"Potion\"^Potion"));
        prepare(&dir);
        assert_eq!(read("mst_decoded/F_ABILITY_MST.ndjson"), format!("{row}\n{{}}\n"));
        assert_eq!(read("text_decoded/F_TEXT_ITEM_NAME.ndjson"), "{\"key\":\"MST_ITEM_NAME_1\",\"v\":[\"The \\\"Potion\\\"\",\"Potion\"]}\n");
        // A damaged table leaves the one before in place; a new version takes it.
        write("files/mst/Ver13_TK61DudV.dat", "damaged");
        prepare(&dir);
        assert_eq!(read("mst_decoded/F_ABILITY_MST.ndjson"), format!("{row}\n{{}}\n"));
        write("files/mst/Ver14_TK61DudV.dat", &encrypt("4sPQ8aXo", None, "{\"a\":1}"));
        // It came while the one before was still being written.
        let source = std::fs::File::options().write(true).open(dir.join("files/mst/Ver14_TK61DudV.dat")).unwrap();
        source.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60)).unwrap();
        prepare(&dir);
        assert_eq!(read("mst_decoded/F_ABILITY_MST.ndjson"), "{\"a\":1}\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
