//! An image a document shows, read from the document's own checkout as a data URL for an `<img>`. Documents are written
//! by agents, so the path is not trusted: it is resolved from the document's folder and never leaves the checkout, it is
//! read through `read_disk` (which never follows a link), and what the file is comes from its content, not its name.
//! An SVG shown through `<img>` runs no script and loads nothing.

use super::file::{inside, read_disk_up_to, Disk};
use anyhow::Result;
use std::path::Path;

/// The most an image may weigh.
pub const IMAGE_LIMIT: u64 = 5 * 1024 * 1024;

/// `href`, as written in the document at `doc_path`, as a data URL; `None` when it is not an image to show: missing,
/// too big, not one of PNG, JPEG, GIF, WebP and SVG, behind a link, or outside `root`. Only a read that failed is an
/// error.
pub fn image(root: &Path, doc_path: &str, href: &str) -> Result<Option<String>> {
    let Some(rel) = resolve(doc_path, href) else {
        return Ok(None);
    };
    let Ok(abs) = inside(root, &rel) else {
        return Ok(None);
    };
    data_url(root, &abs)
}

/// The image at `abs`, under `root`, as a data URL, with the limits of `image`.
pub(super) fn data_url(root: &Path, abs: &Path) -> Result<Option<String>> {
    let Disk::File { head, len } = read_disk_up_to(root, abs, IMAGE_LIMIT)? else {
        return Ok(None);
    };
    if len > IMAGE_LIMIT || head.len() as u64 > IMAGE_LIMIT {
        return Ok(None);
    }
    Ok(kind(&head).map(|mime| format!("data:{mime};base64,{}", base64(&head))))
}

/// The path `href` names from the folder of `doc_path`, relative to the checkout; `None` for anything that is not a
/// relative path inside it.
fn resolve(doc_path: &str, href: &str) -> Option<String> {
    let href = href.split(['?', '#']).next().unwrap_or_default();
    if has_scheme(href) || href.starts_with('/') {
        return None;
    }
    let href = percent_decode(href)?;
    if href.is_empty() || href.contains(['\\', '\0']) {
        return None;
    }
    let (folder, _) = doc_path.rsplit_once('/').unwrap_or_default();
    let mut parts: Vec<&str> = Vec::new();
    for part in folder.split('/').chain(href.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// `scheme:` before any slash: `http:`, `data:`, `javascript:`.
fn has_scheme(href: &str) -> bool {
    let head = href.split('/').next().unwrap_or_default();
    let Some((scheme, _)) = head.split_once(':') else {
        return false;
    };
    scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// `%20` as a space; `None` when the result is not text. A `%` that starts no escape stays as it is.
fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |i: usize| bytes.get(i).and_then(|b| (*b as char).to_digit(16));
        match (bytes[at], hex(at + 1), hex(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                at += 3;
            }
            (byte, ..) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// The media type of `bytes` by what they start with.
fn kind(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if is_svg(bytes) {
        Some("image/svg+xml")
    } else {
        None
    }
}

/// Text whose first element is `<svg`, after an optional byte order mark, XML declaration, comments and doctype.
fn is_svg(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let mut rest = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut doctype = false;
    loop {
        rest = rest.trim_start();
        let skipped = if rest.starts_with("<?") {
            rest.find("?>").map(|end| end + 2)
        } else if rest.starts_with("<!--") {
            rest.find("-->").map(|end| end + 3)
        } else if rest
            .get(..9)
            .is_some_and(|head| head.eq_ignore_ascii_case("<!DOCTYPE"))
        {
            // One is enough, and a file made of them would be searched to its end for each.
            if doctype {
                return false;
            }
            doctype = true;
            doctype_end(rest)
        } else {
            break;
        };
        let Some(skipped) = skipped else {
            return false;
        };
        rest = &rest[skipped..];
    }
    rest.strip_prefix("<svg")
        .and_then(|after| after.chars().next())
        .is_some_and(|c| c.is_ascii_whitespace() || matches!(c, '>' | '/'))
}

/// Where the doctype `text` starts with ends. An internal subset, in brackets, has its own `>`s.
fn doctype_end(text: &str) -> Option<usize> {
    let close = text.find('>')?;
    if !text[..close].contains('[') {
        return Some(close + 1);
    }
    text.match_indices(']').find_map(|(at, _)| {
        let after = text[at + 1..].trim_start();
        after.starts_with('>').then(|| text.len() - after.len() + 1)
    })
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let group = chunk
            .iter()
            .enumerate()
            .fold(0u32, |all, (i, byte)| all | (*byte as u32) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(group >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}
