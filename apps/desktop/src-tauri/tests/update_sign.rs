//! Signing as the installed app is signed, on tiny bundles that are never opened.
#![cfg(unix)]
#![cfg(target_os = "macos")]

use kyra_desktop_lib::update::{
    installed_identity, next_identity, own_identity, sign, Identity, UpdateError,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// The tests that sign, one at a time: each changes the keychains macOS searches while it does.
static ONE_TEST: Mutex<()> = Mutex::new(());

fn one_test() -> MutexGuard<'static, ()> {
    ONE_TEST.lock().unwrap_or_else(PoisonError::into_inner)
}

fn unique() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("time")
        .as_nanos();
    format!("{}x{nanos}", std::process::id())
}

fn run(program: &str, args: &[&str]) -> Output {
    let output = Command::new(program).args(args).output().expect(program);
    assert!(
        output.status.success(),
        "{program} {}: {}",
        args[0],
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn text(path: &Path) -> &str {
    path.to_str().expect("a path in UTF-8")
}

fn keychains() -> Vec<u8> {
    let mut all = run("/usr/bin/security", &["list-keychains"]).stdout;
    all.extend(run("/usr/bin/security", &["default-keychain"]).stdout);
    all
}

/// A bundle of two programs, copies of `content`, signed ad hoc.
fn bundle(folder: &Path, name: &str, identifier: &str, content: &str) -> PathBuf {
    let app = folder.join(format!("{name}.app"));
    let programs = app.join("Contents/MacOS");
    fs::create_dir_all(&programs).expect("folders");
    fs::copy(content, programs.join("tiny")).expect("the program");
    fs::copy(content, programs.join("kyra-sessiond")).expect("the service");
    fs::write(
        app.join("Contents/Info.plist"),
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>tiny</string>
<key>CFBundleIdentifier</key><string>{identifier}</string>
<key>CFBundlePackageType</key><string>APPL</string>
</dict></plist>"#
        ),
    )
    .expect("Info.plist");
    run("/usr/bin/codesign", &["--force", "--sign", "-", text(&app)]);
    app
}

fn requirement(path: &Path) -> String {
    let output = run("/usr/bin/codesign", &["-d", "-r-", text(path)]);
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn signature(path: &Path) -> String {
    let output = run("/usr/bin/codesign", &["-dvvv", text(path)]);
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn an_app_signed_ad_hoc_gets_kyras_identity_and_keeps_it_from_version_to_version() {
    let _one = one_test();
    let before = keychains();
    let scratch = tempfile::tempdir().expect("scratch");
    let own = scratch.path().join("signing");
    let identifier = format!("dev.kyra.test.{}", unique());
    let first = bundle(scratch.path(), "First", &identifier, "/usr/bin/true");

    let installed = installed_identity(&first, &own).expect("identity");
    assert_eq!(installed, Identity::AdHoc);
    assert_eq!(next_identity(&first, &own).expect("next"), "new");
    assert!(!own.exists(), "asking makes nothing");

    sign(&first, &installed, &own).expect("signed");

    let identity = own_identity(&own).expect("read");
    assert!(!identity.made_now);
    run(
        "/usr/bin/codesign",
        &["--verify", "--strict", "--deep", text(&first)],
    );
    let leaf = format!("certificate leaf = H\"{}\"", identity.sha1.to_lowercase());
    let app_requirement = requirement(&first);
    assert!(
        app_requirement.contains(&format!("identifier \"{identifier}\" and {leaf}")),
        "{app_requirement}"
    );
    let service = first.join("Contents/MacOS/kyra-sessiond");
    let service_requirement = requirement(&service);
    assert!(
        service_requirement.contains(&format!("identifier \"kyra-sessiond\" and {leaf}")),
        "{service_requirement}"
    );
    assert!(signature(&first).contains("(runtime)"));
    assert!(signature(&service).contains("(runtime)"));
    assert_eq!(
        installed_identity(&first, &own).expect("identity"),
        Identity::Own(identity.sha1.clone())
    );
    assert_eq!(next_identity(&first, &own).expect("next"), "own");

    // The next version, as after a restart of the Mac: the keychain is locked.
    run(
        "/usr/bin/security",
        &["lock-keychain", text(&identity.keychain)],
    );
    let second = bundle(scratch.path(), "Second", &identifier, "/usr/bin/false");
    sign(&second, &Identity::Own(identity.sha1.clone()), &own).expect("signed");
    assert_eq!(requirement(&second), app_requirement);
    assert_eq!(
        requirement(&second.join("Contents/MacOS/kyra-sessiond")),
        service_requirement
    );
    assert_eq!(keychains(), before);
}

#[test]
fn an_app_of_kyras_identity_whose_keychain_is_gone_gets_a_new_one() {
    let _one = one_test();
    let scratch = tempfile::tempdir().expect("scratch");
    let own = scratch.path().join("signing");
    let identifier = format!("dev.kyra.test.{}", unique());
    let app = bundle(scratch.path(), "Tiny", &identifier, "/usr/bin/true");
    sign(&app, &Identity::AdHoc, &own).expect("signed");
    let old = own_identity(&own).expect("read").sha1;
    fs::remove_dir_all(&own).expect("the folder is gone");

    let installed = installed_identity(&app, &own).expect("identity");
    assert_eq!(installed, Identity::Own(old.clone()));
    assert_eq!(next_identity(&app, &own).expect("next"), "new");

    sign(&app, &installed, &own).expect("signed");

    let new = own_identity(&own).expect("read").sha1;
    assert_ne!(new, old);
    assert_eq!(
        installed_identity(&app, &own).expect("identity"),
        Identity::Own(new)
    );
    assert_eq!(next_identity(&app, &own).expect("next"), "own");
}

/// Puts the list of searched keychains back as the test found it, however the test ends.
struct Back<'a>(Vec<&'a str>);

impl Drop for Back<'_> {
    fn drop(&mut self) {
        // Not asserted: a panic while a test unwinds ends the whole test binary.
        let _ = Command::new("/usr/bin/security")
            .args(["list-keychains", "-d", "user", "-s"])
            .args(&self.0)
            .status();
    }
}

/// An identity of another name, in a keychain made here and searched only while it signs.
fn sign_as_another(folder: &Path, name: &str, app: &Path) {
    let file = |name: &str| folder.join(name).to_str().expect("UTF-8").to_owned();
    fs::write(
        folder.join("request.cnf"),
        format!(
            "[req]\ndistinguished_name=dn\nx509_extensions=ext\nprompt=no\n[dn]\nCN={name}\n\
             [ext]\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=critical,codeSigning\n"
        ),
    )
    .expect("request");
    fs::write(folder.join("password"), "test").expect("password");
    run(
        "/usr/bin/openssl",
        &[
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-days",
            "2",
            "-config",
            &file("request.cnf"),
            "-keyout",
            &file("key.pem"),
            "-out",
            &file("cert.pem"),
        ],
    );
    run(
        "/usr/bin/openssl",
        &[
            "pkcs12",
            "-export",
            "-inkey",
            &file("key.pem"),
            "-in",
            &file("cert.pem"),
            "-out",
            &file("identity.p12"),
            "-passout",
            &format!("file:{}", file("password")),
        ],
    );
    let keychain = file("other.keychain-db");
    let security = |args: &[&str]| run("/usr/bin/security", args);
    security(&["create-keychain", "-p", "test", &keychain]);
    security(&[
        "import",
        &file("identity.p12"),
        "-k",
        &keychain,
        "-P",
        "test",
        "-T",
        "/usr/bin/codesign",
    ]);
    security(&[
        "set-key-partition-list",
        "-S",
        "apple-tool:,apple:",
        "-s",
        "-k",
        "test",
        &keychain,
    ]);
    // `codesign` signs only with an identity of a keychain that is searched.
    let listed = run("/usr/bin/security", &["list-keychains", "-d", "user"]).stdout;
    let listed = String::from_utf8(listed).expect("UTF-8");
    // A line passed over here would be a keychain taken out of the list.
    let others: Vec<&str> = listed
        .lines()
        .map(|line| {
            line.trim()
                .strip_prefix('"')
                .and_then(|line| line.strip_suffix('"'))
                .expect("a quoted path")
        })
        .collect();
    let back = Back(others.clone());
    let mut with = others;
    with.push(&keychain);
    let mut args = vec!["list-keychains", "-d", "user", "-s"];
    args.extend(&with);
    run("/usr/bin/security", &args);
    let signed = Command::new("/usr/bin/codesign")
        .args(["--force", "--sign", name, "--keychain", &keychain])
        .arg(app)
        .output()
        .expect("codesign");
    drop(back);
    assert!(
        signed.status.success(),
        "codesign: {}",
        String::from_utf8_lossy(&signed.stderr)
    );
}

#[test]
fn an_identity_that_is_not_in_the_keychain_signs_nothing() {
    let _one = one_test();
    let before = keychains();
    let scratch = tempfile::tempdir().expect("scratch");
    let own = scratch.path().join("signing");
    let name = format!("Kyra Test {}", unique());
    let app = bundle(
        scratch.path(),
        "Tiny",
        &format!("dev.kyra.test.{}", unique()),
        "/usr/bin/true",
    );
    sign_as_another(scratch.path(), &name, &app);

    let installed = installed_identity(&app, &own).expect("identity");
    assert_eq!(installed, Identity::Named(name));
    assert_eq!(next_identity(&app, &own).expect("next"), "named");
    let signed = signature(&app);
    let program = fs::read(app.join("Contents/MacOS/tiny")).expect("program");
    let service = fs::read(app.join("Contents/MacOS/kyra-sessiond")).expect("service");

    let error = sign(&app, &installed, &own).expect_err("there is no such identity to sign with");

    assert!(matches!(error, UpdateError::NoIdentity), "{error:?}");
    assert_eq!(signature(&app), signed);
    assert_eq!(fs::read(app.join("Contents/MacOS/tiny")).unwrap(), program);
    assert_eq!(
        fs::read(app.join("Contents/MacOS/kyra-sessiond")).unwrap(),
        service
    );
    assert!(!own.exists(), "nothing was made to sign with another");
    assert_eq!(keychains(), before);
}

#[test]
fn an_app_that_cannot_be_read_is_an_error() {
    let _one = one_test();
    let scratch = tempfile::tempdir().expect("scratch");
    let missing = scratch.path().join("Missing.app");
    let error = installed_identity(&missing, scratch.path()).expect_err("there is no app");
    assert!(matches!(error, UpdateError::Sign(_)), "{error:?}");
}
