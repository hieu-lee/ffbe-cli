//! The game as a Windows program (https://github.com/hieu-lee/ffbe-pc), used from WSL. The agent
//! is a program beside it, see `agent/src/pc.rs`.

use super::*;
use std::fs::Permissions;
use std::hash::{Hash, Hasher};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

const AGENT: &[u8] = include_bytes!(env!("FFBE_AGENT_EXE"));
/// Windows starts the agent as a task: programs that WSL starts may have no desktop, and then neither
/// see the window of the game nor get its graphics.
const SCHTASKS: &str = "/mnt/c/Windows/System32/schtasks.exe";

/// With FFBE_LOOK=1 each request is answered by a program of its own, which touches nothing: a new version can look at the game
/// while another one plays. Otherwise each would end the agent of the other.
fn only_looks() -> bool {
    std::env::var_os("FFBE_LOOK").is_some()
}

/// The folder of the game, and the name of its program.
pub struct Pc { dir: PathBuf, program: &'static str }

/// The program in this folder: that of Exvius Offline, or that of FFBE ReVision.
fn game(dir: &Path) -> Option<&'static str> {
    ["Exvius.exe", "ReVision.exe"].into_iter().find(|p| dir.join(p).exists())
}

impl Pc {
    fn new(dir: &Path, program: &'static str) -> Pc {
        // Without a slash at the end, which would hide the quote after it from Windows.
        Pc { dir: dir.components().collect(), program }
    }

    /// The game in this folder.
    pub fn find(dir: &Path) -> Option<Pc> {
        game(dir).map(|program| Pc::new(dir, program))
    }

    fn program(&self) -> PathBuf {
        self.dir.join(format!("ffbe-cli/agent-{AGENT_VER}.exe"))
    }

    /// Each game has its own task, so that both can be played at the same time.
    fn task(&self) -> &'static str {
        if self.program == "ReVision.exe" { "ffbe agent of ReVision" } else { "ffbe agent" }
    }

    /// Write the agent, unless it is there, in place of older ones. Several lookups can do this at the same time.
    fn install(&self) -> std::io::Result<()> {
        let program = self.program();
        if program.exists() {
            return Ok(());
        }
        let folder = program.parent().unwrap_or(&self.dir);
        std::fs::create_dir_all(folder)?;
        for old in std::fs::read_dir(folder)?.flatten().map(|f| f.path()) {
            if old != program && old.extension().is_some_and(|e| e == "exe") {
                let _ = std::fs::remove_file(old); // one that runs stays for the next time
            }
        }
        let new = folder.join(format!("agent{}.new", std::process::id()));
        std::fs::write(&new, AGENT)?;
        std::fs::set_permissions(&new, Permissions::from_mode(0o755))?; // counts where WSL keeps Linux modes on Windows drives
        std::fs::rename(&new, &program).or_else(|e| {
            let _ = std::fs::remove_file(&new);
            // Windows does not replace a program that another call has written and started by now.
            if program.exists() { Ok(()) } else { Err(e) }
        })
    }

    /// Start the agent, and with it the game unless it runs.
    fn launch(&self) -> Result<(), String> {
        let windows = |p: &Path| wslpath("-w", &p.to_string_lossy());
        let xml = self.program().with_file_name("task.xml");
        let text: Vec<u8> = task(&windows(&self.program()), &windows(&self.dir)).encode_utf16().flat_map(u16::to_le_bytes).collect();
        std::fs::write(&xml, text).map_err(|e| format!("{}: {e}", xml.display()))?;
        let name = self.task();
        for args in [vec!["/create", "/f", "/tn", name, "/xml", &windows(&xml)], vec!["/run", "/tn", name]] {
            let o = run(Command::new(SCHTASKS).args(args).current_dir(&self.dir), "").map_err(|e| format!("schtasks: {e}"))?;
            if !o.status.success() {
                return Err(format!("schtasks: {}", String::from_utf8_lossy(&o.stderr).trim()));
            }
        }
        Ok(())
    }

    fn write_agent(&self) {
        if AGENT.is_empty() {
            die("built without the agent for the PC: see Build in README.md");
        }
        self.install().unwrap_or_else(|e| die(&format!("the agent cannot be written to {}: {e}", self.dir.display())));
    }

    /// Make sure that the agent of this version answers; it starts the game unless that runs.
    fn attach(&self) {
        if self.agent("v").trim() == AGENT_VER {
            return;
        }
        self.write_agent();
        if only_looks() {
            if self.agent("v").trim() != AGENT_VER {
                die("the game does not run, and with FFBE_LOOK nothing starts it");
            }
            return;
        }
        // One of another version leaves its port to this one.
        if !self.agent("v").is_empty() {
            self.agent("q");
        }
        self.launch().unwrap_or_else(|e| die(&e));
        let answers = (0..60).any(|_| {
            wait_ms(500);
            self.agent("v").trim() == AGENT_VER
        });
        if !answers {
            die(&format!("the game or its agent did not start: does {} start by hand?", self.dir.join(self.program).display()));
        }
    }
}

/// A task that runs only when asked, on the desktop, also on battery and without a time limit, and
/// with the priority of a normal program (which the game takes over).
fn task(program: &str, folder: &str) -> String {
    let xml = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;");
    format!(
        r#"{}<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Principals><Principal id="user"><LogonType>InteractiveToken</LogonType></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="user"><Exec><Command>{}</Command><Arguments>serve "{}"</Arguments></Exec></Actions>
</Task>
"#,
        '\u{feff}',
        xml(program),
        xml(folder)
    )
}

/// Whether a request marks the screen or waits for the effect of an input, about which the agent then has something to tell.
fn waits(request: &str) -> bool {
    request.split(';').any(|c| {
        let words: Vec<&str> = c.split(' ').collect();
        ["m", "to", "again"].contains(&words[0]) || words[0] == "d" && words.len() > 3
    })
}

/// Steps as requests to the agent, each with the ms to wait after it. The CLI does the waiting, so that
/// the agent stays free when a long wait is broken off.
fn requests(steps: Vec<Step>) -> Vec<(String, u64)> {
    let mut all = vec![(String::new(), 0)];
    for s in steps {
        let (cmd, wait) = all.last_mut().expect("one request");
        let next = match s {
            Step::Agent(c) => c,
            Step::Key(k) => format!("k {k}"),
            Step::Wait(ms) => {
                *wait = ms as u64;
                all.push((String::new(), 0));
                continue;
            }
        };
        if !cmd.is_empty() {
            cmd.push(';');
        }
        cmd.push_str(&next);
    }
    all
}

impl Pc {
    /// Where the game keeps its data.
    fn data(&self) -> PathBuf {
        let settings = std::fs::read_to_string(self.dir.join("settings.json")).unwrap_or_default();
        ffbe_agent::top(&settings, "data").map_or_else(|| self.dir.join("data"), |d| wslpath("-u", &d).into())
    }

    /// What changes when the game gets other tables. FFBE ReVision: the times of those that only the agent can read, after which
    /// it makes readable ones. Exvius Offline: what it has installed, and its pack.
    fn version(&self, data: &Path) -> String {
        let time = |f: &str| format!("{:?}", data.join("files").join(f).metadata().and_then(|m| Ok((m.modified()?, m.len()))).ok());
        if self.program == "ReVision.exe" {
            return ffbe_agent::ENCRYPTED.map(time).join("\n");
        }
        std::fs::read_to_string(data.join("installed.txt")).unwrap_or_default() + &["../installed.txt", "exvius/data/static/client/game-assets.apk"].map(time).concat()
    }

    /// `i` from the tables, unless the agent has to make them readable first.
    fn info(&self, q: &str, data: &Path, version: &str) -> Option<String> {
        let online = self.program == "ReVision.exe";
        if online && std::fs::read_to_string(cached("readable")).ok().as_deref() != Some(version) {
            return None;
        }
        let root = data.join("files/exvius");
        let root = root.to_string_lossy();
        ffbe_agent::keep_copies(&root, &self.copies(version));
        Some(ffbe_agent::info_of(&root, online, q)).filter(|r| !r.starts_with("!no game tables"))
    }

    /// The folder for copies of the tables of this version; those of others are gone after that.
    fn copies(&self, version: &str) -> PathBuf {
        let mut hash = std::hash::DefaultHasher::new();
        version.hash(&mut hash);
        let of_game = cached("tables").join(self.dir.to_string_lossy().replace('/', "_"));
        let folder = of_game.join(format!("{:016x}", hash.finish()));
        if !folder.exists() {
            let _ = std::fs::remove_dir_all(&of_game);
        }
        folder
    }

    fn ask_or_run(&self, request: &str) -> String {
        if let Some(r) = self.agent(&format!("v;{request}")).strip_prefix(AGENT_VER) {
            return r.into();
        }
        self.write_agent();
        match run(Command::new(self.program()).arg("lookup").current_dir(&self.dir), request) {
            Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).into_owned(),
            Ok(o) => format!("!the lookup failed ({}): {}\n", o.status, String::from_utf8_lossy(&o.stderr).trim()),
            Err(e) => format!("!the lookup failed: {}: {e}\n", self.program().display()),
        }
    }
}

impl Host for Pc {
    fn agent(&self, cmd: &str) -> String {
        let start = std::time::Instant::now();
        let seconds = limit(cmd).to_string();
        let how = if only_looks() { vec!["look"] } else { vec!["ask", &seconds] };
        let o = run(Command::new(self.program()).args(how).current_dir(&self.dir), cmd);
        if std::env::var_os("FFBE_TRACE").is_some() && cmd != "waited" {
            eprintln!("{:5} ms {}", start.elapsed().as_millis(), cmd.chars().take(100).collect::<String>());
            // What the game took of it, and what the wait added.
            if waits(cmd) {
                eprint!("{}", self.agent("waited").lines().map(|l| format!("         {l}\n")).collect::<String>());
            }
        }
        o.map_or(String::new(), |o| String::from_utf8_lossy(&o.stdout).into_owned())
    }
    fn steps(&self, steps: Vec<Step>) -> String {
        let mut reply = String::new();
        for (cmd, wait) in requests(steps) {
            reply = if cmd.is_empty() { String::new() } else { self.agent(&cmd) };
            if reply.starts_with('!') {
                break;
            }
            wait_ms(wait);
        }
        reply
    }
    /// `i` here, from copies of the tables, as a program of Windows takes longer to start than to look. Else by the agent
    /// when it runs, which has the tables open, or by a program of its own.
    fn lookup(&self, request: &str) -> String {
        let Some(q) = request.strip_prefix("i ") else { return self.ask_or_run(request) };
        let data = self.data();
        let version = self.version(&data);
        self.info(q, &data, &version).unwrap_or_else(|| {
            let reply = self.ask_or_run(request);
            // Before it answered it has made the tables readable that the game has loaded meanwhile.
            if self.program == "ReVision.exe" && !reply.starts_with("!the lookup failed") {
                let _ = std::fs::write(cached("readable"), version);
            }
            reply
        })
    }
    fn other(&self) -> Option<Box<dyn Host>> {
        let dir = PathBuf::from(var("FFBE_OFFLINE", &exvius()));
        let other = Some(self).filter(|pc| pc.program == "ReVision.exe").and_then(|_| Pc::find(&dir));
        other.filter(|pc| pc.program == "Exvius.exe").map(|pc| Box::new(pc) as Box<dyn Host>)
    }
    fn connect(&self) {
        self.attach();
        if !only_looks() && !self.fine(SLEEPS) {
            self.launched();
        }
    }
    fn start(&self) {
        self.attach();
        if self.fine(SLEEPS) {
            return;
        }
        if !self.wake() {
            self.agent("quit");
            self.attach();
        }
        self.launched();
    }
    fn wake(&self) -> bool {
        self.agent("wake");
        (0..20).any(|_| {
            wait_ms(500);
            !self.frozen(500)
        })
    }
    /// The agent is not in the game, so `!frozen` tells it.
    fn hung(&self) -> bool {
        false
    }
    fn pull(&self, from: &str, to: &str) -> Result<String, String> {
        let file = from.strip_prefix("/data/data/").and_then(|f| f.split_once('/')).ok_or("a path below /data/data/ expected")?.1;
        let data = wslpath("-u", self.agent("dir").trim());
        std::fs::copy(Path::new(&data).join(file), to).map(|n| format!("Ok({n})")).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_parts_the_requests() {
        let agent = |c: &str| Step::Agent(c.into());
        let r = requests(vec![agent("m"), Step::Key(4), Step::Wait(700.0), Step::Wait(50.0), agent("t 1 2"), agent("d")]);
        assert_eq!(r, [("m;k 4".into(), 700), (String::new(), 50), ("t 1 2;d".into(), 0)]);
    }

    #[test]
    fn only_an_input_is_asked_about() {
        assert!(["m;t 1 2;d 250 6000 1500", "t 1 2;d 250 6000 1500", "to gacha", "again 1 2 3;d 60 1500"].into_iter().all(waits));
        assert!(!["v;d", "d 300 5000", "hits", "a", "waited", "i moogle"].into_iter().any(waits));
    }

    #[test]
    fn the_tables_are_read_here_once_the_agent_has_made_them_readable() {
        let dir = std::env::current_exe().unwrap().with_file_name("ffbe-test-tables");
        let write = |f: &str, s: &str| {
            std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
            std::fs::write(dir.join(f), s).unwrap();
        };
        write("ReVision.exe", "");
        write("data/files/mst/Ver1_a.dat", "");
        write("data/files/exvius/data/static/text_decoded/F_TEXT_UNITS_NAME.ndjson", "{\"key\":\"MST_UNIT_NAME_1\",\"v\":[\"Rain\"]}\n");
        let pc = Pc::find(&dir).unwrap();
        let data = pc.data();
        let version = pc.version(&data);
        let _ = std::fs::remove_file(cached("readable"));
        let info = |q: &str| pc.info(q, &data, &pc.version(&data));
        assert_eq!(info("rain"), None);
        std::fs::write(cached("readable"), &version).unwrap();
        assert_eq!(info("rain").as_deref(), Some("1 unit Rain\n"));
        assert!(pc.copies(&version).join("data/static/text_decoded/F_TEXT_UNITS_NAME.ndjson").exists());
        assert_eq!(info("rain /new").map(|r| r.starts_with("!FFBE ReVision keeps")), Some(true));
        // The game has loaded a new table: that changes the time of the folder.
        let folder = std::fs::File::open(dir.join("data/files/mst")).unwrap();
        folder.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(9)).unwrap();
        assert_eq!(info("rain"), None);
        assert!(!pc.copies(&pc.version(&data)).exists() && !pc.copies(&version).exists(), "the copies of the old ones are gone");
        // The agent, which answers first, has made them readable by then.
        let agent = format!("#!/bin/sh\n[ $1 = ask ] && printf '%s1 unit Agent\\n' {AGENT_VER}\n");
        write(&format!("ffbe-cli/agent-{AGENT_VER}.exe"), &agent);
        std::fs::set_permissions(pc.program(), Permissions::from_mode(0o755)).unwrap();
        assert_eq!([0; 3].map(|_| pc.lookup("i rain")), ["1 unit Agent\n", "1 unit Rain\n", "1 unit Rain\n"]);
        assert!(pc.copies(&pc.version(&data)).join("data/static/text_decoded/F_TEXT_UNITS_NAME.ndjson").exists(), "in the folder of this version");
        // Exvius Offline has other tables after another installation, also of the same version.
        let pc = Pc::new(&dir, "Exvius.exe");
        let mut versions = vec![pc.version(&data)];
        write("data/installed.txt", "57");
        versions.push(pc.version(&data));
        std::fs::File::options().write(true).open(dir.join("data/installed.txt")).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
        versions.push(pc.version(&data));
        write("data/files/exvius/data/static/client/game-assets.apk", "pack");
        versions.push(pc.version(&data));
        versions.dedup();
        assert_eq!(versions.len(), 4);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_folder_loses_its_last_slash() {
        assert_eq!(Pc::new(Path::new("/mnt/c/Games/Exvius/"), "Exvius.exe").dir.to_str(), Some("/mnt/c/Games/Exvius"));
    }

    #[test]
    fn a_new_agent_replaces_old_ones_but_not_what_another_call_writes() {
        let dir = std::env::current_exe().unwrap().with_file_name("ffbe-test-install");
        let folder = dir.join("ffbe-cli");
        std::fs::create_dir_all(&folder).unwrap();
        for f in ["agent-old.exe", "agent1.new", "task.xml"] {
            std::fs::write(folder.join(f), "").unwrap();
        }
        let pc = Pc::new(&dir, "Exvius.exe");
        pc.install().unwrap();
        let mut left: Vec<_> = std::fs::read_dir(&folder).unwrap().flatten().map(|f| f.path()).collect();
        left.sort();
        assert_eq!(left, [pc.program(), folder.join("agent1.new"), folder.join("task.xml")]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_task_starts_the_agent_with_its_folder() {
        let t = task(r"C:\Games & more\agent.exe", r"C:\Games & more");
        assert!(t.starts_with('\u{feff}') && t.contains(r#"<Command>C:\Games &amp; more\agent.exe</Command><Arguments>serve "C:\Games &amp; more"</Arguments>"#), "{t}");
    }
}
