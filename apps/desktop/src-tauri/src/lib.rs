//! Wiring only: connect to the daemon, install the app menu, register the commands, hook app exit.

pub mod commands;
pub mod daemon;
pub mod lifecycle;
#[cfg(target_os = "linux")]
mod linux;
pub mod lost;
pub mod menu;
mod network;
pub mod review;
pub mod shell;
pub mod update;
pub mod worktree_memory;

use commands::session::{self, AppState};
use commands::{
    agents, defaults, preferences, quit, review as review_commands, service,
    shell as shell_commands, suggest, update as update_commands,
    worktree_memory as worktree_memory_commands,
};
use daemon::{kyra_home, sessiond_bin, Attachments, DaemonClient};
use std::sync::Arc;
use tauri::{Emitter, Manager, RunEvent};

/// Emitted when a request found the daemon gone and a new one was started; its sessions are lost.
pub const DAEMON_RESTARTED_EVENT: &str = "daemon-restarted";

/// Emitted with whether there is a network, each time that changes, on macOS.
pub const NETWORK_EVENT: &str = "network";

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let context = tauri::generate_context!();
    // Before there is a window: what opens is the new version, not this one for a moment.
    match open_ready_version(&context) {
        Ok(true) => return,
        Ok(false) => {}
        Err(error) => eprintln!("kyra: the version that was ready was not put in place: {error:#}"),
    }
    tauri::Builder::default()
        .menu(|app| menu::build(app, menu::Lang::En))
        .on_menu_event(|app, event| menu::on_event(app, event.id().as_ref()))
        .setup(|app| {
            // Before anything reads what an update that was taken out left in the state.
            if let Err(error) = recover_update(app.handle()) {
                eprintln!("kyra: an update left unfinished was not settled: {error:#}");
            }
            // Before the window asks for anything, so that its first terminal is in the chosen shell.
            if let Ok(config) = app.path().app_config_dir() {
                shell::choose(preferences::load(&config).shell);
            }
            // An install of Git that was cut short leaves its installer: it goes, out of the window's way.
            if let Ok(home) = kyra_home() {
                std::thread::spawn(move || shell::install::clean(&home));
            }
            #[cfg(target_os = "linux")]
            {
                linux::paint_menu_bar();
                linux::act_once_on_held_keys(app.handle())?;
            }
            let handle = app.handle().clone();
            let client = DaemonClient::connect_or_spawn(&kyra_home()?, &sessiond_bin()?)?
                .with_on_respawn(move || {
                    let _ = handle.emit(DAEMON_RESTARTED_EVENT, ());
                });
            let handle = app.handle().clone();
            app.manage(network::watch(move |up| {
                let _ = handle.emit(NETWORK_EVENT, up);
            }));
            app.manage(update_commands::Updating::default());
            app.manage(AppState {
                client: Arc::new(client),
                attachments: Arc::new(Attachments::default()),
            });
            app.manage(match kyra_home() {
                Ok(home) => review_commands::ReviewState::with_store(&home),
                Err(error) => {
                    eprintln!("kyra: what stays to be read will not be kept: {error:#}");
                    review_commands::ReviewState::default()
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            menu::menu_language,
            network::network_gone,
            session::session_create,
            session::session_list,
            session::session_restore,
            session::session_attach,
            session::session_detach,
            session::session_write,
            session::session_resize,
            session::session_kill,
            session::session_forget,
            session::session_seen,
            session::lost_sessions,
            session::lost_dismiss,
            defaults::app_defaults,
            shell_commands::shell_found,
            shell_commands::git_bash_install,
            suggest::folder_suggestions,
            agents::agent_summary,
            agents::agent_stop,
            service::service_version,
            service::service_restart,
            update_commands::update_check,
            update_commands::update_installable,
            update_commands::update_identity,
            update_commands::update_opened,
            update_commands::update_download,
            update_commands::update_prepare,
            update_commands::update_install,
            preferences::preferences_load,
            preferences::preferences_save,
            worktree_memory_commands::worktree_memory_load,
            worktree_memory_commands::worktree_memory_save,
            quit::app_quit,
            review_commands::review_repos,
            review_commands::review_neighbours,
            review_commands::review_sol,
            review_commands::review_work,
            review_commands::review_changes,
            review_commands::review_in_main,
            review_commands::review_mark,
            review_commands::review_file,
            review_commands::review_docs,
            review_commands::review_doc,
            review_commands::review_image,
            review_commands::review_find_docs,
            review_commands::review_read_doc,
            review_commands::review_loose_image,
            review_commands::review_evidence,
            review_commands::review_evidence_image,
            review_commands::review_evidence_play,
            review_commands::open_url,
            review_commands::review_watch,
            review_commands::review_unwatch,
        ])
        .build(context)
        .expect("error while running tauri application")
        .run(|app, event| {
            if let (RunEvent::Exit, Some(state)) = (event, app.try_state::<AppState>()) {
                lifecycle::on_app_exit(&state.attachments);
            }
        });
}

/// Puts the version that waits for a restart in place, after "Later" and a Kyra that was closed. True when this
/// process must end, for that version to open.
fn open_ready_version(context: &tauri::Context) -> anyhow::Result<bool> {
    // Only a bundle is ever replaced: development and Linux have none.
    if !update::CAN_INSTALL || update::installed_app().is_err() {
        return Ok(false);
    }
    // The same folder as `app_config_dir`, which there is no app yet to ask for.
    let config = dirs::config_dir()
        .ok_or_else(|| anyhow::anyhow!("no config folder"))?
        .join(&context.config().identifier);
    let current = context.package_info().version.to_string();
    // An earlier update that nothing watches is settled first, or the install would be refused.
    update::recover(&config, &kyra_home()?, &current)?;
    Ok(update_commands::put_ready_in_place(
        &config, &current, true,
    )?)
}

/// See [`update::recover`].
fn recover_update(app: &tauri::AppHandle) -> anyhow::Result<()> {
    let config = app.path().app_config_dir()?;
    let current = app.package_info().version.to_string();
    Ok(update::recover(&config, &kyra_home()?, &current)?)
}
