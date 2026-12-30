//! Signing the new version as the installed app is signed, so that macOS keeps taking it for the same app.
//! Never ad hoc.

use super::own_identity::{command, succeed, CERTIFICATE_NAME};
use super::{own_identity, UpdateError};
use std::path::Path;
use std::process::Command;

const CODESIGN: &str = "/usr/bin/codesign";
/// The identifier the session service is signed with; the app's is its bundle's.
const SERVICE: &str = "kyra-sessiond";

/// What signed an app.
#[derive(Debug, PartialEq)]
pub enum Identity {
    AdHoc,
    /// The name of its certificate, of an identity of the person's keychain.
    Named(String),
    /// Kyra's own certificate, by its SHA-1. The one in the signing folder, or one that is gone.
    Own(String),
}

#[derive(Debug, PartialEq)]
enum Signature {
    AdHoc,
    Leaf(String),
}

/// What `codesign -dvv` says signed: the first authority is the certificate that did, the rest vouch for it.
fn parse_signature(said: &str) -> Option<Signature> {
    if said.lines().any(|line| line == "Signature=adhoc") {
        return Some(Signature::AdHoc);
    }
    let leaf = said
        .lines()
        .find_map(|line| line.strip_prefix("Authority="))?;
    (leaf != "(unavailable)").then(|| Signature::Leaf(leaf.to_owned()))
}

/// The certificate a designated requirement names by its hash, as `codesign` writes it for a self-signed one.
fn parse_leaf_hash(requirement: &str) -> Option<String> {
    let (_, rest) = requirement.split_once("certificate leaf = H\"")?;
    let (hash, _) = rest.split_once('"')?;
    Some(hash.to_ascii_uppercase())
}

/// The SHA-1 of the valid identity of the person's keychains whose name is exactly `name`, out of what
/// `security find-identity -v` lists: `  1) <SHA-1> "<name>"`.
fn parse_identity(listed: &str, name: &str) -> Option<String> {
    let quoted = format!("\"{name}\"");
    listed.lines().find_map(|line| {
        let (_, entry) = line.split_once(") ")?;
        let (sha1, rest) = entry.split_once(' ')?;
        (rest == quoted).then(|| sha1.to_owned())
    })
}

fn codesign(args: &[&str], path: &Path) -> Command {
    let mut run = command(CODESIGN);
    run.args(args).arg(path);
    run
}

/// What signed `app`. `own` is the signing folder.
pub fn installed_identity(app: &Path, own: &Path) -> Result<Identity, UpdateError> {
    let shown = succeed(codesign(&["-dvv"], app), "codesign -dvv")?;
    let name = match parse_signature(&String::from_utf8_lossy(&shown.stderr)) {
        Some(Signature::AdHoc) => return Ok(Identity::AdHoc),
        Some(Signature::Leaf(name)) => name,
        None => {
            return Err(UpdateError::Sign(
                "codesign does not say what signed the app".into(),
            ))
        }
    };
    let required = succeed(codesign(&["-d", "-r-"], app), "codesign -d -r-")?;
    match parse_leaf_hash(&String::from_utf8_lossy(&required.stdout)) {
        // By its name too: the folder of the certificate that signed may be gone.
        Some(sha1)
            if name == CERTIFICATE_NAME
                || own_identity::certificate_of(own).as_ref() == Some(&sha1) =>
        {
            Ok(Identity::Own(sha1))
        }
        _ => Ok(Identity::Named(name)),
    }
}

/// What signing the next version of `app` means to macOS: `named`, the identity of the person's that signed
/// it; `own`, Kyra's, which macOS already knows for it; `new`, one of Kyra's that it has not seen, so it asks
/// for the permissions once more. Changes nothing.
pub fn next_identity(app: &Path, own: &Path) -> Result<&'static str, UpdateError> {
    Ok(match installed_identity(app, own)? {
        Identity::Named(_) => "named",
        Identity::AdHoc => "new",
        Identity::Own(installed) => match own_identity::existing(own)? {
            Some(identity) if identity.sha1 == installed => "own",
            _ => "new",
        },
    })
}

/// Signs the bundle at `app`, the session service first, and verifies it. `with` is what signed the installed
/// app: an identity of the person's signs again or nothing does, and every other case is signed with Kyra's,
/// made in `own` if there is none.
pub fn sign(app: &Path, with: &Identity, own: &Path) -> Result<(), UpdateError> {
    let (identity, keychain) = match with {
        Identity::Named(name) => {
            let mut list = command("/usr/bin/security");
            list.args(["find-identity", "-v", "-p", "codesigning"]);
            let listed = succeed(list, "security find-identity")?;
            let sha1 = parse_identity(&String::from_utf8_lossy(&listed.stdout), name)
                .ok_or(UpdateError::NoIdentity)?;
            (sha1, None)
        }
        Identity::AdHoc | Identity::Own(_) => {
            let mine = own_identity(own)?;
            own_identity::unlock(own)?;
            (mine.sha1, Some(mine.keychain))
        }
    };
    let one = |path: &Path, identifier: Option<&str>| {
        let mut run = command(CODESIGN);
        run.args(["--force", "--options", "runtime"]);
        if let Some(identifier) = identifier {
            run.args(["-i", identifier]);
        }
        run.args(["--sign", &identity]);
        if let Some(keychain) = &keychain {
            run.arg("--keychain").arg(keychain);
        }
        run.arg(path);
        succeed(run, "codesign --sign")
    };
    let both = || {
        one(&app.join("Contents/MacOS").join(SERVICE), Some(SERVICE))?;
        one(app, None)
    };
    match &keychain {
        Some(keychain) => own_identity::while_listed(keychain, both)?,
        None => both()?,
    };
    verify(app)
}

/// Whether the signature of `app` holds for everything in it.
pub fn verify(app: &Path) -> Result<(), UpdateError> {
    succeed(
        codesign(&["--verify", "--strict", "--deep"], app),
        "codesign --verify",
    )?;
    Ok(())
}

/// What names this very signing of `app`: another build, or the same one signed again by another identity, has
/// another one.
pub fn seal(app: &Path) -> Result<String, UpdateError> {
    let shown = succeed(codesign(&["-dvvv"], app), "codesign -dvvv")?;
    String::from_utf8_lossy(&shown.stderr)
        .lines()
        .find_map(|line| line.strip_prefix("CDHash="))
        .map(str::to_owned)
        .ok_or_else(|| UpdateError::Sign("codesign does not name the signature of the app".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ad_hoc_signature_is_told_from_one_with_authorities() {
        let ad_hoc = "Executable=/A.app/Contents/MacOS/a\nIdentifier=a\nSignature=adhoc\n";
        assert_eq!(parse_signature(ad_hoc), Some(Signature::AdHoc));

        let chain = "Identifier=a\nSignature size=4790\n\
                     Authority=Apple Development: Some One (AB12CD34EF)\n\
                     Authority=Apple Worldwide Developer Relations Certification Authority\n\
                     Authority=Apple Root CA\n";
        assert_eq!(
            parse_signature(chain),
            Some(Signature::Leaf(
                "Apple Development: Some One (AB12CD34EF)".into()
            ))
        );

        assert_eq!(parse_signature("Authority=(unavailable)\n"), None);
        assert_eq!(parse_signature("Identifier=a\n"), None);
    }

    #[test]
    fn an_identity_is_found_by_its_whole_name() {
        let listed = "  1) 1111111111111111111111111111111111111111 \"Apple Development: Some One (A) 2\"\n  \
                      2) 2222222222222222222222222222222222222222 \"Apple Development: Some One (A)\"\n     \
                      2 valid identities found\n";
        assert_eq!(
            parse_identity(listed, "Apple Development: Some One (A)").as_deref(),
            Some("2222222222222222222222222222222222222222")
        );
        assert_eq!(parse_identity(listed, "Apple Development"), None);
        assert_eq!(
            parse_identity("     0 valid identities found\n", "Some One"),
            None
        );
    }
}
