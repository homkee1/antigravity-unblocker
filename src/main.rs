#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod patcher;
mod ui;
mod win_utils;

use std::path::PathBuf;
use std::process::ExitCode;

use eframe::egui;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        win_utils::attach_parent_console_if_needed();
        return run_cli(&args);
    }

    let viewport = egui::ViewportBuilder::default()
        .with_title("Antigravity Unblock")
        .with_inner_size([440.0, 625.0])
        .with_min_inner_size([410.0, 560.0])
        .with_decorations(false)
        .with_resizable(false)
        .with_icon(build_app_icon());

    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        ..Default::default()
    };

    match eframe::run_native(
        "Antigravity Unblock",
        options,
        Box::new(|cc| Ok(Box::new(ui::UnblockApp::new(cc)))),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            win_utils::attach_parent_console_if_needed();
            eprintln!("Ошибка запуска UI: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run_cli(args: &[String]) -> ExitCode {
    let mut mode = "status";
    let mut custom_dir: Option<PathBuf> = None;
    let mut custom_cli: Option<PathBuf> = None;
    let mut proxy_override: Option<String> = None;
    let mut relaunch = false;
    let mut keep_ag_ls_proxy = false;
    let mut no_proxy_forward = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--status" | "-s" => mode = "status",
            "--patch" | "--unlock" => mode = "patch",
            "--restore" | "--rollback" => mode = "restore",
            "--launch" => mode = "launch",
            "--relaunch" => relaunch = true,
            "--keep-ag-ls-proxy" => keep_ag_ls_proxy = true,
            "--no-proxy-forward" => no_proxy_forward = true,
            "--proxy" if i + 1 < args.len() => {
                proxy_override = win_utils::normalize_proxy_url(&args[i + 1]);
                i += 1;
            }
            "--dir" if i + 1 < args.len() => {
                custom_dir = Some(PathBuf::from(&args[i + 1]));
                i += 1;
            }
            "--agy" | "--cli" if i + 1 < args.len() => {
                custom_cli = Some(PathBuf::from(&args[i + 1]));
                i += 1;
            }
            "--help" | "-h" => {
                println!("AntigravityUnblock v{}", env!("CARGO_PKG_VERSION"));
                println!("  (без аргументов)       Запустить графический интерфейс");
                println!("  --status               Проверить Desktop, AG CLI (agy.exe) и прокси Windows");
                println!("  --patch [--relaunch]   Разблокировать вход (ineligible -> inexigible) и вернуть https_proxy");
                println!("  --launch [--proxy URL] (Пере)запустить Desktop с пробросом системного прокси Windows");
                println!("  --restore [--relaunch] Восстановить оригинальные бинарники из .orig.bak");
                println!("  --dir <путь>           Указать папку с Antigravity.exe вручную");
                println!("  --agy <путь>           Указать путь к agy.exe (или папку с ним) вручную");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("Неизвестный аргумент: {other} (используйте --help)");
                return ExitCode::FAILURE;
            }
        }
        i += 1;
    }

    let resolve_proxy = || -> Option<String> {
        if no_proxy_forward {
            return None;
        }
        proxy_override
            .clone()
            .or_else(|| win_utils::detect_active_proxy().map(|p| p.url))
    };

    match mode {
        "status" => match patcher::inspect_targets(custom_dir.as_deref(), custom_cli.as_deref()) {
            Ok(info) => {
                for t in &info.targets {
                    println!("Target:       {}", t.target.label);
                    println!("Binary:       {}", t.target.binary_path.display());
                    println!(
                        "Login:        ineligible={}, inexigible={} ({})",
                        t.ineligible_count,
                        t.inexigible_count,
                        if t.is_login_unlocked() {
                            "UNLOCKED"
                        } else {
                            "LOCKED"
                        }
                    );
                    println!(
                        "Proxy env:    https_proxy={}, AG_LS_PROXY={}",
                        t.https_proxy_count, t.ag_ls_proxy_count
                    );
                    println!("Backup:       {}", if t.has_backup { "yes" } else { "no" });
                    println!();
                }
                println!(
                    "Win Proxy:    {}",
                    info.detected_proxy
                        .as_ref()
                        .map(|p| format!("{} ({})", p.url, p.source))
                        .unwrap_or_else(|| "none (TUN / direct)".into())
                );
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("Ошибка: {e}");
                ExitCode::FAILURE
            }
        },
        "patch" => {
            let p = resolve_proxy();
            match patcher::apply_unlock(
                custom_dir.as_deref(),
                custom_cli.as_deref(),
                !keep_ag_ls_proxy,
                relaunch,
                p.as_deref(),
            ) {
                Ok(out) => {
                    println!("{}", out.summary);
                    for d in out.details {
                        println!("  - {d}");
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("Ошибка: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        "launch" => {
            let p = resolve_proxy();
            match patcher::launch_with_proxy(
                custom_dir.as_deref(),
                custom_cli.as_deref(),
                p.as_deref(),
            ) {
                Ok(out) => {
                    println!("{}", out.summary);
                    for d in out.details {
                        println!("  - {d}");
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("Ошибка: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        "restore" => {
            let p = resolve_proxy();
            match patcher::restore_original(
                custom_dir.as_deref(),
                custom_cli.as_deref(),
                relaunch,
                p.as_deref(),
            ) {
                Ok(out) => {
                    println!("{}", out.summary);
                    for d in out.details {
                        println!("  - {d}");
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("Ошибка: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => ExitCode::FAILURE,
    }
}

/// Generate a crisp 64x64 RGBA squircle indigo app icon procedurally (zero external assets).
fn build_app_icon() -> egui::IconData {
    let size = 64usize;
    let mut rgba = vec![0u8; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let fx = (x as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let fy = (y as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            // Smooth superellipse squircle mask
            let d = (fx.abs().powf(4.2) + fy.abs().powf(4.2)).powf(1.0 / 4.2);
            let idx = (y * size + x) * 4;
            if d <= 0.94 {
                let alpha = ((0.94 - d) * 28.0).clamp(0.0, 1.0);
                // Indigo-to-violet diagonal gradient
                let t = ((fx + fy) * 0.25 + 0.5).clamp(0.0, 1.0);
                let mut r = 79.0 + (124.0 - 79.0) * t;
                let mut g = 86.0 + (58.0 - 86.0) * t;
                let mut b = 246.0 + (237.0 - 246.0) * t;

                // Crisp white "A" chevron silhouette in center
                let left_leg = ((fx + 0.42 * (fy + 0.44)).abs() < 0.09)
                    && fy > -0.45
                    && fy < 0.45
                    && fx <= 0.06;
                let right_leg = ((fx - 0.42 * (fy + 0.44)).abs() < 0.09)
                    && fy > -0.45
                    && fy < 0.45
                    && fx >= -0.06;
                let crossbar = (fy - 0.14).abs() < 0.075 && fx.abs() < 0.23;

                if left_leg || right_leg || crossbar {
                    r = 250.0;
                    g = 252.0;
                    b = 255.0;
                }

                rgba[idx] = r as u8;
                rgba[idx + 1] = g as u8;
                rgba[idx + 2] = b as u8;
                rgba[idx + 3] = (alpha * 255.0) as u8;
            }
        }
    }
    egui::IconData {
        rgba,
        width: size as u32,
        height: size as u32,
    }
}
