#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg_attr(not(windows), allow(dead_code))]
mod payload;
#[cfg(windows)]
mod setup;
#[cfg(windows)]
mod ui;

#[cfg(windows)]
fn main() {
    ui::run(setup::Task::of(std::env::args().skip(1)));
}

#[cfg(not(windows))]
fn main() {
    eprintln!("this installer only runs on Windows");
}
