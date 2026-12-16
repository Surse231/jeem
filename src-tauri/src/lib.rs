mod addons;
mod ai;
mod cache;
mod catalog;
mod discord;
mod google;
mod identity;
mod gsync;
mod download;
mod extras;
mod import;
mod lastfm;
mod library;
mod local;
mod net;
mod server;
mod shell;
mod social;
mod spotify;
mod tools;
mod updater;
mod vibe;
mod ytm;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde_json::Value;
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

pub struct Ctx {
    pub app: AppHandle,
    pub client: net::HttpClient,
    pub token: String,
    pub port: u16,
    pub data_dir: PathBuf,
    pub tools_dir: PathBuf,
    pub search_cache: Mutex<HashMap<String, (Instant, Vec<Value>)>>,
    pub stream_cache: Mutex<HashMap<String, (Instant, String)>>,
    pub resolving: Mutex<HashSet<String>>,
    pub tool_state: Mutex<tools::ToolState>,
    pub welcome_result: Mutex<Option<Value>>,
    pub cache_index: Mutex<HashMap<String, Value>>,
    pub caching: Mutex<HashSet<String>>,
    pub settings: Mutex<Value>,
    pub mini: Mutex<Option<(PhysicalPosition<i32>, PhysicalSize<u32>, bool)>>,
    pub media_keys_active: AtomicBool,
    pub registered_global_shortcuts: Mutex<Vec<tauri_plugin_global_shortcut::Shortcut>>,
    pub global_shortcuts_suspended: AtomicBool,
    pub window_hidden: AtomicBool,
    pub webview_suspended: AtomicBool,
    pub playback_active: AtomicBool,
    pub suspend_gen: AtomicU64,
    pub storage_lock: Mutex<()>,
    pub library_lock: Mutex<()>,
    pub analysis_lock: Mutex<()>,
    pub spotify: Mutex<spotify::Auth>,
    pub google: Mutex<google::Pending>,
    pub gsync: Mutex<google::Pending>,
    pub allowed_files: Mutex<HashMap<String, PathBuf>>,
}

pub fn default_download_dir(ctx: &Ctx) -> PathBuf {
    let base = ctx
        .app
        .path()
        .audio_dir()
        .or_else(|_| ctx.app.path().download_dir())
        .unwrap_or_else(|_| ctx.data_dir.clone());
    base.join("Jeem")
}

pub fn download_dir(ctx: &Ctx) -> PathBuf {
    let dir = shell::get(ctx, "downloadDir")
        .as_str()
        .map(PathBuf::from)
        .unwrap_or_else(|| default_download_dir(ctx));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn random_bytes(n: usize) -> Vec<u8> {
    let mut buf = vec![0u8; n];
    getrandom::getrandom(&mut buf).expect("OS CSPRNG unavailable");
    buf
}

fn random_token() -> String {
    random_bytes(32).iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::CloseRequested { api, .. } => {
                if let Some(ctx) = window.app_handle().try_state::<Arc<Ctx>>() {
                    shell::save_window(&ctx, window);
                    if shell::tray_on_close(&ctx) {
                        api.prevent_close();
                        let _ = window.hide();
                        shell::on_window_visibility_changed(&ctx, false);
                    }
                }
            }
            tauri::WindowEvent::Resized(_) => {
                if let Some(ctx) = window.app_handle().try_state::<Arc<Ctx>>() {
                    let minimized = window.is_minimized().unwrap_or(false);
                    let visible = window.is_visible().unwrap_or(true);
                    if minimized {
                        shell::on_window_visibility_changed(&ctx, false);
                    } else if visible {
                        shell::on_window_visibility_changed(&ctx, true);
                    }
                }
            }
            _ => {}
        })
        .setup(|app| {
            // JEEM_DATA_DIR lets a development build run next to the installed app without sharing its data.
            let (data_dir, is_custom_data_dir) = match std::env::var("JEEM_DATA_DIR") {
                Ok(d) if !d.trim().is_empty() => (PathBuf::from(d), true),
                _ => (app.path().app_local_data_dir()?, false),
            };
            std::fs::create_dir_all(&data_dir)?;
            let listener = std::net::TcpListener::bind("127.0.0.1:38472").or_else(|_| std::net::TcpListener::bind("127.0.0.1:0"))?;
            let port = listener.local_addr()?.port();
            let ctx = Arc::new(Ctx {
                app: app.handle().clone(),
                client: net::HttpClient::new()?,
                token: random_token(),
                port,
                tools_dir: data_dir.join("tools"),
                data_dir: data_dir.clone(),
                search_cache: Mutex::new(HashMap::new()),
                stream_cache: Mutex::new(HashMap::new()),
                resolving: Mutex::new(HashSet::new()),
                tool_state: Mutex::new(tools::ToolState::default()),
                welcome_result: Mutex::new(None),
                cache_index: Mutex::new(cache::load_index(&data_dir.join("cache"))),
                caching: Mutex::new(HashSet::new()),
                settings: Mutex::new(shell::load_settings(&data_dir)),
                mini: Mutex::new(None),
                media_keys_active: AtomicBool::new(false),
                registered_global_shortcuts: Mutex::new(Vec::new()),
                global_shortcuts_suspended: AtomicBool::new(false),
                window_hidden: AtomicBool::new(false),
                webview_suspended: AtomicBool::new(false),
                playback_active: AtomicBool::new(false),
                suspend_gen: AtomicU64::new(0),
                storage_lock: Mutex::new(()),
                library_lock: Mutex::new(()),
                analysis_lock: Mutex::new(()),
                spotify: Mutex::new(spotify::Auth::default()),
                google: Mutex::new(google::Pending::default()),
                gsync: Mutex::new(google::Pending::default()),
                allowed_files: Mutex::new(local::load_allowed_files(&data_dir)),
            });
            net::restore_saved_proxy(&ctx);
            app.manage(ctx.clone());
            tauri::async_runtime::spawn(server::serve(ctx.clone(), listener));

            eprintln!("[jeem] server on http://127.0.0.1:{port}/");
            let page = if data_dir.join("first-run-done").exists() { "index.html" } else { "welcome.html" };
            let url = format!("http://127.0.0.1:{port}/src/renderer/{page}");
            let mut builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url.parse()?))
                .title("Jeem")
                .inner_size(1280.0, 800.0)
                .min_inner_size(800.0, 540.0)
                .decorations(false)
                .background_color(tauri::window::Color(0, 0, 0, 255));
            if is_custom_data_dir {
                builder = builder.data_directory(data_dir.join("webview"));
            } else if port != 38472 {
                // Another Jeem instance already holds the default WebView2 profile folder.
                builder = builder.data_directory(data_dir.join(format!("webview-instance-{port}")));
            }
            let window = builder.build()?;
            shell::restore_window(&ctx, &window);
            shell::setup_tray(app)?;
            shell::sync_global_shortcuts(&ctx);
            updater::spawn_loop(ctx.clone());
            tools::spawn_ytdlp_updater(ctx.clone());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
