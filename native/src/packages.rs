//! Changes to the game's effects and windows, for a game that starts: the part of the native bridge
//! that belongs to no single mod.
//!
//! 1. A newly started game connects, before the interface is told to install the session packages.
//!    Each mod puts its packages into the session folder `S1Game\CookedPC\_RustTB`, and TCC the
//!    ones that hide the windows it replaces.
//! 2. The interface reports `installgpksresult`, and before the game goes on, each mod reroutes its
//!    effects in the session copies of the package maps (`cpm`, `pm`).
//! 3. The game disconnects, and the session folder is removed again. No game file is ever changed.
//!
//! The mods are downloads ([`toolbox_plugin::launch`]). One that doesn't fit the game keeps the
//! game's own effects and does not stop the others.
use crate::mods::{ninja_skill_effects, priest_colors};
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};
use toolbox_gpk::{decode, encode, ANCHOR};
use toolbox_plugin::launch::{Effects, Game, Maps};

/// Mods that change the game's files while it starts, in the order they do it.
pub const IDS: [&str; 2] = [ninja_skill_effects::ID, priest_colors::ID];
/// The session package folder the native bridge hands to the game interface. The interface refuses
/// long package paths ("Path too long!", seen live with `_RustToolbox`), so this stays no longer than
/// the original Toolbox's `_Toolbox`.
pub const SESSION_FOLDER: &str = "_RustTB";

fn check(ok: bool, message: impl Into<String>) -> Result<()> {
    if !ok {
        bail!("{}", message.into());
    }
    Ok(())
}

/// The game's pm with every entry of the anchor package pointed at itself, as the interface does
/// for a session package (`Pkg.Object,Key|` becomes `Pkg.Object,Pkg.Object|`). None when the game
/// maps no object of that package.
#[doc(hidden)]
pub fn anchored_pm(pm: &str) -> Option<(String, Vec<String>)> {
    redirected_pm(pm, ANCHOR)
}

fn redirected_pm(pm: &str, package: &str) -> Option<(String, Vec<String>)> {
    let prefix = format!("{package}.");
    let mut logical = vec![];
    let entries: Vec<String> = pm
        .split('|')
        .map(|entry| match entry.split_once(',') {
            Some((name, _)) if name.starts_with(&prefix) => {
                logical.push(name.to_owned());
                format!("{name},{name}")
            }
            _ => entry.to_owned(),
        })
        .collect();
    (!logical.is_empty()).then(|| (entries.join("|"), logical))
}

/// The game's maps with the packages of TCC in the session folder already put in, as the interface
/// does it: `pm` entries pointed at themselves, and the package's group added to `cpm`.
fn with_windows(session: &Path, game_cpm: &[u8], game_pm: &[u8], session_cpm: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    let installed: Vec<&str> = crate::tcc::WINDOWS.into_iter()
        .filter(|name| session.join(format!("{name}.gpk")).exists()).collect();
    if installed.is_empty() { return Ok((game_cpm.to_vec(), game_pm.to_vec())); }
    let (mut cpm, mut pm, session) = (decode(game_cpm), decode(game_pm), decode(session_cpm));
    for package in installed {
        // A package the game's map doesn't know is left alone by the interface too.
        let Some((redirected, names)) = redirected_pm(&pm, package) else { continue };
        pm = redirected;
        let own = |group: &&str| names.iter().any(|name| group.contains(&format!("{name},")));
        let groups: Vec<&str> = session.split('!').filter(own).filter(|group| !cpm.contains(*group)).collect();
        check(!groups.is_empty(), format!("The interface did not install {package}"))?;
        for group in groups { cpm += group; cpm.push('!'); }
    }
    Ok((encode(&cpm), encode(&pm)))
}

fn sorted_entries(text: &str) -> Vec<&str> {
    let mut entries: Vec<&str> = text.split('|').filter(|entry| !entry.is_empty()).collect();
    entries.sort_unstable();
    entries
}

#[doc(hidden)]
pub fn game_maps(cooked_pc: &Path) -> Result<(Vec<u8>, Vec<u8>)> {
    Ok((
        fs::read(cooked_pc.join("CompositePackageMapper.dat"))?,
        fs::read(cooked_pc.join("PkgMapper.dat"))?,
    ))
}

/// Rewrites cpm and pm in `CookedPC\<folder>`: the game's own maps, with what `change` does to them.
#[doc(hidden)]
pub fn apply(cooked_pc: &Path, folder: &str, change: &mut dyn FnMut(&mut Maps)) -> Result<()> {
    let session = cooked_pc.join(folder);
    let read = |name: &str| fs::read(session.join(name));
    for name in ["cpm", "pm"] {
        check(
            fs::symlink_metadata(session.join(name)).is_ok_and(|meta| meta.is_file()),
            "Expected temporary Toolbox file",
        )?;
    }

    let old_cpm = read("cpm")?;
    let old_pm = read("pm")?;

    // The session maps must be the game's own plus the anchor redirect and those of TCC's window
    // packages, and nothing else. TCC's redirects stay; only the anchor's is undone.
    let (game_cpm, game_pm) = game_maps(cooked_pc)?;
    let (game_cpm, game_pm) = with_windows(&session, &game_cpm, &game_pm, &old_cpm)?;
    {
        let game_pm_text = decode(&game_pm);
        let (expected_pm, anchored) =
            anchored_pm(&game_pm_text).context("The game maps no longer know the anchor package")?;
        // The interface writes its maps sorted, so compare entries, not text.
        check(
            sorted_entries(&decode(&old_pm)) == sorted_entries(&expected_pm),
            "Unexpected session package map",
        )?;
        let session_cpm = decode(&old_cpm);
        check(
            anchored
                .iter()
                .all(|name| session_cpm.contains(&format!("{name},"))),
            "Unexpected session composite map",
        )?;
    }

    let mut maps = Maps { cooked_pc, folder, cpm: game_cpm, pm: game_pm };
    change(&mut maps);
    let (cpm, pm) = (maps.cpm, maps.pm);

    // Write to a temporary file, then swap it in, but only if nothing changed the map meanwhile.
    let replace = |name: &str, expected: &[u8], bytes: &[u8]| -> Result<()> {
        let target = session.join(name);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos() as u64)
            ^ (u64::from(std::process::id()) << 32);
        let temp = session.join(format!("{name}.ninja-{nonce:016x}"));
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?
            .write_all(bytes)?;
        let result = (|| -> Result<()> {
            check(
                read(name)? == expected && fs::read(&temp)? == bytes,
                "Session cache changed",
            )?;
            fs::rename(&temp, &target)?;
            Ok(())
        })();
        if temp.exists() {
            let _ = fs::remove_file(&temp);
        }
        result?;
        check(
            read(name)? == bytes,
            format!("Session cache verification failed for {name}"),
        )
    };

    // cpm first, so the screen entry in pm never points at a row that does not exist yet. pm is
    // always written: that also undoes the anchor redirect.
    replace("cpm", &old_cpm, &cpm)?;
    drop(old_cpm);
    drop(cpm);
    replace("pm", &old_pm, &pm)?;
    Ok(())
}

/// After a failed reroute: puts the game's own maps into the session maps, so the anchor redirect
/// never reaches the game. Returns false when there were no session maps to fix.
pub fn restore_game_maps(cooked_pc: &Path, folder: &str) -> Result<bool> {
    let session = cooked_pc.join(folder);
    let exists = |name: &str| {
        fs::symlink_metadata(session.join(name)).is_ok_and(|meta| meta.is_file())
    };
    if !exists("cpm") && !exists("pm") {
        return Ok(false);
    }
    let (cpm, pm) = game_maps(cooked_pc)?;
    // TCC's windows stay hidden when that is still possible.
    let (cpm, pm) = fs::read(session.join("cpm")).ok().and_then(|now| with_windows(&session, &cpm, &pm, &now).ok()).unwrap_or((cpm, pm));
    fs::write(session.join("cpm"), &cpm)?;
    fs::write(session.join("pm"), &pm)?;
    check(
        fs::read(session.join("cpm"))? == cpm && fs::read(session.join("pm"))? == pm,
        "Session map restore verification failed",
    )?;
    Ok(true)
}

/// One line for the Toolbox log; errors are shown as errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// The mod it is about.
    pub from: &'static str,
    pub error: bool,
    pub text: String,
}

/// Where a mod's lines go.
fn say<'a>(lines: &'a mut Vec<Line>, from: &'static str) -> impl FnMut(bool, String) + 'a {
    move |error, text| lines.push(Line { from, error, text })
}

#[derive(Default)]
struct Sessions {
    /// CookedPC of each connected client whose package is installed.
    installed: HashMap<u64, PathBuf>,
    /// CookedPC of clients whose maps still need rerouting when their packages are ready.
    pending: HashMap<u64, PathBuf>,
}

/// Session package handling for the native bridge. Without a mod for it, it only clears
/// leftovers from the session folder when a game starts, like Toolbox's GPKManager.
#[derive(Default)]
pub struct Packages {
    mods: Vec<(&'static str, Box<dyn Effects>)>,
    /// Mods that are on but whose file could not be used, and why.
    broken: Vec<Line>,
    /// TCC and the profile's folder while it is on: its packages hide the game windows it replaces.
    windows: Option<(&'static crate::plugins::Windows, PathBuf)>,
    sessions: Mutex<Sessions>,
}

fn session_folder(cooked_pc: &Path) -> PathBuf {
    cooked_pc.join(SESSION_FOLDER)
}

/// `path.resolve(info.path, '..', 'S1Game', 'CookedPC')`: info.path is the game's Binaries folder.
fn cooked_pc(metadata: &Value) -> Option<PathBuf> {
    let path = metadata["path"].as_str().filter(|path| !path.is_empty())?;
    let path = Path::new(path.trim_end_matches(['\\', '/']));
    path.is_absolute()
        .then(|| path.parent())
        .flatten()
        .map(|client| client.join("S1Game").join("CookedPC"))
}

/// "name (bytes)" for each entry of `folder`, for diagnostics.
fn listing(folder: &Path) -> String {
    let mut files: Vec<String> = fs::read_dir(folder)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .map(|entry| {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    match fs::symlink_metadata(entry.path()) {
                        Ok(meta) if meta.file_type().is_symlink() => format!("{name} (link)"),
                        Ok(meta) if meta.is_dir() => format!("{name} (folder)"),
                        Ok(meta) => format!("{name} ({} bytes)", meta.len()),
                        Err(error) => format!("{name} ({error})"),
                    }
                })
                .collect()
        })
        .unwrap_or_else(|error| vec![format!("unreadable: {error}")]);
    files.sort();
    files.join(", ")
}

/// Folders under CookedPC whose names start with "_" (session folders), for diagnostics.
fn session_folders(cooked_pc: &Path) -> String {
    let mut names: Vec<String> = fs::read_dir(cooked_pc)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.starts_with('_'))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names.join(", ")
}

impl Packages {
    pub fn disabled() -> Self {
        Self::default()
    }
    #[doc(hidden)]
    pub fn with(mods: Vec<(&'static str, Box<dyn Effects>)>) -> Self {
        Self { mods, ..Self::default() }
    }

    /// Starts the mods that are on.
    pub fn load(root: &Path, modules: &[crate::profile::Module]) -> Result<Self> {
        let on = |id| modules.iter().any(|module| module.id == id && module.enabled);
        let mut packages = Self::default();
        // The game can start without the ones that don't work.
        let broken = |from, error: anyhow::Error| Line { from, error: true, text: format!("{error:#}") };
        if on(crate::tcc::ID) {
            match crate::plugins::windows(root, crate::tcc::ID) {
                Ok(tcc) => packages.windows = Some((tcc, root.to_owned())),
                Err(error) => packages.broken.push(broken(crate::tcc::ID, error)),
            }
        }
        for id in IDS.into_iter().filter(|id| on(id)) {
            match crate::plugins::launch(root, id) {
                Ok(launch) => packages.mods.push((id, (launch.load)(root)?)),
                Err(error) => packages.broken.push(broken(id, error)),
            }
        }
        Ok(packages)
    }

    pub fn enabled(&self) -> bool {
        !self.mods.is_empty()
    }

    fn in_use(&self, cooked: &Path) -> bool {
        self.sessions.lock().unwrap().installed.values().any(|path| path == cooked)
    }
    /// Notes what a mod did for a game.
    #[doc(hidden)]
    pub fn mark(&self, client: u64, cooked: &Path, staged: toolbox_plugin::launch::Staged) {
        let mut sessions = self.sessions.lock().unwrap();
        if staged.installed {
            sessions.installed.insert(client, cooked.to_owned());
        }
        if staged.waiting {
            sessions.pending.insert(client, cooked.to_owned());
        }
    }

    /// A newly started game connected; runs before the interface is told to install packages.
    pub fn launch(&self, client: u64, metadata: &Value) -> Vec<Line> {
        let mut lines = self.broken.clone();
        let cooked = cooked_pc(metadata);
        if let Some(cooked) = &cooked {
            // GPKManager.initialize: clear leftovers unless another game uses the folder now.
            let folder = session_folder(cooked);
            if !self.in_use(cooked) && cooked.is_dir() && folder.exists() {
                let _ = fs::remove_dir_all(&folder);
            }
        }
        if let (Some((tcc, root)), Some(cooked)) = (&self.windows, cooked.as_ref().filter(|_| metadata["arch"] == "x64")) {
            let wanted = (tcc.packages)(root).unwrap_or_else(|error| {
                lines.push(Line { from: crate::tcc::ID, error: true, text: format!("Could not hide the game's own windows: {error:#}") });
                vec![]
            });
            for (name, bytes) in wanted {
                match self.install_window(client, cooked, name, bytes) {
                    Ok(()) => lines.push(Line { from: crate::tcc::ID, error: false, text: format!("Hiding the game's own window ({name}).") }),
                    Err(error) => lines.push(Line { from: crate::tcc::ID, error: true, text: format!("Could not hide the game's own window ({name}): {error:#}") }),
                }
            }
        }
        for (from, effects) in &self.mods {
            let game = Game {
                client,
                metadata,
                cooked_pc: cooked.as_deref(),
                folder: SESSION_FOLDER,
                shared: cooked.as_deref().is_some_and(|cooked| self.in_use(cooked)),
            };
            let staged = effects.start(&game, &mut say(&mut lines, from));
            if let Some(cooked) = &cooked {
                self.mark(client, cooked, staged);
            }
        }
        // Whatever happened above, an anchor in the folder must be undone before the game loads.
        if let Some(cooked) = cooked {
            if session_folder(&cooked).join(format!("{ANCHOR}.gpk")).exists() {
                self.sessions.lock().unwrap().pending.insert(client, cooked);
            }
        }
        crate::compact_heap();
        lines
    }

    fn install_window(&self, client: u64, cooked: &Path, name: &str, bytes: &[u8]) -> Result<()> {
        let (folder, target) = (session_folder(cooked), session_folder(cooked).join(format!("{name}.gpk")));
        if !target.exists() {
            fs::create_dir_all(&folder)?;
            fs::write(&target, bytes)?;
        }
        self.sessions.lock().unwrap().installed.insert(client, cooked.to_owned());
        Ok(())
    }

    /// `installgpksresult` arrived; runs before the game is resumed. `released` is false when the
    /// startup was already released (timed out), so the game is loading and the maps stay as they are.
    pub fn packages_ready(&self, client: u64, data: &Value, released: bool) -> Vec<Line> {
        let mut lines = vec![];
        let Some(cooked) = self.sessions.lock().unwrap().pending.remove(&client) else {
            return lines;
        };
        let result = (|| -> Result<()> {
            ensure!(
                !released,
                "the game had already continued loading (package setup timed out)."
            );
            if data["success"].as_bool() != Some(true) {
                // The interface's own reason (`data.error`, which the original Toolbox printed)
                // and what the session folder held, for diagnosis.
                let mut message = "Toolbox could not set up its session packages.".to_owned();
                if let Some(error) = data.get("error").filter(|error| !error.is_null()) {
                    let error = error.as_str().map_or_else(|| error.to_string(), str::to_owned);
                    message += &format!(" Interface error: {error}");
                }
                message += &format!(" Session folder: [{}]", listing(&session_folder(&cooked)));
                bail!("{message}");
            }
            // The interface may still be finishing the session maps when it reports; the game
            // waits for `resume`, so give them a moment to appear.
            let folder = session_folder(&cooked);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while !["cpm", "pm"].iter().all(|name| {
                fs::symlink_metadata(folder.join(name)).is_ok_and(|meta| meta.is_file())
            }) && std::time::Instant::now() < deadline
            {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            let change = &mut |maps: &mut Maps| {
                for (_, effects) in &self.mods {
                    effects.reroute(client, maps);
                }
            };
            apply(&cooked, SESSION_FOLDER, change).map_err(|error| {
                error.context(format!(
                    "Session folder: [{}]; CookedPC session folders: [{}]; interface result: {data}",
                    listing(&folder),
                    session_folders(&cooked)
                ))
            })
        })();
        let error = result.err().map(|error| format!("{error:#}"));
        for (from, effects) in &self.mods {
            effects.done(client, error.as_deref(), &mut say(&mut lines, from));
        }
        if error.is_some() {
            // Never leave the anchor redirect in maps the game is about to read.
            let restored = match restore_game_maps(&cooked, SESSION_FOLDER) {
                Ok(true) => Some(None),
                Ok(false) => None,
                Err(error) => Some(Some(format!("{error:#}"))),
            };
            if let (Some(error), Some((from, effects))) = (restored, self.mods.first()) {
                effects.restored(error.as_deref(), &mut say(&mut lines, from));
            }
        }
        crate::compact_heap();
        lines
    }

    /// GPKManager.uninstallAll for one game: removes the packages, then the session folder once no
    /// other connected game uses it. Failures are ignored, like the original.
    pub fn disconnected(&self, client: u64) {
        let cooked = {
            let mut sessions = self.sessions.lock().unwrap();
            sessions.pending.remove(&client);
            sessions.installed.remove(&client)
        };
        let folder = cooked.filter(|cooked| !self.in_use(cooked)).map(|cooked| session_folder(&cooked));
        for (_, effects) in &self.mods {
            effects.end(client, folder.as_deref());
        }
        if let Some(folder) = folder {
            let _ = fs::remove_dir_all(&folder);
        }
    }

    pub fn stop(&self) {
        let clients: Vec<u64> = self.sessions.lock().unwrap().installed.keys().copied().collect();
        for client in clients {
            self.disconnected(client);
        }
    }
}

/// Test support: the game's maps (the parity fixture plus the anchor package) in `cooked_pc`, and
/// the session maps the interface writes from them (anchor redirected) in its session folder.
/// Returns the game's maps. The 17.0.0 fixture holds every effect a selected package can reroute.
#[doc(hidden)]
pub fn write_test_maps(cooked_pc: &Path) -> Option<(Vec<u8>, Vec<u8>)> {
    let parity = crate::test_env::docs_path("ninja-skill-effects-parity-17.0.0")?;
    let cpm = decode(&fs::read(parity.join("fixture-cpm.bin")).unwrap());
    let pm = decode(&fs::read(parity.join("fixture-pm.bin")).unwrap());
    // The game's rows for the anchor's two objects, as in the installed client.
    let game_cpm = encode(&format!(
        "{cpm}c7a706fb_303?c7a706fb_15bc7856_3950.CardComposeWindow_dup,c7a706fb_15bc7856_3950,17198156,1249958,|!\
         ffe86d35_308?ffe86d35_64b35ab7_394f.SlotComponent_Master2_dup,ffe86d35_64b35ab7_394f,14952028,237130,|!"
    ));
    let game_pm_text = format!(
        "{pm}{ANCHOR}.CardComposeWindow,c7a706fb_15bc7856_3950.CardComposeWindow_dup|\
         {ANCHOR}.SlotComponent_Master2,ffe86d35_64b35ab7_394f.SlotComponent_Master2_dup|"
    );
    let game_pm = encode(&game_pm_text);
    // As the interface writes them: a new group first, the old rows gone.
    let session_cpm = encode(&format!(
        "?{ANCHOR}.CardComposeWindow,c7a706fb_15bc7856_3950,0,5804583,|\
         {ANCHOR}.SlotComponent_Master2,ffe86d35_64b35ab7_394f,0,5804583,|!{cpm}c7a706fb_303?!ffe86d35_308?!"
    ));
    // Sorted, as the interface writes it.
    let session_pm = encode(&(sorted_entries(&anchored_pm(&game_pm_text).unwrap().0).join("|") + "|"));
    let folder = cooked_pc.join(SESSION_FOLDER);
    fs::create_dir_all(&folder).unwrap();
    fs::write(cooked_pc.join("CompositePackageMapper.dat"), &game_cpm).unwrap();
    fs::write(cooked_pc.join("PkgMapper.dat"), &game_pm).unwrap();
    fs::write(folder.join("cpm"), session_cpm).unwrap();
    fs::write(folder.join("pm"), session_pm).unwrap();
    Some((game_cpm, game_pm))
}


/// Test support: a made-up game with `cpm` and `pm` and a card window. Returns its maps, and what
/// writes the session maps like the interface does.
#[doc(hidden)]
pub fn write_small_game(cooked: &Path, cpm: &str, pm: &str) -> (String, String, impl Fn()) {
    let cpm = format!("{cpm}cards?k_Card.Card_dup,k_Card,0,4,|!");
    let pm = format!("{pm}{ANCHOR}.Card,k_Card.Card_dup|");
    fs::write(cooked.join("CompositePackageMapper.dat"), encode(&cpm)).unwrap();
    fs::write(cooked.join("PkgMapper.dat"), encode(&pm)).unwrap();
    let session_cpm = encode(&format!("{cpm}{SESSION_FOLDER}\\{ANCHOR}?{ANCHOR}.Card,k_Card,0,9,|!"));
    let session_pm = encode(&anchored_pm(&pm).unwrap().0);
    let folder = session_folder(cooked);
    (cpm, pm, move || {
        fs::write(folder.join("cpm"), &session_cpm).unwrap();
        fs::write(folder.join("pm"), &session_pm).unwrap();
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The interface's pm rewrite for a session package, checked on a session pm that the original
    /// Toolbox produced with Instant Everything's S1UI_CardComposeWindow.gpk (june's snapshot).
    #[test]
    fn pm_redirect_matches_a_real_interface_session_map() {
        let Some(snapshot_dir) = crate::test_env::skill_snapshot_dir() else { return; };
        let Some(game_dir) = crate::test_env::game_cooked_pc() else { return; };
        let snapshot = snapshot_dir.join("snapshot-pm");
        let game = game_dir.join("PkgMapper.dat");
        let (Ok(snapshot), Ok(game)) = (fs::read(snapshot), fs::read(game)) else {
            eprintln!("Snapshot or game map not present; skipped");
            return;
        };
        let (redirected, names) = redirected_pm(&decode(&game), "S1UI_CardComposeWindow").unwrap();
        assert_eq!(names.len(), 2);
        let snapshot = decode(&snapshot);
        assert!(sorted_entries(&redirected) == sorted_entries(&snapshot), "interface pm rewrite differs");
        let entries: Vec<&str> = snapshot.split('|').filter(|entry| !entry.is_empty()).collect();
        assert!(entries.windows(2).all(|pair| pair[0] <= pair[1]));
        let (_, anchored) = anchored_pm(&decode(&game)).unwrap();
        assert_eq!(anchored, [format!("{ANCHOR}.CardComposeWindow"), format!("{ANCHOR}.SlotComponent_Master2")]);
    }

    #[test]
    fn tcc_windows_keep_their_place_in_the_session_maps() {
        let session = tempfile::tempdir().unwrap();
        let game_cpm = encode("Big?S1UI_Chat2.Chat2,k1,0,10|S1UI_CardComposeWindow.X,k2,10,20|!");
        let game_pm = encode("S1UI_Chat2.Chat2,k1|S1UI_CardComposeWindow.X,k2|S1UI_Shop.Shop,k3|");
        let own = "_RustTB\\S1UI_Chat2?S1UI_Chat2.Chat2,S1UI_Chat2.Chat2,0,99|";
        let written = encode(&format!("{}{own}!_RustTB\\{ANCHOR}?{ANCHOR}.X,{ANCHOR}.X,0,5|!", decode(&game_cpm)));
        // Without TCC's file nothing changes.
        assert_eq!(with_windows(session.path(), &game_cpm, &game_pm, &written).unwrap(), (game_cpm.clone(), game_pm.clone()));
        fs::write(session.path().join("S1UI_Chat2.gpk"), b"x").unwrap();
        let (cpm, pm) = with_windows(session.path(), &game_cpm, &game_pm, &written).unwrap();
        assert_eq!(decode(&pm), "S1UI_Chat2.Chat2,S1UI_Chat2.Chat2|S1UI_CardComposeWindow.X,k2|S1UI_Shop.Shop,k3|");
        assert_eq!(decode(&cpm), format!("{}{own}!", decode(&game_cpm)), "the anchor stays out");
        assert!(with_windows(session.path(), &game_cpm, &game_pm, &game_cpm).is_err(), "the interface skipped it");
    }

    #[test]
    fn disabled_mod_only_clears_leftovers() {
        let temp = tempfile::tempdir().unwrap();
        let cooked = temp.path().join("S1Game/CookedPC");
        let metadata = json!({"arch":"x64","path":temp.path().join("Binaries").to_string_lossy()});
        let folder = cooked.join(SESSION_FOLDER);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("NinjaSkillColors.gpk"), b"left over").unwrap();
        let packages = Packages::disabled();
        assert!(packages.launch(1, &json!({"arch":"x64"})).is_empty());
        assert!(folder.exists(), "no game path, nothing touched");
        assert!(packages.launch(1, &metadata).is_empty());
        assert!(!folder.exists());
        assert!(packages.packages_ready(1, &json!({"success":true}), false).is_empty());
    }

}
