//! Builds the agents: the library for the Android app (path in FFBE_AGENT_SO) and the program for the
//! PC (FFBE_AGENT_EXE).
use std::{env, path::PathBuf, process::Command};

fn ndk_clang() -> Option<PathBuf> {
    let ndk = env::var_os("ANDROID_NDK_HOME").map(PathBuf::from).or_else(|| {
        let sdk = env::var_os("ANDROID_HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env::var("HOME").unwrap_or_default()).join("Android/Sdk"));
        let mut v: Vec<_> = std::fs::read_dir(sdk.join("ndk")).ok()?.flatten().map(|e| e.path()).collect();
        v.sort();
        v.pop()
    })?;
    let c = ndk.join("toolchains/llvm/prebuilt/linux-x86_64/bin/x86_64-linux-android30-clang");
    c.exists().then_some(c)
}

/// The compiler of mingw-w64; Debian names it after its kind of threads too.
fn mingw_gcc() -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    let dirs = || env::split_paths(&path);
    ["x86_64-w64-mingw32-gcc", "x86_64-w64-mingw32-gcc-posix"].iter().find_map(|n| dirs().map(|d| d.join(n)).find(|p| p.exists()))
}

fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("..");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("agent");
    // Version = hash of everything the agent build depends on, so the CLI can tell a stale
    // injected agent apart.
    let mut inputs: Vec<PathBuf> = std::fs::read_dir(root.join("agent/src")).expect("agent/src").flatten().map(|e| e.path()).collect();
    inputs.sort();
    inputs.extend(["agent/build.rs", "agent/frames.txt", "agent/Cargo.toml", "Cargo.toml", "Cargo.lock"].map(|p| root.join(p)));
    let mut h: u64 = 0xcbf29ce484222325;
    for p in &inputs {
        for b in std::fs::read(p).unwrap_or_default() {
            h = (h ^ b as u64).wrapping_mul(0x100000001b3);
        }
    }
    let ver = format!("{h:016x}");
    println!("cargo:rustc-env=FFBE_AGENT_VER={ver}");
    for p in ["agent/src", "agent/build.rs", "agent/frames.txt", "agent/Cargo.toml", "Cargo.toml", "Cargo.lock"] {
        println!("cargo:rerun-if-changed={}", root.join(p).display());
    }
    // Tests and lints do without the agent, which would take most of their build time.
    if env::var("PROFILE").as_deref() == Ok("debug") {
        println!("cargo:rustc-env=FFBE_AGENT_SO=/dev/null");
        println!("cargo:rustc-env=FFBE_AGENT_EXE=/dev/null");
        return;
    }
    let build = |target: &str, what: &[&str], linker: Option<PathBuf>| {
        let mut cmd = Command::new(env::var("CARGO").unwrap());
        cmd.env("FFBE_AGENT_VER", &ver);
        cmd.current_dir(&root).args(["build", "-p", "agent", "--release", "--target", target, "--target-dir"]).arg(&out).args(what);
        if let Some(l) = linker {
            cmd.env(format!("CARGO_TARGET_{}_LINKER", target.to_uppercase().replace('-', "_")), l);
        }
        cmd.status().expect("cargo").success()
    };
    let android = "x86_64-linux-android";
    assert!(build(android, &["--lib"], ndk_clang()), "agent build failed (install the Android NDK and `rustup target add {android}`)");
    println!("cargo:rustc-env=FFBE_AGENT_SO={}", out.join(android).join("release/libffbe_agent.so").display());
    println!("cargo:rerun-if-env-changed=PATH");
    let windows = "x86_64-pc-windows-gnu";
    let exe = match mingw_gcc() {
        Some(c) => {
            assert!(build(windows, &["--bin", "ffbe-agent"], Some(c)), "agent build for the PC failed (`rustup target add {windows}`)");
            out.join(windows).join("release/ffbe-agent.exe")
        }
        None => {
            println!("cargo:rerun-if-env-changed=FFBE_NO_PC");
            assert!(env::var_os("FFBE_NO_PC").is_some(), "x86_64-w64-mingw32-gcc of mingw-w64 is not in the PATH: without it the CLI cannot use the PC version of the game (FFBE_NO_PC=1 builds it without)");
            "/dev/null".into()
        }
    };
    println!("cargo:rustc-env=FFBE_AGENT_EXE={}", exe.display());
}
