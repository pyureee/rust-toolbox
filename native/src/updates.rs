//! Updates from GitHub releases. The app asks GitHub for the newest release,
//! downloads its signed package in the background and stages it under
//! `update/` in the install folder. The launcher (`Rust Toolbox.exe`) installs
//! it the next time it starts, before the app runs, and puts the old files
//! back if the new version never finishes starting. Only the files a release
//! lists are replaced: settings, mod configs and logs are never touched.
//! Only a beta is offered newer betas.
//!
//! A release offers an automatic update by attaching the three files that
//! `toolbox-native update-package` makes ([`PACKAGE_ARCHIVE`],
//! [`PACKAGE_MANIFEST`], [`PACKAGE_SIGNATURE`]). The file list is signed with
//! the private half of [`UPDATE_PUBLIC_KEY`]; nothing unsigned is installed.
use anyhow::{bail, Context, Result};
use std::{cmp::Ordering, time::Duration};

mod install;
mod manifest;
pub mod packs;
pub mod plugins;
mod stage;

// Retry transport failures only. Never retry invalid signatures, sizes, hashes,
// local filesystem failures or permanent HTTP errors.
async fn retry_transfer<T>(mut attempt: impl AsyncFnMut() -> Result<T>) -> Result<T> {
    const ATTEMPTS: u32 = 3;
    for n in 1..=ATTEMPTS {
        let err = match attempt().await {
            Ok(value) => return Ok(value),
            Err(err) => err,
        };
        let transient = err.downcast_ref::<reqwest::Error>().is_some_and(|e| {
            e.is_timeout() || e.is_connect() || e.is_body() || e.is_decode()
                || e.status().is_some_and(|s| matches!(s.as_u16(), 408 | 500 | 502 | 503 | 504))
        }) || err.is::<IncompleteTransfer>();
        if !transient {
            return Err(err);
        }
        if n == ATTEMPTS {
            return Err(err).context("Update transfer failed after 3 attempts");
        }
        tokio::time::sleep(Duration::from_secs(n.into())).await;
    }
    unreachable!()
}

#[derive(Debug)]
struct IncompleteTransfer;
impl std::fmt::Display for IncompleteTransfer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The update download was cut off. Try again")
    }
}
impl std::error::Error for IncompleteTransfer {}


pub use install::{
    apply_staged, confirm_started, has_pending_install, install_dir_of, lock_launcher, rollback,
    skipped_version, staged_version, take_result, tidy, InstallResult, APP_FILE, LAUNCHER_FILE,
};
pub use manifest::{
    generate_key, make_archive, make_package, public_key_of, sign_archive, PackageSummary, PACKAGE_ARCHIVE,
    PACKAGE_MANIFEST, PACKAGE_SIGNATURE,
};
pub use stage::download_and_stage;

/// Where Rust Toolbox releases are published: the GitHub repository's page,
/// for example `https://github.com/OWNER/REPO`. Put it in the last quotes.
///
/// Empty until that repository exists. While it is empty, Check for updates
/// says updates aren't set up yet and contacts nothing.
pub const RELEASES_REPOSITORY: &str =
    build_setting(option_env!("RUST_TOOLBOX_RELEASES_REPOSITORY"), "https://github.com/pyureee/rust-toolbox");

/// The public half of the release signing key, in base64, as printed by
/// `toolbox-native update-keygen`. Put it in the last quotes. Empty until a
/// key exists: releases can still be found, but this copy won't install them.
pub const UPDATE_PUBLIC_KEY: &str =
    build_setting(option_env!("RUST_TOOLBOX_UPDATE_PUBLIC_KEY"), "Bwf8+7UEC68lwdhhvLWdzeZlhcW1gxT+yvGHPEHJHZM=");

const GITHUB_API: &str = build_setting(option_env!("RUST_TOOLBOX_GITHUB_API"), "https://api.github.com");

/// The value written here, unless the build sets its environment variable
/// (release automation and local end-to-end tests do).
const fn build_setting(from_build: Option<&'static str>, written: &'static str) -> &'static str {
    match from_build {
        Some(value) => value,
        None => written,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum UpdateCheck {
    /// This build has no releases repository set.
    NotConfigured,
    /// The running version is the newest release, or newer than it.
    UpToDate { latest: String },
    /// A newer release is published.
    Available(Release),
}

/// A newer release, as GitHub describes it. Nothing here is trusted for
/// installing: the package's own signature is checked when it downloads.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Release {
    pub latest: String,
    /// Its GitHub release page.
    pub page: String,
    pub notes: String,
    package: Option<PackageLinks>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct PackageLinks {
    manifest: String,
    signature: String,
    archive: String,
}

impl Release {
    /// Whether the release attached an automatic-update package.
    pub fn has_package(&self) -> bool {
        self.package.is_some()
    }

    /// Whether every attached package link stays on `https://github.com/`.
    pub fn has_trusted_links(&self) -> bool {
        self.package.as_ref().is_some_and(|links| {
            [&links.manifest, &links.signature, &links.archive]
                .iter()
                .all(|url| url.starts_with("https://github.com/"))
        })
    }
}

/// Whether this build can install updates by itself: it knows where releases
/// are and has the key that checks them.
pub fn installs_updates() -> bool {
    !RELEASES_REPOSITORY.trim().is_empty() && !UPDATE_PUBLIC_KEY.trim().is_empty()
}

/// Parse cached GitHub metadata without contacting the release or any assets.
pub fn parse_release_metadata(current: &str, body: &str) -> Result<UpdateCheck> {
    let (owner, name) = repository_path(RELEASES_REPOSITORY)?;
    let page = format!("https://github.com/{owner}/{name}/releases/latest");
    interpret(current, body, &page, &["https://github.com/"])
}

/// Checks [`RELEASES_REPOSITORY`] for a release newer than `current`. Only a
/// pre-release is offered other pre-releases.
/// Runs synchronously, including any retries. Call it off the UI thread.
pub fn check(current: &str) -> Result<UpdateCheck> {
    check_repository(current, RELEASES_REPOSITORY, GITHUB_API)
}

/// [`check`] against any repository and GitHub API address (tests use a
/// loopback server).
pub fn check_repository(current: &str, repository: &str, api: &str) -> Result<UpdateCheck> {
    if repository.trim().is_empty() {
        return Ok(UpdateCheck::NotConfigured);
    }
    let (owner, name) = repository_path(repository)?;
    let api = api.trim_end_matches('/');
    // GitHub's "latest" is never a pre-release, so those look through the list instead.
    let beta = parse_version(current).is_some_and(|version| !version.label.is_empty());
    let (list, seconds) = if beta { ("?per_page=30", 60) } else { ("/latest", 20) }; // The list is much bigger.
    let url = format!("{api}/repos/{owner}/{name}/releases{list}");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (status, body) = runtime.block_on(async {
        let client = reqwest::Client::builder()
            .no_hickory_dns()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(seconds))
            .build()?;
        retry_transfer(async || {
            let response = client
                .get(&url)
                // GitHub rejects API requests without a user agent.
                .header(reqwest::header::USER_AGENT, format!("Rust-Toolbox/{current}"))
                .header(reqwest::header::ACCEPT, "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28")
                .send()
                .await
                .context("Couldn't reach GitHub")?;
            if matches!(response.status().as_u16(), 408 | 500 | 502 | 503 | 504) {
                response.error_for_status_ref()?;
            }
            let status = response.status().as_u16();
            let body = response.text().await.context("GitHub's answer was cut off")?;
            anyhow::Ok((status, body))
        }).await
    })?;
    let missing = || format!("No published release was found at github.com/{owner}/{name}");
    match status {
        200 => {}
        // GitHub answers 404 both for a repository without releases and for
        // one that doesn't exist or isn't public.
        404 => bail!(missing()),
        403 | 429 => bail!("GitHub is limiting update checks right now. Try again later"),
        code => bail!("GitHub answered with HTTP {code}"),
    }
    let page = format!("https://github.com/{owner}/{name}/releases");
    let trusted = ["https://github.com/", api];
    if beta {
        return offer(current, newest(&body)?.with_context(missing)?, &page, &trusted);
    }
    interpret(current, &body, &format!("{page}/latest"), &trusted)
}

#[derive(serde::Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

#[derive(serde::Deserialize)]
struct GitHubRelease {
    tag_name: String,
    body: Option<String>,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

/// The highest version in GitHub's list of releases. Drafts and releases that
/// aren't app versions (such as `mods`) don't count.
fn newest(body: &str) -> Result<Option<GitHubRelease>> {
    let releases: Vec<GitHubRelease> =
        serde_json::from_str(body).context("GitHub's answer wasn't a list of releases")?;
    Ok(releases
        .into_iter()
        .filter(|release| !release.draft)
        .filter_map(|release| Some((parse_version(&release.tag_name)?, release)))
        .max_by(|(a, _), (b, _)| compare(a, b))
        .map(|(_, release)| release))
}

/// Reads GitHub's answer about one release.
fn interpret(current: &str, body: &str, fallback_page: &str, trusted: &[&str]) -> Result<UpdateCheck> {
    let release = serde_json::from_str(body).context("GitHub's answer wasn't a release")?;
    offer(current, release, fallback_page, trusted)
}

/// Offers `release` if it is newer than `current`. Download links are only
/// taken from `trusted` addresses.
fn offer(current: &str, release: GitHubRelease, fallback_page: &str, trusted: &[&str]) -> Result<UpdateCheck> {
    let tag = release.tag_name.trim();
    let newer = is_newer(tag, current)
        .with_context(|| format!("Can't read the version of release {tag:?}"))?;
    let latest = strip_v(tag).to_owned();
    if !newer {
        return Ok(UpdateCheck::UpToDate { latest });
    }
    // Only ever open a GitHub page from the button, whatever the answer says.
    let page = if release.html_url.starts_with("https://github.com/") {
        release.html_url
    } else {
        fallback_page.to_owned()
    };
    let link = |name: &str| {
        release
            .assets
            .iter()
            .find(|asset| asset.name == name)
            .map(|asset| asset.browser_download_url.clone())
            .filter(|url| trusted.iter().any(|prefix| url.starts_with(prefix)))
    };
    let package = match (link(PACKAGE_MANIFEST), link(PACKAGE_SIGNATURE), link(PACKAGE_ARCHIVE)) {
        (Some(manifest), Some(signature), Some(archive)) => Some(PackageLinks {
            manifest,
            signature,
            archive,
        }),
        _ => None,
    };
    let notes = release_summary(release.body.as_deref().unwrap_or_default());
    Ok(UpdateCheck::Available(Release { latest, page, notes, package }))
}

// Render a bounded plain-text excerpt. Only the validated release page is clickable.
fn release_summary(body: &str) -> String {
    let mut items = Vec::new();
    let mut code = false;
    for line in body.lines().map(str::trim) {
        if line.starts_with("~~~") || line.starts_with("```") {
            code = !code;
            continue;
        }
        if code || line.is_empty() || line.starts_with(['<', '!', '|']) {
            continue;
        }
        if line.starts_with('#') {
            let section = line.trim_start_matches('#').trim().to_ascii_lowercase();
            if matches!(section.as_str(), "installation" | "downloads" | "how to install" | "full changelog") {
                break;
            }
            continue;
        }
        let line = line.trim_start_matches(['-', '*', '+', '>', ' ']);
        let mut plain = String::new();
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            match ch {
                ']' if chars.peek() == Some(&'(') => {
                    for next in chars.by_ref() {
                        if next == ')' { break; }
                    }
                }
                '[' | ']' | '*' | '`' => {}
                _ if !ch.is_control() => plain.push(ch),
                _ => {}
            }
        }
        let text = plain.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() || text.starts_with("http") || text.starts_with("Full Changelog") {
            continue;
        }
        items.push(text);
        if items.len() == 3 { break; }
    }
    let text = items.join("  •  ");
    if text.is_empty() {
        return "No summary was provided. See the release page for details.".into();
    }
    if text.chars().count() <= 240 { return text; }
    let short = text.chars().take(239).collect::<String>();
    let end = short.rfind(' ').filter(|&pos| pos > 160).unwrap_or(short.len());
    format!("{}…", short[..end].trim_end_matches([' ', '•']))
}

/// Accepts `https://github.com/OWNER/REPO`, with or without a trailing
/// `/releases`, `.git` or slash, or just `OWNER/REPO`.
fn repository_path(link: &str) -> Result<(String, String)> {
    let mut rest = link.trim().trim_end_matches('/');
    for prefix in ["https://github.com/", "http://github.com/", "github.com/"] {
        if let Some(stripped) = rest.strip_prefix(prefix) {
            rest = stripped;
            break;
        }
    }
    for suffix in ["/releases/latest", "/releases", ".git"] {
        rest = rest.strip_suffix(suffix).unwrap_or(rest);
    }
    let valid = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    let mut parts = rest.split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(owner), Some(name), None) if valid(owner) && valid(name) => {
            Ok((owner.to_owned(), name.to_owned()))
        }
        _ => bail!("The releases repository should look like https://github.com/OWNER/REPO, not {link:?}"),
    }
}

fn strip_v(version: &str) -> &str {
    version.strip_prefix(['v', 'V']).unwrap_or(version)
}

/// Whether release tag `latest` is a newer version than `current`, or `None`
/// if either isn't a dotted version number such as `v1.2.3`.
pub fn is_newer(latest: &str, current: &str) -> Option<bool> {
    Some(compare(&parse_version(latest)?, &parse_version(current)?) == Ordering::Greater)
}

struct Version {
    numbers: Vec<u64>,
    /// The parts of `beta.1`. Empty for a final version.
    label: Vec<LabelPart>,
}

/// In SemVer's order: numbers come before words.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum LabelPart {
    Number(u64),
    Word(String),
}

fn parse_version(text: &str) -> Option<Version> {
    let text = strip_v(text.trim());
    let text = text.split('+').next().unwrap_or(text);
    let (core, label) = text.split_once('-').unwrap_or((text, ""));
    let numbers = core
        .split('.')
        .map(|part| part.parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    let label = label
        .split('.')
        .filter(|part| !part.is_empty())
        .map(|part| part.parse().map_or_else(|_| LabelPart::Word(part.into()), LabelPart::Number))
        .collect();
    Some(Version { numbers, label })
}

fn compare(a: &Version, b: &Version) -> Ordering {
    let len = a.numbers.len().max(b.numbers.len());
    for at in 0..len {
        let order = a.numbers.get(at).unwrap_or(&0).cmp(b.numbers.get(at).unwrap_or(&0));
        if order != Ordering::Equal {
            return order;
        }
    }
    // 1.2.0-beta comes before 1.2.0, and beta before beta.1.
    let is_final = |version: &Version| version.label.is_empty();
    is_final(a).cmp(&is_final(b)).then_with(|| a.label.cmp(&b.label))
}

#[cfg(test)]
mod tests;
