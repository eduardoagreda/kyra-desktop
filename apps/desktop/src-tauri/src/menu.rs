//! The app menu: the standard macOS items, except that Cmd+W closes the shown view instead of the window.

use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Runtime};

/// Menu id of the Close item; the frontend listens for `CLOSE_VIEW_EVENT`.
pub const CLOSE_VIEW_ID: &str = "close-view";
pub const CLOSE_VIEW_EVENT: &str = "close-view";
pub const CLOSE_VIEW_ACCELERATOR: &str = "CmdOrCtrl+W";

/// One menu entry. There is deliberately no Close Window: on Kyra's single window it quits the app.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Entry {
    About,
    Hide,
    HideOthers,
    ShowAll,
    Quit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Minimize,
    Zoom,
    Separator,
    /// Emits `CLOSE_VIEW_EVENT` on `CLOSE_VIEW_ACCELERATOR`.
    CloseView,
}

/// The menu as data: submenu titles and their entries, in order.
pub fn layout(app_name: &str) -> Vec<(String, Vec<Entry>)> {
    use Entry::*;
    vec![
        (
            app_name.to_string(),
            vec![About, Separator, Hide, HideOthers, ShowAll, Separator, Quit],
        ),
        ("File".into(), vec![CloseView]),
        (
            "Edit".into(),
            vec![Undo, Redo, Separator, Cut, Copy, Paste, SelectAll],
        ),
        ("Window".into(), vec![Minimize, Zoom]),
    ]
}

/// Builds `layout` with Tauri's items; needs a running app, so only `layout` is unit-tested.
pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let mut menu = MenuBuilder::new(app);
    for (title, entries) in layout(&app.package_info().name) {
        let mut submenu = SubmenuBuilder::new(app, title);
        for entry in entries {
            submenu = match entry {
                Entry::About => submenu.about(None),
                Entry::Hide => submenu.hide(),
                Entry::HideOthers => submenu.hide_others(),
                Entry::ShowAll => submenu.show_all(),
                Entry::Quit => submenu.quit(),
                Entry::Undo => submenu.undo(),
                Entry::Redo => submenu.redo(),
                Entry::Cut => submenu.cut(),
                Entry::Copy => submenu.copy(),
                Entry::Paste => submenu.paste(),
                Entry::SelectAll => submenu.select_all(),
                Entry::Minimize => submenu.minimize(),
                Entry::Zoom => submenu.maximize(),
                Entry::Separator => submenu.separator(),
                Entry::CloseView => submenu.item(
                    &MenuItemBuilder::with_id(CLOSE_VIEW_ID, "Close")
                        .accelerator(CLOSE_VIEW_ACCELERATOR)
                        .build(app)?,
                ),
            };
        }
        menu = menu.item(&submenu.build()?);
    }
    menu.build()
}

/// Forwards the Close item to the frontend; every other item is handled natively.
pub fn on_event<R: Runtime>(app: &AppHandle<R>, id: &str) {
    if id == CLOSE_VIEW_ID {
        if let Err(error) = app.emit(CLOSE_VIEW_EVENT, ()) {
            eprintln!("kyra: cannot forward Close to the window: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries() -> Vec<Entry> {
        layout("Kyra").into_iter().flat_map(|(_, e)| e).collect()
    }

    #[test]
    fn exactly_one_close_item_is_bound_to_cmd_w_and_emits_close_view() {
        assert_eq!(entries().iter().filter(|e| **e == Entry::CloseView).count(), 1);
        assert_eq!(CLOSE_VIEW_ACCELERATOR, "CmdOrCtrl+W");
        assert_eq!(CLOSE_VIEW_ID, "close-view");
        assert_eq!(CLOSE_VIEW_EVENT, "close-view");
    }

    #[test]
    fn quit_and_the_edit_items_stay_so_cmd_q_and_copy_paste_keep_working() {
        let all = entries();
        for kept in [
            Entry::Quit,
            Entry::Undo,
            Entry::Redo,
            Entry::Cut,
            Entry::Copy,
            Entry::Paste,
            Entry::SelectAll,
            Entry::Minimize,
        ] {
            assert_eq!(all.iter().filter(|e| **e == kept).count(), 1, "{kept:?}");
        }
    }
}
