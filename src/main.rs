#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod audio_format;
mod browser_choice;
mod bt;
mod core;
mod dynamic_page;
mod home_messages;
mod http_asset;
mod magnet_search;
mod matroska;
mod model;
mod mp4_metadata;
mod page_resources;
mod paths;
mod process;
mod resource_format;
mod resource_type;
mod routing;
mod runtime;
mod scrape;
mod shortcut;
mod static_page;
mod ui;
mod x_profile;

fn main() -> eframe::Result {
    if !paths::portable() {
        std::thread::spawn(shortcut::install);
    }
    ui::run()
}
