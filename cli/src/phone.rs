//! The game as an app in an Android emulator, reached through adb.

use super::*;

const AGENT: &[u8] = include_bytes!(env!("FFBE_AGENT_SO"));
const PORT: u16 = 47123;

pub struct Phone { adb: String, serial: String, pkg: String }

impl Phone {
    pub fn new() -> Phone {
        Phone {
            adb: var("FFBE_ADB", "/mnt/c/Program Files/BlueStacks_polar/HD-Adb.exe"),
            serial: var("FFBE_SERIAL", "127.0.0.1:6610"),
            pkg: var("FFBE_PKG", "com.exvius.offline.test"),
        }
    }
    fn adb(&self, args: &[&str]) -> String {
        let o = run(Command::new(&self.adb).arg("-s").arg(&self.serial).args(args).current_dir("/"), "").unwrap_or_else(|e| die(&format!("adb: {e}")));
        if !o.status.success() {
            let err = String::from_utf8_lossy(&o.stderr);
            die(&format!("adb {}: {}", args[0], err.trim()));
        }
        String::from_utf8_lossy(&o.stdout).replace('\r', "")
    }
    /// Run a device shell script; only adb-level failures are errors.
    fn sh(&self, script: &str) -> String {
        self.adb(&["exec-out", &format!("{script}; true")])
    }
    /// Shell snippet sending one request to the agent.
    fn nc(cmd: &str) -> String {
        format!("echo {} | timeout {} nc 127.0.0.1 {PORT}", sq(cmd), limit(cmd))
    }
    /// A local path as the adb binary sees it.
    fn host_path(&self, p: &str) -> String {
        if self.adb.ends_with(".exe") { wslpath("-w", p) } else { p.into() }
    }
    fn running(&self) -> bool {
        !self.sh(&format!("pidof {}", self.pkg)).trim().is_empty()
    }
    /// Push the embedded agent and attach it, replacing an older one. A game that hangs does not
    /// take it.
    fn attach(&self) -> bool {
        if AGENT.is_empty() {
            die("a debug build has no agent: use cargo build --release");
        }
        let old = self.agent("v");
        if !old.trim().is_empty() {
            self.agent("q");
        }
        let local = cached("agent.so");
        std::fs::write(&local, AGENT).unwrap_or_else(|e| die(&format!("write agent: {e}")));
        let src = self.host_path(&local.to_string_lossy());
        let remote = format!("/data/local/tmp/ffbe-{AGENT_VER}.so");
        self.adb(&["push", &src, &remote]);
        self.sh(&format!("chmod 755 {remote}"));
        for i in 0..30 {
            // Again after a while: a game that was just launched may not have been ready.
            if i % 10 == 0 {
                self.sh(&format!("cmd activity attach-agent {} {remote}", self.pkg));
            }
            if self.agent("v").trim() == AGENT_VER {
                // Only now: the new agent needs the old file to unload it.
                self.sh(&format!("for f in /data/local/tmp/ffbe-*.so; do [ $f = {remote} ] || rm -f $f; done"));
                return true;
            }
            wait_ms(200);
        }
        false
    }
}

impl Host for Phone {
    fn agent(&self, cmd: &str) -> String {
        self.sh(&format!("{} 2>/dev/null", Phone::nc(cmd)))
    }
    fn steps(&self, steps: Vec<Step>) -> String {
        self.sh(&script(steps))
    }
    fn lookup(&self, request: &str) -> String {
        // The tables lie in the app, which only the agent in it reads.
        if self.agent("v").trim() != AGENT_VER {
            die("the game does not run with this agent: ffbe s starts it");
        }
        self.agent(request)
    }
    fn connect(&self) {
        if !self.running() {
            self.start();
        } else if !self.attach() {
            die(HANGS);
        }
    }
    /// Whether Android shows its "not responding" dialog for an app.
    fn hung(&self) -> bool {
        self.sh("dumpsys window | grep mCurrentFocus").contains("Not Responding")
    }
    fn pull(&self, from: &str, to: &str) -> Result<String, String> {
        let tmp = "/sdcard/Download/ffbe-pull.tmp";
        let r = self.agent(&format!("c {from} {tmp}"));
        if !r.starts_with("Ok") {
            return Err(r);
        }
        let _ = std::fs::write(to, b""); // wslpath needs an existing file
        self.adb(&["pull", tmp, &self.host_path(to)]);
        self.sh(&format!("rm -f {tmp}"));
        Ok(r)
    }

    /// Bring the game to the front and turn the screen off and on: a fresh pause and resume for
    /// a game that Android paused and did not resume. Whether it draws then.
    fn wake(&self) -> bool {
        let p = &self.pkg;
        self.sh(&format!("dumpsys activity activities | grep topResumedActivity | grep -q {p}/ || monkey -p {p} -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1"));
        self.sh("input keyevent SLEEP; sleep 1.5; input keyevent WAKEUP; sleep 1; wm dismiss-keyguard"); // a key for the game itself would hang it here
        (0..20).any(|_| {
            wait_ms(500);
            !self.frozen(500)
        })
    }

    /// Wake a running game or launch it through its data checker. The game measures its
    /// surface once, so configure fullscreen on the emulator before launch.
    fn start(&self) {
        let p = &self.pkg;
        if self.running() && !self.hung() && (self.agent("v").trim() == AGENT_VER || self.attach()) && (!self.frozen(SLEEPS) || self.wake()) && !self.agent("d").starts_with('!') {
            return;
        }
        self.sh(&format!("am force-stop {p}; am start --windowingMode 1 -n $(cmd package resolve-activity --brief {p} | tail -1)"));
        if !self.attach() {
            die("agent did not start (is the game debuggable?)");
        }
        self.launched();
    }
}

/// Device script for steps: consecutive agent commands share one connection, keys and waits come
/// between them.
fn script(steps: Vec<Step>) -> String {
    let (mut out, mut batch) = (String::new(), Vec::new());
    for st in steps {
        let between = match st {
            Step::Agent(c) => {
                batch.push(c);
                continue;
            }
            Step::Key(k) => format!("input keyevent {k};"),
            Step::Wait(ms) => format!("sleep {};", ms / 1000.0),
        };
        if !batch.is_empty() {
            out += &format!("r=$({}); case \"$r\" in '!'*) echo \"$r\"; exit;; esac;", Phone::nc(&batch.join(";")));
            batch.clear();
        }
        out += &between;
    }
    out + &Phone::nc(&batch.join(";"))
}

/// Shell single-quoted string.
fn sq(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_commands_are_batched_around_keys_and_waits() {
        assert_eq!(script(vec![Step::Agent("m".into()), Step::Agent("d 250".into())]), Phone::nc("m;d 250"));
        let s = script(vec![Step::Agent("t 1 2".into()), Step::Key(4), Step::Wait(500.0), Step::Agent("t 3 4".into())]);
        let first = format!("r=$({}); case \"$r\" in '!'*) echo \"$r\"; exit;; esac;", Phone::nc("t 1 2"));
        assert_eq!(s, format!("{first}input keyevent 4;sleep 0.5;{}", Phone::nc("t 3 4")));
    }

    #[test]
    fn shell_quoting_survives_apostrophes() {
        assert_eq!(sq("Y'shtola"), r"'Y'\''shtola'");
    }
}
