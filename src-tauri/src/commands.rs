use tauri::{Emitter, Manager};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use crate::course;
use crate::media_server::MediaServerInfo;
use crate::playback::{now_secs, PlaybackStore};
use crate::workspace::{validate_name, PathMode, WorkspaceState};

type Ws<'a> = tauri::State<'a, WorkspaceState>;

fn path_string(p: &Path) -> String {
    p.to_string_lossy().to_string()
}

const ALLOWED_EXTENSIONS: &[&str] = &[
    "md", "excalidraw", "mp4", "mp3", "wav", "m4a", "flac", "ogg", "pdf", "txt",
];

/// Tauri managed state: maps absolute file path → child process PID.
/// Used to cancel running transcription jobs.
pub struct TranscriptionJobs(pub Arc<Mutex<HashMap<String, u32>>>);

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileNode {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    /// Set on folders marked as a course (explorer badge).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub course: Option<course::CourseMarks>,
}

/// Makes `path` the workspace root and opens the asset protocol for it.
fn activate_root(app: &tauri::AppHandle, ws: &WorkspaceState, path: &Path) -> Result<PathBuf, String> {
    let root = ws.set_root(path)?;
    // Asset protocol scope is empty in tauri.conf.json; allow only the root.
    // Previously opened roots stay allowed until restart (the scope has no revoke
    // short of `forbid`, which would block reopening that folder).
    app.asset_protocol_scope()
        .allow_directory(&root, true)
        .map_err(|e| format!("Cannot allow asset access for workspace: {}", e))?;
    Ok(root)
}

#[tauri::command]
pub async fn pick_directory(app: tauri::AppHandle, ws: Ws<'_>) -> Result<Option<String>, String> {
    let picked = pick_directory_dialog(&app).await?;
    let Some(picked) = picked else { return Ok(None) };
    let root = activate_root(&app, &ws, Path::new(&picked))?;
    ws.persist_root()?;
    Ok(Some(path_string(&root)))
}

/// Restores the workspace root from `appDataDir/workspace.json` (Rust-owned).
/// Returns None if no workspace was saved or the folder no longer exists.
#[tauri::command]
pub fn restore_workspace(app: tauri::AppHandle, ws: Ws<'_>) -> Result<Option<String>, String> {
    let Some(root) = ws.restore_root() else { return Ok(None) };
    let root = activate_root(&app, &ws, &root)?;
    Ok(Some(path_string(&root)))
}

async fn pick_directory_dialog(app: &tauri::AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    use std::sync::mpsc;

    let (tx, rx) = mpsc::channel();

    // pick_folder dispatches to the main thread internally (required on macOS),
    // then calls the callback on completion. blocking_pick_folder does NOT do this
    // and will hang when called from a background command thread.
    app.dialog()
        .file()
        .set_title("Open Folder")
        .pick_folder(move |result| {
            let _ = tx.send(result);
        });

    tauri::async_runtime::spawn_blocking(move || {
        rx.recv()
            .map(|p| p.map(|f| f.to_string()))
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn read_dir(ws: Ws<'_>, path: String) -> Result<Vec<FileNode>, String> {
    let dir = ws.resolve_in_root(&path, PathMode::Existing)?;
    let entries = std::fs::read_dir(&dir).map_err(|e| e.to_string())?;

    let mut nodes: Vec<FileNode> = entries
        .filter_map(|e| e.ok())
        .filter_map(|entry| {
            let file_name = entry.file_name();
            let name = file_name.to_string_lossy().to_string();

            // Hide dotfiles
            if name.starts_with('.') {
                return None;
            }

            let path = entry.path();
            let is_dir = path.is_dir();

            if !is_dir {
                let ext = path.extension()?.to_string_lossy().to_lowercase();
                if !ALLOWED_EXTENSIONS.contains(&ext.as_str()) {
                    return None;
                }
            }

            Some(FileNode {
                name,
                course: if is_dir { course::marks(&path) } else { None },
                path: path.to_string_lossy().to_string(),
                is_dir,
            })
        })
        .collect();

    // Dirs first, then files — both alphabetically
    nodes.sort_by(|a, b| match (a.is_dir, b.is_dir) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
    });

    Ok(nodes)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineEntry {
    pub name: String,
    pub path: String,
    pub modified_secs: i64,
}

/// Every file and folder in the workspace for filename search (M2), minus the
/// §4 deny-list, `node_modules/`, dot-folders and symlinks. Capped at 50k
/// entries; `truncated` is set when the cap was hit.
///
/// Async, with the walk on a blocking worker: a large workspace must not
/// stall the main thread (sync commands run there).
#[tauri::command]
pub async fn list_workspace_files(ws: Ws<'_>) -> Result<crate::file_index::FileList, String> {
    let root = ws.require_root()?;
    tauri::async_runtime::spawn_blocking(move || {
        crate::file_index::list_files(&root, crate::file_index::MAX_ENTRIES)
    })
    .await
    .map_err(|e| format!("File listing failed: {}", e))
}

#[tauri::command]
pub fn get_timeline(ws: Ws<'_>) -> Result<Vec<TimelineEntry>, String> {
    let root = ws.require_root()?;
    let mut entries = Vec::new();
    collect_timeline(&root, &mut entries);
    entries.sort_by(|a, b| b.modified_secs.cmp(&a.modified_secs));
    entries.truncate(100);
    Ok(entries)
}

fn collect_timeline(dir: &std::path::Path, out: &mut Vec<TimelineEntry>) {
    let Ok(read) = std::fs::read_dir(dir) else { return };

    for entry in read.filter_map(|e| e.ok()) {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();

        if name.starts_with('.') {
            continue;
        }

        // Do not follow symlinks: they may lead outside the workspace root.
        let Ok(file_type) = entry.file_type() else { continue };
        if file_type.is_symlink() {
            continue;
        }

        if file_type.is_dir() {
            collect_timeline(&path, out);
        } else {
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();

            if !ALLOWED_EXTENSIONS.contains(&ext.as_str()) {
                continue;
            }

            let modified_secs = path
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);

            out.push(TimelineEntry {
                name,
                path: path.to_string_lossy().to_string(),
                modified_secs,
            });
        }
    }
}

/// Returns the mtime of a single file as a Unix timestamp (seconds).
#[tauri::command]
pub fn get_file_mtime(ws: Ws<'_>, path: String) -> Result<i64, String> {
    let path = ws.resolve_in_root(&path, PathMode::Existing)?;
    std::fs::metadata(&path)
        .map_err(|e| e.to_string())?
        .modified()
        .map_err(|e| e.to_string())
        .map(|t| {
            t.duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
        })
}

/// Returns the absolute path to layout.json in appDataDir.
#[tauri::command]
pub fn get_layout_path(app: tauri::AppHandle) -> Result<String, String> {
    let path = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("layout.json");

    path.to_str()
        .map(|s| s.to_string())
        .ok_or_else(|| "Failed to convert layout path to string".to_string())
}

/// Returns the absolute path to settings.json in appDataDir.
#[tauri::command]
pub fn get_settings_path(app: tauri::AppHandle) -> Result<String, String> {
    let path = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("settings.json");

    path.to_str()
        .map(|s| s.to_string())
        .ok_or_else(|| "Failed to convert settings path to string".to_string())
}

/// Returns the absolute path to keybindings.json in appDataDir.
#[tauri::command]
pub fn get_keybindings_path(app: tauri::AppHandle) -> Result<String, String> {
    let path = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("keybindings.json");

    path.to_str()
        .map(|s| s.to_string())
        .ok_or_else(|| "Failed to convert keybindings path to string".to_string())
}

/// Returns the current OS platform identifier.
#[tauri::command]
pub fn get_platform() -> &'static str {
    #[cfg(target_os = "macos")]
    { "macos" }
    #[cfg(target_os = "windows")]
    { "windows" }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    { "linux" }
}


/// Returns the companion .transcription.json path for a given media file.
/// e.g. "/foo/lecture.mp4" → "/foo/lecture.transcription.json"
#[tauri::command]
pub fn get_transcript_path(ws: Ws<'_>, file_path: String) -> Result<String, String> {
    let media = ws.resolve_in_root(&file_path, PathMode::Existing)?;
    let out = ws.resolve_in_root(transcript_path_for(&media)?, PathMode::New)?;
    Ok(path_string(&out))
}

fn transcript_path_for(media: &Path) -> Result<PathBuf, String> {
    let stem = media
        .file_stem()
        .ok_or_else(|| format!("No file name in \"{}\"", media.display()))?
        .to_string_lossy();
    Ok(media.with_file_name(format!("{}.transcription.json", stem)))
}

/// Reads the companion .transcription.json for a media file.
#[tauri::command]
pub fn read_transcript(ws: Ws<'_>, file_path: String) -> Result<serde_json::Value, String> {
    let media = ws.resolve_in_root(&file_path, PathMode::Existing)?;
    let out_path = ws.resolve_in_root(transcript_path_for(&media)?, PathMode::Existing)?;
    let raw = std::fs::read_to_string(&out_path)
        .map_err(|e| format!("Cannot read {}: {}", out_path.display(), e))?;
    serde_json::from_str(&raw).map_err(|e| e.to_string())
}

/// Writes (overwrites) the companion .transcription.json for a media file.
#[tauri::command]
pub fn save_transcript(ws: Ws<'_>, file_path: String, data: serde_json::Value) -> Result<(), String> {
    let media = ws.resolve_in_root(&file_path, PathMode::Existing)?;
    let out_path = ws.resolve_in_root(transcript_path_for(&media)?, PathMode::New)?;
    let pretty = serde_json::to_string_pretty(&data).map_err(|e| e.to_string())?;
    std::fs::write(&out_path, pretty).map_err(|e| format!("Cannot write {}: {}", out_path.display(), e))
}

/// Spawns the Python transcription sidecar and streams NDJSON progress events
/// back to the frontend via Tauri events.
///
/// Events emitted on `app`:
///   "transcription:progress"  →  { filePath, stage, percent }
///   "transcription:done"      →  { filePath, outputPath }
///   "transcription:error"     →  { filePath, message }
/// Find the best available Python interpreter that has whisper packages installed.
/// Priority order:
///   1. Explicit user override (settings)
///   2. Managed uv environment in appDataDir (production path)
///   3. Known conda env locations (developer fallback — macOS strips PATH for GUI apps)
///   4. "python3" (last resort — will fail cleanly if no backends are installed)
fn resolve_python(python_path: Option<&str>, app_data_dir: Option<&std::path::Path>) -> String {
    // 1. Honour explicit user setting
    if let Some(p) = python_path {
        if !p.trim().is_empty() {
            return p.to_string();
        }
    }

    // 2. Managed uv environment — created by setup_python_env, lives in appDataDir
    if let Some(data_dir) = app_data_dir {
        #[cfg(unix)]
        let managed = data_dir.join("python_env").join("bin").join("python3");
        #[cfg(windows)]
        let managed = data_dir.join("python_env").join("Scripts").join("python.exe");

        if managed.exists() {
            return managed.to_string_lossy().to_string();
        }
    }

    // 3. Known conda env locations — developer fallback
    //    macOS GUI apps get a stripped PATH (/usr/bin:/bin only), so absolute paths are required.
    let home = std::env::var("HOME").unwrap_or_default();
    let candidates: &[&str] = &[
        "/opt/homebrew/Caskroom/miniconda/base/envs/adrianlm/bin/python3",
        "/opt/homebrew/Caskroom/miniforge3/base/envs/adrianlm/bin/python3",
        "~/miniconda3/envs/adrianlm/bin/python3",
        "~/miniforge3/envs/adrianlm/bin/python3",
        "~/opt/miniconda3/envs/adrianlm/bin/python3",
        "/opt/homebrew/bin/python3",
    ];

    for candidate in candidates {
        let expanded = candidate.replacen("~", &home, 1);
        if std::path::Path::new(&expanded).exists() {
            let ok = std::process::Command::new(&expanded)
                .args(["-c", "import faster_whisper"])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
                || std::process::Command::new(&expanded)
                    .args(["-c", "import mlx_whisper"])
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false);
            if ok {
                return expanded;
            }
        }
    }

    // 4. Fall back — produces a clean ImportError the frontend can surface
    "python3".to_string()
}

/// Locate the uv binary.
/// Checks well-known install locations first (uv self-installs to ~/.local/bin or ~/.cargo/bin),
/// then tries PATH. Returns None if uv is not found.
fn find_uv() -> Option<String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let candidates = [
        format!("{}/.local/bin/uv", home),   // `curl … | sh` default
        format!("{}/.cargo/bin/uv", home),   // cargo install uv
        "/usr/local/bin/uv".to_string(),
        "/opt/homebrew/bin/uv".to_string(),
    ];
    for c in &candidates {
        if std::path::Path::new(c).exists() {
            return Some(c.clone());
        }
    }
    // Try uv via PATH (works in shell-launched dev mode)
    if std::process::Command::new("uv")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        return Some("uv".to_string());
    }
    None
}

/// Returns the path to the managed Python interpreter inside appDataDir/python_env,
/// or None if the environment has not been set up yet.
#[tauri::command]
pub fn get_managed_python_path(app: tauri::AppHandle) -> Result<Option<String>, String> {
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;

    #[cfg(unix)]
    let python = data_dir.join("python_env").join("bin").join("python3");
    #[cfg(windows)]
    let python = data_dir.join("python_env").join("Scripts").join("python.exe");

    Ok(if python.exists() {
        Some(python.to_string_lossy().to_string())
    } else {
        None
    })
}

/// Creates a uv-managed Python virtual environment in appDataDir/python_env and
/// installs the packages from sidecar/requirements.txt (embedded at compile time).
///
/// Progress is reported via Tauri events:
///   "env:setup_progress"  →  { stage: string, percent: number }
///   "env:setup_done"      →  { pythonPath: string }
///   "env:setup_error"     →  { message: string }
#[tauri::command]
pub async fn setup_python_env(app: tauri::AppHandle) -> Result<(), String> {
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;

    tauri::async_runtime::spawn(async move {
        // Embedded at compile time — always available even in a bundled app
        let requirements = include_str!("../../sidecar/requirements.txt");

        macro_rules! emit_progress {
            ($stage:expr, $pct:expr) => {
                let _ = app.emit("env:setup_progress", serde_json::json!({
                    "stage": $stage,
                    "percent": $pct
                }));
            };
        }
        macro_rules! emit_error {
            ($msg:expr) => {
                let _ = app.emit("env:setup_error", serde_json::json!({ "message": $msg }));
                return;
            };
        }

        emit_progress!("Locating uv…", 2);
        let uv = match find_uv() {
            Some(p) => p,
            None => {
                emit_error!(
                    "uv not found. Install it with:\n  curl -LsSf https://astral.sh/uv/install.sh | sh\nthen restart AdrianLM."
                );
            }
        };

        emit_progress!("Creating Python environment…", 5);
        let env_dir = data_dir.join("python_env");

        let venv_status = std::process::Command::new(&uv)
            .args(["venv", &env_dir.to_string_lossy()])
            .output();

        match venv_status {
            Ok(out) if out.status.success() => {}
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).to_string();
                emit_error!(format!("Failed to create virtual environment:\n{}", err));
            }
            Err(e) => {
                emit_error!(format!("Failed to run uv venv: {}", e));
            }
        }

        let req_path = data_dir.join("requirements.txt");
        if let Err(e) = std::fs::write(&req_path, requirements) {
            emit_error!(format!("Failed to write requirements: {}", e));
        }

        emit_progress!("Installing packages…", 15);

        let mut child = match std::process::Command::new(&uv)
            .args([
                "pip", "install",
                "--python", &env_dir.to_string_lossy(),
                "-r", &req_path.to_string_lossy(),
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                emit_error!(format!("Failed to spawn uv pip install: {}", e));
            }
        };

        // Stream stderr — uv prints one line per downloaded/installed package.
        // Count " + packagename" lines (installs) to drive a rough progress bar.
        use std::io::BufRead;
        let stderr = child.stderr.take().expect("stderr piped");
        let mut installed = 0u32;
        let expected: u32 = 30; // rough estimate for faster-whisper + mlx-whisper tree

        for line in std::io::BufReader::new(stderr).lines() {
            let Ok(line) = line else { continue };
            let t = line.trim().to_string();
            if t.starts_with("+ ") || t.starts_with("Installed") {
                installed += 1;
                // Map 0..expected → 15..90 %
                let pct = 15 + (installed.min(expected) * 75 / expected);
                let stage = if t.starts_with("Installed") {
                    "Finalizing…".to_string()
                } else {
                    let pkg = t.trim_start_matches("+ ").split_whitespace().next().unwrap_or("");
                    format!("Installing {}…", pkg)
                };
                emit_progress!(stage, pct);
            } else if t.starts_with("error") || t.starts_with("Error") {
                // Kill the child before emitting error (emit_error! returns)
                let _ = child.kill();
                emit_error!(format!("Package installation failed:\n{}", t));
            }
        }

        match child.wait() {
            Ok(s) if s.success() => {}
            Ok(s) => {
                emit_error!(format!("uv pip install exited with code {:?}", s.code()));
            }
            Err(e) => {
                emit_error!(format!("Failed to wait for uv pip install: {}", e));
            }
        }

        #[cfg(unix)]
        let python_bin = env_dir.join("bin").join("python3");
        #[cfg(windows)]
        let python_bin = env_dir.join("Scripts").join("python.exe");

        emit_progress!("Done", 100);
        let _ = app.emit("env:setup_done", serde_json::json!({
            "pythonPath": python_bin.to_string_lossy()
        }));
    });

    Ok(())
}

#[tauri::command]
pub async fn transcribe_file(
    app: tauri::AppHandle,
    state: tauri::State<'_, TranscriptionJobs>,
    ws: Ws<'_>,
    file_path: String,
    model: Option<String>,
    language: Option<String>,
    diarize: Option<bool>,
    hf_token: Option<String>,
    python_path: Option<String>,
) -> Result<(), String> {
    // The sidecar reads this file and writes its .transcription.json next to it,
    // so both must lie in the workspace.
    let input = ws.resolve_in_root(&file_path, PathMode::Existing)?;
    ws.resolve_in_root(transcript_path_for(&input)?, PathMode::New)?;
    let script = format!("{}/../sidecar/transcriber.py", env!("CARGO_MANIFEST_DIR"));
    let model_name = model.unwrap_or_else(|| "large-v3-turbo".to_string());
    let app_data_dir = app.path().app_data_dir().ok();
    let python = resolve_python(python_path.as_deref(), app_data_dir.as_deref());
    let do_diarize = diarize.unwrap_or(false);
    let fp = file_path.clone();
    let jobs_arc = state.0.clone();

    tauri::async_runtime::spawn(async move {
        let mut cmd = std::process::Command::new(&python);
        // `fp` (frontend string) stays the job key and event id; the sidecar
        // gets the canonical, guarded path.
        cmd.arg(&script)
            .arg("--file").arg(&input)
            .arg("--model").arg(&model_name)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());

        if let Some(lang) = &language {
            cmd.arg("--language").arg(lang);
        }
        if do_diarize {
            cmd.arg("--diarize");
        }
        if let Some(token) = &hf_token {
            cmd.arg("--hf-token").arg(token);
        }

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = app.emit("transcription:error", serde_json::json!({
                    "filePath": fp,
                    "message": format!("Failed to spawn transcriber: {}", e)
                }));
                return;
            }
        };

        // Register PID so stop_transcription can kill this process
        let pid = child.id();
        if let Ok(mut map) = jobs_arc.lock() {
            map.insert(fp.clone(), pid);
        }

        use std::io::BufRead;
        let stdout = child.stdout.take().expect("stdout not piped");
        for line in std::io::BufReader::new(stdout).lines() {
            let Ok(line) = line else { continue };
            let Ok(val) = serde_json::from_str::<serde_json::Value>(&line) else { continue };

            match val.get("type").and_then(|t| t.as_str()) {
                Some("progress") => {
                    let _ = app.emit("transcription:progress", serde_json::json!({
                        "filePath": fp,
                        "stage":   val.get("stage").and_then(|s| s.as_str()).unwrap_or(""),
                        "percent": val.get("percent").and_then(|p| p.as_u64()).unwrap_or(0),
                    }));
                }
                Some("done") => {
                    let _ = app.emit("transcription:done", serde_json::json!({
                        "filePath":   fp,
                        "outputPath": val.get("output_path").and_then(|p| p.as_str()).unwrap_or(""),
                    }));
                }
                Some("error") => {
                    let _ = app.emit("transcription:error", serde_json::json!({
                        "filePath": fp,
                        "message":  val.get("message").and_then(|m| m.as_str()).unwrap_or("unknown error"),
                    }));
                }
                _ => {}
            }
        }

        let _ = child.wait();

        // Deregister PID — job finished (normally or killed)
        if let Ok(mut map) = jobs_arc.lock() {
            map.remove(&fp);
        }
    });

    Ok(())
}

/// Kill a running transcription job by file path.
/// The frontend is responsible for updating UI state after calling this.
#[tauri::command]
pub fn stop_transcription(
    state: tauri::State<'_, TranscriptionJobs>,
    file_path: String,
) -> Result<(), String> {
    let pid = {
        let mut map = state.0.lock().map_err(|e| e.to_string())?;
        map.remove(&file_path)
    };

    if let Some(pid) = pid {
        #[cfg(unix)]
        {
            let _ = std::process::Command::new("kill")
                .arg("-TERM")
                .arg(pid.to_string())
                .status();
        }
        #[cfg(windows)]
        {
            let _ = std::process::Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/F"])
                .status();
        }
    }

    Ok(())
}

/// Returns the Python interpreter path that will be used for transcription,
/// and whether each backend is available. Called from the settings UI.
#[tauri::command]
pub fn probe_python(app: tauri::AppHandle, python_path: Option<String>) -> serde_json::Value {
    let app_data_dir = app.path().app_data_dir().ok();
    let py = resolve_python(python_path.as_deref(), app_data_dir.as_deref());

    let has_fw = std::process::Command::new(&py)
        .args(["-c", "import faster_whisper"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    let has_mlx = std::process::Command::new(&py)
        .args(["-c", "import mlx_whisper"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    let ver = std::process::Command::new(&py)
        .args(["--version"])
        .output()
        .ok()
        .and_then(|o| {
            let s = String::from_utf8(o.stdout).unwrap_or_default();
            if s.trim().is_empty() {
                // Some pythons print version to stderr
                None
            } else {
                Some(s)
            }
        })
        .unwrap_or_default()
        .trim()
        .to_string();

    serde_json::json!({
        "pythonPath":       py,
        "pythonVersion":    ver,
        "hasFasterWhisper": has_fw,
        "hasMlxWhisper":    has_mlx,
    })
}

/// Returns the local media HTTP server's port and per-launch token.
/// The frontend constructs media src URLs as:
///   http://localhost:{port}/media?token={token}&path={encodeURIComponent(absolutePath)}
#[tauri::command]
pub fn get_media_server_info(state: tauri::State<'_, MediaServerInfo>) -> MediaServerInfo {
    state.inner().clone()
}

/// Saved resume position (seconds) for a media file, if any (P1).
/// Sync command: runs in order with `save_playback_position`, so a position
/// saved when a tab closes is read back when it reopens (tab move).
#[tauri::command]
pub fn get_playback_position(
    ws: Ws<'_>,
    store: tauri::State<'_, PlaybackStore>,
    file_path: String,
) -> Result<Option<f64>, String> {
    let media = ws.resolve_in_root(&file_path, PathMode::Existing)?;
    Ok(store.get(&path_string(&media)))
}

/// Records the playback position of a media file (P1). `duration` lets Rust
/// drop the entry when playback is within 5 s of the end.
#[tauri::command]
pub fn save_playback_position(
    ws: Ws<'_>,
    store: tauri::State<'_, PlaybackStore>,
    file_path: String,
    seconds: f64,
    duration: Option<f64>,
) -> Result<(), String> {
    let media = ws.resolve_in_root(&file_path, PathMode::Existing)?;
    store.report(path_string(&media), seconds, duration, now_secs())
}


/// Shows a native "Save File" dialog and returns the chosen path, or None if
/// the user cancels. Used by the notebook export feature.
///
/// The chosen path is recorded as a one-shot write grant, so `write_file_text`
/// may write it once even if it lies outside the workspace.
#[tauri::command]
pub async fn pick_save_path(
    app: tauri::AppHandle,
    ws: Ws<'_>,
    title: String,
    default_name: String,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    use std::sync::mpsc;

    let (tx, rx) = mpsc::channel();

    app.dialog()
        .file()
        .set_title(&title)
        .set_file_name(&default_name)
        .save_file(move |result| {
            let _ = tx.send(result);
        });

    let picked = tauri::async_runtime::spawn_blocking(move || {
        rx.recv()
            .map(|p| p.map(|f| f.to_string()))
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;

    let Some(picked) = picked else { return Ok(None) };
    let granted = ws.add_write_grant(Path::new(&picked))?;
    Ok(Some(path_string(&granted)))
}

/// Reads any text file from the filesystem and returns its contents.
/// Used by NotebookTab (markdown) and ExcalidrawSnippet / ExcalidrawTab (JSON).
#[tauri::command]
pub fn read_file_text(ws: Ws<'_>, path: String) -> Result<String, String> {
    let resolved = ws.resolve_in_root(&path, PathMode::Existing)?;
    std::fs::read_to_string(&resolved)
        .map_err(|e| format!("read_file_text: cannot read \"{}\": {}", path, e))
}

/// Writes (overwrites) any text file on the filesystem.
/// Used for markdown auto-save and Excalidraw diagram auto-save.
/// Outside the workspace only with a one-shot grant from `pick_save_path`.
#[tauri::command]
pub fn write_file_text(ws: Ws<'_>, path: String, content: String) -> Result<(), String> {
    let resolved = ws.resolve_in_root(&path, PathMode::GrantedWrite)?;
    // Ensure parent directory exists before writing
    if let Some(parent) = resolved.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("write_file_text: cannot create dirs for \"{}\": {}", path, e))?;
    }
    std::fs::write(&resolved, content)
        .map_err(|e| format!("write_file_text: cannot write \"{}\": {}", path, e))
}

/// Creates a new blank `.excalidraw` sidecar file co-located with a markdown file.
///
/// Layout:
///   <md_dir>/assets/<md_stem>/<name>.excalidraw
///
/// Seeds the file with a minimal valid Excalidraw JSON skeleton so it is
/// immediately loadable by the Excalidraw component.
///
/// Returns the **relative** path from the markdown file's directory, e.g.:
///   "./assets/lecture-01/abc123.excalidraw"
#[tauri::command]
pub fn create_excalidraw_asset(ws: Ws<'_>, md_path: String, name: String) -> Result<String, String> {
    validate_name(&name)?;
    let md = ws.resolve_in_root(&md_path, PathMode::Existing)?;
    let md_dir = md.parent()
        .ok_or_else(|| format!("create_excalidraw_asset: cannot get parent of \"{}\"", md_path))?;
    let md_stem = md.file_stem()
        .ok_or_else(|| format!("create_excalidraw_asset: cannot get stem of \"{}\"", md_path))?
        .to_string_lossy()
        .to_string();

    let file_name = format!("{}.excalidraw", name);
    let abs_path = ws.resolve_in_root(
        md_dir.join("assets").join(&md_stem).join(&file_name),
        PathMode::New,
    )?;
    if let Some(asset_dir) = abs_path.parent() {
        std::fs::create_dir_all(asset_dir)
            .map_err(|e| format!("create_excalidraw_asset: cannot create asset dir: {}", e))?;
    }

    std::fs::write(&abs_path, course::empty_scene_json())
        .map_err(|e| format!("create_excalidraw_asset: cannot write asset: {}", e))?;

    // Return relative path from the md file's directory
    let rel = format!("./assets/{}/{}", md_stem, file_name);
    Ok(rel)
}

/// The course `path` belongs to (roadmap §4). See `course::resolve_course`.
#[tauri::command]
pub fn resolve_course(ws: Ws<'_>, path: String) -> Result<String, String> {
    course::resolve_course(&ws, Path::new(&path)).map(|p| path_string(&p))
}

/// Course badge for one folder (used for the workspace root header).
#[tauri::command]
pub fn course_status(ws: Ws<'_>, folder: String) -> Result<Option<course::CourseMarks>, String> {
    course::course_status(&ws, Path::new(&folder))
}

/// "Mark as course": creates `<folder>/.adrianlm/`.
#[tauri::command]
pub fn mark_course(ws: Ws<'_>, folder: String) -> Result<String, String> {
    course::mark_course(&ws, Path::new(&folder)).map(|p| path_string(&p))
}

/// "Open course whiteboard": creates `.adrianlm/whiteboard.excalidraw` in the
/// course of `folder` on first use and returns its path.
#[tauri::command]
pub fn ensure_course_whiteboard(ws: Ws<'_>, folder: String) -> Result<String, String> {
    course::ensure_course_whiteboard(&ws, Path::new(&folder)).map(|p| path_string(&p))
}

#[tauri::command]
pub fn create_file(ws: Ws<'_>, path: String, content: String) -> Result<(), String> {
    let p = ws.resolve_in_root(&path, PathMode::New)?;
    create_new_file(&p, &content)
}

fn display_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path_string(p))
}

/// Creates `p` (and missing parent folders) with `content`. Refuses when
/// anything already exists at `p`: New File must never truncate a file.
/// `create_new` makes the check and the creation one atomic step.
fn create_new_file(p: &Path, content: &str) -> Result<(), String> {
    use std::io::Write;
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Cannot create parent folder of \"{}\": {}", display_name(p), e))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(p)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => format!("\"{}\" already exists", display_name(p)),
            _ => format!("Cannot create \"{}\": {}", display_name(p), e),
        })?;
    file.write_all(content.as_bytes())
        .map_err(|e| format!("Cannot write \"{}\": {}", display_name(p), e))
}

/// Creates folder `p` (and missing parents). Refuses when anything already
/// exists at `p`, so the user learns the name is taken.
fn create_new_folder(p: &Path) -> Result<(), String> {
    if std::fs::symlink_metadata(p).is_ok() {
        return Err(format!("\"{}\" already exists", display_name(p)));
    }
    std::fs::create_dir_all(p).map_err(|e| format!("Cannot create folder \"{}\": {}", display_name(p), e))
}

#[tauri::command]
pub fn create_folder(ws: Ws<'_>, path: String) -> Result<(), String> {
    let p = ws.resolve_in_root(&path, PathMode::New)?;
    create_new_folder(&p)
}

/// Deletes the entry itself; a symlink is removed, never its target.
/// The workspace root and appDataDir themselves cannot be deleted.
#[tauri::command]
pub fn delete_file_or_folder(ws: Ws<'_>, path: String) -> Result<(), String> {
    let p = match ws.resolve_in_root(&path, PathMode::ExistingNoFollow) {
        Ok(p) => p,
        Err(crate::workspace::PathError::NotFound(_)) => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let meta = std::fs::symlink_metadata(&p)
        .map_err(|e| format!("delete_file_or_folder: cannot stat \"{}\": {}", path, e))?;
    if meta.is_dir() {
        std::fs::remove_dir_all(&p)
            .map_err(|e| format!("delete_file_or_folder: cannot remove directory \"{}\": {}", path, e))
    } else {
        std::fs::remove_file(&p)
            .map_err(|e| format!("delete_file_or_folder: cannot remove file \"{}\": {}", path, e))
    }
}

#[tauri::command]
pub fn rename_path(ws: Ws<'_>, old_path: String, new_path: String) -> Result<(), String> {
    let src = ws.resolve_in_root(&old_path, PathMode::ExistingNoFollow)?;
    let dst = ws.resolve_in_root(&new_path, PathMode::New)?;
    if std::fs::symlink_metadata(&dst).is_ok() {
        return Err(format!("rename_path: destination \"{}\" already exists", new_path));
    }
    std::fs::rename(&src, &dst)
        .map_err(|e| format!("rename_path: failed to rename \"{}\" to \"{}\": {}", old_path, new_path, e))
}

/// Recursive copy. Symlinks are skipped so a copy never pulls in content from
/// outside the workspace.
fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        if ty.is_symlink() {
            continue;
        }
        let dest_child = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &dest_child)?;
        } else {
            std::fs::copy(entry.path(), dest_child)?;
        }
    }
    Ok(())
}

#[tauri::command]
pub fn duplicate_path(ws: Ws<'_>, src_path: String) -> Result<String, String> {
    // `entry` locates the copy (next to the entry itself, even if it is a link);
    // `src` is the guarded content that gets copied.
    let entry = ws.resolve_in_root(&src_path, PathMode::ExistingNoFollow)?;
    let src = ws.resolve_in_root(&src_path, PathMode::Existing)?;

    let parent = entry.parent().ok_or_else(|| "Cannot get parent directory".to_string())?;
    let stem = entry.file_stem().unwrap_or_default().to_string_lossy();
    let ext = entry.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();

    let mut candidate_name = format!("{} copy{}", stem, ext);
    let mut candidate_path = parent.join(&candidate_name);
    let mut counter = 2;
    while std::fs::symlink_metadata(&candidate_path).is_ok() {
        candidate_name = format!("{} copy {}{}", stem, counter, ext);
        candidate_path = parent.join(&candidate_name);
        counter += 1;
    }
    let candidate_path = ws.resolve_in_root(&candidate_path, PathMode::New)?;

    if src.is_dir() {
        copy_dir_all(&src, &candidate_path)
            .map_err(|e| format!("duplicate_path: failed to copy dir: {}", e))?;
    } else {
        std::fs::copy(&src, &candidate_path)
            .map_err(|e| format!("duplicate_path: failed to copy file: {}", e))?;
    }

    Ok(path_string(&candidate_path))
}

#[tauri::command]
pub fn reveal_in_finder(ws: Ws<'_>, path: String) -> Result<(), String> {
    let path = path_string(&ws.resolve_in_root(&path, PathMode::Existing)?);
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .args(["-R", &path])
            .spawn()
            .map_err(|e| format!("reveal_in_finder failed: {}", e))?;
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .args([format!("/select,\"{}\"", path)])
            .spawn()
            .map_err(|e| format!("reveal_in_finder failed: {}", e))?;
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let p = std::path::Path::new(&path);
        let target = if p.is_dir() { p } else { p.parent().unwrap_or(p) };
        std::process::Command::new("xdg-open")
            .arg(target)
            .spawn()
            .map_err(|e| format!("reveal_in_finder failed: {}", e))?;
    }
    Ok(())
}

/// `<root>/.templates`, guarded (it may not be a symlink leading outside).
fn templates_dir(ws: &WorkspaceState) -> Result<PathBuf, String> {
    let root = ws.require_root()?;
    Ok(ws.resolve_in_root(root.join(".templates"), PathMode::New)?)
}

#[tauri::command]
pub fn seed_default_templates(ws: Ws<'_>) -> Result<Vec<String>, String> {
    let templates_dir = templates_dir(&ws)?;
    std::fs::create_dir_all(&templates_dir)
        .map_err(|e| format!("Failed to create .templates dir: {}", e))?;

    let mut created = Vec::new();

    // 1. Daily Note.md
    let daily_note_path = templates_dir.join("Daily Note.md");
    if !daily_note_path.exists() {
        let content = "# {{TITLE}}\n\nDate: {{DATE}}\n\n## Goals for Today\n- [ ] \n\n## Notes\n\n";
        std::fs::write(&daily_note_path, content).map_err(|e| e.to_string())?;
        created.push("Daily Note.md".to_string());
    }

    // 2. Blank Note.md
    let blank_note_path = templates_dir.join("Blank Note.md");
    if !blank_note_path.exists() {
        let content = "# {{TITLE}}\n\nCreated: {{DATE}}\n\n";
        std::fs::write(&blank_note_path, content).map_err(|e| e.to_string())?;
        created.push("Blank Note.md".to_string());
    }

    // 3. Excalidraw Canvas.excalidraw
    let excal_path = templates_dir.join("Excalidraw Canvas.excalidraw");
    if !excal_path.exists() {
        let skeleton = serde_json::json!({
            "type": "excalidraw",
            "version": 2,
            "source": "adrianlm",
            "elements": [],
            "appState": {
                "viewBackgroundColor": "#1e1e2e"
            },
            "files": {}
        });
        let content = serde_json::to_string_pretty(&skeleton).map_err(|e| e.to_string())?;
        std::fs::write(&excal_path, content).map_err(|e| e.to_string())?;
        created.push("Excalidraw Canvas.excalidraw".to_string());
    }

    // 4. Default Folder template
    let default_folder = templates_dir.join("Default Folder");
    if !default_folder.exists() {
        std::fs::create_dir_all(&default_folder).map_err(|e| e.to_string())?;
        let readme = default_folder.join("README.md");
        std::fs::write(&readme, "# {{TITLE}}\n\nFolder initialized on {{DATE}}.\n").map_err(|e| e.to_string())?;
        created.push("Default Folder".to_string());
    }

    // 5. Course Module template
    let course_module = templates_dir.join("Course Module");
    if !course_module.exists() {
        std::fs::create_dir_all(&course_module).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(course_module.join("assets")).map_err(|e| e.to_string())?;
        let module_md = course_module.join("{{TITLE}}.md");
        std::fs::write(&module_md, "# Module: {{TITLE}}\n\nDate: {{DATE}}\n\n## Overview\n\n## Lectures & Notes\n\n").map_err(|e| e.to_string())?;
        created.push("Course Module".to_string());
    }

    Ok(created)
}

#[tauri::command]
pub fn get_templates(ws: Ws<'_>) -> Result<Vec<FileNode>, String> {
    let templates_dir = templates_dir(&ws)?;
    if !templates_dir.exists() {
        return Ok(Vec::new());
    }
    let entries = std::fs::read_dir(&templates_dir).map_err(|e| e.to_string())?;
    let mut result = Vec::new();
    for entry in entries.filter_map(|e| e.ok()) {
        let file_name = entry.file_name().to_string_lossy().to_string();
        if file_name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        result.push(FileNode {
            name: file_name,
            path: path_string(&path),
            is_dir: path.is_dir(),
            course: None,
        });
    }
    result.sort_by(|a, b| match (a.is_dir, b.is_dir) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
    });
    Ok(result)
}

#[tauri::command]
pub fn apply_template(
    ws: Ws<'_>,
    template_path: String,
    target_dir: String,
    provided_name: String,
    date_str: String,
    is_dir: bool,
) -> Result<String, String> {
    // Both strings are substituted into file names below.
    validate_name(&provided_name)?;
    validate_name(&date_str)?;

    let templates = templates_dir(&ws)?;
    let src = ws.resolve_in_root(&template_path, PathMode::Existing)?;
    if !src.starts_with(&templates) {
        return Err(format!("Template is not in the workspace .templates folder: {}", template_path));
    }
    let target = ws.resolve_in_root(&target_dir, PathMode::New)?;
    if !target.exists() {
        std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
    }

    if is_dir {
        let new_dir_path = ws.resolve_in_root(target.join(&provided_name), PathMode::New)?;
        copy_template_recursive(&src, &new_dir_path, &provided_name, &date_str)?;
        Ok(path_string(&new_dir_path))
    } else {
        let mut final_name = provided_name.clone();
        if let Some(ext) = src.extension().map(|e| e.to_string_lossy()) {
            let ext_str = format!(".{}", ext);
            if !final_name.ends_with(&ext_str) {
                final_name = format!("{}{}", final_name, ext_str);
            }
        }
        let new_file_path = ws.resolve_in_root(target.join(&final_name), PathMode::New)?;
        copy_template_file(&src, &new_file_path, &provided_name, &date_str)?;
        Ok(path_string(&new_file_path))
    }
}

/// `provided_name` and `date_str` are validated single names, so the
/// substituted child names cannot contain separators. Symlinks are skipped.
fn copy_template_recursive(
    src_dir: &Path,
    dest_dir: &Path,
    provided_name: &str,
    date_str: &str,
) -> Result<(), String> {
    std::fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;

    for entry in std::fs::read_dir(src_dir).map_err(|e| e.to_string())?.filter_map(|e| e.ok()) {
        let file_name = entry.file_name().to_string_lossy().to_string();
        if file_name.starts_with('.') {
            continue;
        }
        let Ok(file_type) = entry.file_type() else { continue };
        if file_type.is_symlink() {
            continue;
        }

        let new_name = file_name
            .replace("{{TITLE}}", provided_name)
            .replace("{{DATE}}", date_str);

        let src_child = entry.path();
        let dest_child = dest_dir.join(new_name);

        if file_type.is_dir() {
            copy_template_recursive(&src_child, &dest_child, provided_name, date_str)?;
        } else {
            copy_template_file(&src_child, &dest_child, provided_name, date_str)?;
        }
    }
    Ok(())
}

fn copy_template_file(
    src_path: &Path,
    dest_path: &Path,
    provided_name: &str,
    date_str: &str,
) -> Result<(), String> {
    if let Some(parent) = dest_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    if let Ok(content) = std::fs::read_to_string(src_path) {
        let processed = content
            .replace("{{TITLE}}", provided_name)
            .replace("{{DATE}}", date_str);
        std::fs::write(dest_path, processed).map_err(|e| e.to_string())?;
    } else {
        std::fs::copy(src_path, dest_path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod create_tests {
    use super::{create_new_file, create_new_folder};
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn new_file_written_with_missing_parents() {
        let tmp = TempDir::new().unwrap();
        let p = tmp.path().join("Week 1/notes.md");
        create_new_file(&p, "# Notes").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "# Notes");
    }

    #[test]
    fn existing_file_is_never_overwritten() {
        let tmp = TempDir::new().unwrap();
        let p = tmp.path().join("notes.md");
        fs::write(&p, "precious").unwrap();

        let err = create_new_file(&p, "").unwrap_err();
        assert_eq!(err, "\"notes.md\" already exists");
        assert_eq!(fs::read_to_string(&p).unwrap(), "precious");
    }

    #[test]
    fn existing_folder_or_link_blocks_new_file() {
        let tmp = TempDir::new().unwrap();
        fs::create_dir(tmp.path().join("dir.md")).unwrap();
        assert!(create_new_file(&tmp.path().join("dir.md"), "").is_err());

        let target = tmp.path().join("target.md");
        fs::write(&target, "keep").unwrap();
        std::os::unix::fs::symlink(&target, tmp.path().join("link.md")).unwrap();
        assert!(create_new_file(&tmp.path().join("link.md"), "x").is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
    }

    #[test]
    fn new_folder_created_and_existing_refused() {
        let tmp = TempDir::new().unwrap();
        let p = tmp.path().join("Course/Week 1");
        create_new_folder(&p).unwrap();
        assert!(p.is_dir());

        fs::write(p.join("a.md"), "x").unwrap();
        assert_eq!(create_new_folder(&p).unwrap_err(), "\"Week 1\" already exists");
        assert!(p.join("a.md").exists());

        fs::write(tmp.path().join("file"), "x").unwrap();
        assert!(create_new_folder(&tmp.path().join("file")).is_err());
    }
}
