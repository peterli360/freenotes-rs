//! FreeNotes RS desktop shell.
//!
//! All business logic lives in `freenotes-core`; this crate wires it to a
//! Tauri window: commands for load/save/flush, full-text search, attachments,
//! backup export/restore, note export (HTML/PDF), legacy migration, native
//! dialogs, the `freenotes-asset://` protocol and custom window controls.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use base64::Engine;
use freenotes_core::attachments::{
    encode_uri_component, migrate_notebook_inline_images, mime_type_for_path, percent_decode,
    AttachmentStore,
};
use freenotes_core::backup::{is_notebook_data, notebook_data_from_value, parse_backup_content};
use freenotes_core::backup_bundle::{
    backup_default_filename, cleanup_backup_inspection, export_backup_to,
    import_backup_attachments, is_daily_snapshot_name, read_backup_bundle, BackupInspection,
};
use freenotes_core::data::normalize_data;
use freenotes_core::database::NotebookDatabase;
use freenotes_core::files::{
    restore_stamp, sanitize_export_name, today_key, with_extension, write_file_atomically,
};
use freenotes_core::migrate::migrate_legacy_data;
use freenotes_core::model::{
    FileExportResult, FontFamily, NotebookData, RestoreResult, SaveAttachmentResult, SaveResult,
    SearchResponse, SearchResultDto,
};
use freenotes_core::note_export::build_standalone_note_html;
use freenotes_core::search::{parse_search_query, search_notes, SearchCache};
use freenotes_core::seed::create_seed_data;
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use tauri::http::{Request, Response, StatusCode};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WebviewWindow};

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_RESTORE_POINTS: usize = 5;
const ASSET_SCHEME: &str = "freenotes-asset";

static RE_PRE_RESTORE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^pre-restore-\d{4}-\d{2}-\d{2}-\d{6}\.db$").expect("valid regex")
});

/// Set by the webview right before a native context menu is requested so the
/// Windows menu handler knows which app commands to merge in front of the
/// built-in WebView2 items.
#[cfg(windows)]
const CTX_NONE: u8 = 0;
#[cfg(windows)]
const CTX_TASK_ITEM: u8 = 1;
#[cfg(windows)]
const CTX_NOTE_ACTIVE: u8 = 2;
#[cfg(windows)]
const CTX_NOTE_PINNED: u8 = 3;
#[cfg(windows)]
const CTX_NOTE_TRASH: u8 = 4;
#[cfg(windows)]
const CTX_FOLDER: u8 = 5;
#[cfg(windows)]
const CTX_FOLDER_NO_DELETE: u8 = 6;

#[cfg(windows)]
static CONTEXT_MENU_KIND: AtomicU8 = AtomicU8::new(CTX_NONE);

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

struct Backend {
    db: NotebookDatabase,
    store: AttachmentStore,
    data_path: PathBuf,
    backup_dir: PathBuf,
    backup_day: Option<String>,
    search_cache: SearchCache,
}

struct AppState {
    backend: Mutex<Option<Backend>>,
    startup_error: Mutex<Option<String>>,
    allow_close: AtomicBool,
}

impl AppState {
    fn startup_error(&self) -> Option<String> {
        self.startup_error.lock().ok().and_then(|guard| guard.clone())
    }
}

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

fn app_data_root() -> PathBuf {
    if cfg!(windows) {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata);
        }
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            return PathBuf::from(profile).join("AppData").join("Roaming");
        }
        PathBuf::from(".")
    } else if cfg!(target_os = "macos") {
        home_dir()
            .join("Library")
            .join("Application Support")
    } else if let Some(config) = std::env::var_os("XDG_CONFIG_HOME") {
        PathBuf::from(config)
    } else {
        home_dir().join(".config")
    }
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn default_data_dir() -> PathBuf {
    app_data_root().join("FreeNotesRS")
}

fn legacy_macnotes_dir() -> PathBuf {
    match std::env::var_os("MACNOTES_DATA_DIR") {
        Some(dir) => {
            let path = PathBuf::from(dir);
            std::path::absolute(&path).unwrap_or(path)
        }
        None => app_data_root().join("MacNotes"),
    }
}

fn documents_dir() -> PathBuf {
    let docs = home_dir().join("Documents");
    if docs.exists() {
        docs
    } else {
        home_dir()
    }
}

fn asset_base() -> &'static str {
    if cfg!(windows) {
        "http://freenotes-asset.localhost/"
    } else {
        "freenotes-asset://localhost/"
    }
}

fn resolved_asset_url(relative_path: &str) -> String {
    let encoded = relative_path
        .split('/')
        .map(encode_uri_component)
        .collect::<Vec<_>>()
        .join("/");
    format!("{}{}", asset_base(), encoded)
}

// ---------------------------------------------------------------------------
// Startup
// ---------------------------------------------------------------------------

fn setup_backend() -> Result<Backend, String> {
    let custom = std::env::var_os("FREENOTES_DATA_DIR")
        .or_else(|| std::env::var_os("MACNOTES_DATA_DIR"));
    let data_dir = match custom {
        Some(dir) => {
            let path = PathBuf::from(dir);
            std::path::absolute(&path).unwrap_or(path)
        }
        None => default_data_dir(),
    };
    fs::create_dir_all(&data_dir).map_err(|_| "无法初始化数据目录。".to_string())?;

    match migrate_legacy_data(&data_dir, &legacy_macnotes_dir()) {
        Ok(result) if result.migrated => {
            eprintln!(
                "[freenotes-rs] Migrated legacy MacNotes data from {:?}",
                result.source
            );
        }
        Ok(_) => {}
        Err(error) => {
            eprintln!("[freenotes-rs] Failed to migrate legacy MacNotes data: {error}");
            return Err("旧版 MacNotes 数据迁移失败，请检查数据目录权限。".to_string());
        }
    }

    let data_path = data_dir.join("notes.db");
    let legacy_json_path = data_dir.join("notes-data.json");
    let backup_dir = data_dir.join("backups");
    fs::create_dir_all(&data_dir).map_err(|_| "无法初始化数据目录。".to_string())?;
    fs::create_dir_all(&backup_dir).map_err(|_| "无法初始化数据目录。".to_string())?;

    let mut db = NotebookDatabase::new(&data_path)?;
    let store = AttachmentStore::new(&data_dir)?;

    if db.is_initialized() && db.needs_attachment_migration() {
        if let Some(current) = db.load()? {
            let (migrated, attachments) = migrate_notebook_inline_images(&current, &store, &db);
            let saved = db.save(migrated);
            if !saved.ok {
                return Err(saved
                    .error
                    .unwrap_or_else(|| "旧图片迁移到附件目录失败。".to_string()));
            }
            db.save_attachments(&attachments)?;
        }
        db.mark_attachment_migration_complete()?;
    }

    if !db.is_initialized() && legacy_json_path.exists() {
        let raw = fs::read_to_string(&legacy_json_path)
            .map_err(|_| "旧版 notes-data.json 无法解析，已保留原文件。".to_string())?;
        let imported = parse_backup_content(&raw)
            .map_err(|_| "旧版 notes-data.json 无法解析，已保留原文件。".to_string())?;
        let (migrated, attachments) = migrate_notebook_inline_images(&imported, &store, &db);
        let result = db.replace(migrated, &attachments);
        if !result.ok {
            return Err(result
                .error
                .unwrap_or_else(|| "旧版数据导入 SQLite 失败。".to_string()));
        }
        eprintln!("[freenotes-rs] Imported legacy notes-data.json into notes.db");
    }

    Ok(Backend {
        db,
        store,
        data_path,
        backup_dir,
        backup_day: None,
        search_cache: SearchCache::new(),
    })
}

fn maybe_backup_existing_file(backend: &mut Backend) {
    let day = today_key(freenotes_core::now_ms());
    if backend.backup_day.as_deref() == Some(day.as_str()) {
        return;
    }
    backend.backup_day = Some(day.clone());
    if !backend.db.is_initialized() {
        return;
    }
    let backup_path = backend.backup_dir.join(format!("notes-{day}.db"));
    if let Err(error) = backend.db.create_snapshot(&backup_path) {
        eprintln!("[freenotes-rs] Database backup failed: {error}");
        return;
    }
    let Ok(entries) = fs::read_dir(&backend.backup_dir) else {
        return;
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| is_daily_snapshot_name(name))
        .collect();
    names.sort();
    names.reverse();
    for name in names.into_iter().skip(10) {
        let _ = fs::remove_file(backend.backup_dir.join(name));
    }
}

fn create_restore_snapshot(backend: &Backend) -> Result<(), String> {
    let snapshot_path = backend
        .backup_dir
        .join(format!("pre-restore-{}.db", restore_stamp(freenotes_core::now_ms())));
    backend.db.create_snapshot(&snapshot_path)?;
    let Ok(entries) = fs::read_dir(&backend.backup_dir) else {
        return Ok(());
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| RE_PRE_RESTORE.is_match(name))
        .collect();
    names.sort();
    names.reverse();
    for name in names.into_iter().skip(MAX_RESTORE_POINTS) {
        let _ = fs::remove_file(backend.backup_dir.join(name));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Persistence commands
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LoadResponse {
    data: Option<NotebookData>,
    data_path: String,
    version: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppInfo {
    version: String,
    data_path: String,
    data_dir: String,
    platform: String,
    asset_base: String,
}

#[tauri::command]
fn load(state: State<AppState>) -> Result<LoadResponse, String> {
    if let Some(error) = state.startup_error() {
        return Err(error);
    }
    let mut guard = state
        .backend
        .lock()
        .map_err(|_| "本地数据库尚未初始化。".to_string())?;
    let backend = guard
        .as_mut()
        .ok_or_else(|| "本地数据库尚未初始化。".to_string())?;

    let existing = backend.db.load()?;
    let data = match existing {
        Some(data) => normalize_data(data, freenotes_core::now_ms()),
        None => {
            let seed = create_seed_data(freenotes_core::now_ms());
            let saved = backend.db.save(seed.clone());
            if !saved.ok {
                return Err(saved
                    .error
                    .unwrap_or_else(|| "无法初始化本地数据库。".to_string()));
            }
            seed
        }
    };

    Ok(LoadResponse {
        data: Some(data),
        data_path: backend.data_path.display().to_string(),
        version: APP_VERSION.to_string(),
    })
}

fn save_impl(state: &AppState, data: Value) -> SaveResult {
    if let Some(error) = state.startup_error() {
        return SaveResult::err(error);
    }
    let Ok(mut guard) = state.backend.lock() else {
        return SaveResult::err("本地数据库尚未初始化。");
    };
    let Some(backend) = guard.as_mut() else {
        return SaveResult::err("本地数据库尚未初始化。");
    };
    let typed = match notebook_data_from_value(&data) {
        Ok(data) => data,
        Err(_) => return SaveResult::err("数据格式无效，已取消保存。"),
    };
    maybe_backup_existing_file(backend);
    backend.db.save(typed)
}

#[tauri::command]
fn save(state: State<AppState>, data: Value) -> SaveResult {
    save_impl(&state, data)
}

/// Used when the window is closing: synchronous last-chance write.
#[tauri::command]
fn flush(state: State<AppState>, data: Value) -> SaveResult {
    save_impl(&state, data)
}

#[tauri::command]
fn app_info(state: State<AppState>) -> AppInfo {
    let data_dir = std::env::var_os("FREENOTES_DATA_DIR")
        .or_else(|| std::env::var_os("MACNOTES_DATA_DIR"))
        .map(PathBuf::from)
        .map(|p| std::path::absolute(&p).unwrap_or(p))
        .unwrap_or_else(default_data_dir);
    let data_path = data_dir.join("notes.db");
    let data_path = state
        .backend
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|b| b.data_path.clone()))
        .unwrap_or(data_path);
    AppInfo {
        version: APP_VERSION.to_string(),
        data_dir: data_path
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        data_path: data_path.display().to_string(),
        platform: if cfg!(target_os = "macos") {
            "darwin".to_string()
        } else if cfg!(windows) {
            "win32".to_string()
        } else {
            "linux".to_string()
        },
        asset_base: asset_base().to_string(),
    }
}

// ---------------------------------------------------------------------------
// Search
// ---------------------------------------------------------------------------

#[tauri::command]
fn search(state: State<AppState>, query: String, notes: Vec<freenotes_core::model::Note>) -> SearchResponse {
    let parsed = parse_search_query(&query);
    if parsed.normalized_tokens.is_empty() {
        return SearchResponse {
            tokens: Vec::new(),
            results: Vec::new(),
        };
    }
    let results: Vec<SearchResultDto> = match state.backend.lock() {
        Ok(mut guard) => match guard.as_mut() {
            Some(backend) => backend.search_cache.search(&notes, &query),
            None => search_notes(&notes, &query),
        },
        Err(_) => search_notes(&notes, &query),
    };
    SearchResponse {
        tokens: parsed.display_tokens,
        results,
    }
}

// ---------------------------------------------------------------------------
// Shell / window commands
// ---------------------------------------------------------------------------

#[tauri::command]
fn show_data_folder(state: State<AppState>) -> Result<(), String> {
    let data_path = state
        .backend
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|b| b.data_path.clone()))
        .unwrap_or_else(|| default_data_dir().join("notes.db"));
    if data_path.exists() {
        if cfg!(windows) {
            Command::new("explorer")
                .arg(format!("/select,{}", data_path.display()))
                .spawn()
                .map_err(|e| e.to_string())?;
            return Ok(());
        }
        if cfg!(target_os = "macos") {
            Command::new("open")
                .arg("-R")
                .arg(&data_path)
                .spawn()
                .map_err(|e| e.to_string())?;
            return Ok(());
        }
    }
    let folder = data_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| data_path.clone());
    let _ = fs::create_dir_all(&folder);
    open::that_detached(&folder).map_err(|e| e.to_string())
}

#[tauri::command]
fn open_external(url: String) -> Result<(), String> {
    let lower = url.to_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")) {
        return Err("不支持的链接协议。".to_string());
    }
    open::that_detached(&url).map_err(|e| e.to_string())
}

#[tauri::command]
fn window_minimize(window: WebviewWindow) {
    let _ = window.minimize();
}

#[tauri::command]
fn window_toggle_maximize(window: WebviewWindow) {
    match window.is_maximized() {
        Ok(true) => {
            let _ = window.unmaximize();
        }
        _ => {
            let _ = window.maximize();
        }
    }
}

#[tauri::command]
fn window_start_dragging(window: WebviewWindow) {
    let _ = window.start_dragging();
}

#[tauri::command]
fn window_close(window: WebviewWindow, state: State<AppState>) {
    state.allow_close.store(true, Ordering::SeqCst);
    let _ = window.close();
}

#[tauri::command]
fn window_destroy(window: WebviewWindow) {
    let _ = window.destroy();
}

/// Current OS-level focus state of the window. The webview's own
/// `document.hasFocus()` / `focus` event can be unreliable right after
/// startup on WebView2, so the UI asks the native window instead.
#[tauri::command]
fn window_focus_state(window: WebviewWindow) -> bool {
    window.is_focused().unwrap_or(false)
}

/// Remember what the right-click target was so the native context menu
/// handler (Windows) knows which app commands to merge into the menu.
#[tauri::command]
fn context_menu_target(kind: String) {
    #[cfg(windows)]
    {
        let code = match kind.as_str() {
            "task-item" => CTX_TASK_ITEM,
            "note-active" => CTX_NOTE_ACTIVE,
            "note-pinned" => CTX_NOTE_PINNED,
            "note-trash" => CTX_NOTE_TRASH,
            "folder" => CTX_FOLDER,
            "folder-no-delete" => CTX_FOLDER_NO_DELETE,
            _ => CTX_NONE,
        };
        CONTEXT_MENU_KIND.store(code, Ordering::SeqCst);
    }
    #[cfg(not(windows))]
    let _ = kind;
}

/// Merge app commands (note/folder/task actions) into the WebView2 native
/// context menu while keeping every built-in item (返回/刷新/另存为/打印/更多工具…)
/// intact. No-op on platforms without the WebView2 native menu.
#[tauri::command]
async fn install_native_context_menu(window: WebviewWindow) -> Result<(), String> {
    #[cfg(windows)]
    {
        install_windows_context_menu(&window)
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        Ok(())
    }
}

#[cfg(windows)]
fn install_windows_context_menu(window: &WebviewWindow) -> Result<(), String> {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2, ICoreWebView2_11, ICoreWebView2ContextMenuRequestedEventArgs,
        ICoreWebView2ContextMenuItem, ICoreWebView2Environment9,
        COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
        COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR,
    };
    use webview2_com::{ContextMenuRequestedEventHandler, CustomItemSelectedEventHandler};
    use windows::Win32::System::Com::IStream;
    use windows_core::{Interface, HSTRING};

    type MenuItem = ICoreWebView2ContextMenuItem;

    fn command_item(
        env: &ICoreWebView2Environment9,
        core: &ICoreWebView2,
        label: &str,
        action: &'static str,
    ) -> windows_core::Result<MenuItem> {
        let label_h = HSTRING::from(label);
        let item = unsafe {
            env.CreateContextMenuItem(
                &label_h,
                None::<&IStream>,
                COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
            )?
        };
        let click_core = core.clone();
        let handler = CustomItemSelectedEventHandler::create(Box::new(move |_sender, _args| {
            let script = HSTRING::from(format!(
                "window.__freenotesContextAction && window.__freenotesContextAction('{action}')"
            ));
            let _ = unsafe {
                click_core.ExecuteScript(
                    &script,
                    None::<&webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2ExecuteScriptCompletedHandler>,
                )
            };
            Ok(())
        }));
        let mut token = 0i64;
        unsafe { item.add_CustomItemSelected(&handler, &mut token)? };
        // The webview keeps its own reference; leak ours for the window lifetime.
        std::mem::forget(handler);
        Ok(item)
    }

    fn separator_item(env: &ICoreWebView2Environment9) -> windows_core::Result<MenuItem> {
        let label_h = HSTRING::from("");
        unsafe {
            env.CreateContextMenuItem(
                &label_h,
                None::<&IStream>,
                COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR,
            )
        }
    }

    window
        .with_webview(|webview| {
            let result: windows_core::Result<()> = (|| {
                let controller = webview.controller();
                let core: ICoreWebView2 = unsafe { controller.CoreWebView2()? };
                let core11: ICoreWebView2_11 = core.cast()?;
                let environment: ICoreWebView2Environment9 = webview.environment().cast()?;

                // Task-list items
                let delete_task = command_item(&environment, &core, "删除该事项", "delete-task-item")?;
                // Note rows
                let pin = command_item(&environment, &core, "置顶", "pin")?;
                let unpin = command_item(&environment, &core, "取消置顶", "unpin")?;
                let duplicate = command_item(&environment, &core, "复制备忘录", "duplicate")?;
                let trash = command_item(&environment, &core, "移到最近删除", "trash")?;
                let restore = command_item(&environment, &core, "恢复", "restore")?;
                let delete_forever = command_item(&environment, &core, "永久删除", "delete-forever")?;
                // Folder rows
                let rename_folder = command_item(&environment, &core, "重命名文件夹", "rename-folder")?;
                let new_folder = command_item(&environment, &core, "新建文件夹", "new-folder")?;
                let delete_folder = command_item(&environment, &core, "删除文件夹", "delete-folder")?;
                // Separators
                let sep1 = separator_item(&environment)?;
                let sep2 = separator_item(&environment)?;

                // Keep the native menu intact; only prepend app commands for
                // the kind of element that was right-clicked.
                let menu_handler = ContextMenuRequestedEventHandler::create(Box::new(
                    move |_sender, args: Option<ICoreWebView2ContextMenuRequestedEventArgs>| {
                        if let Some(args) = args {
                            let kind = CONTEXT_MENU_KIND.load(Ordering::SeqCst);
                            if kind != CTX_NONE {
                                if let Ok(items) = unsafe { args.MenuItems() } {
                                    let mut index: u32 = 0;
                                    let mut insert = |item: &MenuItem| {
                                        let _ = unsafe { items.InsertValueAtIndex(index, item) };
                                        index += 1;
                                    };
                                    match kind {
                                        CTX_TASK_ITEM => {
                                            insert(&delete_task);
                                            insert(&sep1);
                                        }
                                        CTX_NOTE_ACTIVE => {
                                            insert(&pin);
                                            insert(&duplicate);
                                            insert(&sep1);
                                            insert(&trash);
                                            insert(&sep2);
                                        }
                                        CTX_NOTE_PINNED => {
                                            insert(&unpin);
                                            insert(&duplicate);
                                            insert(&sep1);
                                            insert(&trash);
                                            insert(&sep2);
                                        }
                                        CTX_NOTE_TRASH => {
                                            insert(&restore);
                                            insert(&sep1);
                                            insert(&delete_forever);
                                            insert(&sep2);
                                        }
                                        CTX_FOLDER => {
                                            insert(&rename_folder);
                                            insert(&new_folder);
                                            insert(&sep1);
                                            insert(&delete_folder);
                                            insert(&sep2);
                                        }
                                        CTX_FOLDER_NO_DELETE => {
                                            insert(&rename_folder);
                                            insert(&new_folder);
                                            insert(&sep1);
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                        Ok(())
                    },
                ));
                let mut menu_token = 0i64;
                unsafe { core11.add_ContextMenuRequested(&menu_handler, &mut menu_token)? };

                // The webview holds its own references; leak our handle so it
                // lives for the lifetime of the window.
                std::mem::forget(menu_handler);
                Ok(())
            })();
            if let Err(error) = result {
                eprintln!("[freenotes-rs] Failed to install native context menu: {error}");
            }
        })
        .map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// Dialogs helpers
// ---------------------------------------------------------------------------

fn save_dialog(
    title: &str,
    default_dir: &Path,
    default_name: &str,
    filter_name: &str,
    extensions: &[&str],
) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new()
        .set_title(title)
        .set_file_name(default_name)
        .add_filter(filter_name, extensions);
    if default_dir.exists() {
        dialog = dialog.set_directory(default_dir);
    }
    dialog.save_file()
}

fn open_dialog(title: &str, filters: &[(&str, &[&str])]) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title(title);
    for (name, extensions) in filters.iter().copied() {
        dialog = dialog.add_filter(name, extensions);
    }
    dialog.pick_file()
}

// ---------------------------------------------------------------------------
// Backups
// ---------------------------------------------------------------------------

#[tauri::command]
fn export_backup(state: State<AppState>, data: Value) -> FileExportResult {
    let typed = match notebook_data_from_value(&data) {
        Ok(data) => data,
        Err(_) => return FileExportResult::err("当前数据格式无效，无法导出。"),
    };
    let Ok(mut guard) = state.backend.lock() else {
        return FileExportResult::err("附件存储尚未初始化。");
    };
    let Some(backend) = guard.as_mut() else {
        return FileExportResult::err("附件存储尚未初始化。");
    };

    let default_name = backup_default_filename(freenotes_core::now_ms());
    let Some(picked) = save_dialog(
        "导出完整备份",
        &documents_dir(),
        &default_name,
        "FreeNotes 备份",
        &["zip"],
    ) else {
        return FileExportResult::canceled();
    };
    let output_path = with_extension(&picked.display().to_string(), ".zip");

    match export_backup_to(
        &typed,
        &backend.store,
        &backend.db,
        APP_VERSION,
        Path::new(&output_path),
    ) {
        Ok(()) => FileExportResult::ok(output_path),
        Err(error) => {
            eprintln!("[freenotes-rs] Backup bundle export failed: {error}");
            FileExportResult::err("导出完整备份失败，请检查附件文件和目标文件夹权限。")
        }
    }
}

fn restore_backup_impl(state: &AppState, current_data: &Value) -> RestoreResult {
    if let Some(error) = state.startup_error() {
        return RestoreResult::err(error);
    }
    if !is_notebook_data(current_data) {
        return RestoreResult::err("当前数据格式无效，无法恢复。");
    }

    let Some(file_path) = open_dialog(
        "从 FreeNotes 备份恢复",
        &[
            ("FreeNotes 备份", &["zip", "json"]),
            ("JSON 备份（旧版）", &["json"]),
        ],
    ) else {
        return RestoreResult::canceled();
    };

    let Ok(mut guard) = state.backend.lock() else {
        return RestoreResult::err("本地数据库尚未初始化。");
    };
    let Some(backend) = guard.as_mut() else {
        return RestoreResult::err("本地数据库尚未初始化。");
    };

    let mut inspection: Option<BackupInspection> = None;
    let result: Result<NotebookData, String> = (|| {
        let file_path_str = file_path.display().to_string();
        let is_zip = file_path_str.to_lowercase().ends_with(".zip");
        let imported = if is_zip {
            let inspected =
                read_backup_bundle(&file_path, &std::env::temp_dir()).map_err(|e| e)?;
            let data = inspected.data.clone();
            inspection = Some(inspected);
            data
        } else {
            let raw = fs::read_to_string(&file_path).map_err(|e| e.to_string())?;
            parse_backup_content(&raw)?
        };

        let folder_count = imported.folders.len();
        let trash_count = imported
            .notes
            .iter()
            .filter(|note| note.deleted_at.is_some())
            .count();
        let note_count = imported.notes.len() - trash_count;
        let detail = format!(
            "备份包含 {folder_count} 个文件夹、{note_count} 条备忘录和 {trash_count} 条最近删除。\n\n恢复前会自动保存当前数据库快照。"
        );

        let confirmation = rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title("FreeNotes")
            .set_description(format!("恢复备份会覆盖当前全部备忘录。\n\n{detail}"))
            .set_buttons(rfd::MessageButtons::OkCancelCustom(
                "恢复备份".to_string(),
                "取消".to_string(),
            ))
            .show();
        if confirmation != rfd::MessageDialogResult::Custom("恢复备份".to_string()) {
            return Err("__canceled__".to_string());
        }

        create_restore_snapshot(backend)?;

        let manifest_attachments = match inspection.as_ref() {
            Some(inspected) => {
                import_backup_attachments(inspected, &backend.store, &backend.db)?
            }
            None => Vec::new(),
        };
        let (restored, inline_migrated) =
            migrate_notebook_inline_images(&imported, &backend.store, &backend.db);

        // Later entries win, matching `new Map([...manifest, ...inline])`.
        let mut merged: Vec<freenotes_core::model::AttachmentRecord> = Vec::new();
        for attachment in manifest_attachments.into_iter().chain(inline_migrated.into_iter()) {
            if let Some(existing) = merged
                .iter_mut()
                .find(|entry| entry.relative_path == attachment.relative_path)
            {
                *existing = attachment;
            } else {
                merged.push(attachment);
            }
        }

        let saved = backend.db.replace(restored.clone(), &merged);
        if !saved.ok {
            return Err(saved.error.unwrap_or_else(|| "恢复备份失败。".to_string()));
        }
        Ok(restored)
    })();

    if let Some(inspected) = inspection.take() {
        cleanup_backup_inspection(inspected);
    }

    match result {
        Ok(data) => RestoreResult::ok(data),
        Err(error) if error == "__canceled__" => RestoreResult::canceled(),
        Err(error) => {
            eprintln!("[freenotes-rs] Backup restore failed: {error}");
            let message = if error.contains("备份") || error.contains("JSON") {
                error
            } else {
                "恢复备份失败，请检查备份文件和数据目录权限。".to_string()
            };
            RestoreResult::err(message)
        }
    }
}

#[tauri::command]
fn restore_backup(state: State<AppState>, current_data: Value) -> RestoreResult {
    restore_backup_impl(&state, &current_data)
}

// ---------------------------------------------------------------------------
// Note export
// ---------------------------------------------------------------------------

/// Build the standalone HTML document for a note (title + body + typography)
/// using the core exporter; the webview then hands it to the HTML/PDF export
/// commands above.
#[tauri::command]
fn build_export_html(title: String, content: String, font_family: String, font_size: i64) -> String {
    let family = FontFamily::parse(&font_family).unwrap_or(FontFamily::System);
    let size = if freenotes_core::settings::FONT_SIZES.contains(&font_size) {
        font_size
    } else {
        14
    };
    build_standalone_note_html(&title, &content, family, size)
}

#[tauri::command]
fn export_note_html(state: State<AppState>, html: String, suggested_name: String) -> FileExportResult {
    if html.trim().is_empty() {
        return FileExportResult::err("导出内容为空。");
    }
    let Ok(mut guard) = state.backend.lock() else {
        return FileExportResult::err("附件存储尚未初始化。");
    };
    let Some(backend) = guard.as_mut() else {
        return FileExportResult::err("附件存储尚未初始化。");
    };
    let inlined = match backend.store.inline_assets(&html) {
        Ok(inlined) => inlined,
        Err(error) => {
            eprintln!("[freenotes-rs] Failed to inline attachments for HTML export: {error}");
            return FileExportResult::err("导出 HTML 失败，部分图片附件缺失。");
        }
    };
    let file_name = with_extension(&sanitize_export_name(&suggested_name, "未命名备忘录"), ".html");
    let Some(picked) = save_dialog(
        "导出备忘录为 HTML",
        &documents_dir(),
        &file_name,
        "HTML 文档",
        &["html"],
    ) else {
        return FileExportResult::canceled();
    };
    let output_path = with_extension(&picked.display().to_string(), ".html");
    match write_file_atomically(Path::new(&output_path), inlined.as_bytes()) {
        Ok(()) => FileExportResult::ok(output_path),
        Err(error) => {
            eprintln!("[freenotes-rs] HTML export failed: {error}");
            FileExportResult::err("导出 HTML 失败，请检查目标文件夹权限。")
        }
    }
}

#[tauri::command]
fn export_note_pdf(state: State<AppState>, html: String, suggested_name: String) -> FileExportResult {
    if html.trim().is_empty() {
        return FileExportResult::err("导出内容为空。");
    }
    let Ok(mut guard) = state.backend.lock() else {
        return FileExportResult::err("附件存储尚未初始化。");
    };
    let Some(backend) = guard.as_mut() else {
        return FileExportResult::err("附件存储尚未初始化。");
    };
    let inlined = match backend.store.inline_assets(&html) {
        Ok(inlined) => inlined,
        Err(error) => {
            eprintln!("[freenotes-rs] Failed to inline attachments for PDF export: {error}");
            return FileExportResult::err("导出 PDF 失败，部分图片附件缺失。");
        }
    };
    let file_name = with_extension(&sanitize_export_name(&suggested_name, "未命名备忘录"), ".pdf");
    let Some(picked) = save_dialog(
        "导出备忘录为 PDF",
        &documents_dir(),
        &file_name,
        "PDF 文档",
        &["pdf"],
    ) else {
        return FileExportResult::canceled();
    };
    let output_path = with_extension(&picked.display().to_string(), ".pdf");
    let output = PathBuf::from(&output_path);

    let Some(browser) = find_chromium_browser() else {
        return FileExportResult::err("导出 PDF 失败：未找到可用的 Edge / Chrome 浏览器。");
    };

    let temp_dir =
        std::env::temp_dir().join(format!("freenotes-export-{}", uuid::Uuid::new_v4()));
    if let Err(error) = fs::create_dir_all(&temp_dir) {
        eprintln!("[freenotes-rs] PDF export failed: {error}");
        return FileExportResult::err("导出 PDF 失败，请检查目标文件夹权限。");
    }
    let temp_html = temp_dir.join("note.html");
    let result: Result<(), String> = (|| {
        fs::write(&temp_html, inlined.as_bytes()).map_err(|e| e.to_string())?;
        let file_url = path_to_file_url(&temp_html);
        let profile_dir = temp_dir.join("profile");
        let status = Command::new(&browser)
            .arg("--headless=new")
            .arg("--disable-gpu")
            .arg("--no-first-run")
            .arg("--no-pdf-header-footer")
            .arg(format!("--user-data-dir={}", profile_dir.display()))
            .arg(format!("--print-to-pdf={}", output.display()))
            .arg(&file_url)
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() && !output.exists() {
            return Err(format!("headless browser exited with {status}"));
        }
        if !output.exists() {
            return Err("PDF was not produced".to_string());
        }
        Ok(())
    })();

    let _ = fs::remove_dir_all(&temp_dir);

    match result {
        Ok(()) => FileExportResult::ok(output_path),
        Err(error) => {
            eprintln!("[freenotes-rs] PDF export failed: {error}");
            FileExportResult::err("导出 PDF 失败，请检查目标文件夹权限。")
        }
    }
}

fn path_to_file_url(path: &Path) -> String {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut url = String::from("file:///");
    let text = absolute.display().to_string().replace('\\', "/");
    for ch in text.chars() {
        match ch {
            ' ' => url.push_str("%20"),
            '#' => url.push_str("%23"),
            '?' => url.push_str("%3F"),
            '%' => url.push_str("%25"),
            other => url.push(other),
        }
    }
    url
}

fn find_chromium_browser() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        let roots: Vec<PathBuf> = [
            std::env::var_os("ProgramFiles(x86)"),
            std::env::var_os("ProgramFiles"),
            std::env::var_os("LOCALAPPDATA"),
        ]
        .into_iter()
        .flatten()
        .map(PathBuf::from)
        .collect();
        for root in &roots {
            candidates.push(root.join(r"Microsoft\Edge\Application\msedge.exe"));
            candidates.push(root.join(r"Google\Chrome\Application\chrome.exe"));
        }
    } else if cfg!(target_os = "macos") {
        candidates.push(PathBuf::from(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        ));
        candidates.push(PathBuf::from(
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        ));
        candidates.push(PathBuf::from(
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
        ));
    } else {
        for name in ["chromium", "chromium-browser", "google-chrome", "microsoft-edge", "msedge"] {
            if let Some(paths) = std::env::var_os("PATH") {
                for dir in std::env::split_paths(&paths) {
                    candidates.push(dir.join(name));
                }
            }
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

// ---------------------------------------------------------------------------
// Attachments
// ---------------------------------------------------------------------------

#[tauri::command]
fn save_attachment(
    state: State<AppState>,
    file_name: String,
    mime_type: String,
    data_base64: String,
) -> SaveAttachmentResult {
    let cleaned: String = data_base64.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = match base64::engine::general_purpose::STANDARD
        .decode(&cleaned)
        .or_else(|_| {
            base64::engine::general_purpose::STANDARD_NO_PAD
                .decode(cleaned.trim_end_matches('='))
        }) {
        Ok(bytes) => bytes,
        Err(_) => return SaveAttachmentResult::err("附件内容无效。"),
    };
    if bytes.is_empty() {
        return SaveAttachmentResult::err("附件内容无效。");
    }
    let Ok(mut guard) = state.backend.lock() else {
        return SaveAttachmentResult::err("附件存储尚未初始化。");
    };
    let Some(backend) = guard.as_mut() else {
        return SaveAttachmentResult::err("附件存储尚未初始化。");
    };
    match backend
        .store
        .save_buffer(&backend.db, &bytes, &file_name, &mime_type)
    {
        Ok(attachment) => {
            let url = resolved_asset_url(&attachment.relative_path);
            SaveAttachmentResult::ok(attachment, url)
        }
        Err(error) => {
            eprintln!("[freenotes-rs] Failed to save attachment: {error}");
            SaveAttachmentResult::err(error)
        }
    }
}

/// Serve attachment files to the webview at
/// `http://freenotes-asset.localhost/attachments/...` (Windows)
/// or `freenotes-asset://localhost/attachments/...` (macOS/Linux).
fn handle_asset_request(state: &AppState, request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let not_found = || {
        Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(b"Not found".to_vec())
            .expect("static response")
    };
    let path = request.uri().path();
    let Some(decoded) = percent_decode(path.trim_start_matches('/')) else {
        return not_found();
    };
    let relative_path = decoded.trim_start_matches('/');
    let Ok(guard) = state.backend.lock() else {
        return not_found();
    };
    let Some(backend) = guard.as_ref() else {
        return not_found();
    };
    let Ok(file_path) = backend.store.resolve_relative_path(relative_path) else {
        return not_found();
    };
    let Ok(bytes) = fs::read(&file_path) else {
        return not_found();
    };
    let mime = mime_type_for_path(&file_path);
    Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", mime)
        .header("Cache-Control", "no-store")
        .body(bytes)
        .unwrap_or_else(|_| not_found())
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

pub fn run() {
    let state = match setup_backend() {
        Ok(backend) => AppState {
            backend: Mutex::new(Some(backend)),
            startup_error: Mutex::new(None),
            allow_close: AtomicBool::new(false),
        },
        Err(error) => {
            eprintln!("[freenotes-rs] Startup failed: {error}");
            AppState {
                backend: Mutex::new(None),
                startup_error: Mutex::new(Some(error)),
                allow_close: AtomicBool::new(false),
            }
        }
    };

    let app = tauri::Builder::default()
        .manage(state)
        .register_uri_scheme_protocol(ASSET_SCHEME, |ctx, request| {
            let state = ctx.app_handle().state::<AppState>();
            handle_asset_request(&state, &request)
        })
        .invoke_handler(tauri::generate_handler![
            load,
            save,
            flush,
            app_info,
            search,
            show_data_folder,
            open_external,
            export_backup,
            restore_backup,
            build_export_html,
            export_note_html,
            export_note_pdf,
            save_attachment,
            window_minimize,
            window_toggle_maximize,
            window_start_dragging,
            window_close,
            window_destroy,
            window_focus_state,
            context_menu_target,
            install_native_context_menu
        ])
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::Focused(focused) => {
                let _ = window.emit("freenotes-window-focus", *focused);
            }
            tauri::WindowEvent::CloseRequested { api, .. } => {
                let state = window.state::<AppState>();
                if state.allow_close.load(Ordering::SeqCst) {
                    return;
                }
                // Give the webview a chance to flush unsaved changes first.
                api.prevent_close();
                let _ = window.emit("freenotes-close-requested", ());
                let app_handle: AppHandle = window.app_handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(1500));
                    if let Some(win) = app_handle.get_webview_window("main") {
                        let _ = win.destroy();
                    }
                });
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("error while building FreeNotes RS");

    app.run(|app_handle, event| {
        if let RunEvent::Exit = event {
            if let Some(state) = app_handle.try_state::<AppState>() {
                if let Ok(mut guard) = state.backend.lock() {
                    if let Some(backend) = guard.as_mut() {
                        backend.db.close();
                    }
                }
            }
        }
    });
}

fn main() {
    run();
}
