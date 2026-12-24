use super::*;
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    sync::{Arc, Mutex},
};

#[test]
fn compares_versions() {
    assert_eq!(is_newer("v0.2.0", "0.1.0"), Some(true));
    assert_eq!(is_newer("0.1.0", "0.1.0"), Some(false));
    assert_eq!(is_newer("v0.1", "0.1.0"), Some(false));
    assert_eq!(is_newer("0.1.0", "0.2.0"), Some(false));
    assert_eq!(is_newer("1.10.0", "1.9.9"), Some(true));
    assert_eq!(is_newer("0.2.0", "0.2.0-beta.1"), Some(true));
    assert_eq!(is_newer("0.2.0-beta.1", "0.2.0"), Some(false));
    assert_eq!(is_newer("0.2.0+build.7", "0.2.0"), Some(false));
    assert_eq!(is_newer("nightly", "0.1.0"), None);
    assert_eq!(is_newer("", "0.1.0"), None);
}

#[test]
fn orders_prereleases() {
    let ordered = [
        "0.2.72",
        "0.4.0-1",
        "0.4.0-alpha",
        "0.4.0-alpha.1",
        "0.4.0-beta",
        "0.4.0-beta.1",
        "v0.4.0-beta.5",
        "0.4.0-beta.5.1",
        "0.4.0-beta.6+build.1",
        "0.4.0-beta.9",
        "0.4.0-beta.10",
        "0.4.0-beta.x",
        "0.4.0-rc.1",
        "0.4",
        "0.4.1-beta.1",
        "0.4.1",
    ];
    for (a, older) in ordered.iter().enumerate() {
        for (b, newer) in ordered.iter().enumerate() {
            assert_eq!(is_newer(newer, older), Some(b > a), "{newer} after {older}");
        }
    }
    assert_eq!(is_newer("0.4.0-beta.5+build.2", "0.4.0-beta.5+build.1"), Some(false));
}

#[test]
fn reads_repository_links() {
    let expected = Ok(("owner".to_owned(), "rust-toolbox".to_owned()));
    for link in [
        "https://github.com/owner/rust-toolbox",
        "https://github.com/owner/rust-toolbox/",
        "https://github.com/owner/rust-toolbox.git",
        "https://github.com/owner/rust-toolbox/releases",
        "https://github.com/owner/rust-toolbox/releases/latest",
        "github.com/owner/rust-toolbox",
        " owner/rust-toolbox ",
    ] {
        assert_eq!(repository_path(link).map_err(|e| e.to_string()), expected, "{link}");
    }
    for link in [
        "https://github.com/owner",
        "https://github.com/owner/repo/tree/main",
        "https://github.com/../repo",
        "owner/re po",
    ] {
        assert!(repository_path(link).is_err(), "{link}");
    }
}

fn release_json(tag: &str, base: &str) -> String {
    let asset = |name: &str| format!(r#"{{"name":"{name}","browser_download_url":"{base}/download/{name}"}}"#);
    format!(
        r#"{{"tag_name":"{tag}","html_url":"https://github.com/o/r/releases/tag/{tag}","assets":[{},{},{}]}}"#,
        asset(PACKAGE_MANIFEST),
        asset(PACKAGE_SIGNATURE),
        asset(PACKAGE_ARCHIVE)
    )
}

#[test]
fn interprets_releases() {
    let page = "https://github.com/o/r/releases/latest";
    let trusted = ["https://github.com/"];
    let newer = release_json("v0.2.0", "https://github.com/o/r/releases");
    let UpdateCheck::Available(release) = interpret("0.1.0", &newer, page, &trusted).unwrap() else {
        panic!("expected a newer release");
    };
    assert_eq!(release.latest, "0.2.0");
    assert_eq!(release.page, "https://github.com/o/r/releases/tag/v0.2.0");
    assert!(release.has_package());
    assert_eq!(
        interpret("0.2.0", &newer, page, &trusted).unwrap(),
        UpdateCheck::UpToDate { latest: "0.2.0".into() }
    );
    // Links elsewhere are ignored, and so is a foreign release page.
    let elsewhere = release_json("v0.3.0", "https://example.com").replace("https://github.com/o/r/releases/tag", "https://example.com/x");
    let UpdateCheck::Available(release) = interpret("0.1.0", &elsewhere, page, &trusted).unwrap() else {
        panic!("expected a newer release");
    };
    assert_eq!(release.page, page);
    assert!(!release.has_package());
    let bare = r#"{"tag_name":"v0.3.0"}"#;
    let UpdateCheck::Available(release) = interpret("0.1.0", bare, page, &trusted).unwrap() else {
        panic!("expected a newer release");
    };
    assert!(!release.has_package());
    assert!(interpret("0.1.0", r#"{"tag_name":"latest"}"#, page, &trusted).is_err());
    assert!(interpret("0.1.0", "not json", page, &trusted).is_err());
}

#[test]
fn unset_repository_contacts_nothing() {
    assert_eq!(
        check_repository("0.1.0", "", "http://127.0.0.1:9").unwrap(),
        UpdateCheck::NotConfigured
    );
}

/// A loopback stand-in for GitHub: serves `files` by path (404 otherwise)
/// and records each request line.
pub(super) struct FakeGitHub {
    pub(super) base: String,
    pub(super) files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    requests: Arc<Mutex<Vec<String>>>,
    interrupt: Arc<Mutex<Option<String>>>,
}

impl FakeGitHub {
    pub(super) fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let files: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::default();
        let requests: Arc<Mutex<Vec<String>>> = Arc::default();
        let interrupt = Arc::new(Mutex::new(None));
        let once = interrupt.clone();
        let (served, seen) = (files.clone(), requests.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut head = Vec::new();
                let mut buffer = [0; 1024];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(read) => head.extend_from_slice(&buffer[..read]),
                    }
                }
                let head = String::from_utf8_lossy(&head).to_lowercase();
                let path = head.split_whitespace().nth(1).unwrap_or_default().to_owned();
                seen.lock().unwrap().push(head);
                let body = served.lock().unwrap().get(&path).cloned();
                let (status, body) = match body {
                    Some(body) => ("200 OK", body),
                    None => ("404 Not Found", br#"{"message":"Not Found"}"#.to_vec()),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let mut pending = once.lock().unwrap();
                if pending.as_ref() == Some(&path) {
                    *pending = None;
                    let _ = stream.write_all(&body[..body.len() / 2]);
                } else {
                    let _ = stream.write_all(&body);
                }
            }
        });
        Self { base, files, requests, interrupt }
    }

    fn serve(&self, path: &str, body: impl Into<Vec<u8>>) {
        self.files.lock().unwrap().insert(path.into(), body.into());
    }

    /// Publishes `package` (a folder from `make_package`) as release `tag`.
    fn publish(&self, tag: &str, package: &Path) {
        self.serve("/repos/o/r/releases/latest", release_json(tag, &self.base));
        for name in [PACKAGE_MANIFEST, PACKAGE_SIGNATURE, PACKAGE_ARCHIVE] {
            self.serve(&format!("/download/{name}"), fs::read(package.join(name)).unwrap());
        }
    }
}

#[test]
fn asks_github_for_the_latest_release() {
    let github = FakeGitHub::start();
    github.serve("/repos/o/r/releases/latest", release_json("v9.0.0", &github.base));
    let UpdateCheck::Available(release) = check_repository("0.1.0", "https://github.com/o/r", &github.base).unwrap() else {
        panic!("expected a newer release");
    };
    assert_eq!(release.latest, "9.0.0");
    assert!(release.has_package());
    let request = github.requests.lock().unwrap()[0].clone();
    assert!(request.starts_with("get /repos/o/r/releases/latest "), "{request}");
    assert!(request.contains("user-agent: rust-toolbox/0.1.0"), "{request}");
    assert!(request.contains("accept: application/vnd.github+json"), "{request}");
}

const LIST: &str = "/repos/o/r/releases?per_page=30";

fn list_json(releases: &[String]) -> String {
    format!("[{}]", releases.join(","))
}

/// The release that mods are attached to, as big as the real one.
fn mods_release() -> String {
    let assets: Vec<_> = (0..90)
        .map(|n| serde_json::json!({"name": format!("mod-{n}.dll"), "browser_download_url": "https://github.com/o/r/x", "about": "x".repeat(2000)}))
        .collect();
    serde_json::json!({"tag_name": "mods", "prerelease": true, "assets": assets}).to_string()
}

#[test]
fn final_versions_never_see_betas() {
    let github = FakeGitHub::start();
    github.serve("/repos/o/r/releases/latest", release_json("v0.2.72", &github.base));
    github.serve(LIST, list_json(&[release_json("v0.4.0-beta.6", &github.base)]));
    assert_eq!(found(&github, "0.2.71").latest, "0.2.72");
    assert_eq!(
        check_repository("0.2.72", "o/r", &github.base).unwrap(),
        UpdateCheck::UpToDate { latest: "0.2.72".into() }
    );
    for request in github.requests.lock().unwrap().iter() {
        assert!(request.starts_with("get /repos/o/r/releases/latest "), "{request}");
    }
}

#[test]
fn betas_find_the_highest_version() {
    let github = FakeGitHub::start();
    let release = |tag: &str| release_json(tag, &github.base);
    let draft = release("v0.4.0-beta.7").replacen('{', r#"{"draft":true,"#, 1);
    let mut list = vec![release("v0.2.72"), mods_release(), release("v0.4.0-beta.4"), draft, release("v0.4.0-beta.6"), release("v0.4.0-beta.5")];
    github.serve(LIST, list_json(&list));
    let update = found(&github, "0.4.0-beta.5");
    assert_eq!(update.latest, "0.4.0-beta.6");
    assert_eq!(update.page, "https://github.com/o/r/releases/tag/v0.4.0-beta.6");
    assert!(update.has_package());
    assert_eq!(
        check_repository("0.4.0-beta.6", "o/r", &github.base).unwrap(),
        UpdateCheck::UpToDate { latest: "0.4.0-beta.6".into() }
    );

    list.insert(2, release("v0.4.0"));
    github.serve(LIST, list_json(&list));
    assert_eq!(found(&github, "0.4.0-beta.9").latest, "0.4.0");

    // The highest one counts even without a package: its page is offered instead.
    list.push(r#"{"tag_name":"v0.4.1-beta.1"}"#.into());
    github.serve(LIST, list_json(&list));
    let update = found(&github, "0.4.0-beta.9");
    assert_eq!(update.latest, "0.4.1-beta.1");
    assert_eq!(update.page, "https://github.com/o/r/releases");
    assert!(!update.has_package());
}

#[test]
fn explains_missing_releases_to_betas() {
    let github = FakeGitHub::start();
    let error = || check_repository("0.4.0-beta.5", "o/r", &github.base).unwrap_err().to_string();
    let missing = "No published release was found at github.com/o/r";
    assert_eq!(error(), missing);
    for list in [vec![], vec![mods_release()]] {
        github.serve(LIST, list_json(&list));
        assert_eq!(error(), missing);
    }
}

#[test]
fn explains_missing_releases() {
    let github = FakeGitHub::start();
    let error = check_repository("0.1.0", "o/r", &github.base).unwrap_err();
    assert_eq!(error.to_string(), "No published release was found at github.com/o/r");
}

/// An installed copy: the launcher, the app, data, and the user's settings.
fn installed_copy() -> tempfile::TempDir {
    let install = tempfile::tempdir().unwrap();
    let root = install.path();
    for (path, body) in [
        (LAUNCHER_FILE, "launcher 0.1.0"),
        (APP_FILE, "app 0.1.0"),
        ("bin/tera-client-interface-64.dll", "dll"),
        ("data/data.json", "data 0.1.0"),
        ("profile.json", "my profile"),
        ("modules/afker/config.json", "my afker settings"),
        ("logs/session.log", "my log"),
    ] {
        let path = manifest::under(root, path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }
    install
}

fn read(root: &Path, path: &str) -> String {
    fs::read_to_string(manifest::under(root, path)).unwrap()
}

/// A release folder with the given files, packaged as `version`.
fn package(version: &str, files: &[(&str, &str)], private_key: &str) -> tempfile::TempDir {
    let from = tempfile::tempdir().unwrap();
    for (path, body) in files {
        let path = manifest::under(from.path(), path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }
    let out = tempfile::tempdir().unwrap();
    make_package(from.path(), version, private_key, out.path()).unwrap();
    out
}

fn found(github: &FakeGitHub, current: &str) -> Release {
    match check_repository(current, "o/r", &github.base).unwrap() {
        UpdateCheck::Available(release) => release,
        other => panic!("expected a newer release, got {other:?}"),
    }
}

#[test]
fn recovers_from_partial_archive_without_reusing_bad_bytes() {
    let (private, public) = generate_key().unwrap();
    let github = FakeGitHub::start();
    let pkg = package("0.2.0", &[(APP_FILE, "updated")], &private);
    github.publish("v0.2.0", pkg.path());
    *github.interrupt.lock().unwrap() = Some(format!("/download/{PACKAGE_ARCHIVE}"));
    let install = installed_copy();
    let release = found(&github, "0.1.0");
    let mut starts = 0;
    stage::stage_with(install.path(), "0.1.0", &release, &public, &mut |done, _| {
        if done == 0 { starts += 1; }
    }).unwrap();
    assert_eq!(starts, 2);
    assert_eq!(staged_version(install.path()).as_deref(), Some("0.2.0"));
}

#[test]
fn resumes_interrupted_archive_with_http_range() {
    let (private, public) = generate_key().unwrap();
    let pkg = package("0.2.0", &[(APP_FILE, &"updated-content-".repeat(1024))], &private);
    let manifest_bytes = fs::read(pkg.path().join(PACKAGE_MANIFEST)).unwrap();
    let sig_bytes = fs::read(pkg.path().join(PACKAGE_SIGNATURE)).unwrap();
    let archive_bytes = fs::read(pkg.path().join(PACKAGE_ARCHIVE)).unwrap();
    let total = archive_bytes.len();
    let split = total / 2;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let release_body = release_json("v0.2.0", &base);
    let range_headers = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen_ranges = range_headers.clone();
    let server = std::thread::spawn(move || {
        let mut archive_hits = 0usize;
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut head = Vec::new();
            let mut buffer = [0; 1024];
            while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => head.extend_from_slice(&buffer[..read]),
                }
            }
            let head = String::from_utf8_lossy(&head).into_owned();
            let path = head.split_whitespace().nth(1).unwrap_or_default().to_owned();
            let range = head.lines().find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("range").then(|| value.trim().to_owned())
            });
            match path.as_str() {
                "/repos/o/r/releases/latest" => {
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", release_body.len());
                    let _ = stream.write_all(release_body.as_bytes());
                }
                p if p == format!("/download/{PACKAGE_MANIFEST}") => {
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", manifest_bytes.len());
                    let _ = stream.write_all(&manifest_bytes);
                }
                p if p == format!("/download/{PACKAGE_SIGNATURE}") => {
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", sig_bytes.len());
                    let _ = stream.write_all(&sig_bytes);
                }
                p if p == format!("/download/{PACKAGE_ARCHIVE}") => {
                    archive_hits += 1;
                    if let Some(r) = &range {
                        seen_ranges.lock().unwrap().push(r.clone());
                    }
                    if archive_hits == 1 {
                        let _ = write!(
                            stream,
                            "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nETag: \"v020\"\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n"
                        );
                        let _ = stream.write_all(&archive_bytes[..split]);
                    } else {
                        let start: usize = range
                            .as_deref()
                            .and_then(|r| r.strip_prefix("bytes="))
                            .and_then(|r| r.strip_suffix('-'))
                            .and_then(|r| r.parse().ok())
                            .unwrap();
                        let rest = &archive_bytes[start..];
                        let _ = write!(
                            stream,
                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{}/{total}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            total - 1,
                            rest.len()
                        );
                        let _ = stream.write_all(rest);
                        break;
                    }
                }
                _ => {
                    let _ = write!(stream, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                }
            }
        }
    });
    let install = installed_copy();
    let UpdateCheck::Available(release) = check_repository("0.1.0", "o/r", &base).unwrap() else {
        panic!("expected a newer release");
    };
    let mut starts = 0;
    stage::stage_with(install.path(), "0.1.0", &release, &public, &mut |done, _| {
        if done == 0 { starts += 1; }
    }).unwrap();
    server.join().unwrap();
    assert_eq!(starts, 1, "Resumed transfer should not restart from 0%");
    assert_eq!(range_headers.lock().unwrap().as_slice(), &[format!("bytes={split}-")]);
    assert_eq!(staged_version(install.path()).as_deref(), Some("0.2.0"));
}

#[test]
fn retries_are_bounded_and_permanent_errors_fail_immediately() {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let mut calls = 0;
    let result: Result<()> = rt.block_on(retry_transfer(async || {
        calls += 1;
        Err(IncompleteTransfer.into())
    }));
    assert!(result.is_err());
    assert_eq!(calls, 3);
    let mut calls = 0;
    let result: Result<()> = rt.block_on(retry_transfer(async || {
        calls += 1;
        bail!("bad signature")
    }));
    assert!(result.is_err());
    assert_eq!(calls, 1);
}

#[test]
fn downloads_installs_and_confirms_an_update() {
    let (private, public) = generate_key().unwrap();
    let github = FakeGitHub::start();
    let package = package(
        "0.2.0",
        &[
            (LAUNCHER_FILE, "launcher 0.2.0"),
            (APP_FILE, "app 0.2.0"),
            ("data/data.json", "data 0.2.0"),
            ("bin/new-helper.dll", "new in 0.2.0"),
        ],
        &private,
    );
    github.publish("v0.2.0", package.path());
    let install = installed_copy();
    let root = install.path();

    let release = found(&github, "0.1.0");
    let mut seen = Vec::new();
    let version = stage::stage_with(root, "0.1.0", &release, &public, &mut |done, total| seen.push((done, total))).unwrap();
    assert_eq!(version, "0.2.0");
    assert_eq!(staged_version(root).as_deref(), Some("0.2.0"));
    let total = seen.last().unwrap().1;
    assert_eq!(seen.first(), Some(&(0, total)));
    assert_eq!(seen.last(), Some(&(total, total)));
    // Staging alone changes nothing that is installed.
    assert_eq!(read(root, APP_FILE), "app 0.1.0");

    let result = install::apply_with(root, "0.1.0", &public).unwrap();
    assert!(result.installed, "{result:?}");
    assert_eq!(read(root, LAUNCHER_FILE), "launcher 0.2.0");
    assert_eq!(read(root, APP_FILE), "app 0.2.0");
    assert_eq!(read(root, "data/data.json"), "data 0.2.0");
    assert_eq!(read(root, "bin/new-helper.dll"), "new in 0.2.0");
    // Settings, mod configs, logs and unlisted files stay as they were.
    assert_eq!(read(root, "profile.json"), "my profile");
    assert_eq!(read(root, "modules/afker/config.json"), "my afker settings");
    assert_eq!(read(root, "logs/session.log"), "my log");
    assert_eq!(read(root, "bin/tera-client-interface-64.dll"), "dll");
    assert_eq!(staged_version(root), None);
    assert!(has_pending_install(root));
    assert_eq!(take_result(root), Some(result));
    assert_eq!(take_result(root), None);

    confirm_started(root);
    assert!(!has_pending_install(root));
    assert_eq!(rollback(root).unwrap(), None);
    assert!(!root.join("update/backup").exists());
    // The next start finds nothing to do.
    assert_eq!(install::apply_with(root, "0.2.0", &public), None);
}

#[test]
fn updates_a_beta_to_a_newer_beta() {
    let (private, public) = generate_key().unwrap();
    let (old, new) = ("0.4.0-beta.9", "0.4.0-beta.10");
    let github = FakeGitHub::start();
    let package = package(new, &[(LAUNCHER_FILE, "new launcher"), (APP_FILE, "new app")], &private);
    github.publish("v0.4.0-beta.10", package.path());
    github.serve(LIST, list_json(&[release_json("v0.4.0-beta.9", &github.base), mods_release(), release_json("v0.4.0-beta.10", &github.base)]));
    let install = installed_copy();
    let root = install.path();
    let stage = || stage::stage_with(root, old, &found(&github, old), &public, &mut |_, _| {}).unwrap();

    // A beta that never opens goes back to the one before.
    assert_eq!(stage(), new);
    assert_eq!(staged_version(root).as_deref(), Some(new));
    assert!(install::apply_with(root, old, &public).unwrap().installed);
    assert_eq!(rollback(root).unwrap().unwrap().previous, old);
    assert_eq!(read(root, APP_FILE), "app 0.1.0");
    assert_eq!(skipped_version(root).as_deref(), Some(new));
    take_result(root);

    stage();
    assert_eq!(skipped_version(root), None);
    let result = install::apply_with(root, old, &public).unwrap();
    assert_eq!((result.version.as_str(), result.previous.as_str(), result.installed), (new, old, true));
    assert_eq!(take_result(root), Some(result));
    confirm_started(root);
    tidy(root);
    assert_eq!(read(root, LAUNCHER_FILE), "new launcher");
    assert_eq!(read(root, APP_FILE), "new app");
    assert_eq!(read(root, "profile.json"), "my profile");
    assert!(!has_pending_install(root));
}

#[test]
fn rolls_back_an_update_that_never_started() {
    let (private, public) = generate_key().unwrap();
    let github = FakeGitHub::start();
    let package = package(
        "0.2.0",
        &[(APP_FILE, "app 0.2.0"), ("bin/new-helper.dll", "new in 0.2.0")],
        &private,
    );
    github.publish("v0.2.0", package.path());
    let install = installed_copy();
    let root = install.path();
    stage::stage_with(root, "0.1.0", &found(&github, "0.1.0"), &public, &mut |_, _| {}).unwrap();
    assert!(install::apply_with(root, "0.1.0", &public).unwrap().installed);

    let result = rollback(root).unwrap().unwrap();
    assert!(!result.installed);
    assert_eq!(result.message, "Version 0.2.0 didn't start, so Rust Toolbox went back to 0.1.0");
    assert_eq!(read(root, APP_FILE), "app 0.1.0");
    assert!(!root.join("bin/new-helper.dll").exists());
    assert_eq!(read(root, "profile.json"), "my profile");
    assert!(!has_pending_install(root));
    assert_eq!(take_result(root), Some(result));
    // Automatic checks won't fetch 0.2.0 again; staging it by hand clears that.
    assert_eq!(skipped_version(root).as_deref(), Some("0.2.0"));
    stage::stage_with(root, "0.1.0", &found(&github, "0.1.0"), &public, &mut |_, _| {}).unwrap();
    assert_eq!(skipped_version(root), None);
}

/// Runs a copy of a Windows program as `path`, the way the app runs while
/// someone opens Rust Toolbox.exe again.
#[cfg(windows)]
fn run_as(path: &Path) -> std::process::Child {
    let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    fs::copy(Path::new(&system).join(r"System32\PING.EXE"), path).unwrap();
    std::process::Command::new(path)
        .args(["-n", "30", "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap()
}

#[cfg(windows)]
#[test]
fn waits_while_files_are_in_use() {
    let (private, public) = generate_key().unwrap();
    let github = FakeGitHub::start();
    let package = package("0.2.0", &[(APP_FILE, "app 0.2.0")], &private);
    github.publish("v0.2.0", package.path());
    let install = installed_copy();
    let root = install.path();
    stage::stage_with(root, "0.1.0", &found(&github, "0.1.0"), &public, &mut |_, _| {}).unwrap();

    // The app is running: the update stays staged for a later start.
    let mut running = run_as(&root.join(APP_FILE));
    assert!(install::in_use(&root.join(APP_FILE)));
    assert_eq!(install::apply_with(root, "0.1.0", &public), None);
    assert_eq!(staged_version(root).as_deref(), Some("0.2.0"));
    assert!(!has_pending_install(root));
    running.kill().unwrap();
    running.wait().unwrap();
    assert!(!install::in_use(&root.join(APP_FILE)));
    fs::write(root.join(APP_FILE), "app 0.1.0").unwrap();
    assert!(install::apply_with(root, "0.1.0", &public).unwrap().installed);

    // The new version opened late and is running: no rollback under it.
    let mut running = run_as(&root.join(APP_FILE));
    assert_eq!(rollback(root).unwrap(), None);
    assert!(has_pending_install(root));
    running.kill().unwrap();
    running.wait().unwrap();
    assert!(rollback(root).unwrap().is_some());
    assert_eq!(read(root, APP_FILE), "app 0.1.0");
}

#[test]
fn refuses_packages_that_fail_their_checks() {
    let (private, public) = generate_key().unwrap();
    let (_, other_public) = generate_key().unwrap();
    let github = FakeGitHub::start();
    let package = package("0.2.0", &[(APP_FILE, "app 0.2.0")], &private);
    github.publish("v0.2.0", package.path());
    let install = installed_copy();
    let root = install.path();
    let release = found(&github, "0.1.0");
    let attempt = |key: &str| stage::stage_with(root, "0.1.0", &release, key, &mut |_, _| {});

    // Signed by a different key.
    let error = attempt(&other_public).unwrap_err();
    assert!(error.to_string().contains("signature doesn't match"), "{error:#}");
    // No key built in.
    assert!(attempt("").is_err());
    // Not newer than what is installed, even though GitHub's tag says so.
    let error = stage::stage_with(root, "0.2.0", &release, &public, &mut |_, _| {}).unwrap_err();
    assert!(error.to_string().contains("isn't newer"), "{error:#}");
    // The archive changed after signing.
    let mut archive = fs::read(package.path().join(PACKAGE_ARCHIVE)).unwrap();
    let last = archive.len() - 30;
    archive[last] ^= 0xff;
    github.serve(&format!("/download/{PACKAGE_ARCHIVE}"), archive);
    let error = attempt(&public).unwrap_err();
    assert!(error.to_string().contains("damaged"), "{error:#}");
    assert_eq!(staged_version(root), None);
    // A release without the package can't be installed by itself.
    let mut bare = release.clone();
    bare.package = None;
    assert!(stage::stage_with(root, "0.1.0", &bare, &public, &mut |_, _| {}).is_err());
    // Nothing installed changed, and failed downloads leave nothing behind.
    assert_eq!(read(root, APP_FILE), "app 0.1.0");
    tidy(root);
    assert_eq!(fs::read_dir(root.join("update")).unwrap().count(), 0);
}

#[test]
fn refuses_staged_files_changed_before_install() {
    let (private, public) = generate_key().unwrap();
    let github = FakeGitHub::start();
    let package = package("0.2.0", &[(LAUNCHER_FILE, "launcher 0.2.0"), (APP_FILE, "app 0.2.0")], &private);
    github.publish("v0.2.0", package.path());
    let install = installed_copy();
    let root = install.path();
    stage::stage_with(root, "0.1.0", &found(&github, "0.1.0"), &public, &mut |_, _| {}).unwrap();
    fs::write(root.join("update/staged/files/bin/electron.exe"), "planted").unwrap();

    let result = install::apply_with(root, "0.1.0", &public).unwrap();
    assert!(!result.installed);
    assert!(result.message.contains("damaged"), "{}", result.message);
    assert_eq!(read(root, LAUNCHER_FILE), "launcher 0.1.0");
    assert_eq!(read(root, APP_FILE), "app 0.1.0");
    assert!(!has_pending_install(root));
    assert_eq!(staged_version(root), None);
}

#[test]
fn finds_the_install_folder_of_an_installed_app() {
    let install = installed_copy();
    let root = install.path();
    assert_eq!(install_dir_of(&root.join("bin/electron.exe")).as_deref(), Some(root));
    // A development build isn't in an install folder.
    assert_eq!(install_dir_of(&root.join("target/release/toolbox-native-gui.exe")), None);
    fs::remove_file(root.join(LAUNCHER_FILE)).unwrap();
    assert_eq!(install_dir_of(&root.join("bin/electron.exe")), None);
}

#[test]
fn launcher_lock_is_exclusive() {
    let install = installed_copy();
    let root = install.path();
    assert!(lock_launcher(root).is_none(), "no update folder yet");
    fs::create_dir_all(root.join("update")).unwrap();
    let first = lock_launcher(root).unwrap();
    assert!(lock_launcher(root).is_none());
    drop(first);
    assert!(lock_launcher(root).is_some());
}

#[test]
fn retries_a_stalled_response_body() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/archive", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        for n in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 1024];
            assert!(stream.read(&mut request).unwrap() > 0);
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\na").unwrap();
            if n == 0 {
                std::thread::sleep(Duration::from_millis(500));
            } else {
                stream.write_all(b"b").unwrap();
            }
        }
    });
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let client = reqwest::Client::builder()
            .no_proxy()
            .read_timeout(Duration::from_millis(200))
            .build().unwrap();
        let mut calls = 0;
        let bytes = retry_transfer(async || {
            calls += 1;
            let response = client.get(&url).send().await?;
            Ok(response.bytes().await?)
        }).await.unwrap();
        assert_eq!(calls, 2);
        assert_eq!(bytes.as_ref(), b"ab");
    });
    server.join().unwrap();
}

#[test]
fn release_notes_are_short_plain_text() {
    let body = "## Changes\n- **Faster** startup\n- Fix [latency](https://example.org)\n## Installation\nDownload the installer";
    let json = serde_json::json!({"tag_name":"v0.3.0","body":body}).to_string();
    let UpdateCheck::Available(r) = interpret("0.2.0", &json, "page", &[]).unwrap() else { panic!() };
    assert_eq!(r.notes, "Faster startup  •  Fix latency");
    assert!(release_summary("").contains("No summary"));
    assert!(release_summary(&"界".repeat(500)).chars().count() <= 240);
}

mod mod_files {
    use super::*;
    use crate::updates::packs::{self, Pack};

    /// A pack of two files, served by a stand-in for GitHub.
    fn pack(github: &FakeGitHub, version: &str) -> (Pack, String) {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("in/modules/some-mod");
        fs::create_dir_all(folder.join("data")).unwrap();
        fs::write(folder.join("data/big.gpk"), format!("effects {version}").repeat(500)).unwrap();
        fs::write(folder.join("list.json"), format!("[{version:?}]")).unwrap();
        fs::write(folder.join("config.json"), "{}").unwrap();
        let out = temp.path().join("out");
        let packs = packs::make(&temp.path().join("in"), &["some-mod".into()], &|path| path.ends_with("config.json"), &out).unwrap();
        let archive = fs::read(out.join("mod-some-mod.zip")).unwrap();
        github.files.lock().unwrap().insert(format!("/{version}/mod-some-mod.zip"), archive);
        (packs[0].clone(), format!("{}/{version}/mod-some-mod.zip", github.base))
    }
    fn big(root: &Path) -> String {
        fs::read_to_string(root.join("modules/some-mod/data/big.gpk")).unwrap_or_default()
    }

    #[test]
    fn a_pack_is_downloaded_checked_and_put_in_place() {
        let github = FakeGitHub::start();
        let (one, url) = pack(&github, "one");
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let settings = root.join("modules/some-mod/config.json");
        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        fs::write(&settings, "mine").unwrap();
        assert!(!one.is_ready(root));
        assert!(packs::place_pack(root, &one).is_err());
        let mut seen = (0, 0);
        packs::fetch(root, "0.4.0", &one, &url, &mut |done, total| seen = (done, total)).unwrap();
        assert_eq!(seen, (one.size, one.size));
        // Nothing changes for the mod until it is put in place.
        assert!(!one.is_ready(root) && big(root).is_empty());
        // Downloaded already: no second download.
        packs::fetch(root, "0.4.0", &one, &url, &mut |_, _| {}).unwrap();
        assert_eq!(github.requests.lock().unwrap().len(), 1);
        packs::place_pack(root, &one).unwrap();
        assert!(one.is_ready(root) && big(root).starts_with("effects one"));
        assert_eq!(fs::read_to_string(&settings).unwrap(), "mine");
        assert_eq!(fs::read_dir(root.join("update/mods")).unwrap().count(), 0);

        // A later version with other files: the old ones don't count anymore.
        let (two, url) = pack(&github, "two");
        assert!(one.is_ready(root) && !two.is_ready(root));
        packs::fetch(root, "0.4.1", &two, &url, &mut |_, _| {}).unwrap();
        packs::place_pack(root, &two).unwrap();
        assert!(two.is_ready(root) && !one.is_ready(root) && big(root).starts_with("effects two"));

        // Leaving frees the space and keeps the settings.
        two.delete_from(&root.join("modules/some-mod"));
        assert!(!two.is_ready(root) && !root.join("modules/some-mod/data").exists());
        assert_eq!(fs::read_to_string(&settings).unwrap(), "mine");
    }

    #[test]
    fn a_wrong_or_missing_pack_changes_nothing() {
        let github = FakeGitHub::start();
        let (one, url) = pack(&github, "one");
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let key = "/one/mod-some-mod.zip".to_owned();
        let good = github.files.lock().unwrap().remove(&key).unwrap();
        let error = packs::fetch(root, "0.4.0", &one, &url, &mut |_, _| {}).unwrap_err();
        assert!(error.to_string().contains("aren't on GitHub for version 0.4.0"), "{error:#}");
        let mut bad = good.clone();
        *bad.last_mut().unwrap() ^= 1;
        github.files.lock().unwrap().insert(key, bad);
        assert!(packs::fetch(root, "0.4.0", &one, &url, &mut |_, _| {}).is_err());
        assert!(!root.join("modules").exists() && !root.join("update/mods/some-mod").exists());
        // A copy placed by hand is used instead, but only the right one.
        let local = root.join(packs::LOCAL_FOLDER);
        fs::create_dir_all(&local).unwrap();
        fs::write(local.join(&one.archive), &good).unwrap();
        let before = github.requests.lock().unwrap().len();
        packs::fetch(root, "0.4.0", &one, &url, &mut |_, _| {}).unwrap();
        assert_eq!(github.requests.lock().unwrap().len(), before);
        // Damaged after the download: refused before anything is replaced.
        fs::create_dir_all(root.join("modules/some-mod/data")).unwrap();
        fs::write(root.join("modules/some-mod/data/big.gpk"), "old").unwrap();
        fs::write(root.join("update/mods/some-mod/list.json"), "[\"bad\"]").unwrap();
        assert!(packs::place_pack(root, &one).is_err());
        assert_eq!(big(root), "old");
    }

    #[cfg(windows)]
    #[test]
    fn a_file_in_use_waits_and_the_next_try_continues() {
        use std::os::windows::fs::OpenOptionsExt;
        let github = FakeGitHub::start();
        let (one, url) = pack(&github, "one");
        let (two, next) = pack(&github, "two");
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        packs::fetch(root, "0.4.0", &one, &url, &mut |_, _| {}).unwrap();
        packs::place_pack(root, &one).unwrap();
        packs::fetch(root, "0.4.1", &two, &next, &mut |_, _| {}).unwrap();
        // The game reads the second file.
        let game = fs::OpenOptions::new().read(true).share_mode(1).open(root.join("modules/some-mod/list.json")).unwrap();
        let error = packs::place_pack(root, &two).unwrap_err();
        assert!(error.to_string().contains("Close TERA"), "{error:#}");
        assert!(!one.is_ready(root) && !two.is_ready(root));
        drop(game);
        let asked = github.requests.lock().unwrap().len();
        packs::fetch(root, "0.4.1", &two, &next, &mut |_, _| {}).unwrap();
        assert_eq!(github.requests.lock().unwrap().len(), asked, "nothing is downloaded twice");
        packs::place_pack(root, &two).unwrap();
        assert!(two.is_ready(root));
    }
}
