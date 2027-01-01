//! Installs Git for Windows from its own project, only when the person asked: the order of the steps, where each thing
//! may come from, and what is run. Checking the signature and running the installer are `kyra_os::signed`.

use kyra_os::lock::Lock;
use kyra_os::{private, processes, signed};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use ureq::http::Uri;

/// Who signs Git for Windows: the whole subject of the certificate, as read from its installer.
pub const SIGNER: &str = "C=DE, L=Bruehl, O=Johannes Schindelin, CN=Johannes Schindelin";

/// What the installer is run with: no window, no restart of the computer, no question before it starts.
pub const ARGS: [&str; 3] = ["/VERYSILENT", "/NORESTART", "/SP-"];

const LATEST: &str = "https://api.github.com/repos/git-for-windows/git/releases/latest";
/// Where its installer is, as the answer names it.
const RELEASES: &str = "https://github.com/git-for-windows/git/releases/download/";
/// Where the release may be asked from, redirects included.
const API_HOSTS: [&str; 1] = ["api.github.com"];
/// Where its file may come from: GitHub, and where GitHub sends for the files of releases.
const FILE_HOSTS: [&str; 3] = [
    "github.com",
    "release-assets.githubusercontent.com",
    "objects.githubusercontent.com",
];
const REDIRECTS: usize = 5;
const MIB: u64 = 1024 * 1024;
const MAX_RELEASE: u64 = 4 * MIB;
/// The installer is 72 MiB today.
const MAX_INSTALLER: u64 = 300 * MIB;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const RELEASE_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// How long a download may say nothing: a network that changed under it would otherwise be waited for the whole of
/// [`DOWNLOAD_TIMEOUT`].
const STALL_TIMEOUT: Duration = Duration::from_secs(60);
/// In Kyra's folder: where the installer is while it is needed, and what keeps two from installing at once.
const FOLDER: &str = "git-installer";
const LOCK: &str = "git-installer.lock";
/// What the installer ends with when it was cancelled before it began: with no window, only the prompt of Windows for
/// an administrator can do that.
const CANCELLED_BEFORE_INSTALL: u32 = 2;
/// The system's own numbers for a prompt the person refused, and for a program that may not start without one.
const REFUSED_BY_THE_SYSTEM: [i32; 2] = [1223, 740];
/// Held while a look holds the install's lock, so that two looks of this Kyra do not take each other's for an install,
/// and an install waits for a look instead of finding the lock taken.
static LOOKING: Mutex<()> = Mutex::new(());

/// What the window is told while Git is installed.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum State {
    Looking,
    /// Bytes of the installer.
    Downloading {
        done: u64,
        total: u64,
    },
    Installing,
    Ready,
    Failed {
        reason: Reason,
    },
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Reason {
    /// What had to be downloaded could not be.
    Network,
    /// The prompt of Windows for an administrator was refused.
    Refused,
    /// What came is not what it should be. It was not run.
    File,
    Space,
    /// The installer ran, or was to, and Git Bash is not there.
    Installer,
    /// Another install is under way.
    Busy,
    /// GitHub answers that it will not answer now.
    Unanswered,
}

/// The answer to one request, without following anything.
pub enum Answer {
    Redirect(String),
    Body(Box<dyn Read>),
}

pub trait Web {
    /// One `GET` of `url`, given up after `limit`.
    fn get(&self, url: &str, limit: Duration) -> Result<Answer, Reason>;
}

pub trait System {
    /// Whether Git Bash is there now.
    fn found(&self) -> bool;
    /// See [`signed::run`].
    fn run(&self, installer: &Path, signer: &str, args: &[&str]) -> Result<u32, signed::Error>;
}

/// Installs Git, telling `on` each step; the last one is `Ready` or `Failed`. `home` is Kyra's folder.
pub fn install(web: &dyn Web, system: &dyn System, home: &Path, on: &mut dyn FnMut(State)) {
    let last = match steps(web, system, home, on) {
        Ok(()) => State::Ready,
        Err(reason) => State::Failed { reason },
    };
    on(last);
}

fn steps(
    web: &dyn Web,
    system: &dyn System,
    home: &Path,
    on: &mut dyn FnMut(State),
) -> Result<(), Reason> {
    // Held until the installer is gone. Another window, or another Kyra, finds it taken.
    let _alone = {
        let _one = LOOKING.lock().unwrap_or_else(PoisonError::into_inner);
        alone(home)
    }
    .map_err(unwritten)?
    .ok_or(Reason::Busy)?;
    on(State::Looking);
    // Before anything: the installer an earlier Kyra began may still run, with its Git half there.
    let folder = Folder::new(home.join(FOLDER))?;
    // Somebody may have installed it since the window asked.
    if system.found() {
        return Ok(());
    }
    let (url, size) = latest(web)?;
    let installer = folder
        .0
        .join(format!("Git-setup-{}.exe", uuid::Uuid::new_v4().simple()));
    download(web, &url, size, &installer, on)?;
    on(State::Installing);
    let ended = system.run(&installer, SIGNER, &ARGS).map_err(not_run)?;
    drop(folder);
    match ended {
        0 if system.found() => Ok(()),
        CANCELLED_BEFORE_INSTALL => Err(Reason::Refused),
        other => {
            eprintln!("kyra: the installer of Git ended with {other}");
            Err(Reason::Installer)
        }
    }
}

/// Deletes what an install that was cut short left in `home`, unless one is under way.
pub fn clean(home: &Path) {
    under_way(home);
}

/// Whether Git is being installed: somebody holds the lock, or the installer of a Kyra that was quit still runs from
/// its folder. What is only left over is deleted. A folder that cannot be deleted and runs nothing is no install: it
/// would leave Git Bash counted as missing for ever.
pub fn under_way(home: &Path) -> bool {
    under_way_with(home, &|folder| !processes::programs_in(folder).is_empty())
}

/// [`under_way`], with `runs` saying whether a program runs from a folder.
fn under_way_with(home: &Path, runs: &dyn Fn(&Path) -> bool) -> bool {
    let folder = home.join(FOLDER);
    let _one = LOOKING.lock().unwrap_or_else(PoisonError::into_inner);
    if !folder.is_dir() {
        return false;
    }
    match alone(home) {
        Ok(Some(_alone)) => {
            let running = runs(&folder);
            if !running {
                // Tried once, as somebody waits for the answer: what stays goes at the next look.
                let _ = remove(&folder);
            }
            running
        }
        Ok(None) => true,
        Err(_) => false,
    }
}

/// The one install there is at a time, however many ask for it; `None` while another has it.
fn alone(home: &Path) -> io::Result<Option<Lock>> {
    private::create_folder(home)?;
    Lock::acquire(&home.join(LOCK))
}

/// The folder of the installer, made anew and for this account alone, and deleted with whatever is in it when this is
/// dropped, however the install ends. One that cannot be deleted is never used with what it holds.
struct Folder(PathBuf);

impl Folder {
    fn new(path: PathBuf) -> Result<Folder, Reason> {
        if !delete(&path) {
            return Err(Reason::Busy);
        }
        private::create_folder(&path).map_err(unwritten)?;
        Ok(Folder(path))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        delete(&self.0);
    }
}

/// Whether `folder` is gone. What reads a file that was just written, such as an antivirus, may hold it for a moment.
fn delete(folder: &Path) -> bool {
    for _ in 0..50 {
        if remove(folder).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    eprintln!("kyra: {} could not be deleted yet", folder.display());
    false
}

fn remove(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Why the installer could not be written: there is no room for it, or something else of this computer's.
fn unwritten(error: io::Error) -> Reason {
    eprintln!("kyra: the installer of Git was not written: {error}");
    match error.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Reason::Space,
        _ => Reason::Installer,
    }
}

fn not_run(error: signed::Error) -> Reason {
    eprintln!("kyra: the installer of Git was not run: {error}");
    match error {
        signed::Error::Untrusted(_) => Reason::File,
        // Whether it was revoked could not be asked: that is the network's.
        signed::Error::Unchecked(_) => Reason::Network,
        signed::Error::System(cause)
            if cause
                .raw_os_error()
                .is_some_and(|number| REFUSED_BY_THE_SYSTEM.contains(&number)) =>
        {
            Reason::Refused
        }
        signed::Error::System(_) => Reason::Installer,
    }
}

/// Why `GET` had no answer. GitHub refuses with 403 or 429 who asks too much, which is not for want of internet.
fn unasked(error: &ureq::Error) -> Reason {
    match error {
        ureq::Error::StatusCode(403 | 429) => Reason::Unanswered,
        _ => Reason::Network,
    }
}

/// An address as a log holds it: its host and path. The query of a file's address is what lets it be read.
fn shown(url: &str) -> String {
    match url.parse::<Uri>() {
        Ok(uri) if uri.host().is_some() => {
            format!("{}{}", uri.host().unwrap_or_default(), uri.path())
        }
        _ => "an address that cannot be read".into(),
    }
}

/// Whether `url` is `https` on one of `hosts`, with no port and nobody's name in it.
fn allowed(url: &str, hosts: &[&str]) -> bool {
    url.parse::<Uri>().is_ok_and(|uri| {
        uri.scheme_str() == Some("https")
            && uri.authority().is_some_and(|authority| {
                hosts
                    .iter()
                    .any(|host| authority.as_str().eq_ignore_ascii_case(host))
            })
    })
}

/// The body of `url`, following redirects that stay on `hosts`.
fn follow(
    web: &dyn Web,
    url: &str,
    hosts: &[&str],
    limit: Duration,
) -> Result<Box<dyn Read>, Reason> {
    let mut url = url.to_string();
    for _ in 0..=REDIRECTS {
        if !allowed(&url, hosts) {
            eprintln!("kyra: Git is not asked of {}", shown(&url));
            return Err(Reason::File);
        }
        match web.get(&url, limit)? {
            Answer::Body(body) => return Ok(body),
            Answer::Redirect(to) => url = to,
        }
    }
    Err(Reason::Network)
}

#[derive(Deserialize)]
struct Release {
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    browser_download_url: String,
}

/// Where the installer of the latest release is, and its size.
fn latest(web: &dyn Web) -> Result<(String, u64), Reason> {
    // Each refusal is said, so that a log tells which: the person is told one thing for all of them.
    let refused = |why: &str| {
        eprintln!("kyra: the latest release of Git {why}");
        Reason::File
    };
    let mut body = Vec::new();
    follow(web, LATEST, &API_HOSTS, RELEASE_TIMEOUT)?
        .take(MAX_RELEASE + 1)
        .read_to_end(&mut body)
        .map_err(|error| {
            eprintln!("kyra: the latest release of Git was not read: {error}");
            Reason::Network
        })?;
    if body.len() as u64 > MAX_RELEASE {
        return Err(refused("is said in too many bytes"));
    }
    let release: Release = serde_json::from_slice(&body)
        .map_err(|error| refused(&format!("cannot be understood: {error}")))?;
    let asset = release
        .assets
        .into_iter()
        .find(|asset| is_installer(&asset.name))
        .ok_or_else(|| refused("has no installer of the usual name"))?;
    if !(1..=MAX_INSTALLER).contains(&asset.size) {
        return Err(refused(&format!(
            "has an installer of {} bytes",
            asset.size
        )));
    }
    if !asset.browser_download_url.starts_with(RELEASES) {
        let at = shown(&asset.browser_download_url);
        return Err(refused(&format!("has its installer elsewhere: {at}")));
    }
    Ok((asset.browser_download_url, asset.size))
}

/// `Git-<version>-64-bit.exe`, the version being numbers with points between them.
fn is_installer(name: &str) -> bool {
    let version = name
        .strip_prefix("Git-")
        .and_then(|rest| rest.strip_suffix("-64-bit.exe"));
    version.is_some_and(|version| {
        version.contains('.')
            && version
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    })
}

/// Writes the `size` bytes of `url` to the new file `path`.
fn download(
    web: &dyn Web,
    url: &str,
    size: u64,
    path: &Path,
    on: &mut dyn FnMut(State),
) -> Result<(), Reason> {
    let mut body = follow(web, url, &FILE_HOSTS, DOWNLOAD_TIMEOUT)?;
    let mut file = private::create_new(path).map_err(unwritten)?;
    on(State::Downloading {
        done: 0,
        total: size,
    });
    let mut piece = vec![0; 64 * 1024];
    let (mut done, mut percent) = (0_u64, 0);
    loop {
        let read = match body.read(&mut piece) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                eprintln!("kyra: the installer of Git was cut short: {error}");
                return Err(Reason::Network);
            }
        };
        done += read as u64;
        if done > size {
            return Err(Reason::File);
        }
        file.write_all(&piece[..read]).map_err(unwritten)?;
        if done * 100 / size > percent {
            percent = done * 100 / size;
            on(State::Downloading { done, total: size });
        }
    }
    if done < size {
        return Err(Reason::Network);
    }
    file.sync_all().map_err(unwritten)
}

/// The web itself. Certificates are checked, the proxy of the environment is used, and nothing is followed. It says it
/// is Kyra and nothing of the person.
struct Internet;

impl Web for Internet {
    fn get(&self, url: &str, limit: Duration) -> Result<Answer, Reason> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_global(Some(limit))
            .timeout_per_read(Some(STALL_TIMEOUT))
            .user_agent("Kyra")
            .build()
            .into();
        let response = agent.get(url).call().map_err(|error| {
            eprintln!("kyra: {} could not be asked: {error}", shown(url));
            unasked(&error)
        })?;
        if response.status().is_redirection() {
            let to = response.headers().get("location");
            let to = to.and_then(|to| to.to_str().ok()).ok_or(Reason::Network)?;
            return Ok(Answer::Redirect(to.into()));
        }
        if response.status() != 200 {
            return Err(Reason::Network);
        }
        Ok(Answer::Body(Box::new(response.into_body().into_reader())))
    }
}

/// This computer.
pub struct Computer;

impl System for Computer {
    fn found(&self) -> bool {
        super::git_bash().is_some()
    }

    fn run(&self, installer: &Path, signer: &str, args: &[&str]) -> Result<u32, signed::Error> {
        signed::run(installer, signer, args)
    }
}

/// [`install`] from the internet, on this computer or on `system`, which the tests of CI give.
pub fn install_from_internet(system: &dyn System, home: &Path, on: &mut dyn FnMut(State)) {
    // Nothing is asked for where nothing could be run.
    if !signed::SUPPORTED {
        return on(State::Failed {
            reason: Reason::Installer,
        });
    }
    install(&Internet, system, home, on);
}

#[cfg(test)]
mod tests;
