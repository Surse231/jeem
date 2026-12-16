// Desktop integration: settings file, tray, window state, mini player, media keys and global shortcuts.
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde_json::{Map, Value, json};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

use crate::Ctx;

pub fn load_settings(dir: &std::path::Path) -> Value {
    std::fs::read_to_string(dir.join("settings.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

pub fn get(ctx: &Ctx, key: &str) -> Value {
    ctx.settings.lock().unwrap().get(key).cloned().unwrap_or(Value::Null)
}

pub fn set(ctx: &Ctx, key: &str, value: Value) {
    let mut s = ctx.settings.lock().unwrap();
    if value.is_null() {
        s.as_object_mut().map(|o| o.remove(key));
    } else {
        s[key] = value;
    }
    let _ = std::fs::write(ctx.data_dir.join("settings.json"), s.to_string());
}

pub fn emit(app: &AppHandle, name: &str, data: &str) {
    if let Some(ctx) = app.try_state::<Arc<Ctx>>() {
        if ctx.webview_suspended.load(Ordering::Acquire) {
            resume_webview(&ctx);
        }
    }
    if let Some(w) = app.get_webview_window("main") {
        let name_js = serde_json::to_string(name).unwrap_or_else(|_| "\"\"".into());
        let data_js = serde_json::to_string(data).unwrap_or_else(|_| "\"\"".into());
        let _ = w.eval(format!("window.__jeemEmit&&window.__jeemEmit({name_js},{data_js})"));
    }
}

pub fn show_main(app: &AppHandle) {
    if let Some(ctx) = app.try_state::<Arc<Ctx>>() {
        on_window_visibility_changed(&ctx, true);
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/* ---------- WebView2 memory & background suspension (Windows) ---------- */

#[cfg(target_os = "windows")]
fn set_webview_low_memory(w: &tauri::WebviewWindow, low: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
        ICoreWebView2_19,
    };
    use windows_core::Interface;

    let _ = w.with_webview(move |wv| unsafe {
        if let Ok(core) = wv.controller().CoreWebView2() {
            if let Ok(core19) = core.cast::<ICoreWebView2_19>() {
                let level = if low {
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
                } else {
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
                };
                let _ = core19.SetMemoryUsageTargetLevel(level);
            }
        }
    });
}

#[cfg(not(target_os = "windows"))]
fn set_webview_low_memory(_w: &tauri::WebviewWindow, _low: bool) {}

#[cfg(target_os = "windows")]
pub fn try_suspend_webview(ctx: &Arc<Ctx>) {
    if !ctx.window_hidden.load(Ordering::Relaxed) || ctx.playback_active.load(Ordering::Relaxed) {
        return;
    }
    if ctx.webview_suspended.load(Ordering::Relaxed) {
        return;
    }
    let Some(w) = ctx.app.get_webview_window("main") else { return };
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3;
    use webview2_com::TrySuspendCompletedHandler;
    use windows_core::Interface;

    let ctx_clone = ctx.clone();
    let _ = w.with_webview(move |wv| unsafe {
        if let Ok(core) = wv.controller().CoreWebView2() {
            if let Ok(core3) = core.cast::<ICoreWebView2_3>() {
                let core_for_cb = core3.clone();
                let handler = TrySuspendCompletedHandler::create(Box::new(move |res, is_successful| {
                    if res.is_ok() && is_successful {
                        if !ctx_clone.window_hidden.load(Ordering::Acquire)
                            || ctx_clone.playback_active.load(Ordering::Acquire)
                        {
                            let _ = core_for_cb.Resume();
                        } else {
                            ctx_clone.webview_suspended.store(true, Ordering::Release);
                        }
                    }
                    Ok(())
                }));
                let _ = core3.TrySuspend(&handler);
            }
        }
    });
}

#[cfg(not(target_os = "windows"))]
pub fn try_suspend_webview(_ctx: &Arc<Ctx>) {}

#[cfg(target_os = "windows")]
pub fn resume_webview(ctx: &Arc<Ctx>) {
    if !ctx.webview_suspended.swap(false, Ordering::Relaxed) {
        return;
    }
    let Some(w) = ctx.app.get_webview_window("main") else { return };
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3;
    use windows_core::Interface;

    let _ = w.with_webview(move |wv| unsafe {
        if let Ok(core) = wv.controller().CoreWebView2() {
            if let Ok(core3) = core.cast::<ICoreWebView2_3>() {
                let _ = core3.Resume();
            }
        }
    });
}

#[cfg(not(target_os = "windows"))]
pub fn resume_webview(_ctx: &Arc<Ctx>) {}

fn schedule_idle_suspend(ctx: &Arc<Ctx>, delay_secs: u64) {
    let stamp = ctx.suspend_gen.fetch_add(1, Ordering::AcqRel) + 1;
    let ctx_clone = ctx.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(delay_secs)).await;
        if ctx_clone.suspend_gen.load(Ordering::Acquire) == stamp
            && ctx_clone.window_hidden.load(Ordering::Acquire)
            && !ctx_clone.playback_active.load(Ordering::Acquire)
        {
            try_suspend_webview(&ctx_clone);
        }
    });
}

pub fn on_window_visibility_changed(ctx: &Arc<Ctx>, visible: bool) {
    ctx.suspend_gen.fetch_add(1, Ordering::AcqRel);
    let prev_hidden = ctx.window_hidden.swap(!visible, Ordering::AcqRel);
    let Some(w) = ctx.app.get_webview_window("main") else { return };
    if visible {
        resume_webview(ctx);
        set_webview_low_memory(&w, false);
        if prev_hidden {
            let _ = w.eval("window.__jeemEmit&&window.__jeemEmit('onWindowVisibility','true')");
        }
    } else {
        if !prev_hidden {
            let _ = w.eval("window.__jeemEmit&&window.__jeemEmit('onWindowVisibility','false')");
        }
        set_webview_low_memory(&w, true);
        if !ctx.playback_active.load(Ordering::Relaxed) {
            schedule_idle_suspend(ctx, 4);
        }
    }
}

pub fn set_playback_active(ctx: &Arc<Ctx>, playing: bool) {
    ctx.suspend_gen.fetch_add(1, Ordering::AcqRel);
    ctx.playback_active.store(playing, Ordering::Release);
    if playing {
        resume_webview(ctx);
    } else if ctx.window_hidden.load(Ordering::Acquire) {
        schedule_idle_suspend(ctx, 5);
    }
}

pub fn trim_webview_memory(ctx: &Arc<Ctx>) {
    if !ctx.window_hidden.load(Ordering::Relaxed) {
        return;
    }
    if let Some(w) = ctx.app.get_webview_window("main") {
        set_webview_low_memory(&w, true);
    }
}

pub fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "Show Jeem", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
    let mut b = TrayIconBuilder::new()
        .tooltip("Jeem")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| match ev.id.as_ref() {
            "show" => show_main(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        b = b.icon(icon.clone());
    }
    b.build(app)?;
    Ok(())
}

pub fn tray_on_close(ctx: &Ctx) -> bool {
    get(ctx, "trayOnClose").as_bool().unwrap_or(true)
}

pub fn save_window(ctx: &Ctx, window: &tauri::Window) {
    let maximized = window.is_maximized().unwrap_or(false);
    let mut state = get(ctx, "window");
    if !state.is_object() {
        state = json!({});
    }
    state["max"] = json!(maximized);
    // Only remember the normal (not maximized, not minimized, not mini-player) geometry.
    if !maximized && !window.is_minimized().unwrap_or(false) && ctx.mini.lock().unwrap().is_none() {
        if let (Ok(p), Ok(s)) = (window.outer_position(), window.outer_size()) {
            if s.width >= 800 && s.height >= 540 {
                state["x"] = json!(p.x);
                state["y"] = json!(p.y);
                state["w"] = json!(s.width);
                state["h"] = json!(s.height);
            }
        }
    }
    set(ctx, "window", state);
}

pub fn restore_window(ctx: &Ctx, window: &tauri::WebviewWindow) {
    let st = get(ctx, "window");
    let n = |k: &str| st.get(k).and_then(Value::as_i64);
    if let (Some(x), Some(y), Some(w), Some(h)) = (n("x"), n("y"), n("w"), n("h")) {
        let on_screen = window
            .available_monitors()
            .map(|ms| {
                ms.iter().any(|m| {
                    let (mp, ms) = (m.position(), m.size());
                    x + 100 > mp.x as i64 && x + 100 < mp.x as i64 + ms.width as i64 && y >= mp.y as i64 - 10 && y < mp.y as i64 + ms.height as i64 - 50
                })
            })
            .unwrap_or(false);
        if on_screen {
            let _ = window.set_size(PhysicalSize::new(w as u32, h as u32));
            let _ = window.set_position(PhysicalPosition::new(x as i32, y as i32));
        }
    }
    if st.get("max").and_then(Value::as_bool) == Some(true) {
        let _ = window.maximize();
    }
}

/* ---------- mini player: the main window shrinks and stays on top ---------- */

pub fn toggle_mini(ctx: &Ctx) -> bool {
    let Some(w) = ctx.app.get_webview_window("main") else { return false };
    let mut mini = ctx.mini.lock().unwrap();
    if mini.is_none() {
        let was_max = w.is_maximized().unwrap_or(false);
        if was_max {
            let _ = w.unmaximize();
        }
        if let (Ok(p), Ok(s)) = (w.outer_position(), w.outer_size()) {
            *mini = Some((p, s, was_max));
        }
        let _ = w.set_min_size(Some(tauri::LogicalSize::new(280.0, 115.0)));
        let _ = w.set_size(tauri::LogicalSize::new(380.0, 160.0));
        let _ = w.set_always_on_top(true);
        true
    } else {
        let (p, s, was_max) = mini.take().unwrap();
        let _ = w.set_always_on_top(false);
        let _ = w.set_min_size(Some(tauri::LogicalSize::new(800.0, 540.0)));
        let _ = w.set_size(s);
        let _ = w.set_position(p);
        if was_max {
            let _ = w.maximize();
        }
        false
    }
}

pub fn set_mini_lyrics(ctx: &Ctx, enabled: bool) -> bool {
    let Some(w) = ctx.app.get_webview_window("main") else { return false };
    if ctx.mini.lock().unwrap().is_none() {
        return false;
    }
    let scale = w.scale_factor().unwrap_or(1.0);
    let width = w.outer_size().map(|s| s.width as f64 / scale).unwrap_or(380.0);
    if enabled {
        let _ = w.set_min_size(Some(tauri::LogicalSize::new(320.0, 240.0)));
        let _ = w.set_size(tauri::LogicalSize::new(width, 420.0));
    } else {
        let _ = w.set_min_size(Some(tauri::LogicalSize::new(280.0, 115.0)));
        let _ = w.set_size(tauri::LogicalSize::new(width, 160.0));
    }
    true
}

/* ---------- media keys and global shortcuts ---------- */

pub fn sync_media_keys(ctx: &Arc<Ctx>) {
    let want = get(ctx, "mediaKeys").as_bool().unwrap_or(true) && ctx.media_keys_active.load(std::sync::atomic::Ordering::Relaxed);
    let gs = ctx.app.global_shortcut();
    for (key, cmd) in [("MediaPlayPause", "toggle"), ("MediaTrackNext", "next"), ("MediaTrackPrevious", "prev"), ("MediaStop", "stop")] {
        let _ = gs.unregister(key);
        if want {
            let app = ctx.app.clone();
            let _ = gs.on_shortcut(key, move |_, _, ev| {
                if ev.state() == ShortcutState::Pressed {
                    emit(&app, "onMediaCommand", cmd);
                }
            });
        }
    }
}

pub const GLOBAL_SHORTCUT_ACTIONS: [&str; 10] = [
    "play-pause",
    "next",
    "prev",
    "seek-forward",
    "seek-back",
    "volume-up",
    "volume-down",
    "mute",
    "like",
    "dislike",
];

fn default_global_binding(action: &str) -> Value {
    let code = match action {
        "play-pause" => Some("Space"),
        "next" => Some("ArrowRight"),
        "prev" => Some("ArrowLeft"),
        "seek-forward" => Some("ArrowUp"),
        "seek-back" => Some("ArrowDown"),
        _ => None,
    };
    match code {
        Some(c) => json!({ "code": c, "ctrl": true, "shift": true, "alt": false, "meta": false }),
        None => Value::Null,
    }
}

pub fn default_global_shortcut_bindings() -> Value {
    let mut map = Map::new();
    for action in GLOBAL_SHORTCUT_ACTIONS {
        map.insert(action.to_string(), default_global_binding(action));
    }
    Value::Object(map)
}

fn sanitize_binding(v: &Value) -> Option<Value> {
    if v.is_null() {
        return Some(Value::Null);
    }
    let obj = v.as_object()?;
    let code = obj.get("code")?.as_str()?.trim();
    if code.is_empty() || Code::from_str(code).is_err() {
        return None;
    }
    Some(json!({
        "code": code,
        "ctrl": obj.get("ctrl").and_then(Value::as_bool).unwrap_or(false),
        "shift": obj.get("shift").and_then(Value::as_bool).unwrap_or(false),
        "alt": obj.get("alt").and_then(Value::as_bool).unwrap_or(false),
        "meta": obj.get("meta").and_then(Value::as_bool).unwrap_or(false),
    }))
}

pub fn get_global_shortcut_bindings(ctx: &Ctx) -> Value {
    let saved = get(ctx, "globalShortcutBindings");
    let saved_obj = saved.as_object();
    let mut map = Map::new();
    for action in GLOBAL_SHORTCUT_ACTIONS {
        let binding = saved_obj
            .and_then(|o| o.get(action))
            .and_then(sanitize_binding)
            .unwrap_or_else(|| default_global_binding(action));
        map.insert(action.to_string(), binding);
    }
    Value::Object(map)
}

fn parse_shortcut_value(v: &Value) -> Result<Option<Shortcut>, String> {
    if v.is_null() {
        return Ok(None);
    }
    let Some(obj) = v.as_object() else {
        return Err("invalid binding".into());
    };
    let Some(code_str) = obj.get("code").and_then(Value::as_str) else {
        return Err("missing key code".into());
    };
    let code = Code::from_str(code_str).map_err(|_| format!("unsupported key: {code_str}"))?;
    let mut mods = Modifiers::empty();
    if obj.get("ctrl").and_then(Value::as_bool).unwrap_or(false) {
        #[cfg(target_os = "macos")]
        {
            mods |= Modifiers::SUPER;
        }
        #[cfg(not(target_os = "macos"))]
        {
            mods |= Modifiers::CONTROL;
        }
    }
    if obj.get("shift").and_then(Value::as_bool).unwrap_or(false) {
        mods |= Modifiers::SHIFT;
    }
    if obj.get("alt").and_then(Value::as_bool).unwrap_or(false) {
        mods |= Modifiers::ALT;
    }
    if obj.get("meta").and_then(Value::as_bool).unwrap_or(false) {
        mods |= Modifiers::SUPER;
    }
    let mods_opt = if mods.is_empty() { None } else { Some(mods) };
    Ok(Some(Shortcut::new(mods_opt, code)))
}

pub fn set_global_shortcut_bindings(ctx: &Arc<Ctx>, raw: Value) -> Value {
    let mut merged = Map::new();
    let current = get_global_shortcut_bindings(ctx);
    let raw_obj = raw.as_object();
    let mut invalid = Vec::new();
    for action in GLOBAL_SHORTCUT_ACTIONS {
        if let Some(v) = raw_obj.and_then(|o| o.get(action)) {
            match sanitize_binding(v) {
                Some(clean) => {
                    merged.insert(action.to_string(), clean);
                }
                None => {
                    invalid.push(json!({ "action": action, "error": "Unsupported key for global shortcut" }));
                    merged.insert(action.to_string(), current.get(action).cloned().unwrap_or(Value::Null));
                }
            }
        } else {
            merged.insert(action.to_string(), current.get(action).cloned().unwrap_or(Value::Null));
        }
    }
    let bindings = Value::Object(merged);
    set(ctx, "globalShortcutBindings", bindings.clone());
    let mut failed = sync_global_shortcuts(ctx);
    failed.extend(invalid);
    json!({ "ok": failed.is_empty(), "bindings": bindings, "failed": failed })
}

pub fn reset_global_shortcut_bindings(ctx: &Arc<Ctx>) -> Value {
    set(ctx, "globalShortcutBindings", Value::Null);
    let bindings = default_global_shortcut_bindings();
    let failed = sync_global_shortcuts(ctx);
    json!({ "ok": failed.is_empty(), "bindings": bindings, "failed": failed })
}

pub fn set_global_shortcuts_suspended(ctx: &Arc<Ctx>, suspended: bool) {
    ctx.global_shortcuts_suspended.store(suspended, Ordering::Relaxed);
    sync_global_shortcuts(ctx);
}

pub fn sync_global_shortcuts(ctx: &Arc<Ctx>) -> Vec<Value> {
    let gs = ctx.app.global_shortcut();
    {
        let mut prev = ctx.registered_global_shortcuts.lock().unwrap();
        for sc in prev.drain(..) {
            let _ = gs.unregister(sc);
        }
    }
    let want = get(ctx, "globalShortcuts").as_bool().unwrap_or(false);
    if !want || ctx.global_shortcuts_suspended.load(Ordering::Relaxed) {
        return Vec::new();
    }
    let bindings = get_global_shortcut_bindings(ctx);
    let mut registered = Vec::new();
    let mut failed = Vec::new();
    for action in GLOBAL_SHORTCUT_ACTIONS {
        let Some(entry) = bindings.get(action) else { continue };
        match parse_shortcut_value(entry) {
            Ok(Some(shortcut)) => {
                if registered.contains(&shortcut) {
                    continue;
                }
                let app = ctx.app.clone();
                let act = action;
                match gs.on_shortcut(shortcut, move |_, _, ev| {
                    if ev.state() == ShortcutState::Pressed {
                        emit(&app, "onMediaControl", act);
                    }
                }) {
                    Ok(()) => registered.push(shortcut),
                    Err(e) => failed.push(json!({ "action": action, "error": e.to_string() })),
                }
            }
            Ok(None) => {}
            Err(e) => failed.push(json!({ "action": action, "error": e })),
        }
    }
    *ctx.registered_global_shortcuts.lock().unwrap() = registered;
    failed
}

pub fn install_launcher(ctx: &Ctx) -> Value {
    let Ok(exe) = std::env::current_exe() else {
        return json!({ "ok": false, "error": "Could not locate application executable" });
    };
    let work_dir = exe.parent().map(std::path::PathBuf::from).unwrap_or_else(|| ctx.data_dir.clone());

    #[cfg(windows)]
    {
        let desktop_lnk = ctx.app.path().desktop_dir().ok().map(|d| d.join("Jeem.lnk"));
        let start_menu_lnk = std::env::var_os("APPDATA")
            .map(std::path::PathBuf::from)
            .map(|p| p.join("Microsoft").join("Windows").join("Start Menu").join("Programs").join("Jeem.lnk"));

        if desktop_lnk.is_none() && start_menu_lnk.is_none() {
            return json!({ "ok": false, "error": "Could not resolve Desktop or Start Menu folder" });
        }

        let script = r#"
$ErrorActionPreference = 'Stop'
$ws = New-Object -ComObject WScript.Shell
foreach ($lnk in @($env:JEEM_LNK_DESKTOP, $env:JEEM_LNK_STARTMENU)) {
  if ($lnk) {
    $parent = Split-Path -Parent $lnk
    if ($parent -and -not (Test-Path -LiteralPath $parent)) {
      New-Item -ItemType Directory -Force -Path $parent | Out-Null
    }
    $s = $ws.CreateShortcut($lnk)
    $s.TargetPath = $env:JEEM_EXE
    $s.WorkingDirectory = $env:JEEM_WORKDIR
    $s.IconLocation = "$($env:JEEM_EXE),0"
    $s.Description = 'Jeem Music Player'
    $s.Save()
  }
}
"#;
        let mut cmd = crate::tools::command("powershell.exe");
        cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script]);
        cmd.env("JEEM_EXE", &exe);
        cmd.env("JEEM_WORKDIR", &work_dir);
        if let Some(p) = &desktop_lnk {
            cmd.env("JEEM_LNK_DESKTOP", p);
        }
        if let Some(p) = &start_menu_lnk {
            cmd.env("JEEM_LNK_STARTMENU", p);
        }
        match crate::tools::run_cmd_timeout(cmd, std::time::Duration::from_secs(15)) {
            Ok(_) => json!({ "ok": true }),
            Err(e) => json!({ "ok": false, "error": e }),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = work_dir;
        json!({ "ok": false, "error": "Shortcut installer is only implemented on Windows" })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_arbitrary_keys_and_modifiers() {
        let sc = parse_shortcut_value(&json!({
            "code": "F9", "ctrl": true, "shift": false, "alt": true, "meta": false
        }))
        .unwrap()
        .unwrap();
        assert_eq!(sc.key, Code::F9);
        assert!(sc.mods.contains(Modifiers::ALT));

        let num = parse_shortcut_value(&json!({
            "code": "NumpadAdd", "ctrl": false, "shift": false, "alt": false, "meta": false
        }))
        .unwrap()
        .unwrap();
        assert_eq!(num.key, Code::NumpadAdd);
        assert!(num.mods.is_empty());

        let unbound = parse_shortcut_value(&Value::Null).unwrap();
        assert!(unbound.is_none());
    }

    #[test]
    fn sanitize_rejects_unknown_codes_and_preserves_null() {
        assert_eq!(sanitize_binding(&Value::Null), Some(Value::Null));
        assert!(sanitize_binding(&json!({ "code": "NotARealKey" })).is_none());
        let valid = sanitize_binding(&json!({ "code": "Backquote", "shift": true })).unwrap();
        assert_eq!(valid["code"], "Backquote");
        assert_eq!(valid["shift"], true);
        assert_eq!(valid["ctrl"], false);
    }
}
