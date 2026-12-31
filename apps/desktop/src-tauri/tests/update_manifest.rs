//! What Kyra learns from its latest release, and when it asks. Every server here is a local one.

use kyra_desktop_lib::update::{
    check, check_within, offer, or_prerelease, parse, Manifest, Note, Offer, MANIFEST_URL,
    PRERELEASES_URL, TIMEOUT,
};
use serde_json::{json, Value};
use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{channel, Receiver};
use std::thread;
use std::time::{Duration, Instant};

const MIB: usize = 1024 * 1024;

fn note(version: &str) -> Value {
    json!({ "version": version, "en": format!("en {version}"), "es": format!("es {version}") })
}

fn release(version: &str) -> Value {
    json!({
        "version": version,
        "service": 1,
        "package": "Kyra.app.tar.gz",
        "signature": "c2lnbmVk",
        "notes": [note(version)],
    })
}

fn parsed(value: &Value) -> Manifest {
    parse(value.to_string().as_bytes()).expect("parse")
}

fn refused(value: &Value) -> bool {
    parse(value.to_string().as_bytes()).is_err()
}

/// Answers one connection per response, in order, and hands over each request's head.
fn serve(responses: Vec<Vec<u8>>) -> (String, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!(
        "http://{}/update.json",
        listener.local_addr().expect("addr")
    );
    let (heads, requests) = channel();
    thread::spawn(move || {
        for response in responses {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut head = Vec::new();
            let mut chunk = [0; 1024];
            while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => head.extend_from_slice(&chunk[..n]),
                }
            }
            let _ = heads.send(String::from_utf8_lossy(&head).into_owned());
            // The client may hang up early, as it does on a body over its cap.
            let _ = stream.write_all(&response);
        }
    });
    (url, requests)
}

fn reply(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
    let mut response = format!(
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    response.extend_from_slice(body);
    response
}

fn ok(value: &Value) -> Vec<u8> {
    reply("200 OK", "", value.to_string().as_bytes())
}

/// A listener nobody should reach, and a way to know that nobody did.
fn untouched() -> (TcpListener, std::net::SocketAddr) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.set_nonblocking(true).expect("nonblocking");
    let address = listener.local_addr().expect("addr");
    (listener, address)
}

fn nobody_connected(listener: &TcpListener) -> bool {
    matches!(listener.accept(), Err(error) if error.kind() == ErrorKind::WouldBlock)
}

#[test]
fn nothing_is_offered_for_the_same_version_or_an_older_one() {
    let manifest = parsed(&release("0.2.9"));
    assert_eq!(offer(&manifest, "0.2.9", false), None);
    assert_eq!(offer(&manifest, "0.3.0", false), None);
    assert_eq!(
        offer(&parsed(&release("0.2.9+rebuilt")), "0.2.9", false),
        None
    );
}

#[test]
fn an_offer_carries_the_notes_of_every_version_in_between_newest_first() {
    let mut value = release("0.3.1");
    value["notes"] = json!([
        note("0.2.9"),
        note("0.3.0"),
        note("0.4.0"),
        note("0.3.1"),
        note("0.2.8")
    ]);
    let offered = offer(&parsed(&value), "0.2.9", false).expect("an offer");
    assert_eq!(offered.version, "0.3.1");
    assert_eq!(offered.current, "0.2.9");
    assert_eq!(
        offered.notes,
        ["0.3.1", "0.3.0"].map(|v| Note {
            version: v.into(),
            en: format!("en {v}"),
            es: format!("es {v}"),
        })
    );
    // By number, not by text.
    assert!(offer(&parsed(&release("0.10.0")), "0.9.0", false).is_some());
}

#[test]
fn a_version_written_twice_keeps_its_first_note() {
    let again = |version: &str| json!({ "version": version, "en": "again", "es": "otra vez" });
    let mut value = release("0.3.1");
    value["notes"] = json!([
        note("0.3.0"),
        note("0.3.1"),
        again("0.3.0"),
        again("0.3.1+rebuilt")
    ]);
    let offered = offer(&parsed(&value), "0.2.9", false).expect("an offer");
    assert_eq!(
        offered.notes,
        ["0.3.1", "0.3.0"].map(|v| Note {
            version: v.into(),
            en: format!("en {v}"),
            es: format!("es {v}"),
        })
    );
}

#[test]
fn only_a_mac_on_apple_silicon_installs_and_the_interface_reads_camel_case() {
    let offered = offer(&parsed(&release("0.3.0")), "0.2.9", false).expect("offer");
    let mac = cfg!(all(target_os = "macos", target_arch = "aarch64"));
    assert_eq!(
        serde_json::to_value(offered).expect("json"),
        json!({
            "version": "0.3.0",
            "current": "0.2.9",
            "notes": [note("0.3.0")],
            "canInstall": mac,
            "download": null,
        })
    );
}

#[test]
fn a_manifest_with_a_field_missing_or_a_version_that_is_not_semver_is_refused() {
    for field in ["version", "service", "package", "signature", "notes"] {
        let mut value = release("0.3.0");
        value.as_object_mut().expect("object").remove(field);
        assert!(refused(&value), "without {field}");
    }
    assert!(refused(&release("0.3")));
    assert!(refused(&release("latest")));
    let mut value = release("0.3.0");
    value["notes"] = json!([note("next")]);
    assert!(refused(&value), "a note whose version is not semver");
    assert!(parse(b"<html>").is_err());
}

#[test]
fn absurd_lengths_and_counts_are_refused_and_the_limits_themselves_pass() {
    let text = |length: usize| Value::from("x".repeat(length));
    for (field, limit) in [("package", 255), ("signature", 4096)] {
        let mut value = release("0.3.0");
        value[field] = text(limit);
        assert!(!refused(&value), "{field} at its limit");
        value[field] = text(limit + 1);
        assert!(refused(&value), "{field} over its limit");
    }
    assert!(!refused(&release(&format!("0.3.0+{}", "b".repeat(58)))));
    assert!(refused(&release(&format!("0.3.0+{}", "b".repeat(59)))));
    for language in ["en", "es"] {
        let mut value = release("0.3.0");
        value["notes"][0][language] = text(64 * 1024);
        assert!(!refused(&value), "{language} at its limit");
        value["notes"][0][language] = text(64 * 1024 + 1);
        assert!(refused(&value), "{language} over its limit");
    }
    let mut value = release("0.3.0");
    value["notes"] = Value::from(vec![note("0.3.0"); 1000]);
    assert!(!refused(&value));
    value["notes"] = Value::from(vec![note("0.3.0"); 1001]);
    assert!(refused(&value));
}

#[test]
fn the_latest_release_is_asked_for_once_and_says_only_who_asks() {
    let (url, requests) = serve(vec![ok(&release("0.3.0"))]);
    let offered = check(&url, true, false, "0.2.9")
        .expect("check")
        .expect("offer");
    assert_eq!(offered.version, "0.3.0");
    let head = requests.recv().expect("a request").to_lowercase();
    let mut lines = head.trim_end().lines();
    assert_eq!(lines.next(), Some("get /update.json http/1.1"));
    let mut names: Vec<&str> = lines.clone().filter_map(|l| l.split(':').next()).collect();
    names.sort_unstable();
    assert_eq!(names, ["accept", "host", "user-agent"]);
    assert!(lines.any(|l| l == "user-agent: kyra-desktop"), "{head}");
}

#[test]
fn a_redirect_is_followed() {
    let (target, _) = serve(vec![ok(&release("0.3.0"))]);
    let (url, _) = serve(vec![reply(
        "302 Found",
        &format!("Location: {target}\r\n"),
        b"",
    )]);
    assert!(check(&url, true, true, "0.2.9").expect("check").is_some());
}

#[test]
fn with_the_check_off_no_connection_is_made_unless_the_person_asks() {
    let (listener, address) = untouched();
    let url = format!("http://{address}/update.json");
    let asked = check(&url, false, false, "0.2.9");
    assert_eq!(asked, Ok(None));
    assert!(nobody_connected(&listener));

    let (url, requests) = serve(vec![ok(&release("0.3.0"))]);
    assert!(check(&url, false, true, "0.2.9").expect("check").is_some());
    assert!(requests.recv().is_ok());
}

#[test]
fn a_failure_says_why_whoever_asked() {
    let too_long = "x".repeat(64 * 1024 + 1);
    let mut absurd = release("0.3.0");
    absurd["signature"] = Value::from(too_long);
    for failure in [
        reply("404 Not Found", "", b""),
        reply("500 Internal Server Error", "", b""),
        reply("200 OK", "", b"<html>"),
        ok(&absurd),
    ] {
        let (url, _) = serve(vec![failure.clone(), failure]);
        for force in [false, true] {
            let reason = check(&url, true, force, "0.2.9").expect_err("a reason");
            assert!(!reason.is_empty());
        }
    }
}

#[test]
fn a_body_over_one_mebibyte_is_refused() {
    let padded = |size: usize| {
        let mut body = release("0.3.0").to_string().into_bytes();
        body.resize(size, b' ');
        reply("200 OK", "", &body)
    };
    let (url, _) = serve(vec![padded(MIB), padded(MIB + 1)]);
    assert!(check(&url, true, true, "0.2.9")
        .expect("at the cap")
        .is_some());
    let reason = check(&url, true, true, "0.2.9").expect_err("over the cap");
    assert!(reason.contains("1 MiB"), "{reason}");
}

#[test]
fn plain_http_is_refused_for_anything_but_the_local_test_address() {
    let (listener, address) = untouched();
    let url = format!("http://localhost:{}/update.json", address.port());
    assert!(check(&url, true, true, "0.2.9").is_err());
    assert!(nobody_connected(&listener));
    assert!(MANIFEST_URL.starts_with("https://github.com/"));
}

#[test]
fn a_server_that_never_answers_is_given_up_on_after_the_wait_which_is_ten_seconds() {
    assert_eq!(TIMEOUT, Duration::from_secs(10));
    let wait = Duration::from_millis(300);
    // Bound and never accepted: the system takes the connection and nothing comes back.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!(
        "http://{}/update.json",
        listener.local_addr().expect("addr")
    );
    let started = Instant::now();
    assert!(check_within(wait, &url, true, true, "0.2.9").is_err());
    let waited = started.elapsed();
    assert!(waited >= wait && waited < wait * 10, "{waited:?}");
}

/// One release, as GitHub lists it.
fn listed(tag: &str, prerelease: bool) -> Value {
    json!({ "tag_name": tag, "prerelease": prerelease, "draft": false, "body": format!("about {tag}"), "id": 1 })
}

fn stable(version: &str, can_install: bool) -> Option<Offer> {
    let mut offered = offer(&parsed(&release(version)), "0.7.1", false).expect("offer");
    offered.can_install = can_install;
    Some(offered)
}

fn version_of(offered: Result<Option<Offer>, String>) -> Option<String> {
    offered.expect("an answer").map(|offer| offer.version)
}

#[test]
fn the_newest_prerelease_is_offered_by_number_and_never_as_one_kyra_installs() {
    let (url, _) = serve(vec![ok(&json!([
        listed("v0.7.2-rc.9", true),
        listed("v0.7.2-rc.30", true),
        listed("v0.9.0", false),
        listed("v0.7.3", true),
        listed("nightly", true),
    ]))]);
    let offered = or_prerelease(&url, None, "0.7.1")
        .expect("answer")
        .expect("offer");
    assert_eq!(offered.version, "0.7.2-rc.30");
    assert_eq!(offered.current, "0.7.1");
    assert!(!offered.can_install);
    let about = || "about v0.7.2-rc.30".to_string();
    assert_eq!(
        offered.notes,
        [Note {
            version: "0.7.2-rc.30".into(),
            en: about(),
            es: about()
        }]
    );
}

#[test]
fn a_prerelease_is_offered_only_over_what_there_is() {
    let list = ok(&json!([listed("v0.7.2-rc.30", true)]));
    for (current, stable, expected) in [
        ("0.7.2-rc.29", None, Some("0.7.2-rc.30")),
        ("0.7.2-rc.30", None, None),
        ("0.7.2", None, None),
        // The final version replaces the ones that tried it.
        ("0.7.1", stable("0.7.2", false), Some("0.7.2")),
    ] {
        let (url, _) = serve(vec![list.clone()]);
        assert_eq!(
            version_of(or_prerelease(&url, stable, current)).as_deref(),
            expected,
            "{current}"
        );
    }
    let (url, _) = serve(vec![ok(&json!([listed("v0.8.0-rc.31", true)]))]);
    let offered = or_prerelease(&url, stable("0.7.2", false), "0.7.1")
        .expect("answer")
        .expect("offer");
    let versions: Vec<_> = offered.notes.iter().map(|note| &note.version[..]).collect();
    assert_eq!(versions, ["0.8.0-rc.31", "0.7.2"]);
}

#[test]
fn a_version_kyra_can_install_is_not_hidden_by_a_prerelease_it_cannot() {
    let (listener, address) = untouched();
    let url = format!("http://{address}/releases");
    let offered = or_prerelease(&url, stable("0.7.2", true), "0.7.1");
    assert_eq!(version_of(offered).as_deref(), Some("0.7.2"));
    assert!(nobody_connected(&listener));
}

#[test]
fn prereleases_that_cannot_be_read_take_no_version_away_and_say_why_when_there_is_none() {
    for failure in [
        reply("403 Forbidden", "", b""),
        reply("200 OK", "", b"<html>"),
    ] {
        let (url, _) = serve(vec![failure.clone(), failure]);
        assert!(or_prerelease(&url, None, "0.7.1").is_err());
        let offered = or_prerelease(&url, stable("0.7.2", false), "0.7.1");
        assert_eq!(version_of(offered).as_deref(), Some("0.7.2"));
    }
    let (url, _) = serve(vec![ok(&json!([]))]);
    assert_eq!(or_prerelease(&url, None, "0.7.1"), Ok(None));
    assert!(PRERELEASES_URL.starts_with("https://api.github.com/"));
}
