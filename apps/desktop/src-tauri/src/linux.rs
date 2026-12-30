//! What GTK leaves undone in Kyra's window: the colors of its menu bar.

use gtk::prelude::*;

/// Kyra's window lets the desktop through, and the themes of GTK leave the menu bar to the window behind it: without
/// this the desktop is what its words are read on.
const MENU_BAR: &[u8] = include_bytes!("menubar.css");

/// Called once, as the app starts.
pub fn prepare_windows() {
    paint_menu_bar();
}

fn paint_menu_bar() {
    let provider = gtk::CssProvider::new();
    if let Err(error) = provider.load_from_data(MENU_BAR) {
        eprintln!("kyra: the menu bar is left as the theme draws it: {error}");
        return;
    }
    if let Some(screen) = gtk::gdk::Screen::default() {
        let priority = gtk::STYLE_PROVIDER_PRIORITY_APPLICATION;
        gtk::StyleContext::add_provider_for_screen(&screen, &provider, priority);
    }
}
