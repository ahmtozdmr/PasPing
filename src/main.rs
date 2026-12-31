#![windows_subsystem = "windows"]

mod book;
mod columns_dialog;
mod dialog;
mod engine;
mod export;
mod net;
mod parse;
mod ports;
mod ports_dialog;
mod settings;
mod ui;
mod update;
mod zip;

fn main() {
    ui::run();
}

#[cfg(test)]
#[test]
fn resource_version_matches() {
    assert!(include_str!("../res/app.rc").contains(concat!('"', env!("CARGO_PKG_VERSION"), '"')));
}
