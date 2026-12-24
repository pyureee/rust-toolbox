//! Downloading a release's signed package and staging it in `update/staged`,
//! ready for the launcher to install the next time it starts.
use super::{
    install,
    manifest::{copy_hashed, under, Blob, Manifest, MAX_ARCHIVE_BYTES, PACKAGE_ARCHIVE, PACKAGE_MANIFEST, PACKAGE_SIGNATURE},
    Release,
};
use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::Path, time::Duration};

/// Downloads `release`, checks its signature and every file, and stages it.
/// Returns the staged version. `progress` gets (bytes so far, total bytes).
/// Blocks while downloading, so call it off the UI thread.
pub fn download_and_stage(
    install: &Path,
    current: &str,
    release: &Release,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<String> {
    ensure!(
        release.has_trusted_links(),
        "This release has no trusted GitHub update package. Download it from the releases page"
    );
    stage_with(install, current, release, super::UPDATE_PUBLIC_KEY, progress)
}

pub(super) fn stage_with(
    install: &Path,
    current: &str,
    release: &Release,
    public_key: &str,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<String> {
    ensure!(
        !public_key.trim().is_empty(),
        "This copy has no update signing key, so it can't install updates by itself"
    );
    let links = release
        .package
        .as_ref()
        .context("This release has no update package. Download it from the releases page")?;
    let update = install::update_dir(install);
    fs::create_dir_all(&update)?;
    let incoming = tempfile::Builder::new()
        .prefix("incoming-")
        .tempdir_in(&update)
        .context("Couldn't make a folder for the download")?;
    let archive = incoming.path().join(PACKAGE_ARCHIVE);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (bytes, signature, manifest) = runtime.block_on(async {
        let client = reqwest::Client::builder()
            .no_hickory_dns()
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(30))
            .build()?;
        let bytes = super::retry_transfer(async || fetch_small(&client, &links.manifest, current, 1 << 20).await).await?;
        let signature = super::retry_transfer(async || fetch_small(&client, &links.signature, current, 4096).await).await?;
        let signature = String::from_utf8(signature).context("The update's signature is unreadable")?;
        let manifest = Manifest::verify(&bytes, &signature, public_key)?;
        ensure!(
            super::is_newer(&manifest.version, current) == Some(true),
            "The update package is version {}, which isn't newer than {current}",
            manifest.version
        );
        ensure!(
            manifest.version == release.latest,
            "The signed version differs from the selected release. Check for updates again"
        );
        let mut transfer = DownloadState::default();
        super::retry_transfer(async || {
            download(&client, &links.archive, current, &archive, &manifest.archive, &mut transfer, progress).await
        }).await?;
        anyhow::Ok((bytes, signature, manifest))
    })?;
    extract(&archive, &manifest.files, &incoming.path().join(install::STAGED_FILES), true)?;
    fs::remove_file(&archive)?;
    fs::write(incoming.path().join(PACKAGE_MANIFEST), &bytes)?;
    fs::write(incoming.path().join(PACKAGE_SIGNATURE), &signature)?;
    let staged = install::staged_dir(install);
    install::discard(install, &staged)?;
    let kept = incoming.keep();
    if let Err(error) = fs::rename(&kept, &staged) {
        let _ = fs::remove_dir_all(&kept);
        return Err(error).context("Couldn't stage the update");
    }
    install::clear_skipped(install);
    Ok(manifest.version)
}

/// Downloads one archive, checked against `expected`. Blocks until it is done.
pub(super) fn download_archive(
    url: &str,
    current: &str,
    path: &Path,
    expected: &Blob,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let client = reqwest::Client::builder()
            .no_hickory_dns()
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(30))
            .build()?;
        let mut transfer = DownloadState::default();
        super::retry_transfer(async || {
            download(&client, url, current, path, expected, &mut transfer, progress).await
        }).await
    })
}

/// A small file, in memory.
pub(super) fn download_small(url: &str, current: &str, limit: usize) -> Result<Vec<u8>> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let client = reqwest::Client::builder()
            .no_hickory_dns()
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(30))
            .build()?;
        super::retry_transfer(async || fetch_small(&client, url, current, limit).await).await
    })
}

fn request(client: &reqwest::Client, url: &str, current: &str) -> reqwest::RequestBuilder {
    client
        .get(url)
        .header(reqwest::header::USER_AGENT, format!("Rust-Toolbox/{current}"))
        .header(reqwest::header::ACCEPT, "application/octet-stream")
}

async fn fetch_small(client: &reqwest::Client, url: &str, current: &str, limit: usize) -> Result<Vec<u8>> {
    let mut response = request(client, url, current)
        .send()
        .await
        .context("Couldn't download the update")?
        .error_for_status()
        .context("Couldn't download the update")?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(body.len() + chunk.len() <= limit, "An update file is unexpectedly large");
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[derive(Default)]
struct DownloadState {
    file: Option<fs::File>,
    hasher: Sha256,
    done: u64,
    etag: Option<String>,
}

impl DownloadState {
    fn reset(&mut self) {
        self.file = None;
        self.hasher = Sha256::new();
        self.done = 0;
        self.etag = None;
    }
}

fn matches_content_range(header: &str, start: u64, total: u64) -> bool {
    let Some(rest) = header.trim().strip_prefix("bytes ") else {
        return false;
    };
    let Some((range, size)) = rest.split_once('/') else {
        return false;
    };
    let Some((from, to)) = range.split_once('-') else {
        return false;
    };
    let (Ok(from), Ok(to), Ok(size)) = (from.parse::<u64>(), to.parse::<u64>(), size.parse::<u64>()) else {
        return false;
    };
    from == start && size == total && to >= from && to < total
}

async fn download(
    client: &reqwest::Client,
    url: &str,
    current: &str,
    path: &Path,
    expected: &Blob,
    state: &mut DownloadState,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    ensure!(expected.size <= MAX_ARCHIVE_BYTES, "The update package is too large");
    let mut req = request(client, url, current);
    if state.done > 0 && state.file.is_some() {
        req = req.header(reqwest::header::RANGE, format!("bytes={}-", state.done));
        if let Some(etag) = &state.etag {
            req = req.header(reqwest::header::IF_RANGE, etag);
        }
    }
    let response = req
        .send()
        .await
        .context("Couldn't download the update")?;
    if response.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        state.reset();
        bail!(super::IncompleteTransfer);
    }
    let mut response = response
        .error_for_status()
        .context("Couldn't download the update")?;
    let resuming = state.done > 0
        && state.file.is_some()
        && response.status() == reqwest::StatusCode::PARTIAL_CONTENT
        && response
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| matches_content_range(value, state.done, expected.size));
    if response.status() == reqwest::StatusCode::PARTIAL_CONTENT && !resuming {
        state.reset();
        bail!(super::IncompleteTransfer);
    }
    if !resuming {
        // Fresh attempt (or server answered 200 OK instead of 206): restart cleanly from byte 0.
        state.reset();
        state.etag = response
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|value| value.to_str().ok())
            .filter(|tag| !tag.starts_with("W/"))
            .map(str::to_owned);
        state.file = Some(fs::File::create(path)?);
        progress(0, expected.size);
    }
    let file = state.file.as_mut().context("Missing download file")?;
    while let Some(chunk) = response.chunk().await.context("The update download stopped. Try again")? {
        state.done += chunk.len() as u64;
        ensure!(state.done <= expected.size, "The update download is larger than its file list says");
        state.hasher.update(&chunk);
        file.write_all(&chunk)?;
        progress(state.done, expected.size);
    }
    ensure!(state.done == expected.size, super::IncompleteTransfer);
    ensure!(
        super::manifest::hex(&state.hasher.clone().finalize()) == expected.sha256,
        "The update download is damaged. Try again"
    );
    file.sync_all()?;
    Ok(())
}

/// Unpacks only the listed files, checking each one.
pub(super) fn extract(archive: &Path, files: &[Blob], into: &Path, flush: bool) -> Result<()> {
    let mut zip = zip::ZipArchive::new(fs::File::open(archive)?)
        .context("The update package isn't a readable zip")?;
    for entry in files {
        let mut source = match zip.by_name(&entry.path) {
            Ok(source) => source,
            Err(_) => bail!("The update package is missing {}", entry.path),
        };
        let target = under(into, &entry.path);
        fs::create_dir_all(target.parent().context("No folder")?)?;
        let mut out = fs::File::create(&target)?;
        let (size, sha256) = copy_hashed(&mut std::io::Read::take(&mut source, entry.size + 1), &mut out)?;
        ensure!(
            size == entry.size && sha256 == entry.sha256,
            "{} in the update package is damaged",
            entry.path
        );
        if flush {
            out.sync_all()?;
        }
    }
    Ok(())
}
