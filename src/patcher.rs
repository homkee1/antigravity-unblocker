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

#[derive(Debug, Clone)]
pub struct AntigravityInstall {
    pub dir: PathBuf,
    pub exe: PathBuf,
    pub ls_exe: PathBuf,
    pub legacy_ext: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct BinaryInspection {
    pub install: AntigravityInstall,
    pub file_size_bytes: u64,
    pub ineligible_count: usize,
    pub inexigible_count: usize,
    pub https_proxy_count: usize,
    pub ag_ls_proxy_count: usize,
    pub has_backup: bool,
    pub running_processes: usize,
    pub detected_proxy: Option<DetectedProxy>,
}

impl BinaryInspection {
    pub fn is_login_unlocked(&self) -> bool {
        self.inexigible_count > 0 && self.ineligible_count == 0
    }

    pub fn needs_login_patch(&self) -> bool {
        self.ineligible_count > 0
    }

    pub fn needs_proxy_heal(&self) -> bool {
        self.ag_ls_proxy_count > 0 && self.https_proxy_count == 0
    }

    pub fn backup_path(&self) -> PathBuf {
        backup_path_for(&self.install.ls_exe)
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

pub fn discover_install(explicit_dir: Option<&Path>) -> Result<AntigravityInstall, String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = explicit_dir {
        candidates.push(dir.to_path_buf());
    }
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let base = PathBuf::from(local_app).join("Programs");
        candidates.push(base.join("Antigravity"));
        candidates.push(base.join("Antigravity IDE"));
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        candidates.push(PathBuf::from(pf).join("Antigravity"));
    }

    // Check Windows Uninstall registry keys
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
        if let Ok(uninstall) = RegKey::predef(hive).open_subkey_with_flags(subkey, KEY_READ) {
            for key_name in uninstall.enum_keys().flatten() {
                if let Ok(app_key) = uninstall.open_subkey_with_flags(&key_name, KEY_READ) {
                    let display: String = app_key.get_value("DisplayName").unwrap_or_default();
                    let loc: String = app_key.get_value("InstallLocation").unwrap_or_default();
                    if !loc.is_empty() && display.to_ascii_lowercase().contains("antigravity") {
                        candidates.push(PathBuf::from(loc));
                    }
                }
            }
        }
    }

    let mut seen = std::collections::HashSet::new();
    for dir in candidates {
        let norm = dir.to_string_lossy().to_ascii_lowercase();
        if norm.is_empty() || !seen.insert(norm) || !dir.is_dir() {
            continue;
        }
        let exe = dir.join("Antigravity.exe");
        if !exe.is_file() {
            continue;
        }
        if let Some(ls_exe) = find_language_server(&dir) {
            let legacy_ext = find_legacy_extension(&dir);
            return Ok(AntigravityInstall {
                dir,
                exe,
                ls_exe,
                legacy_ext,
            });
        }
    }

    Err("Antigravity не найден на этом ПК. Выберите папку установки вручную (обычно %LOCALAPPDATA%\\Programs\\Antigravity).".to_string())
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

pub fn inspect_install(explicit_dir: Option<&Path>) -> Result<BinaryInspection, String> {
    let install = discover_install(explicit_dir)?;
    inspect_known_install(install)
}

pub fn inspect_known_install(install: AntigravityInstall) -> Result<BinaryInspection, String> {
    let bytes = fs::read(&install.ls_exe)
        .map_err(|e| format!("Не удалось прочитать {}: {e}", install.ls_exe.display()))?;
    let file_size_bytes = bytes.len() as u64;
    let ineligible_count = count_exact(&bytes, NEEDLE_INELIGIBLE);
    let inexigible_count = count_exact(&bytes, NEEDLE_INEXIGIBLE);
    let https_proxy_count = count_exact(&bytes, NEEDLE_HTTPS_PROXY);
    let ag_ls_proxy_count = count_exact(&bytes, NEEDLE_AG_LS_PROXY);
    let has_backup = backup_path_for(&install.ls_exe).is_file();
    let running_processes = win_utils::find_running_ag_processes().len();
    let detected_proxy = win_utils::detect_active_proxy();

    Ok(BinaryInspection {
        install,
        file_size_bytes,
        ineligible_count,
        inexigible_count,
        https_proxy_count,
        ag_ls_proxy_count,
        has_backup,
        running_processes,
        detected_proxy,
    })
}

fn write_atomic(target: &Path, data: &[u8]) -> Result<(), String> {
    let mut tmp_os = target.as_os_str().to_os_string();
    tmp_os.push(".agtmp");
    let tmp_path = PathBuf::from(tmp_os);

    fs::write(&tmp_path, data)
        .map_err(|e| format!("Ошибка записи временного файла {}: {e}", tmp_path.display()))?;

    if let Err(e) = fs::rename(&tmp_path, target) {
        // On Windows fs::rename fails if destination exists when using older semantics or locked file;
        // try direct overwrite fallback if destination is writable, then clean up tmp.
        match fs::write(target, data) {
            Ok(()) => {
                let _ = fs::remove_file(&tmp_path);
            }
            Err(e2) => {
                let _ = fs::remove_file(&tmp_path);
                return Err(format!(
                    "Файл {} занят или недоступен для записи ({e}; {e2}). Закройте Antigravity и повторите.",
                    target.display()
                ));
            }
        }
    }
    Ok(())
}

pub fn apply_unlock(
    explicit_dir: Option<&Path>,
    heal_ag_ls_proxy: bool,
    auto_relaunch: bool,
    launch_proxy: Option<&str>,
) -> Result<ActionOutcome, String> {
    let before = inspect_install(explicit_dir)?;
    let mut details = Vec::new();

    let need_login = before.needs_login_patch();
    let need_proxy = heal_ag_ls_proxy && before.needs_proxy_heal();

    if !need_login && !need_proxy {
        if before.is_login_unlocked() {
            if auto_relaunch {
                launch_or_restart(&before.install.exe, &before.install.dir, launch_proxy, &mut details)?;
                let refreshed = inspect_known_install(before.install)?;
                return Ok(ActionOutcome {
                    summary: launch_summary(launch_proxy),
                    details,
                    refreshed,
                });
            }
            return Ok(ActionOutcome {
                summary: "Разблокировка входа уже активна — повторный патч не требуется.".into(),
                details: vec![format!(
                    "Найдено {} активных замен (inexigible).",
                    before.inexigible_count
                )],
                refreshed: before,
            });
        }
        return Err(
            "Сигнатура 'ineligible' не найдена в language_server.exe — возможно, формат бинарника изменился."
                .into(),
        );
    }

    let stopped = win_utils::stop_ag_processes(Duration::from_secs(6))?;
    if stopped > 0 {
        details.push(format!("Завершено процессов Antigravity: {stopped}"));
    }

    let bak = before.backup_path();
    if !bak.is_file() && need_login && before.ag_ls_proxy_count == 0 {
        fs::copy(&before.install.ls_exe, &bak)
            .map_err(|e| format!("Не удалось создать бэкап {}: {e}", bak.display()))?;
        details.push(format!("Сохранён чистый бэкап: {}", bak.display()));
    }

    let mut bytes = fs::read(&before.install.ls_exe)
        .map_err(|e| format!("Не удалось прочитать бинарник: {e}"))?;

    let mut login_replaced = 0usize;
    if need_login {
        login_replaced = replace_exact_in_place(&mut bytes, NEEDLE_INELIGIBLE, NEEDLE_INEXIGIBLE);
        details.push(format!(
            "Патч входа (ineligible -> inexigible): {login_replaced} вхождений"
        ));
    }

    let mut proxy_healed = 0usize;
    if need_proxy {
        proxy_healed = replace_exact_in_place(&mut bytes, NEEDLE_AG_LS_PROXY, NEEDLE_HTTPS_PROXY);
        details.push(format!(
            "Восстановлен системный прокси (AG_LS_PROXY -> https_proxy): {proxy_healed} вхождение"
        ));
    }

    write_atomic(&before.install.ls_exe, &bytes)?;

    // Optional legacy <2.4 unpacked extension.js patch
    if let Some(ext) = &before.install.legacy_ext {
        if let Ok(mut ext_bytes) = fs::read(ext) {
            if count_exact(&ext_bytes, NEEDLE_INELIGIBLE) > 0 {
                let ext_bak = backup_path_for(ext);
                if !ext_bak.is_file() {
                    let _ = fs::copy(ext, &ext_bak);
                }
                let n = replace_exact_in_place(&mut ext_bytes, NEEDLE_INELIGIBLE, NEEDLE_INEXIGIBLE);
                if n > 0 && write_atomic(ext, &ext_bytes).is_ok() {
                    details.push(format!("Обновлён legacy extension.js: {n} замен"));
                }
            }
        }
    }

    if auto_relaunch {
        win_utils::launch_antigravity(&before.install.exe, &before.install.dir, launch_proxy)?;
        details.push(if let Some(p) = launch_proxy {
            format!("Antigravity запущен с пробросом прокси ({p}).")
        } else {
            "Antigravity запущен повторно.".into()
        });
    }

    let refreshed = inspect_known_install(before.install)?;
    let summary = match (login_replaced > 0, proxy_healed > 0) {
        (true, true) => format!(
            "Готово! Вход разблокирован ({login_replaced} замен) и восстановлена совместимость с VPN."
        ),
        (true, false) => format!(
            "Готово! Вход в аккаунт разблокирован ({login_replaced} замен). Можно входить под вашим VPN."
        ),
        (false, true) => {
            "Готово! Совместимость с системным VPN/прокси восстановлена (AG_LS_PROXY -> https_proxy)."
                .into()
        }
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
        details.push(format!("Перезапуск: закрыто процессов Antigravity: {stopped}"));
    }
    win_utils::launch_antigravity(exe, dir, launch_proxy)?;
    details.push(if let Some(p) = launch_proxy {
        format!("Antigravity запущен с пробросом прокси: {p}")
    } else {
        "Antigravity запущен в обычном режиме (TUN / прямой выход).".into()
    });
    Ok(())
}

pub fn launch_with_proxy(
    explicit_dir: Option<&Path>,
    launch_proxy: Option<&str>,
) -> Result<ActionOutcome, String> {
    let before = inspect_install(explicit_dir)?;
    let mut details = Vec::new();
    launch_or_restart(&before.install.exe, &before.install.dir, launch_proxy, &mut details)?;
    let refreshed = inspect_known_install(before.install)?;
    Ok(ActionOutcome {
        summary: launch_summary(launch_proxy),
        details,
        refreshed,
    })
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
    auto_relaunch: bool,
    launch_proxy: Option<&str>,
) -> Result<ActionOutcome, String> {
    let before = inspect_install(explicit_dir)?;
    let mut details = Vec::new();

    if before.inexigible_count == 0 && !before.has_backup {
        return Ok(ActionOutcome {
            summary: "Бинарник уже находится в исходном состоянии.".into(),
            details,
            refreshed: before,
        });
    }

    let stopped = win_utils::stop_ag_processes(Duration::from_secs(6))?;
    if stopped > 0 {
        details.push(format!("Завершено процессов Antigravity: {stopped}"));
    }

    let bak = before.backup_path();
    if bak.is_file() {
        let orig_bytes = fs::read(&bak)
            .map_err(|e| format!("Не удалось прочитать бэкап {}: {e}", bak.display()))?;
        write_atomic(&before.install.ls_exe, &orig_bytes)?;
        details.push(format!("Восстановлено из бэкапа: {}", bak.display()));
    } else {
        let mut bytes = fs::read(&before.install.ls_exe)
            .map_err(|e| format!("Не удалось прочитать бинарник: {e}"))?;
        let n = replace_exact_in_place(&mut bytes, NEEDLE_INEXIGIBLE, NEEDLE_INELIGIBLE);
        write_atomic(&before.install.ls_exe, &bytes)?;
        details.push(format!(
            "Выполнен обратный патч (inexigible -> ineligible): {n} замен"
        ));
    }

    if let Some(ext) = &before.install.legacy_ext {
        let ext_bak = backup_path_for(ext);
        if ext_bak.is_file() {
            if let Ok(b) = fs::read(&ext_bak) {
                if write_atomic(ext, &b).is_ok() {
                    details.push("Восстановлен legacy extension.js из бэкапа.".into());
                }
            }
        }
    }

    if auto_relaunch {
        win_utils::launch_antigravity(&before.install.exe, &before.install.dir, launch_proxy)?;
        details.push("Antigravity запущен повторно.".into());
    }

    let refreshed = inspect_known_install(before.install)?;
    Ok(ActionOutcome {
        summary: "Оригинальный language_server.exe успешно восстановлен.".into(),
        details,
        refreshed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_preserves_case_and_reverses_cleanly() {
        let original = b"Ineligible INELIGIBLE ineligibleTiers name=ineligible https_proxy AG_LS_PROXY";
        let mut buf = original.to_vec();

        let n_login = replace_exact_in_place(&mut buf, NEEDLE_INELIGIBLE, NEEDLE_INEXIGIBLE);
        assert_eq!(n_login, 2);
        assert_eq!(
            &buf,
            b"Ineligible INELIGIBLE inexigibleTiers name=inexigible https_proxy AG_LS_PROXY"
        );

        let n_heal = replace_exact_in_place(&mut buf, NEEDLE_AG_LS_PROXY, NEEDLE_HTTPS_PROXY);
        assert_eq!(n_heal, 1);
        assert_eq!(count_exact(&buf, NEEDLE_HTTPS_PROXY), 2);
        assert_eq!(count_exact(&buf, NEEDLE_AG_LS_PROXY), 0);

        let n_rev = replace_exact_in_place(&mut buf, NEEDLE_INEXIGIBLE, NEEDLE_INELIGIBLE);
        assert_eq!(n_rev, 2);
        assert_eq!(count_exact(&buf, NEEDLE_INELIGIBLE), 2);
        assert_eq!(count_exact(&buf, NEEDLE_INEXIGIBLE), 0);
    }
}
