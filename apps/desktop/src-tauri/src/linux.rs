//! What GTK leaves undone in Kyra's window: the colors of its menu bar, and a held key of the menu.

use gtk::gdk::{keys::constants, keys::Key, ModifierType};
use gtk::glib::Propagation;
use gtk::prelude::*;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use tauri::{AppHandle, Manager, Runtime};

/// Kyra's window lets the desktop through, and the themes of GTK leave the menu bar to the window behind it: without
/// this the desktop is what its words are read on.
const MENU_BAR: &[u8] = include_bytes!("menubar.css");

/// Called once, as the app starts.
pub fn paint_menu_bar() {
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

/// GTK takes a key of the menu before the page, on every repeat of one held: Ctrl+T would open one terminal after
/// another. Called once, as the app starts.
pub fn act_once_on_held_keys<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    for window in app.webview_windows().values() {
        let window = window.gtk_window()?;
        let held = Rc::new(RefCell::new(Held::default()));
        let pressed = Rc::clone(&held);
        window.connect_key_press_event(move |window, event| {
            let may = may_act_once(event.state(), event.keyval());
            // What GTK itself would do next, done here so that what the menu took is known.
            let stops = pressed.borrow_mut().press(event.hardware_keycode(), || {
                may && window.activate_key(event)
            });
            match stops {
                true => Propagation::Stop,
                false => Propagation::Proceed,
            }
        });
        let released = Rc::clone(&held);
        window.connect_key_release_event(move |_, event| {
            released.borrow_mut().release(event.hardware_keycode());
            Propagation::Proceed
        });
        window.connect_focus_out_event(move |_, _| {
            held.borrow_mut().release_all();
            Propagation::Proceed
        });
    }
    Ok(())
}

/// Whether a key pressed so may be of an item of the menu that acts once however long it is held. Each of them has
/// Ctrl; Paste, on V, repeats as a paste does anywhere.
fn may_act_once(held: ModifierType, key: Key) -> bool {
    held.contains(ModifierType::CONTROL_MASK) && key != constants::v && key != constants::V
}

/// The keys, by their place on the keyboard, whose press the menu took and that are still down.
#[derive(Default)]
struct Held(HashSet<u16>);

impl Held {
    /// Whether nothing is left to do with a press of `key`: it repeats one the menu took, or `take` takes it now.
    fn press(&mut self, key: u16, take: impl FnOnce() -> bool) -> bool {
        if self.0.contains(&key) {
            return true;
        }
        let taken = take();
        if taken {
            self.0.insert(key);
        }
        taken
    }

    fn release(&mut self, key: u16) {
        self.0.remove(&key);
    }

    fn release_all(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Presses `key`, and says whether the menu was asked and whether the press stops there.
    fn press(held: &mut Held, key: u16, taken: bool) -> (bool, bool) {
        let mut asked = false;
        let stops = held.press(key, || {
            asked = true;
            taken
        });
        (asked, stops)
    }

    #[test]
    fn a_held_key_of_the_menu_acts_once_until_it_is_let_go() {
        let mut held = Held::default();
        assert_eq!(press(&mut held, 28, true), (true, true));
        assert_eq!(press(&mut held, 28, true), (false, true));
        assert_eq!(press(&mut held, 28, true), (false, true));
        // Another key is not held by it.
        assert_eq!(press(&mut held, 24, true), (true, true));
        held.release(28);
        assert_eq!(press(&mut held, 28, true), (true, true));
        // What is let go out of the window's sight is not held either.
        held.release_all();
        assert_eq!(press(&mut held, 28, true), (true, true));
    }

    #[test]
    fn a_held_key_the_menu_does_not_take_goes_on_each_time() {
        let mut held = Held::default();
        assert_eq!(press(&mut held, 25, false), (true, false));
        assert_eq!(press(&mut held, 25, false), (true, false));
    }

    #[test]
    fn the_menu_is_asked_first_for_a_key_with_ctrl_but_the_paste() {
        use gtk::gdk::keys::constants;
        let ctrl = ModifierType::CONTROL_MASK;
        let both = ctrl | ModifierType::SHIFT_MASK;
        assert!(may_act_once(ctrl, constants::t));
        assert!(may_act_once(ctrl, constants::comma));
        assert!(may_act_once(both, constants::W));
        // Held, Ctrl+V goes on pasting, as any paste does.
        assert!(!may_act_once(ctrl, constants::v));
        assert!(!may_act_once(both, constants::V));
        assert!(!may_act_once(ModifierType::SHIFT_MASK, constants::t));
    }
}
