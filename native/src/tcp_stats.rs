//! In-process Windows TCP RTT sampling and local route-owner inspection.
//! RTT sampling selects only this session's exact endpoints and current PID;
//! route inspection identifies loopback proxy owners (e.g. TERA Asura Launcher
//! ExitLag vs standalone ExitLag.exe) using read-only OS tables.
use anyhow::{ensure, Result};
use std::net::{SocketAddr, TcpStream};

/// Snapshot of local ExitLag / launcher TCP routing signals evaluated before
/// deciding whether `fast-connect` should probe a game connection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RouteEnvironment {
    /// Executable basename owning a local listener/bound socket on `target`
    /// when `target` is a loopback address (e.g. `launcher.exe`, `ExitLag.exe`).
    pub target_listener_owner: Option<String>,
    /// True when the standalone ExitLag desktop app (`ExitLag.exe`) is running.
    pub exitlag_app_running: bool,
    /// True when TERA Asura Launcher's built-in ExitLag is active
    /// (`launcher_exitlag.exe` running, or `launcher.exe` listening on loopback).
    pub launcher_exitlag_active: bool,
}

pub fn is_launcher_exitlag_exe(name: &str) -> bool {
    name.eq_ignore_ascii_case("launcher.exe") || name.eq_ignore_ascii_case("launcher_exitlag.exe")
}

pub fn is_standalone_exitlag_exe(name: &str) -> bool {
    name.eq_ignore_ascii_case("exitlag.exe")
}

#[derive(Default)]
pub struct Sampler {
    endpoints: Option<(SocketAddr, SocketAddr)>,
}
impl Sampler {
    pub fn attach(&mut self, stream: &TcpStream) -> Result<()> {
        self.endpoints = Some((stream.local_addr()?, stream.peer_addr()?));
        Ok(())
    }
    pub fn remote_addr(&self) -> Option<SocketAddr> {
        self.endpoints.map(|(_, remote)| remote)
    }
    pub fn sample(&mut self) -> Result<Option<(f64, f64)>> {
        let Some((local, remote)) = self.endpoints else {
            return Ok(None);
        };
        sample(local, remote)
    }
}
#[cfg(windows)]
fn read_tcp_table_v4() -> Result<Vec<windows_sys::Win32::NetworkManagement::IpHelper::MIB_TCPROW_OWNER_PID>> {
    use std::{mem::size_of, ptr};
    use windows_sys::Win32::{NetworkManagement::IpHelper::*, Networking::WinSock::AF_INET};
    let mut bytes = 0;
    let status = unsafe {
        GetExtendedTcpTable(
            ptr::null_mut(),
            &mut bytes,
            0,
            u32::from(AF_INET),
            TCP_TABLE_OWNER_PID_ALL,
            0,
        )
    };
    ensure!(
        status == 122 || status == 0,
        "Sizing TCP table failed: {status}"
    );
    ensure!(bytes <= 16 * 1024 * 1024, "TCP table exceeds native limit");
    let mut table = vec![0u32; (bytes as usize + 3) / 4];
    let status = unsafe {
        GetExtendedTcpTable(
            table.as_mut_ptr().cast(),
            &mut bytes,
            0,
            u32::from(AF_INET),
            TCP_TABLE_OWNER_PID_ALL,
            0,
        )
    };
    ensure!(status == 0, "Reading TCP table failed: {status}");
    let count = table.first().copied().unwrap_or(0) as usize;
    ensure!(
        4 + count * size_of::<MIB_TCPROW_OWNER_PID>() <= bytes as usize,
        "Invalid TCP table length"
    );
    let mut rows = Vec::with_capacity(count);
    for index in 0..count {
        let row = unsafe {
            ptr::read_unaligned(
                table
                    .as_ptr()
                    .cast::<u8>()
                    .add(4 + index * size_of::<MIB_TCPROW_OWNER_PID>())
                    .cast::<MIB_TCPROW_OWNER_PID>(),
            )
        };
        rows.push(row);
    }
    Ok(rows)
}

#[cfg(windows)]
fn process_names() -> std::collections::HashMap<u32, String> {
    use std::{
        collections::HashMap,
        mem::{size_of, zeroed},
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
        System::Diagnostics::ToolHelp::*,
    };
    struct Snapshot(HANDLE);
    impl Drop for Snapshot {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw.is_null() || raw == INVALID_HANDLE_VALUE {
        return HashMap::new();
    }
    let snapshot = Snapshot(raw);
    let mut entry: PROCESSENTRY32W = unsafe { zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut names = HashMap::new();
    let mut found = unsafe { Process32FirstW(snapshot.0, &mut entry) };
    while found != 0 {
        let len = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
        names.insert(entry.th32ProcessID, name);
        found = unsafe { Process32NextW(snapshot.0, &mut entry) };
    }
    names
}

#[cfg(windows)]
fn find_target_listener_pid(
    rows: &[windows_sys::Win32::NetworkManagement::IpHelper::MIB_TCPROW_OWNER_PID],
    target: std::net::SocketAddrV4,
    self_pid: u32,
) -> Option<u32> {
    use windows_sys::Win32::NetworkManagement::IpHelper::MIB_TCP_STATE_LISTEN;
    let target_ip = u32::from_ne_bytes(target.ip().octets());
    let target_port = target.port();
    let matches_endpoint = |row: &windows_sys::Win32::NetworkManagement::IpHelper::MIB_TCPROW_OWNER_PID| {
        row.dwOwningPid != self_pid
            && u16::from_be(row.dwLocalPort as u16) == target_port
            && (row.dwLocalAddr == target_ip || row.dwLocalAddr == 0)
    };
    // Prefer an explicit LISTEN row on the target port.
    if let Some(row) = rows
        .iter()
        .find(|row| row.dwState == MIB_TCP_STATE_LISTEN as u32 && matches_endpoint(row))
    {
        return Some(row.dwOwningPid);
    }
    // Fallback for loopback proxies (e.g. ExitLag.exe WFP interceptors) that hold
    // an unbound-peer socket (`dwRemotePort == 0`) on the target port.
    rows.iter()
        .find(|row| row.dwRemotePort == 0 && matches_endpoint(row))
        .map(|row| row.dwOwningPid)
}

#[cfg(windows)]
fn has_launcher_loopback_listener(
    rows: &[windows_sys::Win32::NetworkManagement::IpHelper::MIB_TCPROW_OWNER_PID],
    names: &std::collections::HashMap<u32, String>,
) -> bool {
    use std::net::Ipv4Addr;
    use windows_sys::Win32::NetworkManagement::IpHelper::MIB_TCP_STATE_LISTEN;
    rows.iter().any(|row| {
        (row.dwState == MIB_TCP_STATE_LISTEN as u32 || row.dwRemotePort == 0)
            && Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()).is_loopback()
            && names
                .get(&row.dwOwningPid)
                .is_some_and(|name| is_launcher_exitlag_exe(name))
    })
}

#[cfg(windows)]
fn find_connected_peer_pid(
    rows: &[windows_sys::Win32::NetworkManagement::IpHelper::MIB_TCPROW_OWNER_PID],
    local: std::net::SocketAddrV4,
    fallback_remote: std::net::SocketAddrV4,
    self_pid: u32,
) -> Option<u32> {
    use std::net::{Ipv4Addr, SocketAddrV4};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        MIB_TCP_STATE_ESTAB, MIB_TCP_STATE_LISTEN,
    };
    let local_ip = u32::from_ne_bytes(local.ip().octets());
    let local_port = local.port();
    // Look up our own kernel TCP row first so WFP/netfilter2 redirects from a
    // virtual/remote IP (e.g. 1.2.3.5:7701) to a loopback proxy are resolved to
    // the actual loopback peer endpoint.
    let actual_remote = rows
        .iter()
        .find(|row| {
            row.dwOwningPid == self_pid
                && row.dwState == MIB_TCP_STATE_ESTAB as u32
                && row.dwLocalAddr == local_ip
                && u16::from_be(row.dwLocalPort as u16) == local_port
        })
        .or_else(|| {
            rows.iter().find(|row| {
                row.dwOwningPid == self_pid
                    && row.dwLocalAddr == local_ip
                    && u16::from_be(row.dwLocalPort as u16) == local_port
                    && row.dwRemotePort != 0
            })
        })
        .map(|row| {
            SocketAddrV4::new(
                Ipv4Addr::from(row.dwRemoteAddr.to_ne_bytes()),
                u16::from_be(row.dwRemotePort as u16),
            )
        })
        .unwrap_or(fallback_remote);

    if !actual_remote.ip().is_loopback() {
        return None;
    }

    let remote_ip = u32::from_ne_bytes(actual_remote.ip().octets());
    let remote_port = actual_remote.port();
    // 1. Exact reverse established socket owned by the local proxy process.
    if let Some(row) = rows.iter().find(|row| {
        row.dwOwningPid != self_pid
            && row.dwLocalAddr == remote_ip
            && u16::from_be(row.dwLocalPort as u16) == remote_port
            && row.dwRemoteAddr == local_ip
            && u16::from_be(row.dwRemotePort as u16) == local_port
    }) {
        return Some(row.dwOwningPid);
    }
    // 2. Fallback to the listener/bound owner on `actual_remote`.
    if let Some(row) = rows.iter().find(|row| {
        row.dwOwningPid != self_pid
            && row.dwState == MIB_TCP_STATE_LISTEN as u32
            && u16::from_be(row.dwLocalPort as u16) == remote_port
            && (row.dwLocalAddr == remote_ip || row.dwLocalAddr == 0)
    }) {
        return Some(row.dwOwningPid);
    }
    rows.iter()
        .find(|row| {
            row.dwOwningPid != self_pid
                && row.dwRemotePort == 0
                && u16::from_be(row.dwLocalPort as u16) == remote_port
                && (row.dwLocalAddr == remote_ip || row.dwLocalAddr == 0)
        })
        .map(|row| row.dwOwningPid)
}

#[cfg(windows)]
pub fn inspect_route_environment(target: SocketAddr) -> RouteEnvironment {
    let names = process_names();
    let rows = read_tcp_table_v4().unwrap_or_default();
    let exitlag_app_running = names.values().any(|name| is_standalone_exitlag_exe(name));
    let launcher_exitlag_active = names
        .values()
        .any(|name| name.eq_ignore_ascii_case("launcher_exitlag.exe"))
        || has_launcher_loopback_listener(&rows, &names);
    let target_listener_owner = match target {
        SocketAddr::V4(v4) if v4.ip().is_loopback() => {
            find_target_listener_pid(&rows, v4, std::process::id())
                .and_then(|pid| names.get(&pid).cloned())
        }
        _ => None,
    };
    RouteEnvironment {
        target_listener_owner,
        exitlag_app_running,
        launcher_exitlag_active,
    }
}

#[cfg(not(windows))]
pub fn inspect_route_environment(_target: SocketAddr) -> RouteEnvironment {
    RouteEnvironment::default()
}

/// Inspects the live kernel TCP table for `stream` and, when the socket was
/// connected or WFP-redirected to a loopback proxy, returns that peer process's
/// executable basename (e.g. `ExitLag.exe` or `launcher.exe`).
#[cfg(windows)]
pub fn connected_peer_process_name(stream: &TcpStream) -> Option<String> {
    let (SocketAddr::V4(local), SocketAddr::V4(peer)) =
        (stream.local_addr().ok()?, stream.peer_addr().ok()?)
    else {
        return None;
    };
    let rows = read_tcp_table_v4().ok()?;
    let pid = find_connected_peer_pid(&rows, local, peer, std::process::id())?;
    process_names().remove(&pid)
}

#[cfg(not(windows))]
pub fn connected_peer_process_name(_stream: &TcpStream) -> Option<String> {
    None
}

#[cfg(windows)]
fn sample(local: SocketAddr, remote: SocketAddr) -> Result<Option<(f64, f64)>> {
    use std::{mem::size_of, ptr};
    use windows_sys::Win32::NetworkManagement::IpHelper::*;
    let (SocketAddr::V4(local), SocketAddr::V4(remote)) = (local, remote) else {
        anyhow::bail!("TCP RTT sampling currently requires IPv4")
    };
    let rows = read_tcp_table_v4()?;
    for row in rows {
        if !owned(&row, &local, &remote) {
            continue;
        }
        let row = MIB_TCPROW_LH {
            Anonymous: MIB_TCPROW_LH_0 {
                dwState: row.dwState,
            },
            dwLocalAddr: row.dwLocalAddr,
            dwLocalPort: row.dwLocalPort,
            dwRemoteAddr: row.dwRemoteAddr,
            dwRemotePort: row.dwRemotePort,
        };
        let mut rw = TCP_ESTATS_PATH_RW_v0::default();
        let mut data = TCP_ESTATS_PATH_ROD_v0::default();
        let status = unsafe {
            GetPerTcpConnectionEStats(
                &row,
                TcpConnectionEstatsPath,
                (&mut rw as *mut TCP_ESTATS_PATH_RW_v0).cast(),
                0,
                size_of::<TCP_ESTATS_PATH_RW_v0>() as u32,
                ptr::null_mut(),
                0,
                0,
                (&mut data as *mut TCP_ESTATS_PATH_ROD_v0).cast(),
                0,
                size_of::<TCP_ESTATS_PATH_ROD_v0>() as u32,
            )
        };
        ensure!(status == 0, "Reading TCP RTT failed: {status}");
        if !rw.EnableCollection {
            rw.EnableCollection = true;
            let status = unsafe {
                SetPerTcpConnectionEStats(
                    &row,
                    TcpConnectionEstatsPath,
                    (&rw as *const TCP_ESTATS_PATH_RW_v0).cast(),
                    0,
                    size_of::<TCP_ESTATS_PATH_RW_v0>() as u32,
                    0,
                )
            };
            ensure!(
                status == 0,
                "Enabling this session's TCP RTT failed: {status}"
            );
            return Ok(None);
        }
        return Ok(Some((f64::from(data.SampleRtt), f64::from(data.MinRtt))));
    }
    Ok(None)
}
#[cfg(windows)]
fn owned(
    row: &windows_sys::Win32::NetworkManagement::IpHelper::MIB_TCPROW_OWNER_PID,
    local: &std::net::SocketAddrV4,
    remote: &std::net::SocketAddrV4,
) -> bool {
    row.dwOwningPid == std::process::id()
        && row.dwLocalAddr == u32::from_ne_bytes(local.ip().octets())
        && row.dwRemoteAddr == u32::from_ne_bytes(remote.ip().octets())
        && u16::from_be(row.dwLocalPort as u16) == local.port()
        && u16::from_be(row.dwRemotePort as u16) == remote.port()
}
#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows_sys::Win32::NetworkManagement::IpHelper::MIB_TCPROW_OWNER_PID;
    #[test]
    fn sampler_selects_only_the_current_pid_and_exact_socket_endpoints() {
        let local = "127.0.0.1:54321".parse().unwrap();
        let remote = "127.0.0.2:7801".parse().unwrap();
        let row = MIB_TCPROW_OWNER_PID {
            dwOwningPid: std::process::id(),
            dwLocalAddr: u32::from_ne_bytes([127, 0, 0, 1]),
            dwRemoteAddr: u32::from_ne_bytes([127, 0, 0, 2]),
            dwLocalPort: 54321u16.to_be() as u32,
            dwRemotePort: 7801u16.to_be() as u32,
            ..Default::default()
        };
        assert!(owned(&row, &local, &remote));
        assert!(!owned(
            &MIB_TCPROW_OWNER_PID {
                dwOwningPid: row.dwOwningPid.wrapping_add(1),
                ..row
            },
            &local,
            &remote
        ));
        assert!(!owned(
            &MIB_TCPROW_OWNER_PID {
                dwLocalPort: 54322u16.to_be() as u32,
                ..row
            },
            &local,
            &remote
        ));
        assert!(!owned(
            &MIB_TCPROW_OWNER_PID {
                dwRemoteAddr: u32::from_ne_bytes([127, 0, 0, 3]),
                ..row
            },
            &local,
            &remote
        ));
    }

    #[test]
    fn route_table_identifies_launcher_vs_standalone_exitlag_owners() {
        use std::collections::HashMap;
        use windows_sys::Win32::NetworkManagement::IpHelper::{
            MIB_TCP_STATE_ESTAB, MIB_TCP_STATE_LISTEN,
        };
        let self_pid = 1000;
        let launcher_pid = 2000;
        let exitlag_pid = 3000;
        let mut names = HashMap::new();
        names.insert(launcher_pid, "launcher.exe".to_string());
        names.insert(exitlag_pid, "ExitLag.exe".to_string());

        let rows = vec![
            // Launcher ExitLag listening on loopback 127.0.0.1:37694
            MIB_TCPROW_OWNER_PID {
                dwState: MIB_TCP_STATE_LISTEN as u32,
                dwLocalAddr: u32::from_ne_bytes([127, 0, 0, 1]),
                dwLocalPort: 37694u16.to_be() as u32,
                dwRemoteAddr: 0,
                dwRemotePort: 0,
                dwOwningPid: launcher_pid,
            },
            // Standalone ExitLag WFP loopback interceptor on 127.0.0.1:46047 (Bound / dwRemotePort=0)
            MIB_TCPROW_OWNER_PID {
                dwState: 0,
                dwLocalAddr: u32::from_ne_bytes([127, 0, 0, 1]),
                dwLocalPort: 46047u16.to_be() as u32,
                dwRemoteAddr: 0,
                dwRemotePort: 0,
                dwOwningPid: exitlag_pid,
            },
            // Our outbound socket WFP-redirected from 1.2.3.5:7701 -> 127.0.0.1:46047
            MIB_TCPROW_OWNER_PID {
                dwState: MIB_TCP_STATE_ESTAB as u32,
                dwLocalAddr: u32::from_ne_bytes([127, 0, 0, 1]),
                dwLocalPort: 58763u16.to_be() as u32,
                dwRemoteAddr: u32::from_ne_bytes([127, 0, 0, 1]),
                dwRemotePort: 46047u16.to_be() as u32,
                dwOwningPid: self_pid,
            },
            // ExitLag.exe reverse established socket
            MIB_TCPROW_OWNER_PID {
                dwState: MIB_TCP_STATE_ESTAB as u32,
                dwLocalAddr: u32::from_ne_bytes([127, 0, 0, 1]),
                dwLocalPort: 46047u16.to_be() as u32,
                dwRemoteAddr: u32::from_ne_bytes([127, 0, 0, 1]),
                dwRemotePort: 58763u16.to_be() as u32,
                dwOwningPid: exitlag_pid,
            },
        ];

        assert_eq!(
            find_target_listener_pid(&rows, "127.0.0.1:37694".parse().unwrap(), self_pid),
            Some(launcher_pid)
        );
        assert_eq!(
            find_target_listener_pid(&rows, "127.0.0.1:46047".parse().unwrap(), self_pid),
            Some(exitlag_pid)
        );
        assert!(has_launcher_loopback_listener(&rows, &names));

        // Even when getpeername() reports virtual IP 1.2.3.5:7701, the kernel TCP
        // table resolves the redirected peer to ExitLag.exe (PID 3000).
        assert_eq!(
            find_connected_peer_pid(
                &rows,
                "127.0.0.1:58763".parse().unwrap(),
                "1.2.3.5:7701".parse().unwrap(),
                self_pid
            ),
            Some(exitlag_pid)
        );

        // Launcher with only outbound HTTPS (no loopback sockets) must not count as active.
        let https_only = vec![MIB_TCPROW_OWNER_PID {
            dwState: MIB_TCP_STATE_ESTAB as u32,
            dwLocalAddr: u32::from_ne_bytes([192, 168, 0, 135]),
            dwLocalPort: 59155u16.to_be() as u32,
            dwRemoteAddr: u32::from_ne_bytes([193, 233, 63, 184]),
            dwRemotePort: 443u16.to_be() as u32,
            dwOwningPid: launcher_pid,
        }];
        assert!(!has_launcher_loopback_listener(&https_only, &names));
    }
}
#[cfg(not(windows))]
fn sample(_local: SocketAddr, _remote: SocketAddr) -> Result<Option<(f64, f64)>> {
    anyhow::bail!("Native TCP RTT sampling requires Windows")
}
