//! The linker sends the agent's own pthread_key_create calls to `keys` in lib.rs.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-cdylib-link-arg=-Wl,--wrap=pthread_key_create");
    }
}
