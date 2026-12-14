#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

use jiudown::{
    browser_choice, core, home_messages, model, paths, resource_format, routing, scrape,
    static_page,
};

mod shortcut;
mod ui;

fn main() -> eframe::Result {
    if !paths::portable() {
        std::thread::spawn(shortcut::install);
    }
    ui::run()
}
