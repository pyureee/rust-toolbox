//! The signed list of files in an update package, the rules for which paths an
//! update may write, and making packages.
use anyhow::{anyhow, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

/// The three files a GitHub release attaches for automatic updates.
pub const PACKAGE_ARCHIVE: &str = "rust-toolbox-update.zip";
pub const PACKAGE_MANIFEST: &str = "rust-toolbox-update.json";
pub const PACKAGE_SIGNATURE: &str = "rust-toolbox-update.json.sig";

const FORMAT: u32 = 1;
const MAX_FILES: usize = 10_000;
pub(super) const MAX_ARCHIVE_BYTES: u64 = 1 << 30;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Manifest {
    pub format: u32,
    pub version: String,
    pub archive: Blob,
    pub files: Vec<Blob>,
}

/// One file: the archive itself (`path` empty) or a file it installs.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Blob {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

impl Manifest {
    /// Checks the signature over the exact manifest bytes, then what it lists.
    pub fn verify(bytes: &[u8], signature: &str, public_key: &str) -> Result<Self> {
        verify_signature(bytes, signature, public_key)?;
        let manifest: Manifest =
            serde_json::from_slice(bytes).context("The update's file list is unreadable")?;
        manifest.validate()?;
        Ok(manifest)
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.format == FORMAT,
            "This update needs a newer Rust Toolbox. Download it from the releases page"
        );
        ensure!(
            super::parse_version(&self.version).is_some(),
            "The update's version {:?} is unreadable",
            self.version
        );
        ensure!(
            !self.files.is_empty() && self.files.len() <= MAX_FILES,
            "The update lists {} files",
            self.files.len()
        );
        ensure!(
            self.archive.size <= MAX_ARCHIVE_BYTES && is_sha256(&self.archive.sha256),
            "The update's package details are invalid"
        );
        let mut seen = HashSet::new();
        for file in &self.files {
            check_path(&file.path)?;
            ensure!(is_sha256(&file.sha256), "The update's checksum for {} is invalid", file.path);
            ensure!(
                seen.insert(file.path.to_ascii_lowercase()),
                "The update lists {} twice",
                file.path
            );
        }
        // A file can't also be a folder another listed file goes in.
        for file in &self.files {
            let lower = file.path.to_ascii_lowercase();
            let mut parent = lower.as_str();
            while let Some((folder, _)) = parent.rsplit_once('/') {
                ensure!(!seen.contains(folder), "The update lists {folder} as both a file and a folder");
                parent = folder;
            }
        }
        Ok(())
    }
}

pub(super) fn verify_signature(bytes: &[u8], signature: &str, public_key: &str) -> Result<()> {
    let key = STANDARD
        .decode(public_key.trim())
        .ok()
        .filter(|key| key.len() == 32)
        .context("The update signing key built into this copy is invalid")?;
    let signature = STANDARD
        .decode(signature.trim())
        .map_err(|_| anyhow!("The update's signature is unreadable, so it was not installed"))?;
    UnparsedPublicKey::new(&ED25519, &key)
        .verify(bytes, &signature)
        .map_err(|_| anyhow!("The update's signature doesn't match, so it was not installed"))
}
pub(super) fn sign(bytes: &[u8], private_key: &str) -> Result<String> {
    Ok(STANDARD.encode(key_pair(private_key)?.sign(bytes).as_ref()))
}

/// Whether an update may write `path`, given relative to the install folder
/// with `/` between parts. Settings and logs stay the user's: an update never
/// writes a top-level .json file, a config.json or settings.json, a .lock
/// file, or anything in logs/, update/ or plugins/ (downloaded mods).
pub(super) fn check_path(path: &str) -> Result<()> {
    let parts: Vec<&str> = path.split('/').collect();
    let reserved = |part: &str| {
        let stem = part.split('.').next().unwrap_or_default().to_ascii_uppercase();
        matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.as_bytes()[3].is_ascii_digit())
    };
    let safe = parts.iter().all(|part| {
        !part.is_empty()
            && *part != "."
            && *part != ".."
            && !part.ends_with(['.', ' '])
            && !part
                .chars()
                .any(|c| c.is_control() || matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
            && !reserved(part)
    });
    ensure!(safe, "The update lists an unsafe file path: {path:?}");
    let name = parts[parts.len() - 1].to_ascii_lowercase();
    let first = parts[0].to_ascii_lowercase();
    let protected = (parts.len() == 1 && name.ends_with(".json"))
        || matches!(name.as_str(), "config.json" | "settings.json")
        || name.ends_with(".lock")
        || matches!(first.as_str(), "logs" | "update" | "plugins");
    ensure!(
        !protected,
        "The update lists {path}, a settings or log file that updates never replace"
    );
    Ok(())
}

/// `bin/electron.exe` as a path under `root`.
pub(super) fn under(root: &Path, path: &str) -> PathBuf {
    path.split('/').fold(root.to_path_buf(), |path, part| path.join(part))
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Copies `reader` to `writer`, returning the size and SHA-256 of what it copied.
pub(super) fn copy_hashed(reader: &mut impl Read, writer: &mut impl Write) -> io::Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 16];
    let mut size = 0;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            return Ok((size, hex(&hasher.finalize())));
        }
        hasher.update(&buffer[..read]);
        writer.write_all(&buffer[..read])?;
        size += read as u64;
    }
}

pub(super) fn file_hash(path: &Path) -> io::Result<(u64, String)> {
    copy_hashed(&mut fs::File::open(path)?, &mut io::sink())
}

/// A new signing key: the private key (keep it secret; it signs packages) and
/// the public key (for `UPDATE_PUBLIC_KEY`), both base64.
pub fn generate_key() -> Result<(String, String)> {
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
        .map_err(|_| anyhow!("Couldn't generate a signing key"))?;
    let public = public_key_of(&STANDARD.encode(pkcs8.as_ref()))?;
    Ok((STANDARD.encode(pkcs8.as_ref()), public))
}

/// The public key belonging to a private key from [`generate_key`].
pub fn public_key_of(private_key: &str) -> Result<String> {
    Ok(STANDARD.encode(key_pair(private_key)?.public_key().as_ref()))
}

fn key_pair(private_key: &str) -> Result<Ed25519KeyPair> {
    let bytes = STANDARD
        .decode(private_key.trim())
        .map_err(|_| anyhow!("The private signing key isn't valid base64"))?;
    Ed25519KeyPair::from_pkcs8(&bytes).map_err(|_| anyhow!("The private signing key is invalid"))
}

/// What [`make_package`] or [`sign_archive`] wrote.
#[derive(Debug)]
pub struct PackageSummary {
    pub version: String,
    pub files: Vec<String>,
    pub archive_bytes: u64,
    pub public_key: String,
}

/// Packs every file in `from` (laid out like the install folder) into the
/// three release files in `out`, signed with `private_key`.
pub fn make_package(from: &Path, version: &str, private_key: &str, out: &Path) -> Result<PackageSummary> {
    sign_archive(&make_archive(from, out)?, version, private_key, out)
}

/// The part of [`make_package`] that needs no key, so that GitHub can do it: the archive.
pub fn make_archive(from: &Path, out: &Path) -> Result<PathBuf> {
    let mut paths = Vec::new();
    collect(from, String::new(), &mut paths)?;
    paths.sort();
    ensure!(!paths.is_empty(), "{} has no files to package", from.display());
    for path in &paths {
        check_path(path)?;
    }
    ensure!(
        !out.exists() || fs::read_dir(out)?.next().is_none(),
        "Choose a new or empty output folder, not {}",
        out.display()
    );
    fs::create_dir_all(out)?;
    let archive_path = out.join(PACKAGE_ARCHIVE);
    let mut zip = zip::ZipWriter::new(fs::File::create(&archive_path)?);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    for path in &paths {
        zip.start_file(path.as_str(), options)?;
        io::copy(&mut fs::File::open(under(from, path))?, &mut zip)?;
    }
    zip.finish()?.sync_all()?;
    Ok(archive_path)
}

/// The part of [`make_package`] that needs the key: the signed list of what is in `archive`,
/// which isn't changed. Both files go to `out`.
pub fn sign_archive(archive: &Path, version: &str, private_key: &str, out: &Path) -> Result<PackageSummary> {
    ensure!(
        super::parse_version(version).is_some(),
        "Use a version like 0.2.0, not {version:?}"
    );
    let pair = key_pair(private_key)?;
    let mut zip = zip::ZipArchive::new(fs::File::open(archive).with_context(|| format!("Opening {}", archive.display()))?)?;
    let mut files = Vec::with_capacity(zip.len());
    for at in 0..zip.len() {
        let mut entry = zip.by_index(at)?;
        let path = entry.name()?.into_owned();
        ensure!(entry.is_file(), "{path} in the archive isn't a file");
        let (size, sha256) = copy_hashed(&mut entry, &mut io::sink())?;
        files.push(Blob { path, size, sha256 });
    }
    let (size, sha256) = file_hash(archive)?;
    let manifest = Manifest {
        format: FORMAT,
        version: version.trim().trim_start_matches(['v', 'V']).to_owned(),
        archive: Blob { path: String::new(), size, sha256 },
        files,
    };
    let bytes = serde_json::to_vec_pretty(&manifest)?;
    let signature = STANDARD.encode(pair.sign(&bytes).as_ref());
    let public_key = STANDARD.encode(pair.public_key().as_ref());
    // Read it back exactly as an install will.
    Manifest::verify(&bytes, &signature, &public_key)?;
    fs::create_dir_all(out)?;
    fs::write(out.join(PACKAGE_MANIFEST), &bytes)?;
    fs::write(out.join(PACKAGE_SIGNATURE), format!("{signature}\n"))?;
    Ok(PackageSummary {
        version: manifest.version,
        files: manifest.files.into_iter().map(|file| file.path).collect(),
        archive_bytes: size,
        public_key,
    })
}

pub(super) fn collect(folder: &Path, prefix: String, paths: &mut Vec<String>) -> Result<()> {
    for entry in fs::read_dir(folder).with_context(|| format!("Reading {}", folder.display()))? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|name| anyhow!("{name:?} isn't a valid file name"))?;
        let path = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
        let kind = entry.file_type()?;
        ensure!(!kind.is_symlink(), "{path} is a link; package real files only");
        if kind.is_dir() {
            collect(&entry.path(), path, paths)?;
        } else {
            paths.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protects_settings_logs_and_unsafe_paths() {
        for path in [
            "Rust Toolbox.exe",
            "bin/electron.exe",
            "bin/tera-client-interface-64.dll",
            "data/data.json",
            "modules/shinra-meter-asura/resources/data/skills.tsv",
            "README.md",
        ] {
            check_path(path).unwrap();
        }
        for path in [
            "profile.json",
            "fast-connect.json",
            "modules/afker/config.json",
            "modules/x/SETTINGS.JSON",
            "logs/today.log",
            "update/staged/x",
            "native.lock",
            "../outside.exe",
            "bin/../../outside.exe",
            "/bin/electron.exe",
            "bin//electron.exe",
            "bin\\electron.exe",
            "C:/Windows/x.dll",
            "bin/electron.exe:stream",
            "bin/con.txt",
            "bin/trailing.",
            "",
        ] {
            assert!(check_path(path).is_err(), "{path:?}");
        }
    }

    fn manifest(files: Vec<Blob>) -> Manifest {
        Manifest {
            format: FORMAT,
            version: "1.0.0".into(),
            archive: Blob { path: String::new(), size: 1, sha256: "0".repeat(64) },
            files,
        }
    }

    fn file(path: &str) -> Blob {
        Blob { path: path.into(), size: 1, sha256: "0".repeat(64) }
    }

    #[test]
    fn rejects_duplicate_and_overlapping_files() {
        manifest(vec![file("bin/a.exe"), file("bin/b.exe")]).validate().unwrap();
        assert!(manifest(vec![file("bin/a.exe"), file("BIN/A.exe")]).validate().is_err());
        assert!(manifest(vec![file("bin"), file("bin/a.exe")]).validate().is_err());
        assert!(manifest(vec![]).validate().is_err());
    }

    #[test]
    fn signatures_bind_the_exact_manifest_and_key() {
        let (private, public) = generate_key().unwrap();
        assert_eq!(public_key_of(&private).unwrap(), public);
        let bytes = serde_json::to_vec(&manifest(vec![file("bin/a.exe")])).unwrap();
        let pair = key_pair(&private).unwrap();
        let signature = STANDARD.encode(pair.sign(&bytes).as_ref());
        Manifest::verify(&bytes, &signature, &public).unwrap();

        let mut tampered = bytes.clone();
        let at = tampered.iter().position(|b| *b == b'1').unwrap();
        tampered[at] = b'9';
        assert!(Manifest::verify(&tampered, &signature, &public).is_err());
        let (_, other) = generate_key().unwrap();
        assert!(Manifest::verify(&bytes, &signature, &other).is_err());
        assert!(Manifest::verify(&bytes, "not base64!", &public).is_err());
        assert!(Manifest::verify(&bytes, &signature, "").is_err());
    }

    #[test]
    fn packages_a_folder_and_verifies_it() {
        let from = tempfile::tempdir().unwrap();
        fs::create_dir_all(from.path().join("bin")).unwrap();
        fs::write(from.path().join("Rust Toolbox.exe"), b"launcher").unwrap();
        fs::write(from.path().join("bin/electron.exe"), b"app").unwrap();
        let out = tempfile::tempdir().unwrap();
        let (private, public) = generate_key().unwrap();
        let summary = make_package(from.path(), "v1.2.0", &private, out.path()).unwrap();
        assert_eq!(summary.version, "1.2.0");
        assert_eq!(summary.files, ["Rust Toolbox.exe", "bin/electron.exe"]);
        assert_eq!(summary.public_key, public);
        let bytes = fs::read(out.path().join(PACKAGE_MANIFEST)).unwrap();
        let signature = fs::read_to_string(out.path().join(PACKAGE_SIGNATURE)).unwrap();
        let manifest = Manifest::verify(&bytes, &signature, &public).unwrap();
        assert_eq!(manifest.archive.size, summary.archive_bytes);
        // Refuses settings files and a non-empty output folder.
        fs::write(from.path().join("profile.json"), b"{}").unwrap();
        let again = tempfile::tempdir().unwrap();
        assert!(make_package(from.path(), "1.2.0", &private, again.path()).is_err());
        fs::remove_file(from.path().join("profile.json")).unwrap();
        assert!(make_package(from.path(), "1.2.0", &private, out.path()).is_err());
    }

    /// GitHub makes the archive, the key signs what is really in it.
    #[test]
    fn signs_an_archive_that_was_made_elsewhere() {
        let (from, made, signed) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::create_dir_all(from.path().join("bin")).unwrap();
        fs::write(from.path().join("Rust Toolbox.exe"), b"launcher").unwrap();
        fs::write(from.path().join("bin/electron.exe"), b"app").unwrap();
        let (private, public) = generate_key().unwrap();
        let archive = make_archive(from.path(), made.path()).unwrap();
        assert_eq!(fs::read_dir(made.path()).unwrap().count(), 1);
        let before = fs::read(&archive).unwrap();
        sign_archive(&archive, "1.2.0", &private, signed.path()).unwrap();
        assert_eq!(fs::read(&archive).unwrap(), before);
        let bytes = fs::read(signed.path().join(PACKAGE_MANIFEST)).unwrap();
        let signature = fs::read_to_string(signed.path().join(PACKAGE_SIGNATURE)).unwrap();
        let manifest = Manifest::verify(&bytes, &signature, &public).unwrap();
        assert_eq!(manifest.archive.sha256, file_hash(&archive).unwrap().1);
        let app = manifest.files.iter().find(|file| file.path == "bin/electron.exe").unwrap();
        assert_eq!((app.size, &app.sha256), (3, &file_hash(&from.path().join("bin/electron.exe")).unwrap().1));
        // Never signs an archive that would write to someone's settings.
        let bad = made.path().join("bad.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&bad).unwrap());
        zip.start_file("profile.json", zip::write::SimpleFileOptions::default()).unwrap();
        zip.finish().unwrap();
        let nowhere = made.path().join("nowhere");
        assert!(sign_archive(&bad, "1.2.0", &private, &nowhere).is_err());
        assert!(!nowhere.exists());
    }
}
