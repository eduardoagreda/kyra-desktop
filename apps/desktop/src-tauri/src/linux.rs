//! What GTK leaves undone in Kyra's window: the colors of its menu bar and one of its shortcuts.

use crate::menu;
use gtk::gdk::{keys::constants, keys::Key, EventKey, Keymap, ModifierType};
use gtk::glib::Propagation;
use gtk::prelude::*;
use tauri::{AppHandle, Manager, Runtime};

/// Kyra's window lets the desktop through, and the themes of GTK leave the menu bar to the window behind it: without
/// this the desktop is what its words are read on.
const MENU_BAR: &[u8] = include_bytes!("menubar.css");

/// Prepares every window there is; called once, as the app starts.
pub fn prepare_windows<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    paint_menu_bar();
    for window in app.webview_windows().values() {
        let window = window.gtk_window()?;
        let app = app.clone();
        window.connect_key_press_event(move |_, event| {
            if !is_settings_shortcut(event.state(), unshifted(event)) {
                return Propagation::Proceed;
            }
            menu::on_event(&app, menu::OPEN_SETTINGS_ID);
            Propagation::Stop
        });
    }
    Ok(())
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

/// Whether these keys are `menu::OPEN_SETTINGS_ACCELERATOR`, given what the key writes without Shift. GTK looks
/// for the accelerator of the menu by what the key writes with it, `<` or `;`, and never finds the comma.
fn is_settings_shortcut(held: ModifierType, key: Option<Key>) -> bool {
    let modifiers = ModifierType::CONTROL_MASK
        | ModifierType::SHIFT_MASK
        | ModifierType::MOD1_MASK
        | ModifierType::MOD4_MASK
        | ModifierType::SUPER_MASK;
    held & modifiers == ModifierType::CONTROL_MASK | ModifierType::SHIFT_MASK
        && key == Some(constants::comma)
}

/// What the key of `event` writes without Shift, in the layout in use.
fn unshifted(event: &EventKey) -> Option<Key> {
    let keymap = Keymap::for_display(&gtk::gdk::Display::default()?)?;
    let (key, ..) = keymap.translate_keyboard_state(
        event.hardware_keycode().into(),
        ModifierType::empty(),
        event.group().into(),
    )?;
    Some(key.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shortcut_of_settings_is_ctrl_shift_and_the_key_that_writes_a_comma() {
        // What the handler stands in for. What `unshifted` reads from a layout needs a screen: it is checked on one.
        assert_eq!(menu::OPEN_SETTINGS_ACCELERATOR, "Ctrl+Shift+,");
        let both = ModifierType::CONTROL_MASK | ModifierType::SHIFT_MASK;
        let comma = Some(constants::comma);
        assert!(is_settings_shortcut(both, comma));
        // Caps Lock and Num Lock, which stay on.
        let locks = ModifierType::LOCK_MASK | ModifierType::MOD2_MASK;
        assert!(is_settings_shortcut(both | locks, comma));
        for held in [
            ModifierType::CONTROL_MASK,
            ModifierType::SHIFT_MASK,
            both | ModifierType::MOD1_MASK,
            both | ModifierType::SUPER_MASK,
        ] {
            assert!(!is_settings_shortcut(held, comma), "{held:?}");
        }
        assert!(!is_settings_shortcut(both, Some(constants::semicolon)));
        assert!(!is_settings_shortcut(both, None));
    }
}
