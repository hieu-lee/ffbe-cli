//! Builds the Android agent (x86_64-linux-android cdylib) and exposes its path as FFBE_AGENT_SO.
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
        return;
    }
    let mut cmd = Command::new(env::var("CARGO").unwrap());
    cmd.env("FFBE_AGENT_VER", &ver);
    cmd.current_dir(&root).args(["build", "-p", "agent", "--release", "--target", "x86_64-linux-android", "--target-dir"]).arg(&out);
    if let Some(c) = ndk_clang() {
        cmd.env("CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER", c);
    }
    assert!(cmd.status().expect("cargo").success(), "agent build failed (install the Android NDK and `rustup target add x86_64-linux-android`)");
    println!("cargo:rustc-env=FFBE_AGENT_SO={}", out.join("x86_64-linux-android/release/libffbe_agent.so").display());
}
