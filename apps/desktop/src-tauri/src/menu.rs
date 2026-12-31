//! The app menu: the standard macOS items, except that Cmd+W closes the shown view instead of the window
//! and Cmd+Q asks the frontend to confirm instead of quitting. On Windows and Linux the shortcuts are Ctrl and the
//! letter, and the menu has no item whose shortcut the programs in the terminal need.

use tauri::menu::{AboutMetadata, Menu, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Runtime};

#[cfg(target_os = "macos")]
macro_rules! shortcut {
    ($key:literal) => {
        concat!("CmdOrCtrl+", $key)
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! shortcut {
    ($key:literal) => {
        concat!("Ctrl+", $key)
    };
}

/// The keys a shell and the agents use without Shift: Ctrl+W deletes a word, Ctrl+L clears, Ctrl+D ends a session.
#[cfg(target_os = "macos")]
macro_rules! shifted {
    ($key:literal) => {
        shortcut!($key)
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! shifted {
    ($key:literal) => {
        concat!("Ctrl+Shift+", $key)
    };
}

/// Menu id of the Close item; the frontend listens for `CLOSE_VIEW_EVENT`.
pub const CLOSE_VIEW_ID: &str = "close-view";
pub const CLOSE_VIEW_EVENT: &str = "close-view";
pub const CLOSE_VIEW_ACCELERATOR: &str = shifted!("W");

/// Menu id of New Terminal; the frontend opens one where the shown terminal is on `NEW_TERMINAL_EVENT`.
pub const NEW_TERMINAL_ID: &str = "new-terminal";
pub const NEW_TERMINAL_EVENT: &str = "new-terminal";
pub const NEW_TERMINAL_ACCELERATOR: &str = shortcut!("T");

/// Menu id of Go to Folder; the frontend focuses the folder field on `FOCUS_FOLDER_EVENT`.
pub const FOCUS_FOLDER_ID: &str = "focus-folder";
pub const FOCUS_FOLDER_EVENT: &str = "focus-folder";
pub const FOCUS_FOLDER_ACCELERATOR: &str = shifted!("L");

/// Menu id of Review; the frontend shows or hides the shown lane's review on `TOGGLE_REVIEW_EVENT`.
pub const TOGGLE_REVIEW_ID: &str = "toggle-review";
pub const TOGGLE_REVIEW_EVENT: &str = "toggle-review";
pub const TOGGLE_REVIEW_ACCELERATOR: &str = shifted!("D");

/// Menu id of Settings…; the frontend opens its dialog on `OPEN_SETTINGS_EVENT`.
pub const OPEN_SETTINGS_ID: &str = "open-settings";
pub const OPEN_SETTINGS_EVENT: &str = "open-settings";
pub const OPEN_SETTINGS_ACCELERATOR: &str = shortcut!(",");

/// Menu id of Quit; the frontend listens for `QUIT_REQUESTED_EVENT`, confirms, then exits the app itself.
pub const QUIT_REQUESTED_ID: &str = "quit-requested";
pub const QUIT_REQUESTED_EVENT: &str = "quit-requested";
pub const QUIT_ACCELERATOR: &str = shortcut!("Q");

/// Ctrl+C is not on the menu's Copy, which would take it from the program: the page copies with it.
#[cfg(not(target_os = "macos"))]
pub const PASTE_ACCELERATOR: &str = shortcut!("V");

/// Menu ids of Copy and Paste where they are not native items: the webview does them.
#[cfg(not(target_os = "macos"))]
const COPY_ID: &str = "copy";
#[cfg(not(target_os = "macos"))]
const PASTE_ID: &str = "paste";

/// One menu entry. There is deliberately no Close Window: on Kyra's single window it quits the app.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Entry {
    About,
    /// Emits `OPEN_SETTINGS_EVENT` on `OPEN_SETTINGS_ACCELERATOR`.
    Settings,
    Hide,
    HideOthers,
    ShowAll,
    /// Emits `QUIT_REQUESTED_EVENT` on `QUIT_ACCELERATOR`; Dock Quit and logout still quit natively.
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
    /// Emits `NEW_TERMINAL_EVENT` on `NEW_TERMINAL_ACCELERATOR`.
    NewTerminal,
    /// Emits `FOCUS_FOLDER_EVENT` on `FOCUS_FOLDER_ACCELERATOR`.
    FocusFolder,
    /// Emits `CLOSE_VIEW_EVENT` on `CLOSE_VIEW_ACCELERATOR`.
    CloseView,
    /// Emits `TOGGLE_REVIEW_EVENT` on `TOGGLE_REVIEW_ACCELERATOR`.
    Review,
}

/// The language of the menu: the one the interface is in.
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lang {
    #[default]
    En,
    Es,
}

/// The title of a submenu of `layout` in `lang`; the app's own keeps its name.
pub fn title(title: &str, lang: Lang) -> String {
    match (lang, title) {
        (Lang::Es, "File") => "Archivo".into(),
        (Lang::Es, "Edit") => "Edición".into(),
        (Lang::Es, "View") => "Ver".into(),
        (Lang::Es, "Window") => "Ventana".into(),
        _ => title.into(),
    }
}

/// The text of an entry in Spanish, or `None` in English: there each item keeps the text it has always had, the
/// system's own for the standard ones.
pub fn spanish(entry: Entry, app_name: &str) -> Option<String> {
    use Entry::*;
    let text = match entry {
        About => format!("Acerca de {app_name}"),
        Settings => "Configuración…".into(),
        Hide => format!("Ocultar {app_name}"),
        HideOthers => "Ocultar otros".into(),
        ShowAll => "Mostrar todo".into(),
        Quit => format!("Salir de {app_name}"),
        Undo => "Deshacer".into(),
        Redo => "Rehacer".into(),
        Cut => "Cortar".into(),
        Copy => "Copiar".into(),
        Paste => "Pegar".into(),
        SelectAll => "Seleccionar todo".into(),
        Minimize => "Minimizar".into(),
        Zoom => "Zoom".into(),
        Separator => return None,
        NewTerminal => "Nueva terminal".into(),
        FocusFolder => "Ir a carpeta".into(),
        CloseView => "Cerrar".into(),
        Review => "Revisión".into(),
    };
    Some(text)
}

/// The menu as data: submenu titles and their entries, in order.
pub fn layout(app_name: &str) -> Vec<(String, Vec<Entry>)> {
    if cfg!(target_os = "macos") {
        mac_layout(app_name)
    } else if cfg!(windows) {
        windows_layout(app_name)
    } else {
        linux_layout(app_name)
    }
}

/// Linux's, without the review, which is not made for Windows yet.
fn windows_layout(app_name: &str) -> Vec<(String, Vec<Entry>)> {
    let mut layout = linux_layout(app_name);
    layout.retain(|(_, entries)| !entries.contains(&Entry::Review));
    layout
}

/// Without Undo (Ctrl+Z), Redo (Ctrl+Y) and Minimize (Ctrl+M): GTK would take those keys from the terminal.
fn linux_layout(app_name: &str) -> Vec<(String, Vec<Entry>)> {
    use Entry::*;
    vec![
        (app_name.to_string(), vec![About, Settings, Separator, Quit]),
        ("File".into(), vec![NewTerminal, FocusFolder, CloseView]),
        ("Edit".into(), vec![Copy, Paste]),
        ("View".into(), vec![Review]),
    ]
}

fn mac_layout(app_name: &str) -> Vec<(String, Vec<Entry>)> {
    use Entry::*;
    vec![
        (
            app_name.to_string(),
            vec![
                About, Settings, Separator, Hide, HideOthers, ShowAll, Separator, Quit,
            ],
        ),
        ("File".into(), vec![NewTerminal, FocusFolder, CloseView]),
        (
            "Edit".into(),
            vec![Undo, Redo, Separator, Cut, Copy, Paste, SelectAll],
        ),
        ("View".into(), vec![Review]),
        ("Window".into(), vec![Minimize, Zoom]),
    ]
}

/// What About shows. macOS has its own panel, which reads the app; GTK shows nothing unless it is told what.
fn about(package: &tauri::PackageInfo) -> Option<AboutMetadata<'static>> {
    (!cfg!(target_os = "macos")).then(|| AboutMetadata {
        name: Some(package.name.clone()),
        version: Some(package.version.to_string()),
        icon: Some(tauri::include_image!("icons/128x128.png")),
        ..AboutMetadata::default()
    })
}

/// Builds `layout` with Tauri's items in `lang`; needs a running app, so only `layout` and the texts are unit-tested.
pub fn build<R: Runtime>(app: &AppHandle<R>, lang: Lang) -> tauri::Result<Menu<R>> {
    let app_name = app.package_info().name.clone();
    // English keeps every text it had, the standard items' included; Spanish names each one.
    let es = |entry: Entry| {
        (lang == Lang::Es)
            .then(|| spanish(entry, &app_name))
            .flatten()
    };
    let custom = |entry: Entry, english: String| es(entry).unwrap_or(english);
    let mut menu = MenuBuilder::new(app);
    for (name, entries) in layout(&app_name) {
        let mut submenu = SubmenuBuilder::new(app, title(&name, lang));
        for entry in entries {
            submenu = match (entry, es(entry)) {
                (Entry::About, Some(text)) => {
                    submenu.about_with_text(text, about(app.package_info()))
                }
                (Entry::About, None) => submenu.about(about(app.package_info())),
                (Entry::Settings, _) => submenu.item(
                    &MenuItemBuilder::with_id(OPEN_SETTINGS_ID, custom(entry, "Settings…".into()))
                        .accelerator(OPEN_SETTINGS_ACCELERATOR)
                        .build(app)?,
                ),
                (Entry::Hide, Some(text)) => submenu.hide_with_text(text),
                (Entry::Hide, None) => submenu.hide(),
                (Entry::HideOthers, Some(text)) => submenu.hide_others_with_text(text),
                (Entry::HideOthers, None) => submenu.hide_others(),
                (Entry::ShowAll, Some(text)) => submenu.show_all_with_text(text),
                (Entry::ShowAll, None) => submenu.show_all(),
                (Entry::Quit, _) => submenu.item(
                    &MenuItemBuilder::with_id(
                        QUIT_REQUESTED_ID,
                        custom(entry, format!("Quit {app_name}")),
                    )
                    .accelerator(QUIT_ACCELERATOR)
                    .build(app)?,
                ),
                (Entry::Undo, Some(text)) => submenu.undo_with_text(text),
                (Entry::Undo, None) => submenu.undo(),
                (Entry::Redo, Some(text)) => submenu.redo_with_text(text),
                (Entry::Redo, None) => submenu.redo(),
                (Entry::Cut, Some(text)) => submenu.cut_with_text(text),
                (Entry::Cut, None) => submenu.cut(),
                #[cfg(target_os = "macos")]
                (Entry::Copy, Some(text)) => submenu.copy_with_text(text),
                #[cfg(target_os = "macos")]
                (Entry::Copy, None) => submenu.copy(),
                #[cfg(target_os = "macos")]
                (Entry::Paste, Some(text)) => submenu.paste_with_text(text),
                #[cfg(target_os = "macos")]
                (Entry::Paste, None) => submenu.paste(),
                #[cfg(not(target_os = "macos"))]
                (Entry::Copy, _) => submenu.item(
                    &MenuItemBuilder::with_id(COPY_ID, custom(entry, "Copy".into())).build(app)?,
                ),
                #[cfg(not(target_os = "macos"))]
                (Entry::Paste, _) => submenu.item(
                    &MenuItemBuilder::with_id(PASTE_ID, custom(entry, "Paste".into()))
                        .accelerator(PASTE_ACCELERATOR)
                        .build(app)?,
                ),
                (Entry::SelectAll, Some(text)) => submenu.select_all_with_text(text),
                (Entry::SelectAll, None) => submenu.select_all(),
                (Entry::Minimize, Some(text)) => submenu.minimize_with_text(text),
                (Entry::Minimize, None) => submenu.minimize(),
                (Entry::Zoom, Some(text)) => submenu.maximize_with_text(text),
                (Entry::Zoom, None) => submenu.maximize(),
                (Entry::Separator, _) => submenu.separator(),
                (Entry::NewTerminal, _) => submenu.item(
                    &MenuItemBuilder::with_id(
                        NEW_TERMINAL_ID,
                        custom(entry, "New Terminal".into()),
                    )
                    .accelerator(NEW_TERMINAL_ACCELERATOR)
                    .build(app)?,
                ),
                (Entry::FocusFolder, _) => submenu.item(
                    &MenuItemBuilder::with_id(
                        FOCUS_FOLDER_ID,
                        custom(entry, "Go to Folder".into()),
                    )
                    .accelerator(FOCUS_FOLDER_ACCELERATOR)
                    .build(app)?,
                ),
                (Entry::CloseView, _) => submenu.item(
                    &MenuItemBuilder::with_id(CLOSE_VIEW_ID, custom(entry, "Close".into()))
                        .accelerator(CLOSE_VIEW_ACCELERATOR)
                        .build(app)?,
                ),
                (Entry::Review, _) => submenu.item(
                    &MenuItemBuilder::with_id(TOGGLE_REVIEW_ID, custom(entry, "Review".into()))
                        .accelerator(TOGGLE_REVIEW_ACCELERATOR)
                        .build(app)?,
                ),
            };
        }
        menu = menu.item(&submenu.build()?);
    }
    menu.build()
}

/// Puts the menu in `lang`, when the interface changes language.
#[tauri::command]
pub fn menu_language(app: AppHandle, lang: Lang) -> Result<(), String> {
    let menu = build(&app, lang).map_err(|error| error.to_string())?;
    app.set_menu(menu)
        .map(drop)
        .map_err(|error| error.to_string())
}

/// The frontend event a menu item forwards to; `None` for the items handled natively.
pub fn forwarded_event(id: &str) -> Option<&'static str> {
    match id {
        NEW_TERMINAL_ID => Some(NEW_TERMINAL_EVENT),
        FOCUS_FOLDER_ID => Some(FOCUS_FOLDER_EVENT),
        CLOSE_VIEW_ID => Some(CLOSE_VIEW_EVENT),
        TOGGLE_REVIEW_ID => Some(TOGGLE_REVIEW_EVENT),
        OPEN_SETTINGS_ID => Some(OPEN_SETTINGS_EVENT),
        QUIT_REQUESTED_ID => Some(QUIT_REQUESTED_EVENT),
        _ => None,
    }
}

/// Forwards New Terminal, Go to Folder, Close, Review, Settings and Quit to the frontend; every other item is handled natively.
pub fn on_event<R: Runtime>(app: &AppHandle<R>, id: &str) {
    #[cfg(any(target_os = "linux", windows))]
    if let Some(command) = editing_command(id) {
        edit(app, command);
    }
    if let Some(event) = forwarded_event(id) {
        if let Err(error) = app.emit(event, ()) {
            eprintln!("kyra: cannot forward {id} to the window: {error}");
        }
    }
}

/// What the webview calls the edit of a menu item.
#[cfg(any(target_os = "linux", windows))]
fn editing_command(id: &str) -> Option<&'static str> {
    match id {
        COPY_ID => Some("Copy"),
        PASTE_ID => Some("Paste"),
        _ => None,
    }
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::edit;

/// Tauri's own Copy and Paste press Ctrl+C and Ctrl+V for the user, which the terminal takes for itself.
#[cfg(target_os = "linux")]
fn edit<R: Runtime>(app: &AppHandle<R>, command: &'static str) {
    use tauri::Manager;
    use webkit2gtk::WebViewExt;
    for window in app.webview_windows().values() {
        let done =
            window.with_webview(move |webview| webview.inner().execute_editing_command(command));
        if let Err(error) = done {
            eprintln!("kyra: cannot {command}: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries() -> Vec<Entry> {
        layout("Kyra").into_iter().flat_map(|(_, e)| e).collect()
    }

    /// The shortcut of `key` as the author chose it for each system.
    fn on(key: &str) -> String {
        if cfg!(target_os = "macos") {
            format!("CmdOrCtrl+{key}")
        } else {
            format!("Ctrl+{key}")
        }
    }

    /// The same for the keys a shell and the agents use without Shift.
    fn shifted(key: &str) -> String {
        if cfg!(target_os = "macos") {
            format!("CmdOrCtrl+{key}")
        } else {
            format!("Ctrl+Shift+{key}")
        }
    }

    /// Each as its system has it: the three are read here, whichever runs the tests.
    #[test]
    fn the_shortcuts_of_each_system() {
        let all = [
            NEW_TERMINAL_ACCELERATOR,
            OPEN_SETTINGS_ACCELERATOR,
            QUIT_ACCELERATOR,
            CLOSE_VIEW_ACCELERATOR,
            FOCUS_FOLDER_ACCELERATOR,
            TOGGLE_REVIEW_ACCELERATOR,
        ];
        let mac = [
            "CmdOrCtrl+T",
            "CmdOrCtrl+,",
            "CmdOrCtrl+Q",
            "CmdOrCtrl+W",
            "CmdOrCtrl+L",
            "CmdOrCtrl+D",
        ];
        let others = [
            "Ctrl+T",
            "Ctrl+,",
            "Ctrl+Q",
            "Ctrl+Shift+W",
            "Ctrl+Shift+L",
            "Ctrl+Shift+D",
        ];
        assert_eq!(
            all,
            if cfg!(target_os = "macos") {
                mac
            } else {
                others
            }
        );
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn paste_is_ctrl_v() {
        assert_eq!(PASTE_ACCELERATOR, "Ctrl+V");
    }

    /// WebView2 has keys of its own, which reload, print, search and zoom, and it takes them from the terminal.
    #[test]
    fn the_webview_of_windows_has_no_keys_of_its_own() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).expect("the configuration");
        assert_eq!(config["app"]["windows"][0]["browserAcceleratorKeys"], false);
        // That of Windows would replace the list of windows, and the setting with it.
        let windows: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.windows.conf.json")).expect("Windows'");
        assert!(windows.get("app").is_none());
    }

    #[test]
    fn on_linux_no_item_takes_a_key_the_terminal_needs() {
        let all: Vec<Entry> = linux_layout("Kyra")
            .into_iter()
            .flat_map(|(_, entries)| entries)
            .collect();
        // The ones GTK binds to Ctrl and a letter.
        for taken in [
            Entry::Undo,
            Entry::Redo,
            Entry::Cut,
            Entry::SelectAll,
            Entry::Minimize,
        ] {
            assert!(!all.contains(&taken), "{taken:?}");
        }
        for kept in [
            Entry::Quit,
            Entry::NewTerminal,
            Entry::FocusFolder,
            Entry::CloseView,
            Entry::Copy,
            Entry::Paste,
            Entry::Review,
        ] {
            assert!(all.contains(&kept), "{kept:?}");
        }
    }

    #[test]
    fn the_menu_of_windows_has_no_review_and_is_otherwise_that_of_linux() {
        let mut without = linux_layout("Kyra");
        without.retain(|(title, _)| title != "View");
        assert_eq!(windows_layout("Kyra"), without);
        assert!(windows_layout("Kyra")
            .iter()
            .all(|(_, entries)| !entries.contains(&Entry::Review)));
    }

    #[test]
    fn about_says_the_version_where_the_system_does_not() {
        let package = tauri::PackageInfo {
            name: "Kyra".into(),
            version: "0.7.0".parse().expect("a version"),
            authors: "",
            description: "",
            crate_name: "",
        };
        let said = about(&package).map(|about| (about.name, about.version));
        let expected = (Some("Kyra".to_owned()), Some("0.7.0".to_owned()));
        assert_eq!(said, (!cfg!(target_os = "macos")).then_some(expected));
    }

    #[test]
    fn exactly_one_close_item_is_bound_to_cmd_w_and_emits_close_view() {
        assert_eq!(
            entries().iter().filter(|e| **e == Entry::CloseView).count(),
            1
        );
        assert_eq!(CLOSE_VIEW_ACCELERATOR, shifted("W"));
        assert_eq!(CLOSE_VIEW_ID, "close-view");
        assert_eq!(CLOSE_VIEW_EVENT, "close-view");
    }

    #[test]
    fn exactly_one_new_terminal_item_is_bound_to_cmd_t_and_asks_the_frontend() {
        assert_eq!(
            entries()
                .iter()
                .filter(|e| **e == Entry::NewTerminal)
                .count(),
            1
        );
        assert_eq!(NEW_TERMINAL_ACCELERATOR, on("T"));
        assert_eq!(forwarded_event(NEW_TERMINAL_ID), Some("new-terminal"));
        let file = layout("Kyra")
            .into_iter()
            .find(|(title, _)| title == "File")
            .unwrap()
            .1;
        assert_eq!(
            file,
            vec![Entry::NewTerminal, Entry::FocusFolder, Entry::CloseView]
        );
    }

    #[test]
    fn exactly_one_focus_folder_item_is_bound_to_cmd_l_and_asks_the_frontend() {
        assert_eq!(
            entries()
                .iter()
                .filter(|e| **e == Entry::FocusFolder)
                .count(),
            1
        );
        assert_eq!(FOCUS_FOLDER_ACCELERATOR, shifted("L"));
        assert_eq!(forwarded_event(FOCUS_FOLDER_ID), Some("focus-folder"));
    }

    #[cfg(unix)]
    #[test]
    fn exactly_one_review_item_is_bound_to_cmd_d_and_asks_the_frontend() {
        assert_eq!(entries().iter().filter(|e| **e == Entry::Review).count(), 1);
        assert_eq!(TOGGLE_REVIEW_ACCELERATOR, shifted("D"));
        assert_eq!(forwarded_event(TOGGLE_REVIEW_ID), Some("toggle-review"));
        let titles: Vec<String> = layout("Kyra").into_iter().map(|(title, _)| title).collect();
        let mac = ["Kyra", "File", "Edit", "View", "Window"];
        let expected = if cfg!(target_os = "macos") {
            &mac[..]
        } else {
            &mac[..4]
        };
        assert_eq!(titles, expected);
        assert_eq!(layout("Kyra")[3].1, vec![Entry::Review]);
    }

    #[test]
    fn exactly_one_settings_item_is_bound_to_cmd_comma_and_asks_the_frontend() {
        assert_eq!(
            entries().iter().filter(|e| **e == Entry::Settings).count(),
            1
        );
        assert_eq!(OPEN_SETTINGS_ACCELERATOR, on(","));
        assert_eq!(OPEN_SETTINGS_ID, "open-settings");
        assert_eq!(forwarded_event(OPEN_SETTINGS_ID), Some("open-settings"));
        // Right after About, in the app's own menu, on both systems.
        for layout in [mac_layout("Kyra"), linux_layout("Kyra")] {
            assert_eq!(layout[0].1[..2], [Entry::About, Entry::Settings]);
        }
    }

    #[test]
    fn exactly_one_quit_item_is_bound_to_cmd_q_and_asks_the_frontend() {
        assert_eq!(entries().iter().filter(|e| **e == Entry::Quit).count(), 1);
        assert_eq!(QUIT_ACCELERATOR, on("Q"));
        assert_eq!(forwarded_event(QUIT_REQUESTED_ID), Some("quit-requested"));
        assert_eq!(forwarded_event(CLOSE_VIEW_ID), Some("close-view"));
        let native = ["about", "hide", "copy", "paste", ""];
        assert_eq!(
            native
                .iter()
                .filter(|id| forwarded_event(id).is_some())
                .count(),
            0
        );
    }

    #[test]
    fn in_spanish_every_title_and_item_has_its_text_and_english_keeps_its_own() {
        for (name, entries) in mac_layout("Kyra").into_iter().chain(linux_layout("Kyra")) {
            assert_eq!(title(&name, Lang::En), name);
            for entry in entries {
                assert_eq!(
                    spanish(entry, "Kyra").is_none(),
                    entry == Entry::Separator,
                    "{entry:?}"
                );
            }
        }
        let titles: Vec<String> = mac_layout("Kyra")
            .iter()
            .map(|(name, _)| title(name, Lang::Es))
            .collect();
        assert_eq!(titles, ["Kyra", "Archivo", "Edición", "Ver", "Ventana"]);
        assert_eq!(
            spanish(Entry::Settings, "Kyra").as_deref(),
            Some("Configuración…")
        );
        assert_eq!(
            spanish(Entry::Quit, "Kyra").as_deref(),
            Some("Salir de Kyra")
        );
        let lang: Lang = serde_json::from_str(r#""es""#).expect("es");
        assert_eq!(lang, Lang::Es);
    }

    #[test]
    fn quit_and_the_edit_items_stay_so_cmd_q_and_copy_paste_keep_working() {
        let all: Vec<Entry> = mac_layout("Kyra")
            .into_iter()
            .flat_map(|(_, entries)| entries)
            .collect();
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
