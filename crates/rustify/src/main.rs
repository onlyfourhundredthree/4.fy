#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! Fourify as a program. All of it is in the library, which Android loads as well.

fn main() {
    rustify::main()
}
