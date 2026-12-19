//! SynapBench desktop wrapper.
//!
//! Loads the same built fixture-backed shell (`ui/dist/web`) as the browser
//! client inside a Tauri 2 / WebKitGTK window. The shell is read-only fixture
//! data: this wrapper registers no plugins, no network capability and no
//! remote origin. The only extra surface is the local fixture smoke hook
//! (`SYNAPBENCH_DESKTOP_SMOKE_DRIVER`, `SYNAPBENCH_DESKTOP_SMOKE_AXE`,
//! `SYNAPBENCH_DESKTOP_SMOKE_REPORT`), which the smoke harness sets to inject
//! its check driver and receive the boot marker and final JSON report. The
//! scripts are only read and injected when the report path is set; without it
//! the hook does nothing and the report commands fail closed.

use std::fs;
use std::path::Path;
use tauri::{WebviewUrl, WebviewWindowBuilder};

const SMOKE_DRIVER_ENV: &str = "SYNAPBENCH_DESKTOP_SMOKE_DRIVER";
const SMOKE_AXE_ENV: &str = "SYNAPBENCH_DESKTOP_SMOKE_AXE";
const SMOKE_REPORT_ENV: &str = "SYNAPBENCH_DESKTOP_SMOKE_REPORT";
const SMOKE_REPORT_MAX_BYTES: usize = 4 * 1024 * 1024;
const SMOKE_READY_MAX_BYTES: usize = 64 * 1024;

fn read_optional_script(variable: &str) -> Result<Option<String>, String> {
    let Ok(path) = std::env::var(variable) else {
        return Ok(None);
    };
    if path.is_empty() {
        return Ok(None);
    }
    fs::read_to_string(&path)
        .map(Some)
        .map_err(|_| format!("smoke_script_unreadable:{variable}"))
}

fn smoke_target_path(suffix: &str) -> Result<String, String> {
    let path = std::env::var(SMOKE_REPORT_ENV).map_err(|_| "smoke_disabled".to_string())?;
    if path.is_empty() {
        return Err("smoke_disabled".to_string());
    }
    Ok(format!("{path}{suffix}"))
}

/// Writes the payload through a same-directory temporary file and an atomic
/// rename so the polling harness never observes a partially written file.
fn write_smoke_json(path: &str, payload: String, max_bytes: usize) -> Result<(), String> {
    if payload.len() > max_bytes {
        return Err("smoke_report_too_large".to_string());
    }
    serde_json::from_str::<serde_json::Value>(&payload)
        .map_err(|_| "smoke_report_invalid_json".to_string())?;
    let temporary = format!("{path}.tmp");
    fs::write(Path::new(&temporary), payload.as_bytes())
        .map_err(|_| "smoke_report_write_failed".to_string())?;
    fs::rename(Path::new(&temporary), Path::new(path)).map_err(|_| {
        let _ = fs::remove_file(Path::new(&temporary));
        "smoke_report_write_failed".to_string()
    })
}

/// Receives the single final JSON report from the injected smoke driver.
#[tauri::command]
fn desktop_smoke_report(report: String) -> Result<(), String> {
    let path = smoke_target_path("")?;
    write_smoke_json(&path, report, SMOKE_REPORT_MAX_BYTES)
}

/// Receives the boot marker (shell rendered, fonts ready) from the driver so
/// the harness can measure wall-clock startup before the longer checks run.
#[tauri::command]
fn desktop_smoke_ready(ready: String) -> Result<(), String> {
    let path = smoke_target_path(".ready")?;
    write_smoke_json(&path, ready, SMOKE_READY_MAX_BYTES)
}

fn main() {
    let smoke_enabled = std::env::var(SMOKE_REPORT_ENV)
        .map(|path| !path.is_empty())
        .unwrap_or(false);
    let mut axe_script = None;
    let mut driver_script = None;
    if smoke_enabled {
        for (variable, target) in [
            (SMOKE_AXE_ENV, &mut axe_script),
            (SMOKE_DRIVER_ENV, &mut driver_script),
        ] {
            match read_optional_script(variable) {
                Ok(script) => *target = script,
                Err(message) => {
                    eprintln!("{message}");
                    std::process::exit(2);
                }
            }
        }
    }

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            desktop_smoke_report,
            desktop_smoke_ready
        ])
        .setup(move |app| {
            let mut window =
                WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                    .title("SynapBench")
                    .inner_size(1440.0, 900.0)
                    .min_inner_size(640.0, 480.0);
            if let Some(script) = &axe_script {
                window = window.initialization_script(script);
            }
            if let Some(script) = &driver_script {
                window = window.initialization_script(script);
            }
            window.build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running SynapBench desktop shell");
}
