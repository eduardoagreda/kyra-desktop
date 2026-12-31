//! Asking for Kyra's latest release, and installing it.

use super::preferences;
use super::session::{AppState, CommandError};
use crate::daemon::kyra_home;
use crate::lifecycle::{self, Reopened};
use crate::lost;
use crate::update::{
    self, InstallReady, MakeReady, Offer, Opened, Package, Progress, Source, Undone, UpdateError,
    Watcher, CAN_INSTALL, MANIFEST_URL, MAX_PACKAGE_BYTES, PRERELEASES_URL, PROJECT_KEY, RELEASES,
};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

/// What tells the interface how far an update is.
const UPDATE_PROGRESS_EVENT: &str = "update-progress";

/// The newer version there is, if any. `force` is the person asking: it asks with the check off too. A
/// failure says why; the interface keeps one of its own checks from the person and tries again.
#[tauri::command]
pub async fn update_check<R: Runtime>(
    app: AppHandle<R>,
    force: bool,
) -> Result<Option<Offer>, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|error| format!("no app config folder: {error}"))?;
    let current = app.package_info().version.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let chosen = preferences::load(&dir);
        let offer = update::check(MANIFEST_URL, chosen.check_updates, force, &current)?;
        if chosen.prereleases && (chosen.check_updates || force) {
            return update::or_prerelease(PRERELEASES_URL, offer, &current);
        }
        Ok(offer)
    })
    .await
    .map_err(|error| format!("a background task panicked: {error}"))?
}

/// Whether this build can install an update, known with none offered. Apart from anything that can fail.
#[tauri::command]
pub fn update_installable() -> bool {
    CAN_INSTALL
}

/// The interface drew its window and listed the lanes: a new version has opened well. Answers the update
/// that was undone, once, for the version put back, and the lanes that were opened again.
#[tauri::command]
pub async fn update_opened<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
) -> Result<Opening, String> {
    let current = app.package_info().version.to_string();
    let client = Arc::clone(&state.client);
    let config = app
        .path()
        .app_config_dir()
        .map_err(|error| format!("no app config folder: {error}"))?;
    tauri::async_runtime::spawn_blocking(move || {
        let home = kyra_home().map_err(|error| format!("{error:#}"))?;
        let found = update::opened(&config, &home, &current, &Watcher::default())
            .map_err(|error| error.to_string())?;
        let opening = settle_opening(found, || lifecycle::restart_and_reopen(&client))?;
        for lane in &opening.reopened {
            // Its place is taken: it is not a lost one.
            if let Err(error) = lost::dismiss(&config, &lane.was) {
                eprintln!("kyra: a lane opened again stays among the lost ones: {error:#}");
            }
        }
        Ok(opening)
    })
    .await
    .map_err(|error| format!("a background task panicked: {error}"))?
}

/// What signing the next version means to macOS: `named`, `own` or `new`. See [`update::next_identity`].
#[tauri::command]
pub async fn update_identity() -> Result<&'static str, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let program = std::env::current_exe()
            .map_err(|error| format!("cannot locate the app executable: {error}"))?;
        let own = update::signing_dir().map_err(|error| error.to_string())?;
        update::next_identity(&app_bundle(&program), &own).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("a background task panicked: {error}"))?
}

/// Downloads the package of `version` and checks it, telling how far it is with `update-progress` events. A
/// refusal carries the code of its [`UpdateError`].
#[tauri::command]
pub async fn update_download<R: Runtime>(
    app: AppHandle<R>,
    updating: State<'_, Updating>,
    version: String,
) -> Result<(), CommandError> {
    let current = app.package_info().version.to_string();
    let held = Arc::clone(&updating.0);
    tauri::async_runtime::spawn_blocking(move || {
        let mut held = alone(&held)?;
        hold(&mut held, || downloaded(&app, &version, &current))
    })
    .await
    .map_err(|error| CommandError::Failed(format!("a background task panicked: {error}")))?
    .map_err(refusal)
}

/// Unpacks and signs `version`, downloading it first when it is not here, and leaves it ready for
/// [`update_install`] or the next opening. The installed app is not touched.
#[tauri::command]
pub async fn update_prepare<R: Runtime>(
    app: AppHandle<R>,
    updating: State<'_, Updating>,
    version: String,
) -> Result<(), CommandError> {
    let current = app.package_info().version.to_string();
    let held = Arc::clone(&updating.0);
    tauri::async_runtime::spawn_blocking(move || {
        let mut held = alone(&held)?;
        let package = package_of(&mut held, &version, PROJECT_KEY, || {
            downloaded(&app, &version, &current)
        })?;
        let home = kyra_home().map_err(|error| UpdateError::Swap(format!("{error:#}")))?;
        update::make_ready(
            &MakeReady {
                package: &package.path,
                installed: &update::installed_app()?,
                home: &home,
                signing: &update::signing_dir()?,
                from: &current,
                to: &package.version,
            },
            |progress| tell(&app, progress),
        )
    })
    .await
    .map_err(|error| CommandError::Failed(format!("a background task panicked: {error}")))?
    .map_err(refusal)
}

/// Puts the version that is ready in place; Kyra ends and opens again. Any failure leaves Kyra running and as
/// it was, with nothing ready.
#[tauri::command]
pub async fn update_install<R: Runtime>(
    app: AppHandle<R>,
    updating: State<'_, Updating>,
) -> Result<(), CommandError> {
    let current = app.package_info().version.to_string();
    let config = app
        .path()
        .app_config_dir()
        .map_err(|error| CommandError::Failed(format!("no app config folder: {error}")))?;
    let held = Arc::clone(&updating.0);
    tauri::async_runtime::spawn_blocking(move || {
        let _held = alone(&held)?;
        if put_ready_in_place(&config, &current, false)? {
            return Ok(());
        }
        Err(UpdateError::Swap("no version is ready".into()))
    })
    .await
    .map_err(|error| CommandError::Failed(format!("a background task panicked: {error}")))?
    .map_err(refusal)?;
    // The watcher waits for this Kyra to end.
    app.exit(0);
    Ok(())
}

/// Puts the version that is ready, if any, where the app this program runs from is. After `true` this process
/// must end: the watcher opens the new version then.
pub fn put_ready_in_place(
    config: &Path,
    current: &str,
    at_opening: bool,
) -> Result<bool, UpdateError> {
    let home = kyra_home().map_err(|error| UpdateError::Swap(format!("{error:#}")))?;
    update::install_ready(&InstallReady {
        installed: &update::installed_app()?,
        config,
        home: &home,
        current,
        old_pid: std::process::id(),
        watcher: &Watcher::default(),
        at_opening,
    })
}

/// The package that was downloaded and is waiting to be installed. Whoever holds it is updating.
#[derive(Default)]
pub struct Updating(Arc<Mutex<Option<Package>>>);

/// The one download or install at a time.
fn alone(held: &Mutex<Option<Package>>) -> Result<MutexGuard<'_, Option<Package>>, UpdateError> {
    match held.try_lock() {
        Ok(held) => Ok(held),
        Err(TryLockError::WouldBlock) => Err(UpdateError::Busy),
        Err(TryLockError::Poisoned(poisoned)) => Ok(poisoned.into_inner()),
    }
}

/// Holds what `download` brings. One that fails leaves what was held, and its file.
fn hold(
    held: &mut Option<Package>,
    download: impl FnOnce() -> Result<Package, UpdateError>,
) -> Result<(), UpdateError> {
    *held = Some(download()?);
    Ok(())
}

/// The package of `version`: the one held, while its file still verifies against `key`, else what `download`
/// brings, which was verified as it arrived.
fn package_of(
    held: &mut Option<Package>,
    version: &str,
    key: Option<&str>,
    download: impl FnOnce() -> Result<Package, UpdateError>,
) -> Result<Package, UpdateError> {
    if let Some(package) = held
        .as_ref()
        .filter(|package| package.version == version && package.verify(key).is_ok())
    {
        return Ok(package.clone());
    }
    *held = None;
    let package = download()?;
    *held = Some(package.clone());
    Ok(package)
}

fn downloaded<R: Runtime>(
    app: &AppHandle<R>,
    version: &str,
    current: &str,
) -> Result<Package, UpdateError> {
    installable(CAN_INSTALL, || {
        let folder = update::update_dir()?;
        let source = Source {
            releases: RELEASES,
            key: PROJECT_KEY,
            current,
            folder: &folder,
            max_bytes: MAX_PACKAGE_BYTES,
        };
        update::download_version(version, &source, |progress| tell(app, progress))
    })
}

/// What `ask` answers, on a computer that `can` install; on another nothing is asked.
fn installable<T>(
    can: bool,
    ask: impl FnOnce() -> Result<T, UpdateError>,
) -> Result<T, UpdateError> {
    if can {
        return ask();
    }
    Err(UpdateError::Swap(
        "this computer cannot install an update".into(),
    ))
}

/// An event that is not heard changes nothing of the update.
fn tell<R: Runtime>(app: &AppHandle<R>, progress: Progress) {
    let _ = app.emit(UPDATE_PROGRESS_EVENT, progress);
}

/// The refusal the interface words: by the code of the error.
fn refusal(error: UpdateError) -> CommandError {
    let code = match error {
        UpdateError::Network(_) => "network",
        UpdateError::NotVerified => "not_verified",
        UpdateError::NoIdentity => "no_identity",
        UpdateError::NoPermission(_) => "no_permission",
        UpdateError::Unpack(_) => "unpack",
        UpdateError::Sign(_) => "sign",
        UpdateError::Swap(_) => "swap",
        UpdateError::State(_) => "state",
        UpdateError::Busy => "busy",
        UpdateError::NoKey => "no_key",
    };
    CommandError::Refused {
        code: code.into(),
        message: error.to_string(),
    }
}

/// Restarts the session service when this opening asks for it, and answers what there is to say of an update
/// that was put back. A restart that fails is the answer's error, except beside such a report: the report is
/// told once, so it is answered and the failure is only printed. [`update::opened`] never answers both: an
/// opening that tells a report asks for no restart, and leaves it to the next one.
fn settle_opening(
    opened: Opened,
    restart: impl FnOnce() -> anyhow::Result<Vec<Reopened>>,
) -> Result<Opening, String> {
    let mut opening = Opening {
        undone: opened.undone,
        reopened: vec![],
    };
    if opened.restart_service {
        match restart() {
            Ok(reopened) => opening.reopened = reopened,
            Err(error) if opening.undone.is_none() => return Err(format!("{error:#}")),
            Err(error) => eprintln!("kyra: the session service was not restarted: {error:#}"),
        }
    }
    Ok(opening)
}

/// What the window is told once it opened.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Opening {
    pub undone: Option<Undone>,
    pub reopened: Vec<Reopened>,
}

/// The `.app` that `program` runs from; a program in none, as in development, stands for itself.
fn app_bundle(program: &Path) -> PathBuf {
    program
        .ancestors()
        .find(|path| path.extension().is_some_and(|extension| extension == "app"))
        .unwrap_or(program)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};

    #[test]
    fn the_service_is_restarted_only_at_the_opening_that_asks_for_it() {
        let mut restarts = 0;
        let asked = Opened {
            undone: None,
            restart_service: true,
        };
        assert_eq!(
            settle_opening(asked, || {
                restarts += 1;
                Ok(vec![])
            }),
            Ok(Opening::default())
        );
        assert_eq!(restarts, 1);

        let report = Undone {
            version: "1.1.0".into(),
            reason: "did-not-open".into(),
        };
        let put_back = Opened {
            undone: Some(report.clone()),
            restart_service: false,
        };
        assert_eq!(
            settle_opening(put_back, || panic!("nothing to restart")),
            Ok(Opening {
                undone: Some(report),
                reopened: vec![],
            })
        );

        let asked = Opened {
            undone: None,
            restart_service: true,
        };
        let why = settle_opening(asked, || Err(anyhow::anyhow!("it will not stop")));
        assert!(why.is_err_and(|why| why.contains("it will not stop")));
    }

    #[test]
    fn a_restart_that_fails_does_not_take_the_report_of_an_undone_update() {
        let report = Undone {
            version: "1.1.0".into(),
            reason: "did-not-open".into(),
        };
        let both = Opened {
            undone: Some(report.clone()),
            restart_service: true,
        };
        assert_eq!(
            settle_opening(both, || Err(anyhow::anyhow!("it will not stop"))),
            Ok(Opening {
                undone: Some(report),
                reopened: vec![],
            })
        );
    }

    #[test]
    fn a_computer_that_cannot_install_is_refused_before_anything_is_asked() {
        assert!(matches!(installable(true, || Ok(7)), Ok(7)));
        let refused: Result<(), _> = installable(false, || panic!("asked"));
        assert!(matches!(refused, Err(UpdateError::Swap(_))));
    }

    #[test]
    fn whether_this_build_can_install_an_update_is_said_with_no_offer() {
        assert_eq!(
            update_installable(),
            cfg!(all(target_os = "macos", target_arch = "aarch64"))
        );
    }

    #[test]
    fn a_download_that_fails_leaves_the_package_that_was_held() {
        let folder = tempfile::tempdir().expect("folder");
        let (earlier, _) = signed(folder.path(), "1.1.0");
        let mut held = Some(earlier.clone());

        let failed = hold(&mut held, || Err(UpdateError::NotVerified));

        assert!(matches!(failed, Err(UpdateError::NotVerified)));
        assert_eq!(held, Some(earlier.clone()));
        let newer = Package {
            version: "1.2.0".into(),
            ..earlier
        };
        hold(&mut held, || Ok(newer.clone())).expect("downloaded");
        assert_eq!(held, Some(newer));
    }

    #[test]
    fn the_installed_app_is_the_bundle_the_program_runs_from() {
        let program = Path::new("/Apps/Kyra.app/Contents/MacOS/kyra-desktop");
        assert_eq!(app_bundle(program), Path::new("/Apps/Kyra.app"));
        // A development build is in no bundle.
        let loose = Path::new("/work/target/debug/kyra-desktop");
        assert_eq!(app_bundle(loose), loose);
    }

    #[test]
    fn every_way_an_update_ends_reaches_the_interface_with_its_code() {
        let why = || "why".to_string();
        for (error, code) in [
            (UpdateError::Network(why()), "network"),
            (UpdateError::NotVerified, "not_verified"),
            (UpdateError::NoIdentity, "no_identity"),
            (UpdateError::NoPermission("/Apps".into()), "no_permission"),
            (UpdateError::Unpack(why()), "unpack"),
            (UpdateError::Sign(why()), "sign"),
            (UpdateError::Swap(why()), "swap"),
            (UpdateError::State(why()), "state"),
            (UpdateError::Busy, "busy"),
            (UpdateError::NoKey, "no_key"),
        ] {
            let message = error.to_string();
            assert_eq!(
                serde_json::to_value(refusal(error)).expect("json"),
                serde_json::json!({ "code": code, "message": message })
            );
        }
    }

    #[test]
    fn only_one_download_or_install_runs_at_a_time() {
        let held = Mutex::new(None);
        let first = alone(&held).expect("free");
        assert!(matches!(alone(&held), Err(UpdateError::Busy)));
        drop(first);
        drop(alone(&held).expect("free again"));
    }

    /// A package on disk in `folder`, with the public key it verifies against.
    fn signed(folder: &Path, version: &str) -> (Package, String) {
        let path = folder.join("package");
        std::fs::write(&path, "the package").expect("written");
        let keys = minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519)
            .expect("a key pair");
        let comment = format!("timestamp:1\tfile:package\tversion:{version}");
        let signature = minisign::sign(
            Some(&keys.pk),
            &keys.sk,
            std::io::Cursor::new(b"the package"),
            Some(&comment),
            None,
        )
        .expect("signed");
        let package = Package {
            version: version.into(),
            path,
            service: 3,
            signature: STANDARD.encode(signature.into_string()),
        };
        let key = STANDARD.encode(keys.pk.to_box().expect("a box").into_string());
        (package, key)
    }

    #[cfg(unix)]
    #[test]
    fn the_downloaded_package_is_installed_without_downloading_it_again() {
        let folder = tempfile::tempdir().expect("folder");
        let (package, key) = signed(folder.path(), "1.1.0");
        let mut held = Some(package.clone());
        assert_eq!(
            package_of(&mut held, "1.1.0", Some(&key), || panic!(
                "downloaded again"
            ))
            .expect("held"),
            package
        );

        // Another version, a file that changed and one that is gone are downloaded.
        for (version, on_disk) in [
            ("1.2.0", Some("the package")),
            ("1.1.0", Some("another one")),
            ("1.1.0", None),
        ] {
            match on_disk {
                Some(bytes) => std::fs::write(&package.path, bytes).expect("written"),
                None => std::fs::remove_file(&package.path).expect("removed"),
            }
            let mut held = Some(package.clone());
            let fresh = Package {
                service: 4,
                version: version.into(),
                ..package.clone()
            };
            let got = package_of(&mut held, version, Some(&key), || Ok(fresh.clone()))
                .expect("downloaded");
            assert_eq!(got, fresh, "{version} {on_disk:?}");
            assert_eq!(held, Some(fresh));
        }

        let mut held = None;
        let failed = package_of(&mut held, "1.1.0", Some(&key), || {
            Err(UpdateError::NotVerified)
        });
        assert!(matches!(failed, Err(UpdateError::NotVerified)));
        assert_eq!(held, None);
    }
}
