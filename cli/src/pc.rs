//! The game as a Windows program (https://github.com/hieu-lee/ffbe-pc), used from WSL. The agent
//! is a program beside it, see `agent/src/pc.rs`.

use super::*;
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

const AGENT: &[u8] = include_bytes!(env!("FFBE_AGENT_EXE"));
/// Windows starts the agent as a task: programs that WSL starts may have no desktop, and then neither
/// see the window of the game nor get its graphics.
const SCHTASKS: &str = "/mnt/c/Windows/System32/schtasks.exe";

/// The folder of the game, and the name of its program.
pub struct Pc { dir: PathBuf, program: &'static str }

/// The program in this folder: that of Exvius Offline, or that of FFBE ReVision.
pub fn game(dir: &Path) -> Option<&'static str> {
    ["Exvius.exe", "ReVision.exe"].into_iter().find(|p| dir.join(p).exists())
}

impl Pc {
    pub fn new(dir: &Path) -> Pc {
        // Without a slash at the end, which would hide the quote after it from Windows.
        Pc { dir: dir.components().collect(), program: game(dir).unwrap_or("Exvius.exe") }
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

impl Host for Pc {
    fn agent(&self, cmd: &str) -> String {
        let start = std::time::Instant::now();
        let o = run(Command::new(self.program()).args(["ask", &limit(cmd).to_string()]).current_dir(&self.dir), cmd);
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
    /// By the agent when it runs, which has the tables open, else by a program of its own.
    fn lookup(&self, request: &str) -> String {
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
    fn other(&self) -> Option<Box<dyn Host>> {
        let dir = PathBuf::from(var("FFBE_OFFLINE", &exvius()));
        (self.program == "ReVision.exe" && game(&dir) == Some("Exvius.exe")).then(|| Box::new(Pc::new(&dir)) as Box<dyn Host>)
    }
    fn connect(&self) {
        self.attach();
        if !self.fine(SLEEPS) {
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
    fn a_folder_loses_its_last_slash() {
        assert_eq!(Pc::new(Path::new("/mnt/c/Games/Exvius/")).dir.to_str(), Some("/mnt/c/Games/Exvius"));
    }

    #[test]
    fn a_new_agent_replaces_old_ones_but_not_what_another_call_writes() {
        let dir = std::env::current_exe().unwrap().with_file_name("ffbe-test-install");
        let folder = dir.join("ffbe-cli");
        std::fs::create_dir_all(&folder).unwrap();
        for f in ["agent-old.exe", "agent1.new", "task.xml"] {
            std::fs::write(folder.join(f), "").unwrap();
        }
        let pc = Pc::new(&dir);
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
