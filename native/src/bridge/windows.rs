//! Windows backend. Tests exercise the policy with a recorder instead.
use super::{candidate, Discovery, Process};
use anyhow::{Context, Result};
use std::{
    mem::{size_of, zeroed},
    path::{Path, PathBuf},
    ptr,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::{Debug::WriteProcessMemory, ToolHelp::*},
        LibraryLoader::*,
        Memory::*,
        Threading::*,
    },
};
struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}
fn handle(raw: HANDLE, context: &str) -> Result<Handle> {
    anyhow::ensure!(
        !raw.is_null() && raw != INVALID_HANDLE_VALUE,
        "{context}: {}",
        std::io::Error::last_os_error()
    );
    Ok(Handle(raw))
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
fn string(value: &[u16]) -> String {
    String::from_utf16_lossy(&value[..value.iter().position(|v| *v == 0).unwrap_or(value.len())])
}
fn creation(process: HANDLE) -> Result<u64> {
    let (mut created, mut exit, mut kernel, mut user): (FILETIME, FILETIME, FILETIME, FILETIME) =
        unsafe { zeroed() };
    anyhow::ensure!(
        unsafe { GetProcessTimes(process, &mut created, &mut exit, &mut kernel, &mut user) } != 0,
        "Reading game process identity: {}",
        std::io::Error::last_os_error()
    );
    Ok((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}
fn executable_path(process: HANDLE) -> Result<PathBuf> {
    let mut path = vec![0u16; 32768];
    let mut length = path.len() as u32;
    anyhow::ensure!(
        unsafe { QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length) } != 0,
        "QueryFullProcessImageNameW(PROCESS_QUERY_LIMITED_INFORMATION): {}",
        std::io::Error::last_os_error()
    );
    path.truncate(length as usize);
    Ok(PathBuf::from(String::from_utf16(&path)?))
}
pub(super) fn is_current(identity: &Process) -> Result<bool> {
    let process = handle(
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, identity.pid) },
        &format!(
            "OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION), PID {}",
            identity.pid
        ),
    )?;
    Ok(creation(process.0)? == identity.created)
}
#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: i32, out: *mut u64, bytes: u32, needed: *mut u32) -> i32;
}
/// Windows' lists of running programs: their number, and where a program's ID and name are in it.
/// The first one is short and quick, but older versions than Windows 11 24H2 don't have it.
const LISTS: [(i32, usize, usize); 2] = [(252, 8, 32), (5, 80, 56)];

/// Reads a single UTF-16 code unit from an aligned `u64` buffer at `byte_offset`.
#[inline]
fn utf16_unit(list: &[u64], byte_offset: usize) -> Option<u16> {
    Some((list.get(byte_offset / 8)? >> ((byte_offset % 8) * 8)) as u16)
}
/// Compares a UTF-16 slice inside `list` against an ASCII target without allocating.
#[inline]
fn utf16_eq_ascii(list: &[u64], byte_offset: usize, units: usize, target: &[u8]) -> bool {
    if units != target.len() {
        return false;
    }
    for (i, &expected) in target.iter().enumerate() {
        let Some(unit) = utf16_unit(list, byte_offset + i * 2) else {
            return false;
        };
        if unit > 0x7f || !(unit as u8).eq_ignore_ascii_case(&expected) {
            return false;
        }
    }
    true
}
#[inline]
fn is_game_utf16(list: &[u64], byte_offset: usize, units: usize) -> bool {
    utf16_eq_ascii(list, byte_offset, units, b"TERA.exe")
        || utf16_eq_ascii(list, byte_offset, units, b"VTEQ.exe")
}
/// Queries a Windows process list into a reusable buffer and invokes `each(pid, byte_offset, units)`.
fn scan_programs(
    (class, id_at, name_at): (i32, usize, usize),
    list: &mut Vec<u64>,
    mut each: impl FnMut(u32, &[u64], usize, usize),
) -> Option<()> {
    if list.len() < 8 * 1024 {
        list.resize(8 * 1024, 0);
    }
    let mut needed = 0;
    loop {
        let bytes = (list.len() * 8) as u32;
        match unsafe { NtQuerySystemInformation(class, list.as_mut_ptr(), bytes, &mut needed) } {
            0 => break,
            // Too short. More programs may start before the next try.
            -0x3fff_fffc if needed > bytes && needed < 1 << 26 => {
                list.resize(needed as usize / 8 + 8 * 1024, 0);
            }
            _ => return None,
        }
    }
    let start = list.as_ptr() as usize;
    let number = |at: usize| (at % 8 == 0).then(|| list.get(at / 8).copied()).flatten();
    let own = std::process::id();
    let (mut at, mut complete) = (0, false);
    loop {
        let id = number(at + id_at)? as u32;
        let length = usize::from(number(at + name_at)? as u16) / 2;
        let from = if length > 0 {
            let from = (number(at + name_at + 8)? as usize)
                .checked_sub(start)
                .filter(|from| from % 2 == 0)?;
            // Bounds-check the final code unit once.
            utf16_unit(list, from + (length - 1) * 2)?;
            from
        } else {
            0
        };
        complete |= id == own && length > 0;
        each(id, list, from, length);
        match number(at)? as u32 as usize {
            0 => return complete.then_some(()),
            next => at += next,
        }
    }
}
#[cfg(test)]
fn programs(spec: (i32, usize, usize), mut each: impl FnMut(u32, &[u16])) -> Option<()> {
    let mut list = Vec::new();
    let mut name = Vec::new();
    scan_programs(spec, &mut list, |id, buf, from, len| {
        name.clear();
        name.reserve(len);
        for unit in 0..len {
            if let Some(ch) = utf16_unit(buf, from + unit * 2) {
                name.push(ch);
            }
        }
        each(id, &name);
    })
}
fn is_game(name: &str) -> bool {
    name.eq_ignore_ascii_case("TERA.exe") || name.eq_ignore_ascii_case("VTEQ.exe")
}
/// While Toolbox waits for the game it looks many times a second, and a whole snapshot takes
/// milliseconds each time. Reuses one query buffer and caches the working list class so
/// idle polling makes zero heap allocations. `true` also if the lists can't tell.
fn game_may_run() -> bool {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex, OnceLock,
    };
    static WORKING: AtomicUsize = AtomicUsize::new(usize::MAX);
    static BUFFER: OnceLock<Mutex<Vec<u64>>> = OnceLock::new();
    let mut buf = BUFFER
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap();
    let probe = |spec: (i32, usize, usize), buf: &mut Vec<u64>| -> Option<bool> {
        let mut found = false;
        scan_programs(spec, buf, |_, data, from, len| {
            if !found && len == 8 && is_game_utf16(data, from, len) {
                found = true;
            }
        })?;
        Some(found)
    };
    let cached = WORKING.load(Ordering::Relaxed);
    if let Some(&spec) = LISTS.get(cached) {
        if let Some(found) = probe(spec, &mut buf) {
            return found;
        }
    }
    for (idx, spec) in LISTS.into_iter().enumerate() {
        if let Some(found) = probe(spec, &mut buf) {
            WORKING.store(idx, Ordering::Relaxed);
            return found;
        }
    }
    true
}
pub(super) fn discover() -> Result<Discovery> {
    if !game_may_run() {
        return Ok(Discovery::default());
    }
    snapshot()
}
fn snapshot() -> Result<Discovery> {
    let snapshot = handle(
        unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) },
        "Enumerating game processes",
    )?;
    let mut entry: PROCESSENTRY32W = unsafe { zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut found = unsafe { Process32FirstW(snapshot.0, &mut entry) };
    let mut result = Discovery::default();
    while found != 0 {
        let name = string(&entry.szExeFile);
        if is_game(&name) {
            let pid = entry.th32ProcessID;
            result.candidates.insert(pid);
            // A target may exit, be temporarily inaccessible during startup, or
            // deny image-path queries even though its identity is queryable.
            // Keep each failure local; never abort discovery of other games.
            let inspected = (|| -> Result<_> {
                let process = handle(
                    unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) },
                    "OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)",
                )?;
                let created = creation(process.0)?;
                Ok(candidate(pid, &name, created, executable_path(process.0)))
            })();
            match inspected {
                Ok((process, diagnostic)) => {
                    result.processes.push(process);
                    if let Some(diagnostic) = diagnostic { result.diagnostics.push(diagnostic); }
                }
                Err(error) => result.diagnostics.push(format!(
                    "[process] PID {pid} ({name}) identity unavailable: {error:#}; will retry discovery"
                )),
            }
        }
        found = unsafe { Process32NextW(snapshot.0, &mut entry) };
    }
    Ok(result)
}
fn retry_module_snapshot<T>(
    mut inspect: impl FnMut() -> std::io::Result<T>,
    mut wait: impl FnMut(),
) -> std::io::Result<T> {
    // Bitness has already been checked by inject(). A new game's loader table
    // can still be unavailable/changing. Retry only the read, not DLL loading.
    for attempt in 0..8 {
        match inspect() {
            Err(error) if attempt < 7 && matches!(error.raw_os_error(), Some(18 | 24 | 299)) => {
                wait()
            }
            result => return result,
        }
    }
    unreachable!()
}
fn module_snapshot(pid: u32) -> std::io::Result<Vec<(String, PathBuf, usize)>> {
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid) };
    if raw.is_null() || raw == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error());
    }
    let snapshot = Handle(raw);
    let mut entry: MODULEENTRY32W = unsafe { zeroed() };
    entry.dwSize = size_of::<MODULEENTRY32W>() as u32;
    let mut found = unsafe { Module32FirstW(snapshot.0, &mut entry) };
    if found == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut result = vec![];
    while found != 0 {
        result.push((
            string(&entry.szModule),
            PathBuf::from(string(&entry.szExePath)),
            entry.modBaseAddr as usize,
        ));
        found = unsafe { Module32NextW(snapshot.0, &mut entry) };
        if found == 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(18) {
                return Err(error);
            }
        }
    }
    Ok(result)
}
fn modules(pid: u32) -> Result<Vec<(String, PathBuf, usize)>> {
    retry_module_snapshot(
        || module_snapshot(pid),
        || std::thread::sleep(std::time::Duration::from_millis(25)),
    )
    .with_context(|| format!("Reading game modules for PID {pid} (up to 8 startup attempts)"))
}
#[cfg(test)]
mod snapshot_tests {
    use super::retry_module_snapshot;
    #[test]
    fn startup_module_read_retries_transient_errors_then_returns_the_actual_result() {
        let mut errors = [299, 24, 18].into_iter();
        let mut waits = 0;
        let result = retry_module_snapshot(
            || match errors.next() {
                Some(code) => Err(std::io::Error::from_raw_os_error(code)),
                None => Ok(vec!["kernel32.dll"]),
            },
            || waits += 1,
        )
        .unwrap();
        assert_eq!(result, ["kernel32.dll"]);
        assert_eq!(waits, 3);
    }
    #[test]
    fn permanent_permissions_and_exhausted_startup_failures_stay_errors() {
        for (code, expected_calls, expected_waits) in [(5, 1, 0), (299, 8, 7)] {
            let (mut calls, mut waits) = (0, 0);
            let result: std::io::Result<()> = retry_module_snapshot(
                || {
                    calls += 1;
                    Err(std::io::Error::from_raw_os_error(code))
                },
                || waits += 1,
            );
            assert_eq!(result.unwrap_err().raw_os_error(), Some(code));
            assert_eq!((calls, waits), (expected_calls, expected_waits));
        }
    }
}
pub(super) fn inject(identity: &Process, dll: &Path) -> Result<()> {
    let process = handle(
        unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION
                    | PROCESS_CREATE_THREAD
                    | PROCESS_VM_OPERATION
                    | PROCESS_VM_WRITE
                    | PROCESS_VM_READ
                    | PROCESS_SYNCHRONIZE,
                0,
                identity.pid,
            )
        },
        "Opening game for its native interface",
    )?;
    anyhow::ensure!(
        creation(process.0)? == identity.created,
        "Game PID was reused"
    );
    let (mut machine, mut native) = (0u16, 0u16);
    anyhow::ensure!(
        unsafe { IsWow64Process2(process.0, &mut machine, &mut native) } != 0,
        "Checking client architecture"
    );
    anyhow::ensure!(
        machine == 0 && native == 0x8664,
        "This build requires a native 64-bit TERA process"
    );
    let remote = modules(identity.pid)?;
    anyhow::ensure!(
        !remote.iter().any(|(name, _, _)| name
            .to_ascii_lowercase()
            .starts_with("tera-client-interface")),
        "A game interface is already loaded; restart TERA before switching Toolbox builds"
    );
    let kernel = unsafe { GetModuleHandleW(wide("kernel32.dll").as_ptr()) };
    anyhow::ensure!(!kernel.is_null(), "kernel32 is unavailable");
    let load = unsafe { GetProcAddress(kernel, c"LoadLibraryW".as_ptr() as *const u8) }
        .context("LoadLibraryW is unavailable")?;
    let mut containing = ptr::null_mut();
    anyhow::ensure!(
        unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                load as *const u16,
                &mut containing,
            )
        } != 0,
        "Locating loader module"
    );
    let mut filename = [0u16; 32768];
    let length =
        unsafe { GetModuleFileNameW(containing, filename.as_mut_ptr(), filename.len() as u32) }
            as usize;
    anyhow::ensure!(
        length > 0 && length < filename.len(),
        "Reading loader module path"
    );
    let filename = String::from_utf16(&filename[..length])?;
    let filename = Path::new(&filename)
        .file_name()
        .context("Loader module name")?
        .to_string_lossy();
    let base = remote
        .iter()
        .find(|(name, _, _)| name.eq_ignore_ascii_case(&filename))
        .map(|(_, _, base)| *base)
        .context("Game loader module is not ready")?;
    let start = base
        .checked_add(load as usize - containing as usize)
        .context("Loader address overflow")?;
    let path = wide(dll.to_str().context("Game interface path is not Unicode")?);
    let bytes = path.len() * 2;
    let memory = unsafe {
        VirtualAllocEx(
            process.0,
            ptr::null(),
            bytes,
            MEM_COMMIT | MEM_RESERVE,
            PAGE_READWRITE,
        )
    };
    anyhow::ensure!(
        !memory.is_null(),
        "Allocating native interface path: {}",
        std::io::Error::last_os_error()
    );
    let (mut thread_started, mut thread_finished) = (false, false);
    let result = (|| -> Result<bool> {
        let mut written = 0;
        anyhow::ensure!(
            unsafe {
                WriteProcessMemory(
                    process.0,
                    memory,
                    path.as_ptr() as *const _,
                    bytes,
                    &mut written,
                )
            } != 0
                && written == bytes,
            "Writing native interface path: {}",
            std::io::Error::last_os_error()
        );
        let thread = handle(
            unsafe {
                CreateRemoteThread(
                    process.0,
                    ptr::null(),
                    0,
                    Some(std::mem::transmute::<
                        usize,
                        unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
                    >(start)),
                    memory,
                    0,
                    ptr::null_mut(),
                )
            },
            "Loading native game interface",
        )?;
        thread_started = true;
        let wait = unsafe { WaitForSingleObject(thread.0, 10000) };
        if wait == 258 {
            return Ok(false);
        }
        anyhow::ensure!(wait == 0, "Waiting for native game interface failed");
        thread_finished = true;
        let mut status = 0;
        anyhow::ensure!(
            unsafe { GetExitCodeThread(thread.0, &mut status) } != 0 && status != 0,
            "Windows could not load the game interface DLL"
        );
        Ok(true)
    })();
    // A timed-out loader may still read its argument. Keep that small remote
    // allocation alive rather than freeing memory under a running game thread.
    if !thread_started || thread_finished {
        unsafe {
            VirtualFreeEx(process.0, memory, 0, MEM_RELEASE);
        }
    }
    anyhow::ensure!(
        result?,
        "Game interface load timed out; restart TERA before retrying"
    );
    Ok(())
}
#[cfg(test)]
mod discovery_tests {
    use super::*;
    use std::collections::BTreeMap;
    #[test]
    fn the_quick_lists_have_the_same_programs_as_a_snapshot() {
        let quick = LISTS.map(|list| {
            let mut found = BTreeMap::new();
            programs(list, |id, name| drop(found.insert(id, String::from_utf16_lossy(name)))).map(|()| found)
        });
        assert!(quick[1].is_some());
        let mut whole = BTreeMap::new();
        let snapshot = handle(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }, "Snapshot").unwrap();
        let mut entry: PROCESSENTRY32W = unsafe { zeroed() };
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = unsafe { Process32FirstW(snapshot.0, &mut entry) };
        while more != 0 {
            whole.insert(entry.th32ProcessID, string(&entry.szExeFile));
            more = unsafe { Process32NextW(snapshot.0, &mut entry) };
        }
        for list in quick.into_iter().flatten() {
            // Programs start and stop between the two. Number 0 is no program and has no name.
            let same = list.iter().filter(|(id, name)| **id != 0 && whole.get(id) == Some(*name)).count();
            assert!(same > 10 && same + 10 > whole.len(), "{same} of {}", whole.len());
            assert!(list.iter().all(|(id, name)| *id == 0 || whole.get(id).is_none_or(|known| known == name)));
        }
    }
}
