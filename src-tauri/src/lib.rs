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
mod rank;
mod server;
mod shell;
mod social;
mod spotify;
mod tools;
mod updater;
mod vibe;
mod ytm;

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

pub type SearchCacheEntry = (Instant, Vec<Value>);
pub type StreamCacheEntry = (Instant, String);

static ATOMIC_WRITE_SEQ: AtomicU64 = AtomicU64::new(1);

pub struct Ctx {
    pub app: AppHandle,
    pub client: net::HttpClient,
    pub token: String,
    pub media_token: String,
    pub boot_nonce: String,
    pub boot_claimed: AtomicBool,
    pub close_hook_ready: AtomicBool,
    pub port: u16,
    pub data_dir: PathBuf,
    pub is_custom_data_dir: bool,
    pub tools_dir: PathBuf,
    pub search_cache: Mutex<HashMap<String, SearchCacheEntry>>,
    pub stream_cache: Mutex<HashMap<String, StreamCacheEntry>>,
    pub resolving: Mutex<HashSet<String>>,
    pub tool_state: Mutex<tools::ToolState>,
    pub welcome_result: Mutex<Option<Value>>,
    pub cache_index: Mutex<HashMap<String, Value>>,
    pub cache_index_read_only: bool,
    pub caching: Mutex<HashSet<String>>,
    pub settings: Mutex<Value>,
    pub last_normal: Mutex<Option<shell::NormalWindowSnap>>,
    pub mini: Mutex<Option<shell::NormalWindowSnap>>,
    pub mini_pinned: AtomicBool,
    pub mini_overlay: AtomicBool,
    pub overlay_from_full: AtomicBool,
    pub mini_lyrics: AtomicBool,
    pub overlay_restore: Mutex<Option<shell::MiniWindowSnap>>,
    pub mini_transitioning: AtomicBool,
    pub mini_mode_lock: Mutex<()>,
    pub media_keys_active: AtomicBool,
    pub registered_global_shortcuts: Mutex<Vec<tauri_plugin_global_shortcut::Shortcut>>,
    pub global_shortcuts_suspended: AtomicBool,
    pub overlay_tray_item: Mutex<Option<tauri::menu::MenuItem<tauri::Wry>>>,
    pub window_hidden: AtomicBool,
    pub webview_suspended: AtomicBool,
    pub playback_active: AtomicBool,
    pub suspend_gen: AtomicU64,
    pub storage_lock: Mutex<server::StorageState>,
    pub library_lock: Mutex<()>,
    pub analysis_lock: Mutex<()>,
    pub addons_lock: Mutex<()>,
    pub cache_file_lock: Mutex<()>,
    pub moments_lock: Mutex<()>,
    pub oauth_refresh_lock: tokio::sync::Mutex<()>,
    pub gsync_lock: tokio::sync::Mutex<()>,
    pub spotify: Mutex<spotify::Auth>,
    pub google: Mutex<google::Pending>,
    pub gsync: Mutex<google::Pending>,
    pub allowed_files: Mutex<HashMap<String, PathBuf>>,
    pub allowed_files_read_only: bool,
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
        .map(str::trim)
        .filter(|s| !s.is_empty())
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

pub fn random_token() -> String {
    random_bytes(32).iter().map(|b| format!("{b:02x}")).collect()
}

/// Deterministic 16-hex-char SHA-256 digest prefix for stable disk keys across Rust versions.
pub fn sha256_hex16(s: &str) -> String {
    let digest = Sha256::digest(s.as_bytes());
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// Never truncate the working file when staging or replacing it fails.
pub fn atomic_write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let (tmp, mut f) = loop {
        let seq = ATOMIC_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_file_name(format!("{fname}.tmp-{}-{seq}", std::process::id()));
        match std::fs::File::create_new(&tmp) {
            Ok(f) => break (tmp, f),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    let staged = f.write_all(data).and_then(|_| f.flush());
    drop(f);
    if let Err(e) = staged {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    for attempt in 0..3 {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) if attempt == 2 => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e);
            }
            Err(_) => std::thread::sleep(Duration::from_millis(25)),
        }
    }
    unreachable!()
}

fn try_focus_running_instance(port: u16) -> bool {
    let addr: std::net::SocketAddr = ([127, 0, 0, 1], port).into();
    let Ok(mut stream) = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(600)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(900)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(600)));
    let req = format!(
        "POST /__focus HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut resp = String::new();
    let _ = stream.read_to_string(&mut resp);
    resp.contains("\"app\":\"jeem\"")
}

fn pick_secondary_webview_dir(data_dir: &Path, port: u16) -> PathBuf {
    for slot in 2..=6 {
        let candidate = data_dir.join(format!("webview-instance-{slot}"));
        let lock_probe = candidate.join("EBWebView").join("lockfile");
        if !lock_probe.exists() || std::fs::OpenOptions::new().write(true).open(&lock_probe).is_ok() {
            return candidate;
        }
    }
    data_dir.join(format!("webview-instance-{port}"))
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
                    } else if ctx.close_hook_ready.load(Ordering::Acquire) {
                        api.prevent_close();
                        shell::emit(window.app_handle(), "onBeforeClose", "close");
                    }
                }
            }
            tauri::WindowEvent::Moved(_) => {
                if let Some(ctx) = window.app_handle().try_state::<Arc<Ctx>>() {
                    shell::track_normal_window(&ctx, window);
                }
            }
            tauri::WindowEvent::Resized(_) => {
                if let Some(ctx) = window.app_handle().try_state::<Arc<Ctx>>() {
                    let minimized = window.is_minimized().unwrap_or(false);
                    let visible = window.is_visible().unwrap_or(true);
                    if minimized {
                        shell::on_window_visibility_changed(&ctx, false);
                    } else {
                        if visible {
                            shell::on_window_visibility_changed(&ctx, true);
                        }
                        shell::enforce_window_mode(&ctx, window);
                        shell::track_normal_window(&ctx, window);
                    }
                }
            }
            tauri::WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(ctx) = window.app_handle().try_state::<Arc<Ctx>>() {
                    shell::on_scale_factor_changed(&ctx, window);
                }
            }
            tauri::WindowEvent::Focused(false) => {
                if let Some(ctx) = window.app_handle().try_state::<Arc<Ctx>>() {
                    shell::enforce_topmost_policy(&ctx, window);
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
            let initial_settings = shell::load_settings(&data_dir);
            let multi_instance = initial_settings
                .get("multiInstance")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let listener = match std::net::TcpListener::bind("127.0.0.1:38472") {
                Ok(l) => l,
                Err(_) => {
                    if !multi_instance && !is_custom_data_dir && try_focus_running_instance(38472) {
                        std::process::exit(0);
                    }
                    std::net::TcpListener::bind("127.0.0.1:0")?
                }
            };
            let port = listener.local_addr()?.port();
            let cache_index = cache::load_index(&data_dir.join("cache"));
            let allowed_files = local::load_allowed_files(&data_dir);
            let ctx = Arc::new(Ctx {
                app: app.handle().clone(),
                client: net::HttpClient::new()?,
                token: random_token(),
                media_token: random_token(),
                boot_nonce: random_token(),
                boot_claimed: AtomicBool::new(false),
                close_hook_ready: AtomicBool::new(false),
                port,
                tools_dir: data_dir.join("tools"),
                data_dir: data_dir.clone(),
                is_custom_data_dir,
                search_cache: Mutex::new(HashMap::new()),
                stream_cache: Mutex::new(HashMap::new()),
                resolving: Mutex::new(HashSet::new()),
                tool_state: Mutex::new(tools::ToolState::default()),
                welcome_result: Mutex::new(None),
                cache_index_read_only: cache_index.is_err(),
                cache_index: Mutex::new(cache_index.unwrap_or_default()),
                caching: Mutex::new(HashSet::new()),
                settings: Mutex::new(initial_settings),
                last_normal: Mutex::new(None),
                mini: Mutex::new(None),
                mini_pinned: AtomicBool::new(false),
                mini_overlay: AtomicBool::new(false),
                overlay_from_full: AtomicBool::new(false),
                mini_lyrics: AtomicBool::new(false),
                overlay_restore: Mutex::new(None),
                mini_transitioning: AtomicBool::new(false),
                mini_mode_lock: Mutex::new(()),
                media_keys_active: AtomicBool::new(false),
                registered_global_shortcuts: Mutex::new(Vec::new()),
                global_shortcuts_suspended: AtomicBool::new(false),
                overlay_tray_item: Mutex::new(None),
                window_hidden: AtomicBool::new(false),
                webview_suspended: AtomicBool::new(false),
                playback_active: AtomicBool::new(false),
                suspend_gen: AtomicU64::new(0),
                storage_lock: Mutex::new(server::StorageState::default()),
                library_lock: Mutex::new(()),
                analysis_lock: Mutex::new(()),
                addons_lock: Mutex::new(()),
                cache_file_lock: Mutex::new(()),
                moments_lock: Mutex::new(()),
                oauth_refresh_lock: tokio::sync::Mutex::new(()),
                gsync_lock: tokio::sync::Mutex::new(()),
                spotify: Mutex::new(spotify::Auth::default()),
                google: Mutex::new(google::Pending::default()),
                gsync: Mutex::new(google::Pending::default()),
                allowed_files_read_only: allowed_files.is_err(),
                allowed_files: Mutex::new(allowed_files.unwrap_or_default()),
            });
            // Migrate legacy credentials once, after single-instance ownership is established.
            shell::set_many(&ctx, []);
            net::restore_saved_proxy(&ctx);
            app.manage(ctx.clone());
            tauri::async_runtime::spawn(server::serve(ctx.clone(), listener));

            eprintln!("[jeem] server on http://127.0.0.1:{port}/");
            let page = if data_dir.join("first-run-done").exists() { "index.html" } else { "welcome.html" };
            let url = format!("http://127.0.0.1:{port}/src/renderer/{page}?__jeem_boot={}", ctx.boot_nonce);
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
                builder = builder.data_directory(pick_secondary_webview_dir(&data_dir, port));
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
