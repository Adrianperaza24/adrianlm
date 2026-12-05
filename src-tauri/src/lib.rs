use tauri::Manager;

mod commands;
mod media_server;
mod workspace;

/// Managed state: port the media HTTP server is listening on.
pub struct MediaServerPort(pub u16);

pub fn run() {
    // Start the local media server before building the Tauri app so the port
    // is available as managed state as soon as the app starts.
    let media_port = media_server::start();

    tauri::Builder::default()
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(commands::TranscriptionJobs(
            std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()))
        ))
        .manage(MediaServerPort(media_port))
        .setup(|app| {
            let app_data_dir = app
                .path()
                .app_data_dir()
                .expect("Failed to resolve appDataDir");

            if !app_data_dir.exists() {
                std::fs::create_dir_all(&app_data_dir)
                    .expect("Failed to create appDataDir");
            }

            // Workspace path guard (S3). Root starts unset; set by
            // pick_directory / restore_workspace only.
            let workspace = workspace::WorkspaceState::new(&app_data_dir)
                .expect("Failed to initialise workspace state");
            app.manage(workspace);

            let layout_path = app_data_dir.join("layout.json");
            if !layout_path.exists() {
                let default_layout = include_str!("default_layout.json");
                std::fs::write(&layout_path, default_layout)
                    .expect("Failed to seed default layout.json");
            }

            let settings_path = app_data_dir.join("settings.json");
            if !settings_path.exists() {
                let default_settings = include_str!("default_settings.json");
                std::fs::write(&settings_path, default_settings)
                    .expect("Failed to seed default settings.json");
            }

            let keybindings_path = app_data_dir.join("keybindings.json");
            if !keybindings_path.exists() {
                let default_keybindings = include_str!("default_keybindings.json");
                std::fs::write(&keybindings_path, default_keybindings)
                    .expect("Failed to seed default keybindings.json");
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_layout_path,
            commands::get_settings_path,
            commands::get_keybindings_path,
            commands::get_platform,
            commands::pick_directory,
            commands::restore_workspace,
            commands::read_dir,
            commands::get_timeline,
            commands::get_file_mtime,
            commands::transcribe_file,
            commands::stop_transcription,
            commands::probe_python,
            commands::get_transcript_path,
            commands::read_transcript,
            commands::save_transcript,
            commands::get_managed_python_path,
            commands::setup_python_env,
            commands::get_media_server_port,
            commands::read_file_text,
            commands::write_file_text,
            commands::create_excalidraw_asset,
            commands::pick_save_path,
            commands::create_file,
            commands::create_folder,
            commands::delete_file_or_folder,
            commands::rename_path,
            commands::duplicate_path,
            commands::reveal_in_finder,
            commands::seed_default_templates,
            commands::get_templates,
            commands::apply_template,
        ])
        .run(tauri::generate_context!())
        .expect("error while running AdrianLM");
}
