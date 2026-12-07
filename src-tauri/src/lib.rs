use tauri::Manager;

mod chats;
mod commands;
mod course;
mod file_index;
mod file_ops;
mod hf_token;
mod llm;
mod media_server;
mod pdf;
mod playback;
mod retrieval;
mod transcript;
mod workspace;

/// `main.rs` runs the PDF text child process (R7) before the app starts.
pub use pdf::{extract_main as pdf_extract_main, EXTRACT_ARG as PDF_EXTRACT_ARG};

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(commands::TranscriptionJobs(
            std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()))
        ))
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

            // Local media server (S2). It holds a handle sharing the root with
            // the managed state; port and per-launch token are managed state,
            // read by the frontend via get_media_server_info.
            let media_info = media_server::start(workspace.clone());
            app.manage(media_info);
            app.manage(workspace);

            // Media resume positions (P1), Rust-owned appDataDir/playback.json.
            app.manage(playback::PlaybackStore::load(&app_data_dir, playback::now_secs()));

            // LLM bridge (L1/L2). Provider list: Rust-owned appDataDir/llm_providers.json;
            // API keys: OS keychain.
            app.manage(llm::LlmState::new(llm::registry::Registry::new(
                app_data_dir.clone(),
                llm::config::load(&app_data_dir),
                std::sync::Arc::new(llm::secrets::KeychainStore),
            ), llm::embed_settings::EmbeddingStore::load(&app_data_dir)));

            // Course index jobs (R3), one per course at a time.
            app.manage(retrieval::commands::IndexJobs::default());
            app.manage(retrieval::commands::SearchCache::default());

            // Assistant chats (L7): per course, global ones in appDataDir/chats.
            app.manage(chats::ChatStore::new(&app_data_dir));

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

            // Hugging Face token: OS keychain. Older builds kept it in
            // settings.json; move it before the frontend reads the file.
            let hf = hf_token::HfTokenState(std::sync::Arc::new(hf_token::HfKeychainStore));
            if let Err(e) = hf_token::migrate_settings(&settings_path, hf.0.as_ref()) {
                eprintln!("[hf_token] migration failed, will retry next launch: {e}");
            }
            app.manage(hf);

            let keybindings_path = app_data_dir.join("keybindings.json");
            if !keybindings_path.exists() {
                let default_keybindings = include_str!("default_keybindings.json");
                std::fs::write(&keybindings_path, default_keybindings)
                    .expect("Failed to seed default keybindings.json");
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            pdf::pdf_read,
            commands::get_layout_path,
            commands::get_settings_path,
            commands::get_keybindings_path,
            commands::get_platform,
            commands::resolve_course,
            commands::mark_course,
            commands::course_status,
            commands::ensure_course_whiteboard,
            commands::pick_directory,
            commands::restore_workspace,
            commands::read_dir,
            commands::list_workspace_files,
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
            commands::get_media_server_info,
            commands::get_playback_position,
            commands::save_playback_position,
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
            llm::commands::llm_list_providers,
            llm::commands::llm_save_provider,
            llm::commands::llm_delete_provider,
            llm::commands::llm_list_models,
            llm::commands::llm_test_connection,
            llm::commands::llm_chat,
            llm::commands::llm_preview_context,
            llm::commands::llm_summarize_transcript,
            llm::commands::llm_check_refs,
            llm::commands::llm_cancel,
            llm::commands::llm_get_embedding_settings,
            llm::commands::llm_save_embedding_settings,
            llm::commands::llm_test_embeddings,
            retrieval::commands::index_status,
            retrieval::commands::index_update,
            retrieval::commands::index_cancel,
            retrieval::commands::index_search,
            chats::chat_list,
            chats::chat_load,
            chats::chat_append,
            chats::chat_rename,
            chats::chat_delete,
            hf_token::hf_token_status,
            hf_token::hf_token_set,
            hf_token::hf_token_clear,
        ])
        .run(tauri::generate_context!())
        .expect("error while running AdrianLM");
}
