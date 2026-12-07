//! Assistant chat persistence (roadmap L7).
//!
//! One JSON file per chat. Course chats live in
//! `<course>/.adrianlm/chats/<id>.json` (course per §4, marker created on the
//! first saved chat); global chats, used when no workspace is open, in
//! `appDataDir/chats/<id>.json`. The frontend names a scope (a course folder
//! or global) and a chat id; Rust resolves and guards every path, so a chat
//! id can never point outside its folder.
//!
//! Writes are read-modify-write under one lock and land atomically (temp
//! file + rename): a crash leaves the previous version, not half a file.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::course;
use crate::llm::context::ContextRef;
use crate::llm::Usage;
use crate::workspace::{PathMode, WorkspaceState};

pub const CHATS_DIR: &str = "chats";
const FILE_VERSION: u32 = 1;
const MAX_ID_LEN: usize = 64;
const MAX_TITLE_CHARS: usize = 120;
/// Per message, per append, per file.
const MAX_MESSAGE_BYTES: usize = 1024 * 1024;
const MAX_APPEND_MESSAGES: usize = 200;
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_ATTACHMENTS: usize = 32;
/// Retrieved passages kept per message (search returns at most 32).
const MAX_PASSAGES: usize = 32;
const MAX_PASSAGE_TEXT: usize = 4096;

/// Where a chat lives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ChatScope {
    /// The course `path` belongs to (resolved in Rust; any file or folder in it).
    Course { path: String },
    /// Not tied to a workspace.
    Global,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StoredRole {
    User,
    Assistant,
}

/// Final state of a stored message (a stream in progress is never saved).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StoredStatus {
    Done,
    Cancelled,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredMessage {
    pub id: String,
    pub role: StoredRole,
    pub content: String,
    #[serde(default)]
    pub reasoning: String,
    pub status: StoredStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    /// Transcript summary: number of parts (L5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts: Option<u32>,
    /// Transcript summary: the media file its timestamps refer to (L8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Passages "Search course" put into the prompt (R5), without their text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieved: Option<StoredRetrieval>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredRetrieval {
    /// `hybrid`, `keyword` or `none`.
    pub mode: String,
    #[serde(default)]
    pub tokens: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    #[serde(default)]
    pub passages: Vec<StoredPassage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredPassage {
    /// Workspace-relative.
    pub path: String,
    /// `note`, `transcript` or `pdf`.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
    pub label: String,
    /// Transcript range in seconds (links bare timestamps in the reply).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chat {
    pub version: u32,
    pub id: String,
    pub title: String,
    /// Unix milliseconds.
    pub created_at: u64,
    pub updated_at: u64,
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub attachments: Vec<ContextRef>,
    /// "Search course" was on (R5).
    #[serde(default)]
    pub search_course: bool,
    pub messages: Vec<StoredMessage>,
}

/// One row of the chat list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSummary {
    pub id: String,
    pub title: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub message_count: usize,
    pub model: Option<String>,
}

/// Chat settings saved with every append (the latest wins).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMeta {
    /// Used only when the chat is created.
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub attachments: Vec<ContextRef>,
    #[serde(default)]
    pub search_course: bool,
}

/// Managed state: the global chats folder and the write lock.
pub struct ChatStore {
    global_dir: PathBuf,
    lock: Mutex<()>,
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn validate_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok { Ok(()) } else { Err(format!("Invalid chat id {id:?}")) }
}

/// Trimmed, one line, at most 120 characters; empty → "Untitled chat".
pub fn clean_title(title: &str) -> String {
    let one_line: String = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut t: String = one_line.chars().filter(|c| !c.is_control()).take(MAX_TITLE_CHARS).collect();
    if one_line.chars().count() > MAX_TITLE_CHARS {
        t.pop();
        t.push('…');
    }
    if t.is_empty() { "Untitled chat".into() } else { t }
}

fn validate_messages(messages: &[StoredMessage]) -> Result<(), String> {
    if messages.len() > MAX_APPEND_MESSAGES {
        return Err("Too many messages in one save".into());
    }
    for m in messages {
        validate_id(&m.id).map_err(|_| "Invalid message id".to_string())?;
        if m.content.len() + m.reasoning.len() > MAX_MESSAGE_BYTES {
            return Err("A message is too large to save".into());
        }
        if m.retrieved.as_ref().is_some_and(|r| {
            r.passages.len() > MAX_PASSAGES || r.passages.iter().any(|p| p.path.len() + p.label.len() > MAX_PASSAGE_TEXT)
        }) {
            return Err("Too many retrieved passages to save".into());
        }
    }
    Ok(())
}

impl ChatStore {
    pub fn new(app_data_dir: &Path) -> Self {
        Self { global_dir: app_data_dir.join(CHATS_DIR), lock: Mutex::new(()) }
    }

    /// The chats folder for `scope`. `create`: make it (and the course
    /// marker) if missing. Course folders go through the workspace guard.
    fn dir(&self, ws: &WorkspaceState, scope: &ChatScope, create: bool) -> Result<PathBuf, String> {
        match scope {
            ChatScope::Global => {
                if create {
                    std::fs::create_dir_all(&self.global_dir)
                        .map_err(|e| format!("Cannot create {}: {e}", self.global_dir.display()))?;
                }
                Ok(self.global_dir.clone())
            }
            ChatScope::Course { path } => {
                let course_dir = course::resolve_course(ws, Path::new(path))?;
                let marker = if create {
                    course::ensure_marker(ws, &course_dir)?
                } else {
                    course_dir.join(course::MARKER_DIR)
                };
                let dir = marker.join(CHATS_DIR);
                if create {
                    let dir = ws.resolve_in_root(&dir, PathMode::New).map_err(|e| e.to_string())?;
                    std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
                    // Re-check after creation: a symlink planted as `chats` is refused.
                    return ws.resolve_in_root(&dir, PathMode::Existing).map_err(|e| e.to_string());
                }
                if !dir.exists() {
                    return Ok(dir); // nothing saved yet
                }
                ws.resolve_in_root(&dir, PathMode::Existing).map_err(|e| e.to_string())
            }
        }
    }

    fn file(dir: &Path, id: &str) -> Result<PathBuf, String> {
        validate_id(id)?;
        Ok(dir.join(format!("{id}.json")))
    }

    fn read(path: &Path) -> Result<Chat, String> {
        let meta = std::fs::symlink_metadata(path).map_err(|e| format!("Cannot read chat: {e}"))?;
        if !meta.is_file() {
            return Err("Chat is not a regular file".into());
        }
        if meta.len() > MAX_FILE_BYTES {
            return Err("Chat file is too large".into());
        }
        let text = std::fs::read_to_string(path).map_err(|e| format!("Cannot read chat: {e}"))?;
        let chat: Chat = serde_json::from_str(&text).map_err(|e| format!("Invalid chat file: {e}"))?;
        if chat.version != FILE_VERSION {
            return Err(format!("Unsupported chat version {}", chat.version));
        }
        Ok(chat)
    }

    fn write(path: &Path, chat: &Chat) -> Result<(), String> {
        let text = serde_json::to_string_pretty(chat).map_err(|e| e.to_string())?;
        if text.len() as u64 > MAX_FILE_BYTES {
            return Err("Chat is too large to save; start a new chat".into());
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| format!("Cannot save chat: {e}"))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("Cannot save chat: {e}"))
    }

    /// Chats in `scope`, most recently updated first. Unreadable files are skipped.
    pub fn list(&self, ws: &WorkspaceState, scope: &ChatScope) -> Result<Vec<ChatSummary>, String> {
        let dir = self.dir(ws, scope, false)?;
        let Ok(entries) = std::fs::read_dir(&dir) else { return Ok(Vec::new()) };
        let mut out: Vec<ChatSummary> = entries
            .filter_map(Result::ok)
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let id = name.strip_suffix(".json")?;
                validate_id(id).ok()?;
                let chat = Self::read(&e.path()).ok().filter(|c| c.id == id)?;
                Some(ChatSummary {
                    id: chat.id,
                    title: chat.title,
                    created_at: chat.created_at,
                    updated_at: chat.updated_at,
                    message_count: chat.messages.len(),
                    model: chat.model,
                })
            })
            .collect();
        out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.id.cmp(&b.id)));
        Ok(out)
    }

    pub fn load(&self, ws: &WorkspaceState, scope: &ChatScope, id: &str) -> Result<Chat, String> {
        let dir = self.dir(ws, scope, false)?;
        Self::read(&Self::file(&dir, id)?)
    }

    /// Append `messages` to chat `id`, creating it if missing, and store the
    /// chat settings. Messages whose id is already saved are replaced
    /// (a retried save does not duplicate them).
    pub fn append(
        &self,
        ws: &WorkspaceState,
        scope: &ChatScope,
        id: &str,
        meta: ChatMeta,
        messages: Vec<StoredMessage>,
    ) -> Result<ChatSummary, String> {
        validate_id(id)?;
        validate_messages(&messages)?;
        if meta.attachments.len() > MAX_ATTACHMENTS {
            return Err("Too many attachments".into());
        }
        let _guard = self.lock.lock().map_err(|_| "chat store unavailable")?;
        let dir = self.dir(ws, scope, true)?;
        let path = Self::file(&dir, id)?;
        let now = now_ms();
        let mut chat = if path.exists() {
            Self::read(&path)?
        } else {
            let first_user = messages.iter().find(|m| m.role == StoredRole::User).map(|m| m.content.as_str());
            Chat {
                version: FILE_VERSION,
                id: id.to_string(),
                title: clean_title(meta.title.as_deref().or(first_user).unwrap_or("")),
                created_at: now,
                updated_at: now,
                provider_id: None,
                model: None,
                attachments: Vec::new(),
                search_course: false,
                messages: Vec::new(),
            }
        };
        for m in messages {
            match chat.messages.iter_mut().find(|x| x.id == m.id) {
                Some(existing) => *existing = m,
                None => chat.messages.push(m),
            }
        }
        chat.provider_id = meta.provider_id;
        chat.model = meta.model;
        chat.attachments = meta.attachments;
        chat.search_course = meta.search_course;
        chat.updated_at = now;
        Self::write(&path, &chat)?;
        Ok(ChatSummary {
            id: chat.id,
            title: chat.title,
            created_at: chat.created_at,
            updated_at: chat.updated_at,
            message_count: chat.messages.len(),
            model: chat.model,
        })
    }

    pub fn rename(&self, ws: &WorkspaceState, scope: &ChatScope, id: &str, title: &str) -> Result<String, String> {
        let _guard = self.lock.lock().map_err(|_| "chat store unavailable")?;
        let dir = self.dir(ws, scope, false)?;
        let path = Self::file(&dir, id)?;
        let mut chat = Self::read(&path)?;
        chat.title = clean_title(title);
        Self::write(&path, &chat)?;
        Ok(chat.title)
    }

    pub fn delete(&self, ws: &WorkspaceState, scope: &ChatScope, id: &str) -> Result<(), String> {
        let _guard = self.lock.lock().map_err(|_| "chat store unavailable")?;
        let dir = self.dir(ws, scope, false)?;
        let path = Self::file(&dir, id)?;
        match std::fs::symlink_metadata(&path) {
            Ok(m) if m.is_file() => std::fs::remove_file(&path).map_err(|e| format!("Cannot delete chat: {e}")),
            Ok(_) => Err("Chat is not a regular file".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("Cannot delete chat: {e}")),
        }
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

/// Run `f` with owned copies of the managed state on a blocking thread.
fn with_state<T: Send + 'static>(
    app: &tauri::AppHandle,
    f: impl FnOnce(&ChatStore, &WorkspaceState) -> Result<T, String> + Send + 'static,
) -> impl std::future::Future<Output = Result<T, String>> {
    use tauri::Manager;
    let app = app.clone();
    blocking(move || {
        let store = app.state::<ChatStore>();
        let ws = app.state::<WorkspaceState>();
        f(&store, &ws)
    })
}

#[tauri::command]
pub async fn chat_list(app: tauri::AppHandle, scope: ChatScope) -> Result<Vec<ChatSummary>, String> {
    with_state(&app, move |s, ws| s.list(ws, &scope)).await
}

#[tauri::command]
pub async fn chat_load(app: tauri::AppHandle, scope: ChatScope, id: String) -> Result<Chat, String> {
    with_state(&app, move |s, ws| s.load(ws, &scope, &id)).await
}

#[tauri::command]
pub async fn chat_append(
    app: tauri::AppHandle,
    scope: ChatScope,
    id: String,
    meta: ChatMeta,
    messages: Vec<StoredMessage>,
) -> Result<ChatSummary, String> {
    with_state(&app, move |s, ws| s.append(ws, &scope, &id, meta, messages)).await
}

#[tauri::command]
pub async fn chat_rename(app: tauri::AppHandle, scope: ChatScope, id: String, title: String) -> Result<String, String> {
    with_state(&app, move |s, ws| s.rename(ws, &scope, &id, &title)).await
}

#[tauri::command]
pub async fn chat_delete(app: tauri::AppHandle, scope: ChatScope, id: String) -> Result<(), String> {
    with_state(&app, move |s, ws| s.delete(ws, &scope, &id)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::test_workspace;
    use std::fs;

    fn msg(id: &str, role: StoredRole, content: &str) -> StoredMessage {
        StoredMessage {
            id: id.into(),
            role,
            content: content.into(),
            reasoning: String::new(),
            status: StoredStatus::Done,
            error: None,
            model: None,
            usage: None,
            parts: None,
            source: None,
            retrieved: None,
        }
    }

    fn meta() -> ChatMeta {
        ChatMeta { title: None, provider_id: Some("ollama".into()), model: Some("gemma4:e4b".into()), attachments: vec![], search_course: false }
    }

    #[test]
    fn course_chat_roundtrip_creates_marker_and_survives_reload() {
        let (_tmp, root, ws) = test_workspace();
        fs::create_dir_all(root.join("course-a/week1")).unwrap();
        fs::create_dir(root.join("course-a/.adrianlm")).unwrap();
        fs::write(root.join("course-a/week1/notes.md"), "x").unwrap();
        let store = ChatStore::new(&root.join("../appdata"));
        // Any path inside the course resolves to it.
        let scope = ChatScope::Course { path: root.join("course-a/week1/notes.md").display().to_string() };

        assert!(store.list(&ws, &scope).unwrap().is_empty());
        let s = store
            .append(&ws, &scope, "chat-1", meta(), vec![msg("m1", StoredRole::User, "What is   a\nmonad?"), msg("m2", StoredRole::Assistant, "A monoid…")])
            .unwrap();
        assert_eq!((s.title.as_str(), s.message_count), ("What is a monad?", 2));
        assert!(root.join("course-a/.adrianlm/chats/chat-1.json").is_file());

        // Retried save of m2 replaces it; a new turn appends.
        let mut m2 = msg("m2", StoredRole::Assistant, "A monoid in the category of endofunctors.");
        m2.usage = Some(Usage { input_tokens: Some(10), output_tokens: Some(9) });
        store.append(&ws, &scope, "chat-1", meta(), vec![m2.clone(), msg("m3", StoredRole::User, "Example?")]).unwrap();

        let fresh = ChatStore::new(&root.join("../appdata")); // "restart"
        let chat = fresh.load(&ws, &ChatScope::Course { path: root.join("course-a").display().to_string() }, "chat-1").unwrap();
        assert_eq!(chat.messages.len(), 3);
        assert_eq!(chat.messages[1], m2);
        assert_eq!(chat.model.as_deref(), Some("gemma4:e4b"));

        // "Search course" (R5): the toggle and each reply's passages (no text) are kept.
        let mut m4 = msg("m4", StoredRole::Assistant, "See [SVD](adrianlm://open?path=course-a/w.md#svd).");
        m4.retrieved = Some(StoredRetrieval {
            mode: "hybrid".into(),
            tokens: 120,
            warning: None,
            passages: vec![StoredPassage { path: "course-a/w.md".into(), kind: "note".into(), anchor: Some("svd".into()), label: "course-a/w.md › SVD".into(), start: None, end: None }],
        });
        store.append(&ws, &scope, "chat-1", ChatMeta { search_course: true, ..meta() }, vec![m4.clone()]).unwrap();
        let chat = fresh.load(&ws, &scope, "chat-1").unwrap();
        assert!(chat.search_course);
        assert_eq!(chat.messages[3], m4);
        let json = fs::read_to_string(root.join("course-a/.adrianlm/chats/chat-1.json")).unwrap();
        assert!(json.contains("\"searchCourse\": true") && json.contains("\"retrieved\""));
        m4.retrieved.as_mut().unwrap().passages = vec![m4.retrieved.as_ref().unwrap().passages[0].clone(); 33];
        assert!(store.append(&ws, &scope, "chat-1", meta(), vec![m4]).is_err());

        // Another course does not see it.
        fs::create_dir_all(root.join("course-b/.adrianlm")).unwrap();
        let other = ChatScope::Course { path: root.join("course-b").display().to_string() };
        assert!(store.list(&ws, &other).unwrap().is_empty());
    }

    #[test]
    fn unmarked_folder_uses_workspace_root_course() {
        let (_tmp, root, ws) = test_workspace();
        fs::create_dir_all(root.join("misc")).unwrap();
        let store = ChatStore::new(&root.join("../appdata"));
        let scope = ChatScope::Course { path: root.join("misc").display().to_string() };
        store.append(&ws, &scope, "c", meta(), vec![msg("m1", StoredRole::User, "hi")]).unwrap();
        assert!(root.join(".adrianlm/chats/c.json").is_file());
    }

    #[test]
    fn list_sorts_by_update_rename_and_delete() {
        let (_tmp, root, ws) = test_workspace();
        let store = ChatStore::new(&root.join("../appdata"));
        let scope = ChatScope::Course { path: root.display().to_string() };
        store.append(&ws, &scope, "old", meta(), vec![msg("a", StoredRole::User, "first")]).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        store.append(&ws, &scope, "new", meta(), vec![msg("b", StoredRole::User, "second")]).unwrap();
        // Junk in the folder is ignored.
        let dir = root.join(".adrianlm/chats");
        fs::write(dir.join("broken.json"), "{").unwrap();
        fs::write(dir.join("notes.txt"), "x").unwrap();
        let ids: Vec<String> = store.list(&ws, &scope).unwrap().into_iter().map(|c| c.id).collect();
        assert_eq!(ids, ["new", "old"]);

        assert_eq!(store.rename(&ws, &scope, "old", "  Monads\tand more ").unwrap(), "Monads and more");
        assert_eq!(store.rename(&ws, &scope, "old", "x".repeat(300).as_str()).unwrap().chars().count(), 120);
        store.delete(&ws, &scope, "old").unwrap();
        store.delete(&ws, &scope, "old").unwrap(); // already gone: fine
        assert_eq!(store.list(&ws, &scope).unwrap().len(), 1);
        assert!(store.load(&ws, &scope, "old").is_err());
    }

    #[test]
    fn global_scope_uses_app_data() {
        let (_tmp, root, ws) = test_workspace();
        let app_data = root.parent().unwrap().join("appdata");
        let store = ChatStore::new(&app_data);
        store.append(&ws, &ChatScope::Global, "g1", meta(), vec![msg("a", StoredRole::User, "hi")]).unwrap();
        assert!(app_data.join("chats/g1.json").is_file());
        assert_eq!(store.list(&ws, &ChatScope::Global).unwrap().len(), 1);
    }

    #[test]
    fn ids_paths_and_symlinks_are_guarded() {
        let (_tmp, root, ws) = test_workspace();
        let store = ChatStore::new(&root.join("../appdata"));
        let scope = ChatScope::Course { path: root.display().to_string() };
        for bad in ["../x", "a/b", "", ".hidden", &"x".repeat(65)] {
            assert!(store.append(&ws, &scope, bad, meta(), vec![]).is_err(), "{bad:?}");
            assert!(store.load(&ws, &scope, bad).is_err(), "{bad:?}");
        }
        assert!(store.append(&ws, &scope, "ok", meta(), vec![msg("../m", StoredRole::User, "x")]).is_err());

        // A course path outside the workspace is refused.
        let outside = root.parent().unwrap().join("outside");
        fs::create_dir_all(&outside).unwrap();
        let out_scope = ChatScope::Course { path: outside.display().to_string() };
        assert!(store.append(&ws, &out_scope, "c", meta(), vec![]).is_err());
        assert!(!outside.join(".adrianlm").exists());

        // `chats` planted as a symlink out of the workspace is refused.
        fs::create_dir_all(root.join("sneaky/.adrianlm")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("sneaky/.adrianlm/chats")).unwrap();
        let sneaky = ChatScope::Course { path: root.join("sneaky").display().to_string() };
        assert!(store.append(&ws, &sneaky, "c", meta(), vec![msg("a", StoredRole::User, "x")]).is_err());
        assert!(store.list(&ws, &sneaky).is_err());
        assert!(fs::read_dir(&outside).unwrap().next().is_none(), "nothing written outside");
    }

    #[test]
    fn wire_format() {
        let scope: ChatScope = serde_json::from_str(r#"{"kind":"course","path":"/w/a"}"#).unwrap();
        assert_eq!(scope, ChatScope::Course { path: "/w/a".into() });
        assert_eq!(serde_json::from_str::<ChatScope>(r#"{"kind":"global"}"#).unwrap(), ChatScope::Global);
        let m: StoredMessage = serde_json::from_str(
            r#"{"id":"m1","role":"assistant","content":"x","status":"cancelled","usage":{"inputTokens":1,"outputTokens":2},"parts":3}"#,
        )
        .unwrap();
        assert_eq!((m.status, m.parts, m.reasoning.as_str()), (StoredStatus::Cancelled, Some(3), ""));
        assert!(serde_json::from_str::<StoredMessage>(r#"{"id":"m","role":"user","content":"x","status":"streaming"}"#).is_err());
        assert_eq!(clean_title(" \n "), "Untitled chat");
    }
}
