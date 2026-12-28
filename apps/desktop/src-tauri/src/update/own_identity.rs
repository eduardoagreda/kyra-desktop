//! The signing identity Kyra makes on a Mac whose Kyra has none of an Apple account: a self-signed certificate
//! in a keychain of Kyra's own, which is never added to the keychains macOS searches.
//!
//! The keychain's password is kept beside it, readable by the person's user alone. It is given to `security`
//! as an argument, so while one of its commands runs it can be seen in the list of processes; alone it opens
//! nothing, since the keychain is in a folder of the person's user only. It is never put in an error or a log.

use super::UpdateError;
use crate::daemon::kyra_home;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The name of the certificate: an app signed by it was signed by a Kyra, on this Mac or another.
pub(super) const CERTIFICATE_NAME: &str = "Kyra Local Signing";

const KEYCHAIN: &str = "signing.keychain-db";
const PASSWORD: &str = "password";
/// Written last: a folder without it is half made.
const CERTIFICATE: &str = "certificate.pem";
/// Where the key and the PKCS12 are, only while the identity is made.
const MAKING: &str = "making";

/// The system's LibreSSL: another openssl writes a PKCS12 that `security import` refuses.
const OPENSSL: &str = "/usr/bin/openssl";
const SECURITY: &str = "/usr/bin/security";

#[derive(Debug)]
pub struct OwnIdentity {
    pub keychain: PathBuf,
    /// The SHA-1 of the certificate, in uppercase hex.
    pub sha1: String,
    pub made_now: bool,
}

/// Where the identity lives. Apart from the folder of an update, which is deleted when the update ends.
pub fn signing_dir() -> Result<PathBuf, UpdateError> {
    let home = kyra_home().map_err(|error| UpdateError::Sign(format!("{error:#}")))?;
    Ok(home.join("signing"))
}

/// Kyra's identity in `dir`: the one that is there, or a new one when the keychain, its password or its
/// certificate is missing, the certificate has expired, or what is there cannot sign. A check that could not
/// be run is an error, and what is there is left as it is.
pub fn own_identity(dir: &Path) -> Result<OwnIdentity, UpdateError> {
    match existing(dir)? {
        Some(identity) => {
            // A make that was ended after the certificate was in place left the key behind.
            let _ = fs::remove_dir_all(dir.join(MAKING));
            Ok(identity)
        }
        None => make(dir),
    }
}

/// The identity that is in `dir`, if it can sign: its pieces are there, the certificate has not expired, the
/// password opens the keychain, and the keychain holds the certificate with its key. Writes nothing; the
/// keychain is left open. `Err` when a check could not be run, which says nothing about the identity.
pub(super) fn existing(dir: &Path) -> Result<Option<OwnIdentity>, UpdateError> {
    let keychain = dir.join(KEYCHAIN);
    let certificate = dir.join(CERTIFICATE);
    if !keychain.is_file() || !dir.join(PASSWORD).is_file() || !certificate.is_file() {
        return Ok(None);
    }
    let mut unexpired = command(OPENSSL);
    unexpired
        .args(["x509", "-noout", "-checkend", "0", "-in"])
        .arg(&certificate);
    if answer(unexpired, "openssl x509")?.is_none() {
        return Ok(None);
    }
    let Some(sha1) = answer(fingerprint(&certificate), "openssl x509")?
        .as_ref()
        .and_then(parse_fingerprint)
    else {
        return Ok(None);
    };
    let password =
        fs::read_to_string(dir.join(PASSWORD)).map_err(failed("reading the password"))?;
    let mut open = command(SECURITY);
    open.args(["unlock-keychain", "-p", &password])
        .arg(&keychain);
    if answer(open, "security unlock-keychain")?.is_none() {
        return Ok(None);
    }
    // Without `-v`: a certificate nobody was asked to trust is not among the valid ones, and signs all the same.
    let mut held = command(SECURITY);
    held.args(["find-identity", "-p", "codesigning"])
        .arg(&keychain);
    let holds = answer(held, "security find-identity")?
        .is_some_and(|listed| String::from_utf8_lossy(&listed.stdout).contains(&sha1));
    Ok(holds.then_some(OwnIdentity {
        keychain,
        sha1,
        made_now: false,
    }))
}

/// What `command` answered: `None` when it ran and said no. `Err` when it could not be run or was ended,
/// which is no answer.
fn answer(mut command: Command, what: &str) -> Result<Option<Output>, UpdateError> {
    let output = command.output().map_err(failed(what))?;
    match output.status.code() {
        Some(0) => Ok(Some(output)),
        Some(_) => Ok(None),
        None => Err(UpdateError::Sign(format!(
            "{what} was ended ({})",
            output.status
        ))),
    }
}

/// The SHA-1 of the certificate in `dir`, whatever else is there.
pub(super) fn certificate_of(dir: &Path) -> Option<String> {
    certificate_sha1(&dir.join(CERTIFICATE)).ok()
}

/// Opens the keychain of `dir`, which is locked again after the Mac restarts.
pub(super) fn unlock(dir: &Path) -> Result<(), UpdateError> {
    let password =
        fs::read_to_string(dir.join(PASSWORD)).map_err(failed("reading the password"))?;
    security("unlock-keychain", &["-p", &password], dir.join(KEYCHAIN))
}

/// A program of the system, by its absolute path, with nothing of the environment that could change what it
/// does.
pub(super) fn command(program: &str) -> Command {
    let mut command = Command::new(program);
    command.env_clear().env("PATH", "/usr/bin:/bin");
    if let Some(home) = std::env::var_os("HOME") {
        command.env("HOME", home);
    }
    command
}

/// Runs `command`; a failure says `what` and what the program said, never its arguments.
pub(super) fn succeed(mut command: Command, what: &str) -> Result<Output, UpdateError> {
    let output = command.output().map_err(failed(what))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        return Err(UpdateError::Sign(format!(
            "{what} failed ({}): {}",
            output.status,
            said.trim()
        )));
    }
    Ok(output)
}

fn failed<'a>(what: &'a str) -> impl Fn(std::io::Error) -> UpdateError + 'a {
    move |error| UpdateError::Sign(format!("{what}: {error}"))
}

fn security(subcommand: &str, args: &[&str], last: impl AsRef<OsStr>) -> Result<(), UpdateError> {
    let mut run = command(SECURITY);
    run.arg(subcommand).args(args).arg(last);
    succeed(run, &format!("security {subcommand}")).map(drop)
}

fn fingerprint(certificate: &Path) -> Command {
    let mut run = command(OPENSSL);
    run.args(["x509", "-noout", "-fingerprint", "-sha1", "-in"])
        .arg(certificate);
    run
}

/// The SHA-1 in `SHA1 Fingerprint=AB:CD:…`, in uppercase hex.
fn parse_fingerprint(output: &Output) -> Option<String> {
    let text = String::from_utf8_lossy(&output.stdout);
    let sha1: String = text
        .split_once('=')
        .map_or("", |(_, hex)| hex)
        .chars()
        .filter(char::is_ascii_hexdigit)
        .collect();
    (sha1.len() == 40).then(|| sha1.to_ascii_uppercase())
}

fn certificate_sha1(certificate: &Path) -> Result<String, UpdateError> {
    let output = succeed(fingerprint(certificate), "openssl x509")?;
    parse_fingerprint(&output)
        .ok_or_else(|| UpdateError::Sign("openssl gave no fingerprint".into()))
}

/// The folder of the key while it is made, removed however that ends.
struct Making(PathBuf);

impl Drop for Making {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn folder(path: &Path) -> Result<(), UpdateError> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .and_then(|()| fs::set_permissions(path, fs::Permissions::from_mode(0o700)))
        .map_err(failed("making the signing folder"))
}

/// A file only the person's user can read, from its first byte.
fn private_file(path: &Path, content: &str) -> Result<(), UpdateError> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| file.write_all(content.as_bytes()))
        .map_err(failed("writing a file of the signing folder"))
}

fn random_password() -> Result<String, UpdateError> {
    let mut bytes = [0; 32];
    File::open("/dev/urandom")
        .and_then(|mut random| random.read_exact(&mut bytes))
        .map_err(failed("reading random bytes"))?;
    Ok(bytes.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    }))
}

fn make(dir: &Path) -> Result<OwnIdentity, UpdateError> {
    folder(dir)?;
    // What a half-made or outlived identity left. A piece that cannot be removed fails what writes it next.
    for piece in [KEYCHAIN, PASSWORD, CERTIFICATE] {
        let _ = fs::remove_file(dir.join(piece));
    }
    let making = Making(dir.join(MAKING));
    let _ = fs::remove_dir_all(&making.0);
    folder(&making.0)?;

    let password = random_password()?;
    private_file(&dir.join(PASSWORD), &password)?;

    let request = making.0.join("request.cnf");
    let key = making.0.join("key.pem");
    let certificate = making.0.join("certificate.pem");
    let package = making.0.join("identity.p12");
    private_file(
        &request,
        &format!(
            "[req]\ndistinguished_name = dn\nx509_extensions = ext\nprompt = no\n\
             [dn]\nCN = {CERTIFICATE_NAME}\n\
             [ext]\nkeyUsage = critical,digitalSignature\nextendedKeyUsage = critical,codeSigning\n"
        ),
    )?;
    let mut request_certificate = command(OPENSSL);
    request_certificate
        .args(["req", "-x509", "-newkey", "rsa:2048", "-nodes"])
        // Twenty years.
        .args(["-days", "7305", "-config"])
        .arg(&request)
        .arg("-keyout")
        .arg(&key)
        .arg("-out")
        .arg(&certificate);
    succeed(request_certificate, "openssl req")?;
    let mut pack = command(OPENSSL);
    pack.args(["pkcs12", "-export", "-inkey"])
        .arg(&key)
        .arg("-in")
        .arg(&certificate)
        .arg("-out")
        .arg(&package)
        // Read from the file, so that openssl is not given it as an argument.
        .arg("-passout")
        .arg(format!("file:{}", dir.join(PASSWORD).display()));
    succeed(pack, "openssl pkcs12")?;

    let keychain = dir.join(KEYCHAIN);
    security("create-keychain", &["-p", &password], &keychain)?;
    // With no options: it does not lock by itself after a time or when the Mac sleeps.
    security("set-keychain-settings", &[], &keychain)?;
    let mut import = command(SECURITY);
    import
        .arg("import")
        .arg(&package)
        .arg("-k")
        .arg(&keychain)
        .args(["-P", &password, "-T", "/usr/bin/codesign"]);
    succeed(import, "security import")?;
    security(
        "set-key-partition-list",
        &["-S", "apple-tool:,apple:", "-s", "-k", &password],
        &keychain,
    )?;

    let sha1 = certificate_sha1(&certificate)?;
    fs::rename(&certificate, dir.join(CERTIFICATE))
        .map_err(failed("putting the certificate in place"))?;
    Ok(OwnIdentity {
        keychain,
        sha1,
        made_now: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_that_could_not_be_run_is_no_answer() {
        assert!(matches!(
            answer(command("/usr/bin/true"), "true"),
            Ok(Some(_))
        ));
        assert!(matches!(
            answer(command("/usr/bin/false"), "false"),
            Ok(None)
        ));
        assert!(matches!(
            answer(
                command("/nonexistent/program"),
                "a program that is not there"
            ),
            Err(UpdateError::Sign(_))
        ));
    }
}
