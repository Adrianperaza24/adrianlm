use tauri::{Emitter, Manager};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use crate::MediaServerPort;

const ALLOWED_EXTENSIONS: &[&str] = &["md", "excalidraw", "mp4", "mp3", "wav", "pdf", "txt"];

/// Tauri managed state: maps absolute file path → child process PID.
/// Used to cancel running transcription jobs.
pub struct TranscriptionJobs(pub Arc<Mutex<HashMap<String, u32>>>);

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileNode {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
}

#[tauri::command]
pub async fn pick_directory(app: tauri::AppHandle) -> Result<Option<String>, String> {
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
pub fn read_dir(path: String) -> Result<Vec<FileNode>, String> {
    let entries = std::fs::read_dir(&path).map_err(|e| e.to_string())?;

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

#[tauri::command]
pub fn get_timeline(root: String) -> Result<Vec<TimelineEntry>, String> {
    let mut entries = Vec::new();
    collect_timeline(&std::path::Path::new(&root), &mut entries);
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

        if path.is_dir() {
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
pub fn get_file_mtime(path: String) -> Result<i64, String> {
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
pub fn get_transcript_path(file_path: String) -> String {
    let p = std::path::Path::new(&file_path);
    let stem = p.file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let dir = p.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
    format!("{}/{}.transcription.json", dir, stem)
}

/// Reads the companion .transcription.json for a media file.
#[tauri::command]
pub fn read_transcript(file_path: String) -> Result<serde_json::Value, String> {
    let out_path = get_transcript_path(file_path);
    let raw = std::fs::read_to_string(&out_path)
        .map_err(|e| format!("Cannot read {}: {}", out_path, e))?;
    serde_json::from_str(&raw).map_err(|e| e.to_string())
}

/// Writes (overwrites) the companion .transcription.json for a media file.
#[tauri::command]
pub fn save_transcript(file_path: String, data: serde_json::Value) -> Result<(), String> {
    let out_path = get_transcript_path(file_path);
    let pretty = serde_json::to_string_pretty(&data).map_err(|e| e.to_string())?;
    std::fs::write(&out_path, pretty).map_err(|e| format!("Cannot write {}: {}", out_path, e))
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
    file_path: String,
    model: Option<String>,
    language: Option<String>,
    diarize: Option<bool>,
    hf_token: Option<String>,
    python_path: Option<String>,
) -> Result<(), String> {
    let script = format!("{}/../sidecar/transcriber.py", env!("CARGO_MANIFEST_DIR"));
    let model_name = model.unwrap_or_else(|| "large-v3-turbo".to_string());
    let app_data_dir = app.path().app_data_dir().ok();
    let python = resolve_python(python_path.as_deref(), app_data_dir.as_deref());
    let do_diarize = diarize.unwrap_or(false);
    let fp = file_path.clone();
    let jobs_arc = state.0.clone();

    tauri::async_runtime::spawn(async move {
        let mut cmd = std::process::Command::new(&python);
        cmd.arg(&script)
            .arg("--file").arg(&fp)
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

/// Returns the port the local media HTTP server is bound to.
/// The frontend constructs video src URLs as:
///   http://localhost:{port}/media?path={encodeURIComponent(absolutePath)}
#[tauri::command]
pub fn get_media_server_port(state: tauri::State<'_, MediaServerPort>) -> u16 {
    state.0
}


/// Shows a native "Save File" dialog and returns the chosen path, or None if
/// the user cancels. Used by the notebook export feature.
#[tauri::command]
pub async fn pick_save_path(
    app: tauri::AppHandle,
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

    tauri::async_runtime::spawn_blocking(move || {
        rx.recv()
            .map(|p| p.map(|f| f.to_string()))
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Reads any text file from the filesystem and returns its contents.
/// Used by NotebookTab (markdown) and ExcalidrawSnippet / ExcalidrawTab (JSON).
#[tauri::command]
pub fn read_file_text(path: String) -> Result<String, String> {
    std::fs::read_to_string(&path)
        .map_err(|e| format!("read_file_text: cannot read \"{}\": {}", path, e))
}

/// Writes (overwrites) any text file on the filesystem.
/// Used for markdown auto-save and Excalidraw diagram auto-save.
#[tauri::command]
pub fn write_file_text(path: String, content: String) -> Result<(), String> {
    // Ensure parent directory exists before writing
    if let Some(parent) = std::path::Path::new(&path).parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("write_file_text: cannot create dirs for \"{}\": {}", path, e))?;
    }
    std::fs::write(&path, content)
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
pub fn create_excalidraw_asset(md_path: String, name: String) -> Result<String, String> {
    let md = std::path::Path::new(&md_path);
    let md_dir = md.parent()
        .ok_or_else(|| format!("create_excalidraw_asset: cannot get parent of \"{}\"", md_path))?;
    let md_stem = md.file_stem()
        .ok_or_else(|| format!("create_excalidraw_asset: cannot get stem of \"{}\"", md_path))?
        .to_string_lossy();

    let asset_dir = md_dir.join("assets").join(md_stem.as_ref());
    std::fs::create_dir_all(&asset_dir)
        .map_err(|e| format!("create_excalidraw_asset: cannot create asset dir: {}", e))?;

    let file_name = format!("{}.excalidraw", name);
    let abs_path = asset_dir.join(&file_name);

    // Minimal valid Excalidraw JSON — dark background matches Catppuccin Mocha base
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
    let content = serde_json::to_string_pretty(&skeleton)
        .map_err(|e| format!("create_excalidraw_asset: serialise failed: {}", e))?;

    std::fs::write(&abs_path, content)
        .map_err(|e| format!("create_excalidraw_asset: cannot write asset: {}", e))?;

    // Return relative path from the md file's directory
    let rel = format!("./assets/{}/{}", md_stem, file_name);
    Ok(rel)
}

#[tauri::command]
pub fn create_file(path: String, content: String) -> Result<(), String> {
    let p = std::path::Path::new(&path);
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create_file: cannot create parent directory: {}", e))?;
    }
    std::fs::write(p, content)
        .map_err(|e| format!("create_file: cannot write file \"{}\": {}", path, e))
}

#[tauri::command]
pub fn create_folder(path: String) -> Result<(), String> {
    std::fs::create_dir_all(&path)
        .map_err(|e| format!("create_folder: cannot create folder \"{}\": {}", path, e))
}

#[tauri::command]
pub fn delete_file_or_folder(path: String) -> Result<(), String> {
    let p = std::path::Path::new(&path);
    if !p.exists() {
        return Ok(());
    }
    if p.is_dir() {
        std::fs::remove_dir_all(p)
            .map_err(|e| format!("delete_file_or_folder: cannot remove directory \"{}\": {}", path, e))
    } else {
        std::fs::remove_file(p)
            .map_err(|e| format!("delete_file_or_folder: cannot remove file \"{}\": {}", path, e))
    }
}

#[tauri::command]
pub fn rename_path(old_path: String, new_path: String) -> Result<(), String> {
    let src = std::path::Path::new(&old_path);
    let dst = std::path::Path::new(&new_path);
    if !src.exists() {
        return Err(format!("rename_path: source \"{}\" does not exist", old_path));
    }
    if dst.exists() {
        return Err(format!("rename_path: destination \"{}\" already exists", new_path));
    }
    std::fs::rename(src, dst)
        .map_err(|e| format!("rename_path: failed to rename \"{}\" to \"{}\": {}", old_path, new_path, e))
}

fn copy_dir_all(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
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
pub fn duplicate_path(src_path: String) -> Result<String, String> {
    let src = std::path::Path::new(&src_path);
    if !src.exists() {
        return Err(format!("duplicate_path: source \"{}\" does not exist", src_path));
    }

    let parent = src.parent().ok_or_else(|| "Cannot get parent directory".to_string())?;
    let stem = src.file_stem().unwrap_or_default().to_string_lossy();
    let ext = src.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();

    let mut candidate_name = format!("{} copy{}", stem, ext);
    let mut candidate_path = parent.join(&candidate_name);
    let mut counter = 2;
    while candidate_path.exists() {
        candidate_name = format!("{} copy {}{}", stem, counter, ext);
        candidate_path = parent.join(&candidate_name);
        counter += 1;
    }

    if src.is_dir() {
        copy_dir_all(src, &candidate_path)
            .map_err(|e| format!("duplicate_path: failed to copy dir: {}", e))?;
    } else {
        std::fs::copy(src, &candidate_path)
            .map_err(|e| format!("duplicate_path: failed to copy file: {}", e))?;
    }

    Ok(candidate_path.to_string_lossy().to_string())
}

#[tauri::command]
pub fn reveal_in_finder(path: String) -> Result<(), String> {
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

#[tauri::command]
pub fn seed_default_templates(root_path: String) -> Result<Vec<String>, String> {
    let templates_dir = std::path::Path::new(&root_path).join(".templates");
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
pub fn get_templates(root_path: String) -> Result<Vec<FileNode>, String> {
    let templates_dir = std::path::Path::new(&root_path).join(".templates");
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
            path: path.to_string_lossy().to_string(),
            is_dir: path.is_dir(),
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
    template_path: String,
    target_dir: String,
    provided_name: String,
    date_str: String,
    is_dir: bool,
) -> Result<String, String> {
    let src = std::path::Path::new(&template_path);
    let target = std::path::Path::new(&target_dir);

    if !src.exists() {
        return Err(format!("Template does not exist: {}", template_path));
    }
    if !target.exists() {
        std::fs::create_dir_all(target).map_err(|e| e.to_string())?;
    }

    if is_dir {
        let new_dir_path = target.join(&provided_name);
        copy_template_recursive(src, &new_dir_path, &provided_name, &date_str)?;
        Ok(new_dir_path.to_string_lossy().to_string())
    } else {
        let mut final_name = provided_name.clone();
        if let Some(ext) = src.extension().map(|e| e.to_string_lossy()) {
            let ext_str = format!(".{}", ext);
            if !final_name.ends_with(&ext_str) {
                final_name = format!("{}{}", final_name, ext_str);
            }
        }
        let new_file_path = target.join(&final_name);
        copy_template_file(src, &new_file_path, &provided_name, &date_str)?;
        Ok(new_file_path.to_string_lossy().to_string())
    }
}

fn copy_template_recursive(
    src_dir: &std::path::Path,
    dest_dir: &std::path::Path,
    provided_name: &str,
    date_str: &str,
) -> Result<(), String> {
    std::fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;

    for entry in std::fs::read_dir(src_dir).map_err(|e| e.to_string())?.filter_map(|e| e.ok()) {
        let file_name = entry.file_name().to_string_lossy().to_string();
        if file_name.starts_with('.') {
            continue;
        }

        let new_name = file_name
            .replace("{{TITLE}}", provided_name)
            .replace("{{DATE}}", date_str);

        let src_child = entry.path();
        let dest_child = dest_dir.join(new_name);

        if src_child.is_dir() {
            copy_template_recursive(&src_child, &dest_child, provided_name, date_str)?;
        } else {
            copy_template_file(&src_child, &dest_child, provided_name, date_str)?;
        }
    }
    Ok(())
}

fn copy_template_file(
    src_path: &std::path::Path,
    dest_path: &std::path::Path,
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

