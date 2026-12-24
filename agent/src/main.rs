//! The agent beside the Windows port of the game.
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    #[cfg(windows)]
    ffbe_agent::pc::main();
}
