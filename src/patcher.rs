use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use memchr::memmem;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};
use winreg::RegKey;

use crate::win_utils::{self, DetectedProxy};

pub const NEEDLE_INELIGIBLE: &[u8] = b"ineligible";
pub const NEEDLE_INEXIGIBLE: &[u8] = b"inexigible";
pub const NEEDLE_HTTPS_PROXY: &[u8] = b"https_proxy";
pub const NEEDLE_AG_LS_PROXY: &[u8] = b"AG_LS_PROXY";

const MIN_STANDALONE_CLI_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    DesktopEngine,
    CliBinary,
}

#[derive(Debug, Clone)]
pub struct DiscoveredTarget {
    pub kind: TargetKind,
    pub label: String,
    pub work_dir: PathBuf,
    pub launch_exe: Option<PathBuf>,
    pub binary_path: PathBuf,
    pub legacy_ext: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct TargetStatus {
    pub target: DiscoveredTarget,
    pub file_size_bytes: u64,
    pub ineligible_count: usize,
    pub inexigible_count: usize,
    pub https_proxy_count: usize,
    pub ag_ls_proxy_count: usize,
    pub has_backup: bool,
}

impl TargetStatus {
    pub fn is_login_unlocked(&self) -> bool {
        self.inexigible_count > 0 && self.ineligible_count == 0
    }

    pub fn needs_login_patch(&self) -> bool {
        self.ineligible_count > 0
    }

    pub fn needs_proxy_heal(&self) -> bool {
        self.ag_ls_proxy_count > 0 && self.https_proxy_count == 0
    }

    pub fn is_ready(&self) -> bool {
        self.is_login_unlocked() && !self.needs_proxy_heal()
    }

    pub fn can_restore(&self) -> bool {
        self.inexigible_count > 0 || self.has_backup
    }

    pub fn backup_path(&self) -> PathBuf {
        backup_path_for(&self.target.binary_path)
    }
}

#[derive(Debug, Clone)]
pub struct BinaryInspection {
    pub targets: Vec<TargetStatus>,
    pub running_processes: usize,
    pub detected_proxy: Option<DetectedProxy>,
}

impl BinaryInspection {
    pub fn desktop(&self) -> Option<&TargetStatus> {
        self.targets
            .iter()
            .find(|t| t.target.kind == TargetKind::DesktopEngine)
    }

    pub fn cli(&self) -> Option<&TargetStatus> {
        self.targets
            .iter()
            .find(|t| t.target.kind == TargetKind::CliBinary)
    }

    pub fn primary_launch_target(&self) -> Option<&DiscoveredTarget> {
        self.desktop()
            .and_then(|t| t.target.launch_exe.as_ref().map(|_| &t.target))
    }

    pub fn is_all_ready(&self) -> bool {
        !self.targets.is_empty() && self.targets.iter().all(TargetStatus::is_ready)
    }

    pub fn any_login_unlocked(&self) -> bool {
        self.targets.iter().any(TargetStatus::is_login_unlocked)
    }

    pub fn any_needs_login_patch(&self) -> bool {
        self.targets.iter().any(TargetStatus::needs_login_patch)
    }

    pub fn any_needs_proxy_heal(&self) -> bool {
        self.targets.iter().any(TargetStatus::needs_proxy_heal)
    }

    pub fn any_can_restore(&self) -> bool {
        self.targets.iter().any(TargetStatus::can_restore)
    }
}

#[derive(Debug, Clone)]
pub struct ActionOutcome {
    pub summary: String,
    pub details: Vec<String>,
    pub refreshed: BinaryInspection,
}

pub fn backup_path_for(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".orig.bak");
    PathBuf::from(os)
}

pub fn count_exact(haystack: &[u8], needle: &[u8]) -> usize {
    memmem::find_iter(haystack, needle).count()
}

/// Replace all exact case-sensitive occurrences of `from` with `to` in-place (equal length).
pub fn replace_exact_in_place(buf: &mut [u8], from: &[u8], to: &[u8]) -> usize {
    assert_eq!(from.len(), to.len(), "replacement lengths must match");
    let positions: Vec<usize> = memmem::find_iter(buf, from).collect();
    let mut last_end = 0usize;
    let mut replaced = 0usize;
    for pos in positions {
        if pos < last_end {
            continue;
        }
        buf[pos..pos + to.len()].copy_from_slice(to);
        last_end = pos + to.len();
        replaced += 1;
    }
    replaced
}

fn normalized_dedupe_key(path: &Path) -> String {
    fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_ascii_lowercase()
}

fn collect_uninstall_paths() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut desktop_dirs = Vec::new();
    let mut cli_bins = Vec::new();

    for (hive, subkey) in [
        (
            HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
    ] {
        let Ok(uninstall) = RegKey::predef(hive).open_subkey_with_flags(subkey, KEY_READ) else {
            continue;
        };
        for key_name in uninstall.enum_keys().flatten() {
            let Ok(app_key) = uninstall.open_subkey_with_flags(&key_name, KEY_READ) else {
                continue;
            };
            let display: String = app_key.get_value("DisplayName").unwrap_or_default();
            let display_low = display.to_ascii_lowercase();
            if !display_low.contains("antigravity") && display_low != "agy" {
                continue;
            }
            let loc: String = app_key.get_value("InstallLocation").unwrap_or_default();
            if !loc.is_empty() {
                let p = PathBuf::from(&loc);
                desktop_dirs.push(p.clone());
                cli_bins.push(p.join("agy.exe"));
                cli_bins.push(p.join("bin").join("agy.exe"));
            }
            let icon: String = app_key.get_value("DisplayIcon").unwrap_or_default();
            let cleaned = icon.split(',').next().unwrap_or("").trim().trim_matches('"');
            if cleaned.to_ascii_lowercase().ends_with("agy.exe") {
                cli_bins.push(PathBuf::from(cleaned));
            }
        }
    }

    (desktop_dirs, cli_bins)
}

fn find_language_server(root: &Path) -> Option<PathBuf> {
    for rel in [
        r"resources\bin\language_server.exe",
        r"resources\bin\language_server_windows_x64.exe",
        r"resources\app\extensions\antigravity\bin\language_server_windows_x64.exe",
    ] {
        let p = root.join(rel);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn find_legacy_extension(root: &Path) -> Option<PathBuf> {
    for rel in [
        r"resources\app\extensions\antigravity\dist\extension.js",
        r"resources\app\extensions\google.google-antigravity\dist\extension.js",
    ] {
        let p = root.join(rel);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn looks_like_standalone_agy(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    meta.is_file() && meta.len() >= MIN_STANDALONE_CLI_BYTES
}

pub fn discover_targets(
    explicit_dir: Option<&Path>,
    explicit_cli: Option<&Path>,
) -> Result<Vec<DiscoveredTarget>, String> {
    let (reg_desktop_dirs, reg_cli_bins) = collect_uninstall_paths();

    let mut desktop_candidates: Vec<PathBuf> = Vec::new();
    let mut cli_primary_candidates: Vec<PathBuf> = Vec::new();
    let mut cli_fallback_candidates: Vec<PathBuf> = Vec::new();

    if let Some(p) = explicit_cli {
        if p.is_file() {
            cli_primary_candidates.push(p.to_path_buf());
        } else if p.is_dir() {
            cli_primary_candidates.push(p.join("agy.exe"));
            cli_primary_candidates.push(p.join("bin").join("agy.exe"));
        } else {
            return Err(format!("Указанный путь AG CLI не найден: {}", p.display()));
        }
    }

    if let Some(p) = explicit_dir {
        if p.is_file() {
            let name_low = p
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if name_low.starts_with("agy") {
                cli_primary_candidates.push(p.to_path_buf());
            } else if let Some(parent) = p.parent() {
                desktop_candidates.push(parent.to_path_buf());
            }
        } else {
            desktop_candidates.push(p.to_path_buf());
            cli_primary_candidates.push(p.join("agy.exe"));
            cli_primary_candidates.push(p.join("bin").join("agy.exe"));
        }
    }

    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let base = PathBuf::from(&local_app).join("Programs");
        desktop_candidates.push(base.join("Antigravity"));
        desktop_candidates.push(base.join("Antigravity IDE"));
        cli_primary_candidates.push(base.join("Antigravity CLI").join("agy.exe"));
        cli_primary_candidates.push(base.join("agy").join("agy.exe"));
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        let base = PathBuf::from(pf);
        desktop_candidates.push(base.join("Antigravity"));
        cli_primary_candidates.push(base.join("Antigravity CLI").join("agy.exe"));
        cli_primary_candidates.push(base.join("Antigravity").join("bin").join("agy.exe"));
    }
    desktop_candidates.extend(reg_desktop_dirs);
    cli_primary_candidates.extend(reg_cli_bins);

    if let Ok(profile) = std::env::var("USERPROFILE") {
        let home = PathBuf::from(profile);
        cli_primary_candidates.push(home.join(".local").join("bin").join("agy.exe"));
        cli_primary_candidates.push(home.join(".gemini").join("bin").join("agy.exe"));
        cli_primary_candidates.push(home.join(".antigravity").join("bin").join("agy.exe"));
        cli_primary_candidates.push(home.join(".antigravity").join("agy.exe"));
        cli_primary_candidates.push(home.join("bin").join("agy.exe"));
        cli_fallback_candidates.push(home.join("Downloads").join("agy.exe"));
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            cli_primary_candidates.push(dir.join("agy.exe"));
        }
    }

    let mut targets = Vec::new();
    let mut seen = HashSet::new();

    // 1. Desktop target (at most one primary Desktop install)
    for dir in desktop_candidates {
        if !dir.is_dir() {
            continue;
        }
        let key = normalized_dedupe_key(&dir);
        if !seen.insert(key) {
            continue;
        }
        let exe = dir.join("Antigravity.exe");
        if !exe.is_file() {
            continue;
        }
        if let Some(ls_exe) = find_language_server(&dir) {
            cli_primary_candidates.push(dir.join("agy.exe"));
            cli_primary_candidates.push(dir.join("bin").join("agy.exe"));
            cli_primary_candidates.push(dir.join("resources").join("app").join("bin").join("agy.exe"));
            let legacy_ext = find_legacy_extension(&dir);
            targets.push(DiscoveredTarget {
                kind: TargetKind::DesktopEngine,
                label: "Antigravity Desktop".to_string(),
                work_dir: dir,
                launch_exe: Some(exe),
                binary_path: ls_exe,
                legacy_ext,
            });
            break;
        }
    }

    // 2. CLI target (`agy.exe`)
    seen.clear();
    let mut push_cli_if_valid = |cand: PathBuf, require_size_check: bool| -> bool {
        if !cand.is_file() {
            return false;
        }
        if require_size_check && !looks_like_standalone_agy(&cand) {
            return false;
        }
        let key = normalized_dedupe_key(&cand);
        if !seen.insert(key) {
            return false;
        }
        let work_dir = cand.parent().map(Path::to_path_buf).unwrap_or_default();
        targets.push(DiscoveredTarget {
            kind: TargetKind::CliBinary,
            label: "Antigravity CLI (agy.exe)".to_string(),
            work_dir,
            launch_exe: None,
            binary_path: cand,
            legacy_ext: None,
        });
        true
    };

    let mut found_cli = false;
    for cand in cli_primary_candidates {
        let is_explicit = explicit_cli.is_some()
            || explicit_dir.is_some_and(|p| normalized_dedupe_key(p) == normalized_dedupe_key(&cand));
        if push_cli_if_valid(cand, !is_explicit) {
            found_cli = true;
            break;
        }
    }
    if !found_cli {
        for cand in cli_fallback_candidates {
            if push_cli_if_valid(cand, true) {
                break;
            }
        }
    }

    if targets.is_empty() {
        return Err(
            "Не найдены ни Antigravity Desktop, ни AG CLI (agy.exe). Укажите папку или файл agy.exe вручную."
                .to_string(),
        );
    }

    Ok(targets)
}

fn inspect_target(target: DiscoveredTarget) -> Result<TargetStatus, String> {
    let bytes = fs::read(&target.binary_path)
        .map_err(|e| format!("Не удалось прочитать {}: {e}", target.binary_path.display()))?;
    let file_size_bytes = bytes.len() as u64;
    let ineligible_count = count_exact(&bytes, NEEDLE_INELIGIBLE);
    let inexigible_count = count_exact(&bytes, NEEDLE_INEXIGIBLE);
    let https_proxy_count = count_exact(&bytes, NEEDLE_HTTPS_PROXY);
    let ag_ls_proxy_count = count_exact(&bytes, NEEDLE_AG_LS_PROXY);
    let has_backup = backup_path_for(&target.binary_path).is_file();

    Ok(TargetStatus {
        target,
        file_size_bytes,
        ineligible_count,
        inexigible_count,
        https_proxy_count,
        ag_ls_proxy_count,
        has_backup,
    })
}

pub fn inspect_targets(
    explicit_dir: Option<&Path>,
    explicit_cli: Option<&Path>,
) -> Result<BinaryInspection, String> {
    let discovered = discover_targets(explicit_dir, explicit_cli)?;
    inspect_known_targets(discovered)
}

fn inspect_known_targets(discovered: Vec<DiscoveredTarget>) -> Result<BinaryInspection, String> {
    let mut targets = Vec::with_capacity(discovered.len());
    for t in discovered {
        targets.push(inspect_target(t)?);
    }
    Ok(BinaryInspection {
        targets,
        running_processes: win_utils::find_running_ag_processes().len(),
        detected_proxy: win_utils::detect_active_proxy(),
    })
}

fn write_atomic(target: &Path, data: &[u8]) -> Result<(), String> {
    let mut tmp_os = target.as_os_str().to_os_string();
    tmp_os.push(".agtmp");
    let tmp_path = PathBuf::from(tmp_os);

    fs::write(&tmp_path, data)
        .map_err(|e| format!("Ошибка записи временного файла {}: {e}", tmp_path.display()))?;

    if let Err(e) = fs::rename(&tmp_path, target) {
        match fs::write(target, data) {
            Ok(()) => {
                let _ = fs::remove_file(&tmp_path);
            }
            Err(e2) => {
                let _ = fs::remove_file(&tmp_path);
                return Err(format!(
                    "Файл {} занят или недоступен для записи ({e}; {e2}). Закройте Antigravity / agy и повторите.",
                    target.display()
                ));
            }
        }
    }
    Ok(())
}

fn patch_single_target(
    status: &TargetStatus,
    heal_ag_ls_proxy: bool,
    details: &mut Vec<String>,
) -> Result<(usize, usize), String> {
    let need_login = status.needs_login_patch();
    let need_proxy = heal_ag_ls_proxy && status.needs_proxy_heal();
    if !need_login && !need_proxy {
        return Ok((0, 0));
    }

    let bak = status.backup_path();
    if !bak.is_file() && need_login && status.ag_ls_proxy_count == 0 {
        fs::copy(&status.target.binary_path, &bak)
            .map_err(|e| format!("Не удалось создать бэкап {}: {e}", bak.display()))?;
        details.push(format!("[{}] Сохранён бэкап: {}", status.target.label, bak.display()));
    }

    let mut bytes = fs::read(&status.target.binary_path).map_err(|e| {
        format!(
            "Не удалось прочитать {}: {e}",
            status.target.binary_path.display()
        )
    })?;

    let mut login_replaced = 0usize;
    if need_login {
        login_replaced = replace_exact_in_place(&mut bytes, NEEDLE_INELIGIBLE, NEEDLE_INEXIGIBLE);
        details.push(format!(
            "[{}] Патч входа (ineligible -> inexigible): {login_replaced} замен",
            status.target.label
        ));
    }

    let mut proxy_healed = 0usize;
    if need_proxy {
        proxy_healed = replace_exact_in_place(&mut bytes, NEEDLE_AG_LS_PROXY, NEEDLE_HTTPS_PROXY);
        details.push(format!(
            "[{}] Возвращён прокси (AG_LS_PROXY -> https_proxy): {proxy_healed} замен",
            status.target.label
        ));
    }

    write_atomic(&status.target.binary_path, &bytes)?;

    if let Some(ext) = &status.target.legacy_ext {
        if let Ok(mut ext_bytes) = fs::read(ext) {
            if count_exact(&ext_bytes, NEEDLE_INELIGIBLE) > 0 {
                let ext_bak = backup_path_for(ext);
                if !ext_bak.is_file() {
                    let _ = fs::copy(ext, &ext_bak);
                }
                let n = replace_exact_in_place(&mut ext_bytes, NEEDLE_INELIGIBLE, NEEDLE_INEXIGIBLE);
                if n > 0 && write_atomic(ext, &ext_bytes).is_ok() {
                    details.push(format!("[{}] Обновлён legacy extension.js: {n} замен", status.target.label));
                }
            }
        }
    }

    Ok((login_replaced, proxy_healed))
}

fn restore_single_target(status: &TargetStatus, details: &mut Vec<String>) -> Result<bool, String> {
    if !status.can_restore() {
        return Ok(false);
    }

    let bak = status.backup_path();
    if bak.is_file() {
        let orig_bytes = fs::read(&bak)
            .map_err(|e| format!("Не удалось прочитать бэкап {}: {e}", bak.display()))?;
        write_atomic(&status.target.binary_path, &orig_bytes)?;
        details.push(format!(
            "[{}] Восстановлено из бэкапа: {}",
            status.target.label,
            bak.display()
        ));
    } else {
        let mut bytes = fs::read(&status.target.binary_path).map_err(|e| {
            format!(
                "Не удалось прочитать {}: {e}",
                status.target.binary_path.display()
            )
        })?;
        let n = replace_exact_in_place(&mut bytes, NEEDLE_INEXIGIBLE, NEEDLE_INELIGIBLE);
        write_atomic(&status.target.binary_path, &bytes)?;
        details.push(format!(
            "[{}] Обратный патч (inexigible -> ineligible): {n} замен",
            status.target.label
        ));
    }

    if let Some(ext) = &status.target.legacy_ext {
        let ext_bak = backup_path_for(ext);
        if ext_bak.is_file() {
            if let Ok(b) = fs::read(&ext_bak) {
                if write_atomic(ext, &b).is_ok() {
                    details.push(format!(
                        "[{}] Восстановлен legacy extension.js из бэкапа.",
                        status.target.label
                    ));
                }
            }
        }
    }

    Ok(true)
}

pub fn apply_unlock(
    explicit_dir: Option<&Path>,
    explicit_cli: Option<&Path>,
    heal_ag_ls_proxy: bool,
    auto_relaunch: bool,
    launch_proxy: Option<&str>,
) -> Result<ActionOutcome, String> {
    let before = inspect_targets(explicit_dir, explicit_cli)?;
    let mut details = Vec::new();

    let need_any_write = before
        .targets
        .iter()
        .any(|t| t.needs_login_patch() || (heal_ag_ls_proxy && t.needs_proxy_heal()));

    if !need_any_write {
        if before.any_login_unlocked() {
            if auto_relaunch {
                if let Some(desktop) = before.primary_launch_target() {
                    let exe = desktop.launch_exe.as_ref().expect("desktop has Antigravity.exe");
                    launch_or_restart(exe, &desktop.work_dir, launch_proxy, &mut details)?;
                    let list: Vec<_> = before.targets.iter().map(|t| t.target.clone()).collect();
                    let refreshed = inspect_known_targets(list)?;
                    return Ok(ActionOutcome {
                        summary: launch_summary(launch_proxy),
                        details,
                        refreshed,
                    });
                }
            }
            return Ok(ActionOutcome {
                summary: "Разблокировка входа уже активна — повторный патч не требуется.".into(),
                details: before
                    .targets
                    .iter()
                    .map(|t| {
                        format!(
                            "[{}] Активно {} замен (inexigible).",
                            t.target.label, t.inexigible_count
                        )
                    })
                    .collect(),
                refreshed: before,
            });
        }
        return Err(
            "Сигнатура 'ineligible' не найдена ни в одном бинарнике — возможно, формат изменился."
                .into(),
        );
    }

    let stopped = win_utils::stop_ag_processes(Duration::from_secs(6))?;
    if stopped > 0 {
        details.push(format!("Завершено процессов Antigravity / agy: {stopped}"));
    }

    let mut total_login = 0usize;
    let mut total_proxy = 0usize;
    let mut patched_labels = Vec::new();

    for status in &before.targets {
        let (l, p) = patch_single_target(status, heal_ag_ls_proxy, &mut details)?;
        if l > 0 || p > 0 {
            total_login += l;
            total_proxy += p;
            patched_labels.push(status.target.label.clone());
        }
    }

    if auto_relaunch {
        if let Some(desktop) = before.primary_launch_target() {
            let exe = desktop.launch_exe.as_ref().expect("desktop has Antigravity.exe");
            win_utils::launch_antigravity(exe, &desktop.work_dir, launch_proxy)?;
            details.push(if let Some(p) = launch_proxy {
                format!("Antigravity Desktop запущен с пробросом прокси ({p}).")
            } else {
                "Antigravity Desktop запущен повторно.".into()
            });
        } else if before.cli().is_some() {
            if let Some(p) = launch_proxy {
                details.push(format!(
                    "Для прокси в терминале используйте: set HTTPS_PROXY={p}"
                ));
            }
        }
    }

    let list: Vec<_> = before.targets.iter().map(|t| t.target.clone()).collect();
    let refreshed = inspect_known_targets(list)?;

    let scope = if patched_labels.is_empty() {
        String::new()
    } else {
        format!(" ({})", patched_labels.join(" + "))
    };
    let summary = match (total_login > 0, total_proxy > 0) {
        (true, true) => format!(
            "Готово{scope}! Вход разблокирован ({total_login} замен) и возвращён системный прокси."
        ),
        (true, false) => format!(
            "Готово{scope}! Вход разблокирован ({total_login} замен). Можно пользоваться под VPN."
        ),
        (false, true) => format!(
            "Готово{scope}! Совместимость с системным VPN/прокси восстановлена (AG_LS_PROXY -> https_proxy)."
        ),
        (false, false) => "Изменений не потребовалось.".into(),
    };

    Ok(ActionOutcome {
        summary,
        details,
        refreshed,
    })
}

pub fn launch_or_restart(
    exe: &Path,
    dir: &Path,
    launch_proxy: Option<&str>,
    details: &mut Vec<String>,
) -> Result<(), String> {
    let stopped = win_utils::stop_ag_processes(Duration::from_secs(6))?;
    if stopped > 0 {
        details.push(format!("Перезапуск: закрыто процессов Antigravity / agy: {stopped}"));
    }
    win_utils::launch_antigravity(exe, dir, launch_proxy)?;
    details.push(if let Some(p) = launch_proxy {
        format!("Antigravity Desktop запущен с пробросом прокси: {p}")
    } else {
        "Antigravity Desktop запущен в обычном режиме (TUN / прямой выход).".into()
    });
    Ok(())
}

pub fn launch_with_proxy(
    explicit_dir: Option<&Path>,
    explicit_cli: Option<&Path>,
    launch_proxy: Option<&str>,
) -> Result<ActionOutcome, String> {
    let before = inspect_targets(explicit_dir, explicit_cli)?;
    let mut details = Vec::new();
    let list: Vec<_> = before.targets.iter().map(|t| t.target.clone()).collect();

    if let Some(desktop) = before.primary_launch_target() {
        let exe = desktop.launch_exe.as_ref().expect("desktop has Antigravity.exe");
        launch_or_restart(exe, &desktop.work_dir, launch_proxy, &mut details)?;
        let refreshed = inspect_known_targets(list)?;
        Ok(ActionOutcome {
            summary: launch_summary(launch_proxy),
            details,
            refreshed,
        })
    } else {
        let msg = if let Some(p) = launch_proxy {
            format!("AG CLI (agy.exe) запускается в терминале: задайте HTTPS_PROXY={p}")
        } else {
            "AG CLI (agy.exe) готов — запускайте agy в терминале под вашим TUN-VPN.".to_string()
        };
        details.push(msg.clone());
        Ok(ActionOutcome {
            summary: msg,
            details,
            refreshed: before,
        })
    }
}

fn launch_summary(launch_proxy: Option<&str>) -> String {
    if let Some(p) = launch_proxy {
        format!("Antigravity запущен с прокси {p} (ошибки 400 быть не должно).")
    } else {
        "Antigravity запущен — можно входить под вашим TUN-VPN.".into()
    }
}

pub fn restore_original(
    explicit_dir: Option<&Path>,
    explicit_cli: Option<&Path>,
    auto_relaunch: bool,
    launch_proxy: Option<&str>,
) -> Result<ActionOutcome, String> {
    let before = inspect_targets(explicit_dir, explicit_cli)?;
    let mut details = Vec::new();

    if !before.any_can_restore() {
        return Ok(ActionOutcome {
            summary: "Все бинарники уже находятся в исходном состоянии.".into(),
            details,
            refreshed: before,
        });
    }

    let stopped = win_utils::stop_ag_processes(Duration::from_secs(6))?;
    if stopped > 0 {
        details.push(format!("Завершено процессов Antigravity / agy: {stopped}"));
    }

    let mut restored_labels = Vec::new();
    for status in &before.targets {
        if restore_single_target(status, &mut details)? {
            restored_labels.push(status.target.label.clone());
        }
    }

    if auto_relaunch {
        if let Some(desktop) = before.primary_launch_target() {
            let exe = desktop.launch_exe.as_ref().expect("desktop has Antigravity.exe");
            win_utils::launch_antigravity(exe, &desktop.work_dir, launch_proxy)?;
            details.push("Antigravity Desktop запущен повторно.".into());
        }
    }

    let list: Vec<_> = before.targets.iter().map(|t| t.target.clone()).collect();
    let refreshed = inspect_known_targets(list)?;
    let summary = if restored_labels.is_empty() {
        "Оригинальные файлы уже восстановлены.".to_string()
    } else {
        format!(
            "Оригинальные файлы восстановлены ({}).",
            restored_labels.join(" + ")
        )
    };

    Ok(ActionOutcome {
        summary,
        details,
        refreshed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_preserves_case_and_reverses_cleanly() {
        let original =
            b"Ineligible INELIGIBLE ineligibleTiers name=ineligible ineligible_reason eligible https_proxy AG_LS_PROXY";
        let mut buf = original.to_vec();

        let n_login = replace_exact_in_place(&mut buf, NEEDLE_INELIGIBLE, NEEDLE_INEXIGIBLE);
        assert_eq!(n_login, 3);
        assert_eq!(
            &buf,
            b"Ineligible INELIGIBLE inexigibleTiers name=inexigible inexigible_reason eligible https_proxy AG_LS_PROXY"
        );

        let n_heal = replace_exact_in_place(&mut buf, NEEDLE_AG_LS_PROXY, NEEDLE_HTTPS_PROXY);
        assert_eq!(n_heal, 1);
        assert_eq!(count_exact(&buf, NEEDLE_HTTPS_PROXY), 2);
        assert_eq!(count_exact(&buf, NEEDLE_AG_LS_PROXY), 0);

        let n_rev = replace_exact_in_place(&mut buf, NEEDLE_INEXIGIBLE, NEEDLE_INELIGIBLE);
        assert_eq!(n_rev, 3);
        assert_eq!(count_exact(&buf, NEEDLE_INELIGIBLE), 3);
        assert_eq!(count_exact(&buf, NEEDLE_INEXIGIBLE), 0);
    }

    #[test]
    fn agy_cli_proto_descriptor_leaves_eligible_intact() {
        let proto = b"eligible\x18\x07\x12\x11ineligible_reasonR\x10ineligibleReason";
        let mut buf = proto.to_vec();
        let n = replace_exact_in_place(&mut buf, NEEDLE_INELIGIBLE, NEEDLE_INEXIGIBLE);
        assert_eq!(n, 2);
        assert!(memmem::find(&buf, b"eligible\x18\x07").is_some());
        assert!(memmem::find(&buf, b"inexigible_reason").is_some());
        assert!(memmem::find(&buf, b"inexigibleReason").is_some());
    }

    #[test]
    fn disk_patch_backup_and_restore_roundtrip() {
        let temp_root = std::env::temp_dir().join(format!(
            "ag_unblock_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&temp_root);
        fs::create_dir_all(&temp_root).unwrap();

        let agy_path = temp_root.join("agy.exe");
        let original = b"MZ_FAKE_AGY ineligibleTiers name=ineligible AG_LS_PROXY eligible";
        fs::write(&agy_path, original).unwrap();

        let target = DiscoveredTarget {
            kind: TargetKind::CliBinary,
            label: "Antigravity CLI (agy.exe)".into(),
            work_dir: temp_root.clone(),
            launch_exe: None,
            binary_path: agy_path.clone(),
            legacy_ext: None,
        };
        let status = inspect_target(target.clone()).unwrap();
        assert!(status.needs_login_patch());
        assert!(status.needs_proxy_heal());

        let mut details = Vec::new();
        let (login_n, proxy_n) = patch_single_target(&status, true, &mut details).unwrap();
        assert_eq!(login_n, 2);
        assert_eq!(proxy_n, 1);

        let patched_status = inspect_target(target).unwrap();
        assert!(patched_status.is_ready());
        assert_eq!(patched_status.ineligible_count, 0);
        assert_eq!(patched_status.ag_ls_proxy_count, 0);

        let restored = restore_single_target(&patched_status, &mut details).unwrap();
        assert!(restored);
        let after_bytes = fs::read(&agy_path).unwrap();
        assert_eq!(after_bytes, b"MZ_FAKE_AGY ineligibleTiers name=ineligible https_proxy eligible");

        let _ = fs::remove_dir_all(&temp_root);
    }
}
