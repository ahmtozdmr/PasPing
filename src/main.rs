#![windows_subsystem = "windows"]

mod engine;
mod net;
mod parse;
mod ui;

fn main() {
    ui::run();
}
