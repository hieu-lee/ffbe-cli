//! The files that the lookups read. The CLI runs in WSL, where a look at a file on a drive of Windows takes 10 ms and more, and
//! some files are packed. So it keeps copies on its own disk.

use std::fs::File;
use std::io::{Error, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

/// Where FFBE ReVision keeps its tables, below `files`; `tables::prepare` makes readable ones of them.
pub const ENCRYPTED: [&str; 2] = ["mst", "localized_texts/en"];

/// Folders of games, and those with the copies of their files.
static COPIES: Mutex<Vec<(String, PathBuf)>> = Mutex::new(Vec::new());

/// From now on `open` and `rules` read the files below `root` from copies in this folder, and make those that are missing. The
/// folder is of one version of the game: a copy is not compared with its source again.
pub fn keep_copies(root: &str, folder: &Path) {
    let mut copies = COPIES.lock().unwrap_or_else(|e| e.into_inner());
    match copies.iter_mut().find(|c| c.0 == root) {
        Some(same) if same.1 == folder => {}
        // The game has got other tables since the last lookup of this process, which has the old ones open.
        Some(old) => {
            old.1 = folder.into();
            drop(copies); // who fills a cache holds that and waits for these
            crate::data::clear();
        }
        None => copies.push((root.into(), folder.into())),
    }
}

/// Where the copy of a file is, if there are copies of that game.
fn copy_of(path: &str) -> Option<PathBuf> {
    let copies = COPIES.lock().unwrap_or_else(|e| e.into_inner());
    copies.iter().find_map(|(root, folder)| Some(folder.join(path.strip_prefix(root.as_str())?.strip_prefix('/')?)))
}

/// Make this copy. Under another name first, as several lookups can do this at the same time.
fn write(copy: &Path, from: &mut dyn Read) -> std::io::Result<File> {
    std::fs::create_dir_all(copy.parent().ok_or(Error::other("no folder"))?)?;
    let new = copy.with_extension(format!("new{}", std::process::id()));
    let made = File::create(&new).and_then(|mut f| std::io::copy(from, &mut f)).and_then(|_| std::fs::rename(&new, copy));
    if made.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    made.and_then(|()| File::open(copy))
}

pub fn open(path: &str) -> std::io::Result<File> {
    let Some(copy) = copy_of(path) else { return File::open(path) };
    // Without room for a copy the source has to do.
    File::open(&copy).or_else(|_| write(&copy, &mut File::open(path)?).or_else(|_| File::open(path)))
}

/// A rule file of the offline server as a stream: a plain copy under `rules/` (host), else from the game's asset pack.
pub fn rules(root: &str, file: &str) -> Box<dyn Read> {
    let path = format!("{root}/rules/{file}");
    if let Ok(f) = open(&path) {
        return Box::new(f);
    }
    let mut unzip = crate::host::unzip(&format!("{root}/data/static/client/game-assets.apk"), &format!("assets/rules/{file}"));
    unzip.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    if let Some(f) = copy_of(&path).and_then(|copy| unpacked(&copy, &mut unzip)) {
        return Box::new(f);
    }
    unzip.spawn().map_or(Box::new(std::io::empty()), |c| Box::new(Unzip(c)))
}

/// Make the copy of a packed file with this program; only a whole one is kept, and an empty one when there is no such pack (9) or
/// no such file in it (11), as with FFBE ReVision.
fn unpacked(copy: &Path, unzip: &mut Command) -> Option<File> {
    let done = unzip.output().ok()?;
    let file = match done.status.code() {
        Some(0) => done.stdout,
        Some(9 | 11) => Vec::new(),
        _ => return None,
    };
    write(copy, &mut &file[..]).ok()
}

struct Unzip(std::process::Child);
impl Read for Unzip {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        self.0.stdout.as_mut().map_or(Ok(0), |o| o.read(b))
    }
}
impl Drop for Unzip {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_copied_once_and_only_a_whole_one_of_a_pack_is_kept() {
        let dir = std::env::temp_dir().join(format!("ffbe-files-{}", std::process::id()));
        let (root, copies) = (dir.join("game").to_str().unwrap().to_string(), dir.join("copies"));
        let put = |f: &str, s: &str| { std::fs::create_dir_all(Path::new(f).parent().unwrap()).unwrap(); std::fs::write(f, s).unwrap() };
        let text = |f: &mut dyn Read| { let mut s = String::new(); f.read_to_string(&mut s).unwrap(); s };
        let (table, other) = (format!("{root}/data/table"), format!("{root}2/table"));
        put(&table, "one");
        put(&other, "other");
        keep_copies(&root, &copies);
        assert_eq!(text(&mut open(&table).unwrap()), "one");
        put(&table, "two");
        assert_eq!((text(&mut open(&table).unwrap()), std::fs::read_to_string(copies.join("data/table")).unwrap()), ("one".into(), "one".into()));
        assert_eq!(text(&mut open(&other).unwrap()), "other", "another game has no copies");
        let newer = dir.join("newer");
        keep_copies(&root, &newer);
        assert_eq!((text(&mut open(&table).unwrap()), newer.join("data/table").exists()), ("two".into(), true));
        keep_copies(&root, &copies);
        assert!(open(&format!("{root}/none")).is_err() && !copies.join("none").exists());
        put(&format!("{root}/rules/a.json"), "plain");
        assert_eq!((text(&mut rules(&root, "a.json")), copies.join("rules/a.json").exists()), ("plain".into(), true));
        // By a program that fails or gives the file.
        let sh = |script: &str| { let mut c = Command::new("sh"); c.args(["-c", script]); c };
        let rule = copies.join("rules/b.json");
        assert!(unpacked(&rule, &mut sh("echo half; exit 1")).is_none() && !rule.exists());
        assert_eq!(text(&mut unpacked(&copies.join("rules/c.json"), &mut sh("exit 11")).unwrap()), "");
        assert_eq!(text(&mut unpacked(&rule, &mut sh("echo whole")).unwrap()), "whole\n");
        assert_eq!(text(&mut rules(&root, "b.json")), "whole\n", "it is not unpacked again");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
