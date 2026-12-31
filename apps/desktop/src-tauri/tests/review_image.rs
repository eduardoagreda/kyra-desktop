//! The images a document shows, and the links it opens in the browser: what is let through and what is not.
#![cfg(unix)]

use kyra_desktop_lib::commands::review::{web_url, ReviewState};
use kyra_desktop_lib::review::docs::DocSource;
use kyra_desktop_lib::review::image::{image, IMAGE_LIMIT};
use std::os::unix::fs::symlink;
use std::path::Path;

mod common;
use common::repo::TestRepo;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";

fn shown(root: &Path, doc: &str, href: &str) -> Option<String> {
    image(root, doc, href).expect("a readable answer")
}

#[test]
fn an_image_beside_the_document_is_a_data_url() {
    let repo = TestRepo::new();
    repo.write("docs/shot.png", PNG);
    assert_eq!(
        shown(repo.path(), "docs/guide.md", "shot.png").as_deref(),
        Some("data:image/png;base64,iVBORw0KGgoAAAANSUhEUg==")
    );
}

#[test]
fn the_kind_comes_from_the_content_and_not_from_the_name() {
    let repo = TestRepo::new();
    repo.write("a.txt", PNG);
    repo.write("b.png", b"not an image at all");
    repo.write("c", b"GIF89a\x01\x00\x01\x00");
    repo.write("d.bin", b"\xff\xd8\xff\xe0ab");
    repo.write("e.dat", b"RIFF\x04\x00\x00\x00WEBPVP8 ");
    repo.write("f.xyz", b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>");
    let at = |name| shown(repo.path(), "x.md", name);
    assert!(at("a.txt").unwrap().starts_with("data:image/png;base64,"));
    assert_eq!(at("b.png"), None);
    assert_eq!(
        at("c").as_deref(),
        Some("data:image/gif;base64,R0lGODlhAQABAA==")
    );
    assert_eq!(
        at("d.bin").as_deref(),
        Some("data:image/jpeg;base64,/9j/4GFi")
    );
    assert_eq!(
        at("e.dat").as_deref(),
        Some("data:image/webp;base64,UklGRgQAAABXRUJQVlA4IA==")
    );
    assert!(at("f.xyz")
        .unwrap()
        .starts_with("data:image/svg+xml;base64,"));
}

#[test]
fn an_svg_may_start_with_a_prolog_a_comment_and_a_doctype_but_a_page_is_not_one() {
    let repo = TestRepo::new();
    repo.write(
        "ok.svg",
        "\u{feff}\n<?xml version=\"1.0\"?>\n<!-- made by hand -->\n<!DOCTYPE svg>\n<svg/>",
    );
    repo.write("page.svg", "<html><body><svg/></body></html>");
    repo.write("text.svg", "just words");
    assert!(shown(repo.path(), "x.md", "ok.svg").is_some());
    assert_eq!(shown(repo.path(), "x.md", "page.svg"), None);
    assert_eq!(shown(repo.path(), "x.md", "text.svg"), None);
}

#[test]
fn the_path_is_read_from_the_documents_folder_and_may_go_up_but_never_out() {
    let repo = TestRepo::new();
    repo.write("img/up.png", PNG);
    repo.write("odd/tasks/deep/near.png", PNG);
    let at = |doc, href| shown(repo.path(), doc, href);
    assert!(at("odd/tasks/f.md", "../../img/up.png").is_some());
    assert!(at("odd/tasks/f.md", "deep/near.png").is_some());
    assert!(at("odd/tasks/f.md", "./deep/near.png").is_some());
    assert_eq!(at("odd/tasks/f.md", "../../../img/up.png"), None);
    assert_eq!(at("odd/tasks/f.md", "../../../../etc/passwd"), None);
    assert_eq!(at("odd/tasks/f.md", "/img/up.png"), None);
    assert_eq!(at("odd/tasks/f.md", "missing.png"), None);
    assert_eq!(at("odd/tasks/f.md", ""), None);
}

#[test]
fn only_a_relative_path_is_read() {
    let repo = TestRepo::new();
    repo.write("a.png", PNG);
    for href in [
        "http://example.com/a.png",
        "https://example.com/a.png",
        "//example.com/a.png",
        "data:image/png;base64,AAAA",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "\\a.png",
        "a.png\0",
    ] {
        assert_eq!(shown(repo.path(), "x.md", href), None, "{href}");
    }
}

#[test]
fn the_spelling_of_a_link_is_undone_before_looking_for_the_file() {
    let repo = TestRepo::new();
    repo.write("my shot.png", PNG);
    repo.write("é.png", PNG);
    let at = |href| shown(repo.path(), "x.md", href);
    assert!(at("my%20shot.png").is_some());
    assert!(at("my%20shot.png?raw=1#top").is_some());
    assert!(at("%C3%A9.png").is_some());
    // A name that is not text is no name.
    assert_eq!(at("%ff.png"), None);
    // An encoded dot-dot is still a dot-dot.
    assert_eq!(shown(repo.path(), "a/x.md", "%2e%2e/%2e%2e/a.png"), None);
}

#[test]
fn nothing_is_read_through_a_link_or_out_of_git_s_folder() {
    let repo = TestRepo::new();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.png"), PNG).unwrap();
    symlink(outside.path(), repo.path().join("folder")).unwrap();
    symlink(
        outside.path().join("secret.png"),
        repo.path().join("file.png"),
    )
    .unwrap();
    repo.write("real.png", PNG);
    assert_eq!(shown(repo.path(), "x.md", "folder/secret.png"), None);
    assert_eq!(shown(repo.path(), "x.md", "file.png"), None);
    assert_eq!(shown(repo.path(), "x.md", ".git/config"), None);
    assert_eq!(shown(repo.path(), "x.md", "sub/../.git/HEAD"), None);
    assert!(shown(repo.path(), "x.md", "real.png").is_some());
}

#[test]
fn a_folder_is_no_image() {
    let repo = TestRepo::new();
    repo.write("dir/a.png", PNG);
    assert_eq!(shown(repo.path(), "x.md", "dir"), None);
}

#[test]
fn an_image_over_the_limit_is_not_shown_and_one_at_the_limit_is() {
    let repo = TestRepo::new();
    let mut big = PNG.to_vec();
    big.resize(IMAGE_LIMIT as usize + 1, 0);
    repo.write("big.png", &big);
    big.pop();
    repo.write("limit.png", &big);
    assert_eq!(IMAGE_LIMIT, 5 * 1024 * 1024);
    assert_eq!(shown(repo.path(), "x.md", "big.png"), None);
    assert!(shown(repo.path(), "x.md", "limit.png").is_some());
}

#[test]
fn the_documents_own_checkout_decides_where_it_is_read() {
    let repo = TestRepo::new();
    repo.write("README.md", "# Project\n");
    repo.commit("base");
    // Not committed, so the worktree does not have it.
    repo.write("a.png", PNG);
    let worktree = repo.worktree("wt");
    std::fs::write(worktree.join("b.png"), PNG).unwrap();
    let state = ReviewState::default();
    let root = worktree.to_string_lossy().into_owned();
    let at = |source, href| state.image(&root, source, "x.md", href).unwrap();
    assert!(at(DocSource::Worktree, "b.png").is_some());
    assert_eq!(at(DocSource::Worktree, "a.png"), None);
    assert!(at(DocSource::Main, "a.png").is_some());
    assert_eq!(at(DocSource::Main, "b.png"), None);
}

#[test]
fn a_folder_that_is_no_checkout_is_an_error() {
    let state = ReviewState::default();
    let plain = tempfile::tempdir().unwrap();
    let root = plain.path().to_string_lossy().into_owned();
    assert!(state
        .image(&root, DocSource::Worktree, "x.md", "a.png")
        .is_err());
}

#[test]
fn only_http_and_https_open_in_the_browser() {
    for good in [
        "http://example.com",
        "https://example.com/a?b=c#d",
        "HTTPS://Example.com/x",
        "http://localhost:3000",
        "http://[::1]:3000/",
    ] {
        assert_eq!(web_url(good).unwrap(), good);
    }
    for bad in [
        "",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "data:text/html,hi",
        "ftp://example.com",
        "mailto:a@b.c",
        "-a",
        "--args",
        "/usr/bin/true",
        "example.com",
        "http:",
        "http://",
        "https:///path",
        "http:/example.com",
        " http://example.com",
        "http://example.com ",
        "http://exa mple.com",
        "http://example.com\n-a",
        "http://example.com\0",
        "http://example.com/\u{7f}",
        "http://@/",
        "http://:80/",
        "https://user@:443",
    ] {
        assert!(web_url(bad).is_err(), "{bad:?} should be refused");
    }
}

#[test]
fn a_doctype_may_have_a_subset_with_a_blank_before_its_end() {
    let repo = TestRepo::new();
    let subset = "<!DOCTYPE svg [\n<!ENTITY a \"]\">\n]\n>\n<svg></svg>";
    repo.write("docs/a.svg", subset);
    assert!(shown(repo.path(), "docs/a.md", "a.svg").is_some());
}

#[test]
fn a_file_of_nothing_but_doctypes_is_refused_at_once() {
    let repo = TestRepo::new();
    repo.write("docs/a.svg", "<!DOCTYPE>".repeat(200_000));
    let start = std::time::Instant::now();
    assert_eq!(shown(repo.path(), "docs/a.md", "a.svg"), None);
    assert!(start.elapsed().as_secs() < 2, "{:?}", start.elapsed());
}
