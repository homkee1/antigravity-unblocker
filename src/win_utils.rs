use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
use winreg::RegKey;

const TARGET_PROCESS_NAMES: &[&str] = &[
    "antigravity.exe",
    "antigravity ide.exe",
    "antigravity cli.exe",
    "agy.exe",
    "language_server.exe",
    "language_server_windows_x64.exe",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedProxy {
    pub url: String,
    pub source: String,
}

/// Attach to parent console when invoked with CLI flags so stdout/stderr are visible in PowerShell/CMD.
pub fn attach_parent_console_if_needed() {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

/// Normalize a user-supplied or registry proxy string into a URL usable by Go and Chromium.
pub fn normalize_proxy_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("socks5://")
    {
        return Some(trimmed.to_string());
    }
    if let Some(rest) = trimmed
        .strip_prefix("socks5h://")
        .or_else(|| trimmed.strip_prefix("socks://"))
    {
        return Some(format!("socks5://{rest}"));
    }
    if let Some(rest) = trimmed.strip_prefix("socks=") {
        return normalize_proxy_url(&format!("socks5://{rest}"));
    }

    // Handle per-protocol Windows ProxyServer syntax: "http=127.0.0.1:10808;https=127.0.0.1:10808"
    if trimmed.contains('=') {
        let mut https_val = None;
        let mut http_val = None;
        let mut socks_val = None;
        for part in trimmed.split(';') {
            let Some((k, v)) = part.split_once('=') else {
                continue;
            };
            let kl = k.trim().to_ascii_lowercase();
            let vt = v.trim();
            if vt.is_empty() {
                continue;
            }
            match kl.as_str() {
                "https" => https_val = Some(format!("http://{vt}")),
                "http" => http_val = Some(format!("http://{vt}")),
                "socks" | "socks5" => socks_val = Some(format!("socks5://{vt}")),
                _ => {}
            }
        }
        return https_val.or(http_val).or(socks_val);
    }

    Some(format!("http://{trimmed}"))
}

/// Detect active Windows System Proxy (v2rayN/Clash/Hiddify) or existing proxy env vars.
pub fn detect_active_proxy() -> Option<DetectedProxy> {
    if let Ok(inet) = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings", KEY_READ)
    {
        let enabled: u32 = inet.get_value("ProxyEnable").unwrap_or(0);
        let server: String = inet.get_value("ProxyServer").unwrap_or_default();
        if enabled == 1 {
            if let Some(url) = normalize_proxy_url(&server) {
                return Some(DetectedProxy {
                    url,
                    source: "Системный прокси Windows".to_string(),
                });
            }
        }
    }

    for key in ["AGY_LLM_GATEWAY_PROXY_URL", "HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy", "HTTP_PROXY"] {
        if let Ok(val) = std::env::var(key) {
            if let Some(url) = normalize_proxy_url(&val) {
                return Some(DetectedProxy {
                    url,
                    source: format!("Переменная {key}"),
                });
            }
        }
    }

    None
}

/// Return PIDs and names of currently running Antigravity / language_server processes.
pub fn find_running_ag_processes() -> Vec<(u32, String)> {
    let mut found = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return found;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = OsString::from_wide(&entry.szExeFile[..len])
                    .to_string_lossy()
                    .into_owned();
                let lower = name.to_ascii_lowercase();
                if TARGET_PROCESS_NAMES.iter().any(|&t| t == lower) {
                    found.push((entry.th32ProcessID, name));
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    found
}

/// Stop running Antigravity & language_server processes and wait up to `timeout` for locks to release.
pub fn stop_ag_processes(timeout: Duration) -> Result<usize, String> {
    let procs = find_running_ag_processes();
    if procs.is_empty() {
        return Ok(0);
    }

    let mut terminated = 0usize;
    for (pid, _) in &procs {
        unsafe {
            let handle = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, *pid);
            if !handle.is_null() {
                if TerminateProcess(handle, 0) != 0 {
                    terminated += 1;
                    WaitForSingleObject(handle, 2500);
                }
                CloseHandle(handle);
            }
        }
    }

    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if find_running_ag_processes().is_empty() {
            // Brief grace period for Windows file handle release
            std::thread::sleep(Duration::from_millis(250));
            return Ok(terminated);
        }
        std::thread::sleep(Duration::from_millis(120));
    }

    let remaining = find_running_ag_processes();
    if remaining.is_empty() {
        Ok(terminated)
    } else {
        Err(format!(
            "Не удалось закрыть процессы Antigravity ({}). Закройте окно вручную и повторите.",
            remaining
                .iter()
                .map(|(_, n)| n.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ))
    }
}

/// Launch Antigravity.exe detached, injecting proxy env vars so Go language_server.exe honors Windows proxy.
pub fn launch_antigravity(
    exe_path: &Path,
    work_dir: &Path,
    proxy_url: Option<&str>,
) -> Result<(), String> {
    let mut cmd = std::process::Command::new(exe_path);
    cmd.current_dir(work_dir);

    if let Some(proxy) = proxy_url.and_then(normalize_proxy_url) {
        cmd.arg(format!("--proxy-server={proxy}"))
            .arg("--proxy-bypass-list=<-loopback>;localhost;127.0.0.1;[::1]")
            .env("HTTP_PROXY", &proxy)
            .env("HTTPS_PROXY", &proxy)
            .env("ALL_PROXY", &proxy)
            .env("http_proxy", &proxy)
            .env("https_proxy", &proxy)
            .env("all_proxy", &proxy)
            .env("AGY_LLM_GATEWAY_PROXY_URL", &proxy)
            .env("AG_LS_PROXY", &proxy)
            .env("NO_PROXY", "localhost,127.0.0.1,::1")
            .env("no_proxy", "localhost,127.0.0.1,::1");
    }

    cmd.spawn()
        .map_err(|e| format!("Не удалось запустить Antigravity.exe: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_windows_proxy_formats() {
        assert_eq!(
            normalize_proxy_url("127.0.0.1:10808").as_deref(),
            Some("http://127.0.0.1:10808")
        );
        assert_eq!(
            normalize_proxy_url("http=127.0.0.1:10809;https=127.0.0.1:10808").as_deref(),
            Some("http://127.0.0.1:10808")
        );
        assert_eq!(
            normalize_proxy_url("socks=127.0.0.1:10808").as_deref(),
            Some("socks5://127.0.0.1:10808")
        );
        assert_eq!(
            normalize_proxy_url("socks5h://127.0.0.1:10808").as_deref(),
            Some("socks5://127.0.0.1:10808")
        );
        assert_eq!(normalize_proxy_url("   "), None);
    }
}
