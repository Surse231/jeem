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
    let path = dir.join("settings.json");
    match std::fs::read_to_string(&path) {
        Ok(s) => match serde_json::from_str::<Value>(&s) {
            Ok(v) if v.is_object() => v,
            _ => {
                if !s.trim().is_empty() {
                    let ts = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs());
                    let _ = std::fs::copy(
                        &path,
                        dir.join(format!("settings.json.corrupt-{ts}.bak")),
                    );
                }
                json!({})
            }
        },
        Err(_) => json!({}),
    }
}

pub fn get(ctx: &Ctx, key: &str) -> Value {
    ctx.settings
        .lock()
        .unwrap()
        .get(key)
        .cloned()
        .unwrap_or(Value::Null)
}

pub fn set(ctx: &Ctx, key: &str, value: Value) {
    let mut s = ctx.settings.lock().unwrap();
    if value.is_null() {
        if let Some(o) = s.as_object_mut() {
            o.remove(key);
        }
    } else {
        s[key] = value;
    }
    let _ = crate::atomic_write(
        &ctx.data_dir.join("settings.json"),
        s.to_string().as_bytes(),
    );
}

pub fn emit(app: &AppHandle, name: &str, data: &str) {
    if let Some(ctx) = app.try_state::<Arc<Ctx>>()
        && ctx.webview_suspended.load(Ordering::Acquire)
    {
        ctx.suspend_gen.fetch_add(1, Ordering::AcqRel);
        resume_webview(&ctx);
        if ctx.window_hidden.load(Ordering::Acquire)
            && !ctx.playback_active.load(Ordering::Acquire)
        {
            schedule_idle_suspend(&ctx, 5);
        }
    }
    if let Some(w) = app.get_webview_window("main") {
        let name_js = serde_json::to_string(name).unwrap_or_else(|_| "\"\"".into());
        let data_js = serde_json::to_string(data).unwrap_or_else(|_| "\"\"".into());
        let _ = w.eval(format!(
            "window.__jeemEmit&&window.__jeemEmit({name_js},{data_js})"
        ));
    }
}

pub fn show_main(app: &AppHandle) {
    if let Some(ctx) = app.try_state::<Arc<Ctx>>() {
        if ctx.mini_overlay.load(Ordering::Acquire) || is_overlay(&ctx) {
            set_mini_overlay(&ctx, false);
        }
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
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
        ICoreWebView2_19,
    };
    use windows_core::Interface;

    let _ = w.with_webview(move |wv| unsafe {
        if let Ok(core) = wv.controller().CoreWebView2()
            && let Ok(core19) = core.cast::<ICoreWebView2_19>()
        {
            let level = if low {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
            } else {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
            };
            let _ = core19.SetMemoryUsageTargetLevel(level);
        }
    });
}

#[cfg(not(target_os = "windows"))]
fn set_webview_low_memory(_w: &tauri::WebviewWindow, _low: bool) {}

#[cfg(target_os = "windows")]
pub fn try_suspend_webview(ctx: &Arc<Ctx>) {
    if !ctx.window_hidden.load(Ordering::Acquire) || ctx.playback_active.load(Ordering::Acquire) {
        return;
    }
    if ctx.webview_suspended.load(Ordering::Acquire) {
        return;
    }
    let stamp = ctx.suspend_gen.load(Ordering::Acquire);
    let Some(w) = ctx.app.get_webview_window("main") else {
        return;
    };
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3;
    use webview2_com::TrySuspendCompletedHandler;
    use windows_core::Interface;

    let ctx_clone = ctx.clone();
    let _ = w.with_webview(move |wv| unsafe {
        if !ctx_clone.window_hidden.load(Ordering::Acquire)
            || ctx_clone.playback_active.load(Ordering::Acquire)
            || ctx_clone.suspend_gen.load(Ordering::Acquire) != stamp
        {
            return;
        }
        let controller = wv.controller();
        if let Ok(core) = controller.CoreWebView2()
            && let Ok(core3) = core.cast::<ICoreWebView2_3>()
        {
            // WebView2 requires IsVisible == FALSE before TrySuspend can succeed.
            let _ = controller.SetIsVisible(false);
            let core_for_cb = core3.clone();
            let ctrl_for_cb = controller.clone();
            let ctx_for_cb = ctx_clone.clone();
            let handler =
                TrySuspendCompletedHandler::create(Box::new(move |res, is_successful| {
                    let should_stay_hidden = ctx_for_cb.window_hidden.load(Ordering::Acquire)
                        && !ctx_for_cb.playback_active.load(Ordering::Acquire)
                        && ctx_for_cb.suspend_gen.load(Ordering::Acquire) == stamp;
                    if res.is_ok() && is_successful {
                        if !should_stay_hidden {
                            let _ = core_for_cb.Resume();
                            let _ = ctrl_for_cb.SetIsVisible(true);
                        } else {
                            ctx_for_cb.webview_suspended.store(true, Ordering::Release);
                        }
                    } else if !ctx_for_cb.window_hidden.load(Ordering::Acquire) {
                        let _ = ctrl_for_cb.SetIsVisible(true);
                    }
                    Ok(())
                }));
            if core3.TrySuspend(&handler).is_err()
                && !ctx_clone.window_hidden.load(Ordering::Acquire)
            {
                let _ = controller.SetIsVisible(true);
            }
        }
    });
}

#[cfg(not(target_os = "windows"))]
pub fn try_suspend_webview(_ctx: &Arc<Ctx>) {}

#[cfg(target_os = "windows")]
pub fn resume_webview(ctx: &Arc<Ctx>) {
    let was_suspended = ctx.webview_suspended.swap(false, Ordering::AcqRel);
    let Some(w) = ctx.app.get_webview_window("main") else {
        return;
    };
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3;
    use windows_core::Interface;

    let _ = w.with_webview(move |wv| unsafe {
        let controller = wv.controller();
        let _ = controller.SetIsVisible(true);
        if was_suspended
            && let Ok(core) = controller.CoreWebView2()
            && let Ok(core3) = core.cast::<ICoreWebView2_3>()
        {
            let _ = core3.Resume();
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
    let Some(w) = ctx.app.get_webview_window("main") else {
        return;
    };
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
    let overlay = MenuItem::with_id(
        app,
        "overlay",
        "Toggle Overlay Mode (Ctrl+Alt+J)",
        true,
        None::<&str>,
    )?;
    let exit_overlay = MenuItem::with_id(
        app,
        "exit_overlay",
        "Exit Overlay Mode",
        true,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &overlay, &exit_overlay, &quit])?;
    let mut b = TrayIconBuilder::new()
        .tooltip("Jeem")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| match ev.id.as_ref() {
            "show" => show_main(app),
            "exit_overlay" => {
                let app = app.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    if let Some(ctx) = app.try_state::<Arc<Ctx>>() {
                        let ctx = ctx.inner().clone();
                        set_mini_overlay(&ctx, false);
                    }
                    show_main(&app);
                });
            }
            "overlay" => {
                let app = app.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    if let Some(ctx) = app.try_state::<Arc<Ctx>>() {
                        let ctx = ctx.inner().clone();
                        let next = !is_overlay(&ctx);
                        set_mini_overlay(&ctx, next);
                    }
                });
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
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
    // `set_size` takes inner (client) size, so store `inner_size` to avoid adding DWM frame borders on every restore.
    if !maximized && !window.is_minimized().unwrap_or(false) && ctx.mini.lock().unwrap().is_none() {
        let scale = window.scale_factor().unwrap_or(1.0);
        if let (Ok(p), Ok(s)) = (
            window.outer_position(),
            window.inner_size().or_else(|_| window.outer_size()),
        ) && (s.width as f64 / scale) >= NORMAL_MIN.0 - 1.0
            && (s.height as f64 / scale) >= NORMAL_MIN.1 - 1.0
        {
            state["x"] = json!(p.x);
            state["y"] = json!(p.y);
            state["w"] = json!(s.width);
            state["h"] = json!(s.height);
        }
    }
    set(ctx, "window", state);
}

pub fn restore_window(ctx: &Ctx, window: &tauri::WebviewWindow) {
    let _ = window.set_always_on_top(false);
    clear_native_topmost_webview(window);
    let st = get(ctx, "window");
    let n = |k: &str| st.get(k).and_then(Value::as_i64);
    if let (Some(x), Some(y), Some(w), Some(h)) = (n("x"), n("y"), n("w"), n("h"))
        && w >= NORMAL_MIN.0 as i64
        && h >= NORMAL_MIN.1 as i64
    {
        let on_screen = window
            .available_monitors()
            .map(|ms| {
                ms.iter().any(|m| {
                    let (mp, ms) = (m.position(), m.size());
                    x + 100 > mp.x as i64
                        && x + 100 < mp.x as i64 + ms.width as i64
                        && y >= mp.y as i64 - 10
                        && y < mp.y as i64 + ms.height as i64 - 50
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

/* ---------- mini player: compact mode with optional explicit pin ---------- */

const NORMAL_MIN: (f64, f64) = (800.0, 540.0);
// The web UI switches to the mini layout only while the window is <= 520 px wide (app.js checkCompactLayout), so mini sizes must stay below that.
const MINI_MIN: (f64, f64) = (320.0, 115.0);
const MINI_MAX: (f64, f64) = (500.0, 220.0);
const MINI_LYRICS_MIN: (f64, f64) = (320.0, 240.0);
const MINI_LYRICS_MAX: (f64, f64) = (500.0, 460.0);
const OVERLAY_FULL_BASE: (f64, f64) = (250.0, 76.0);
const OVERLAY_COVER_BASE: (f64, f64) = (76.0, 76.0);
const OVERLAY_SCALE_MIN: i64 = 70;
const OVERLAY_SCALE_MAX: i64 = 150;
const OVERLAY_ALPHA: u8 = 230;

fn sanitize_overlay_config(
    mode_val: Option<&Value>,
    scale_val: Option<&Value>,
) -> (&'static str, i64) {
    let mode = match mode_val.and_then(Value::as_str) {
        Some("cover") => "cover",
        _ => "full",
    };
    let raw_scale = scale_val
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64)))
        .unwrap_or(100);
    let scale = raw_scale.clamp(OVERLAY_SCALE_MIN, OVERLAY_SCALE_MAX);
    (mode, scale)
}

fn compute_overlay_logical_size(mode: &str, scale_pct: i64) -> (f64, f64) {
    let pct = scale_pct.clamp(OVERLAY_SCALE_MIN, OVERLAY_SCALE_MAX) as f64;
    let factor = pct / 100.0;
    let (bw, bh) = if mode == "cover" {
        OVERLAY_COVER_BASE
    } else {
        OVERLAY_FULL_BASE
    };
    ((bw * factor).round(), (bh * factor).round())
}

fn overlay_config(ctx: &Ctx) -> (&'static str, i64) {
    let m = get(ctx, "overlayMode");
    let s = get(ctx, "overlayScale");
    sanitize_overlay_config(Some(&m), Some(&s))
}

pub fn overlay_logical_size(ctx: &Ctx) -> (f64, f64) {
    let (mode, scale) = overlay_config(ctx);
    compute_overlay_logical_size(mode, scale)
}

fn apply_mini_limits_webview(w: &tauri::WebviewWindow, lyrics: bool) {
    let (min, max) = if lyrics {
        (MINI_LYRICS_MIN, MINI_LYRICS_MAX)
    } else {
        (MINI_MIN, MINI_MAX)
    };
    let _ = w.set_max_size(Some(tauri::LogicalSize::new(max.0, max.1)));
    let _ = w.set_min_size(Some(tauri::LogicalSize::new(min.0, min.1)));
}

fn apply_mini_limits_window(w: &tauri::Window, lyrics: bool) {
    let (min, max) = if lyrics {
        (MINI_LYRICS_MIN, MINI_LYRICS_MAX)
    } else {
        (MINI_MIN, MINI_MAX)
    };
    let _ = w.set_max_size(Some(tauri::LogicalSize::new(max.0, max.1)));
    let _ = w.set_min_size(Some(tauri::LogicalSize::new(min.0, min.1)));
}

struct MiniTransitionGuard<'a> {
    flag: &'a std::sync::atomic::AtomicBool,
    owned: bool,
}

impl<'a> MiniTransitionGuard<'a> {
    fn enter(flag: &'a std::sync::atomic::AtomicBool) -> Self {
        let owned = !flag.swap(true, Ordering::AcqRel);
        Self { flag, owned }
    }
}

impl Drop for MiniTransitionGuard<'_> {
    fn drop(&mut self) {
        if self.owned {
            self.flag.store(false, Ordering::Release);
        }
    }
}

#[cfg(target_os = "windows")]
fn clear_native_topmost_hwnd(hwnd: *mut core::ffi::c_void) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongW, HWND_NOTOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SetWindowPos, WS_EX_TOPMOST,
    };
    if hwnd.is_null() {
        return;
    }
    unsafe {
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_TOPMOST) != 0 {
            let _ = SetWindowPos(
                hwnd,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

#[cfg(target_os = "windows")]
fn clear_native_topmost_window(window: &tauri::Window) {
    if let Ok(hwnd) = window.hwnd() {
        clear_native_topmost_hwnd(hwnd.0);
    }
}

#[cfg(not(target_os = "windows"))]
fn clear_native_topmost_window(_window: &tauri::Window) {}

#[cfg(target_os = "windows")]
fn clear_native_topmost_webview(window: &tauri::WebviewWindow) {
    if let Ok(hwnd) = window.hwnd() {
        clear_native_topmost_hwnd(hwnd.0);
    }
}

#[cfg(not(target_os = "windows"))]
fn clear_native_topmost_webview(_window: &tauri::WebviewWindow) {}

#[cfg(target_os = "windows")]
fn apply_native_overlay(hwnd: *mut core::ffi::c_void, on: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongW, HWND_NOTOPMOST, HWND_TOPMOST, LWA_ALPHA, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetLayeredWindowAttributes, SetWindowLongW,
        SetWindowPos, WS_EX_LAYERED, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    };
    if hwnd.is_null() {
        return;
    }
    unsafe {
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if on {
            let next = ex | WS_EX_LAYERED | WS_EX_TRANSPARENT;
            if next != ex {
                let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, next as i32);
            }
            let _ = SetLayeredWindowAttributes(hwnd, 0, OVERLAY_ALPHA, LWA_ALPHA);
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        } else {
            let next = ex & !(WS_EX_LAYERED | WS_EX_TRANSPARENT);
            if next != ex {
                let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, next as i32);
                let z = if (ex & WS_EX_TOPMOST) != 0 {
                    HWND_TOPMOST
                } else {
                    HWND_NOTOPMOST
                };
                let _ = SetWindowPos(
                    hwnd,
                    z,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn apply_native_overlay(_hwnd: *mut core::ffi::c_void, _on: bool) {}

#[cfg(target_os = "windows")]
fn schedule_native_overlay_hwnd(ctx: &Arc<Ctx>, hwnd_raw: isize, on: bool) {
    let ctx_clone = ctx.clone();
    let _ = ctx.app.run_on_main_thread(move || {
        if ctx_clone.mini_overlay.load(Ordering::Acquire) == on {
            apply_native_overlay(hwnd_raw as *mut core::ffi::c_void, on);
        }
    });
}

#[cfg(not(target_os = "windows"))]
fn schedule_native_overlay_hwnd(_ctx: &Arc<Ctx>, _hwnd_raw: isize, _on: bool) {}

#[cfg(target_os = "windows")]
fn schedule_native_overlay_webview(ctx: &Arc<Ctx>, window: &tauri::WebviewWindow, on: bool) {
    if let Ok(hwnd) = window.hwnd() {
        schedule_native_overlay_hwnd(ctx, hwnd.0 as isize, on);
    }
}

#[cfg(not(target_os = "windows"))]
fn schedule_native_overlay_webview(_ctx: &Arc<Ctx>, _window: &tauri::WebviewWindow, _on: bool) {}

#[cfg(target_os = "windows")]
fn schedule_native_overlay_window(ctx: &Arc<Ctx>, window: &tauri::Window, on: bool) {
    if let Ok(hwnd) = window.hwnd() {
        schedule_native_overlay_hwnd(ctx, hwnd.0 as isize, on);
    }
}

#[cfg(not(target_os = "windows"))]
fn schedule_native_overlay_window(_ctx: &Arc<Ctx>, _window: &tauri::Window, _on: bool) {}

pub fn is_mini(ctx: &Ctx) -> bool {
    ctx.mini.lock().unwrap().is_some()
}

pub fn is_overlay(ctx: &Ctx) -> bool {
    is_mini(ctx) && ctx.mini_overlay.load(Ordering::Acquire)
}

pub fn mini_state(ctx: &Ctx) -> Value {
    let mini = is_mini(ctx);
    let pinned = mini && ctx.mini_pinned.load(Ordering::Acquire);
    let overlay = mini && ctx.mini_overlay.load(Ordering::Acquire);
    let (mode, scale) = overlay_config(ctx);
    json!({
        "mini": mini,
        "pinned": pinned,
        "overlay": overlay,
        "overlayMode": mode,
        "overlayScale": scale
    })
}

pub fn set_mini_pinned(ctx: &Arc<Ctx>, pinned: bool) -> bool {
    let _mode_guard = ctx.mini_mode_lock.lock().unwrap();
    let allow = pinned && is_mini(ctx);
    ctx.mini_pinned.store(allow, Ordering::Release);
    if let Some(w) = ctx.app.get_webview_window("main") {
        if allow {
            let _ = w.set_always_on_top(true);
        } else if !is_overlay(ctx) {
            let _ = w.set_always_on_top(false);
            clear_native_topmost_webview(&w);
        }
    }
    allow
}

fn wait_mini_settled(w: &tauri::WebviewWindow) {
    for _ in 0..40 {
        let scale = w.scale_factor().unwrap_or(1.0);
        let maxed = w.is_maximized().unwrap_or(false);
        let lw = w
            .inner_size()
            .map(|s| s.width as f64 / scale)
            .unwrap_or(999.0);
        if !maxed && lw <= 520.0 {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

fn saved_overlay_pos(
    ctx: &Ctx,
    w: &tauri::WebviewWindow,
    new_outer_w: i32,
    new_outer_h: i32,
) -> Option<PhysicalPosition<i32>> {
    let st = get(ctx, "overlayPos");
    let x = st.get("x").and_then(Value::as_i64)? as i32;
    let y = st.get("y").and_then(Value::as_i64)? as i32;
    let saved_w = st
        .get("w")
        .and_then(Value::as_i64)
        .map(|v| v as i32)
        .unwrap_or(new_outer_w);
    let saved_h = st
        .get("h")
        .and_then(Value::as_i64)
        .map(|v| v as i32)
        .unwrap_or(new_outer_h);
    let monitors = w.available_monitors().ok()?;
    let mon = monitors.iter().find(|m| {
        let (mp, ms) = (m.position(), m.size());
        x >= mp.x - 40
            && x < mp.x + ms.width as i32 - 40
            && y >= mp.y - 20
            && y < mp.y + ms.height as i32 - 20
    })?;
    let (mp, ms) = (mon.position(), mon.size());
    let mon_cx = mp.x as i64 + (ms.width as i64) / 2;
    let mon_cy = mp.y as i64 + (ms.height as i64) / 2;
    let win_cx = x as i64 + (saved_w as i64) / 2;
    let win_cy = y as i64 + (saved_h as i64) / 2;
    let mut nx = if win_cx > mon_cx {
        x + saved_w - new_outer_w
    } else {
        x
    };
    let mut ny = if win_cy > mon_cy {
        y + saved_h - new_outer_h
    } else {
        y
    };
    let max_x = (mp.x + ms.width as i32 - new_outer_w).max(mp.x);
    let max_y = (mp.y + ms.height as i32 - new_outer_h).max(mp.y);
    nx = nx.clamp(mp.x, max_x);
    ny = ny.clamp(mp.y, max_y);
    Some(PhysicalPosition::new(nx, ny))
}

fn save_current_overlay_pos(
    ctx: &Ctx,
    pos: PhysicalPosition<i32>,
    size: Option<PhysicalSize<u32>>,
) {
    let mut obj = json!({ "x": pos.x, "y": pos.y });
    if let Some(s) = size {
        obj["w"] = json!(s.width);
        obj["h"] = json!(s.height);
    }
    set(ctx, "overlayPos", obj);
}

fn clear_overlay(ctx: &Arc<Ctx>, window: &tauri::WebviewWindow) {
    if !ctx.mini_overlay.swap(false, Ordering::AcqRel) {
        return;
    }
    if let Ok(pos) = window.outer_position() {
        save_current_overlay_pos(ctx, pos, window.outer_size().ok());
    }
    let _ = window.set_ignore_cursor_events(false);
    schedule_native_overlay_webview(ctx, window, false);
    let _ = window.set_skip_taskbar(false);
    let keep_topmost = is_mini(ctx) && ctx.mini_pinned.load(Ordering::Acquire);
    let _ = window.set_always_on_top(keep_topmost);
    if !keep_topmost {
        clear_native_topmost_webview(window);
    }
    let restore = ctx.overlay_restore.lock().unwrap().take();
    if is_mini(ctx) && !ctx.overlay_from_full.load(Ordering::Acquire) {
        let _guard = MiniTransitionGuard::enter(&ctx.mini_transitioning);
        let lyrics = ctx.mini_lyrics.load(Ordering::Acquire);
        apply_mini_limits_webview(window, lyrics);
        if let Some((pos, size)) = restore {
            let _ = window.set_size(size);
            let _ = window.set_position(pos);
        } else {
            let h = if lyrics { 380.0 } else { 160.0 };
            let _ = window.set_size(tauri::LogicalSize::new(410.0, h));
        }
    }
    emit(&ctx.app, "onMiniOverlayChanged", "false");
}

fn clear_overlay_window(ctx: &Arc<Ctx>, window: &tauri::Window) {
    if !ctx.mini_overlay.swap(false, Ordering::AcqRel) {
        return;
    }
    if let Ok(pos) = window.outer_position() {
        save_current_overlay_pos(ctx, pos, window.outer_size().ok());
    }
    let _ = window.set_ignore_cursor_events(false);
    schedule_native_overlay_window(ctx, window, false);
    let _ = window.set_skip_taskbar(false);
    let keep_topmost = is_mini(ctx) && ctx.mini_pinned.load(Ordering::Acquire);
    let _ = window.set_always_on_top(keep_topmost);
    if !keep_topmost {
        clear_native_topmost_window(window);
    }
    let restore = ctx.overlay_restore.lock().unwrap().take();
    if is_mini(ctx) && !ctx.overlay_from_full.load(Ordering::Acquire) {
        let _guard = MiniTransitionGuard::enter(&ctx.mini_transitioning);
        let lyrics = ctx.mini_lyrics.load(Ordering::Acquire);
        apply_mini_limits_window(window, lyrics);
        if let Some((pos, size)) = restore {
            let _ = window.set_size(size);
            let _ = window.set_position(pos);
        } else {
            let h = if lyrics { 380.0 } else { 160.0 };
            let _ = window.set_size(tauri::LogicalSize::new(410.0, h));
        }
    }
    emit(&ctx.app, "onMiniOverlayChanged", "false");
}

pub fn set_mini_overlay(ctx: &Arc<Ctx>, on: bool) -> bool {
    let _mode_guard = ctx.mini_mode_lock.lock().unwrap();
    let Some(w) = ctx.app.get_webview_window("main") else {
        return false;
    };
    if on {
        if ctx.mini_overlay.load(Ordering::Acquire) {
            return true;
        }
        let _outer = MiniTransitionGuard::enter(&ctx.mini_transitioning);
        let was_mini = is_mini(ctx);
        if !was_mini {
            if !toggle_mini_locked(ctx) {
                return false;
            }
            wait_mini_settled(&w);
        }
        if !w.is_visible().unwrap_or(true) {
            let _ = w.show();
        }
        if w.is_minimized().unwrap_or(false) {
            let _ = w.unminimize();
        }
        let old_pos = w.outer_position().ok();
        let old_outer = w.outer_size().ok();
        let old_inner = w.inner_size().ok();
        if was_mini {
            ctx.overlay_from_full.store(false, Ordering::Release);
            if let (Some(p), Some(s)) = (old_pos, old_inner.or(old_outer)) {
                *ctx.overlay_restore.lock().unwrap() = Some((p, s));
            }
        } else {
            ctx.overlay_from_full.store(true, Ordering::Release);
            *ctx.overlay_restore.lock().unwrap() = None;
        }
        let (ov_w, ov_h) = overlay_logical_size(ctx);
        let _ = w.set_max_size(None::<tauri::Size>);
        let _ = w.set_min_size(Some(tauri::LogicalSize::new(ov_w, ov_h)));
        let _ = w.set_max_size(Some(tauri::LogicalSize::new(ov_w, ov_h)));
        let scale = w.scale_factor().unwrap_or(1.0);
        let new_inner_w = (ov_w * scale).round().max(1.0) as u32;
        let new_inner_h = (ov_h * scale).round().max(1.0) as u32;
        let _ = w.set_size(PhysicalSize::new(new_inner_w, new_inner_h));
        let border_w = old_outer
            .zip(old_inner)
            .map(|(os, is)| os.width.saturating_sub(is.width))
            .unwrap_or(0);
        let border_h = old_outer
            .zip(old_inner)
            .map(|(os, is)| os.height.saturating_sub(is.height))
            .unwrap_or(0);
        let new_outer_w = (new_inner_w + border_w) as i32;
        let new_outer_h = (new_inner_h + border_h) as i32;
        if was_mini {
            if let (Some(p), Some(os)) = (old_pos, old_outer) {
                let (new_x, new_y) = if let Ok(Some(mon)) = w.current_monitor() {
                    let (mp, ms) = (mon.position(), mon.size());
                    let mon_cx = mp.x as i64 + (ms.width as i64) / 2;
                    let mon_cy = mp.y as i64 + (ms.height as i64) / 2;
                    let win_cx = p.x as i64 + (os.width as i64) / 2;
                    let win_cy = p.y as i64 + (os.height as i64) / 2;
                    let nx = if win_cx > mon_cx {
                        p.x + os.width as i32 - new_outer_w
                    } else {
                        p.x
                    };
                    let ny = if win_cy > mon_cy {
                        p.y + os.height as i32 - new_outer_h
                    } else {
                        p.y
                    };
                    (nx, ny)
                } else {
                    (p.x, p.y)
                };
                let _ = w.set_position(PhysicalPosition::new(new_x, new_y));
            }
        } else {
            let margin = (16.0 * scale).round() as i32;
            let (new_x, new_y) =
                if let Some(saved_p) = saved_overlay_pos(ctx, &w, new_outer_w, new_outer_h) {
                    (saved_p.x, saved_p.y)
                } else if let Ok(Some(mon)) = w.current_monitor() {
                    let (mp, ms) = (mon.position(), mon.size());
                    (mp.x + ms.width as i32 - new_outer_w - margin, mp.y + margin)
                } else if let Some(p) = old_pos {
                    (p.x, p.y)
                } else {
                    (margin, margin)
                };
            let _ = w.set_position(PhysicalPosition::new(new_x, new_y));
        }
        ctx.mini_overlay.store(true, Ordering::Release);
        let _ = w.set_always_on_top(true);
        let _ = w.set_skip_taskbar(true);
        let _ = w.set_ignore_cursor_events(true);
        schedule_native_overlay_webview(ctx, &w, true);
        if w.is_visible().unwrap_or(true) {
            on_window_visibility_changed(ctx, true);
        }
        emit(&ctx.app, "onMiniOverlayChanged", "true");
        true
    } else {
        let from_full = ctx.overlay_from_full.load(Ordering::Acquire);
        clear_overlay(ctx, &w);
        ctx.overlay_from_full.store(false, Ordering::Release);
        if from_full && is_mini(ctx) {
            toggle_mini_locked(ctx);
        }
        false
    }
}

pub fn set_mini_overlay_config(ctx: &Arc<Ctx>, raw: Value) -> Value {
    let _mode_guard = ctx.mini_mode_lock.lock().unwrap();
    let cur_mode = get(ctx, "overlayMode");
    let cur_scale = get(ctx, "overlayScale");
    let mode_in = raw.get("mode").unwrap_or(&cur_mode);
    let scale_in = raw.get("scale").unwrap_or(&cur_scale);
    let (mode, scale_pct) = sanitize_overlay_config(Some(mode_in), Some(scale_in));
    set(ctx, "overlayMode", json!(mode));
    set(ctx, "overlayScale", json!(scale_pct));
    let (ov_w, ov_h) = compute_overlay_logical_size(mode, scale_pct);
    if is_overlay(ctx)
        && let Some(w) = ctx.app.get_webview_window("main")
    {
        let _guard = MiniTransitionGuard::enter(&ctx.mini_transitioning);
        let old_pos = w.outer_position().ok();
        let old_outer = w.outer_size().ok();
        let old_inner = w.inner_size().ok();
        let _ = w.set_max_size(None::<tauri::Size>);
        let _ = w.set_min_size(Some(tauri::LogicalSize::new(ov_w, ov_h)));
        let _ = w.set_max_size(Some(tauri::LogicalSize::new(ov_w, ov_h)));
        let scale = w.scale_factor().unwrap_or(1.0);
        let new_inner_w = (ov_w * scale).round().max(1.0) as u32;
        let new_inner_h = (ov_h * scale).round().max(1.0) as u32;
        let _ = w.set_size(PhysicalSize::new(new_inner_w, new_inner_h));
        if let (Some(p), Some(os)) = (old_pos, old_outer) {
            let border_w = old_inner
                .map(|is| os.width.saturating_sub(is.width))
                .unwrap_or(0);
            let border_h = old_inner
                .map(|is| os.height.saturating_sub(is.height))
                .unwrap_or(0);
            let new_outer_w = (new_inner_w + border_w) as i32;
            let new_outer_h = (new_inner_h + border_h) as i32;
            let (new_x, new_y) = if let Ok(Some(mon)) = w.current_monitor() {
                let (mp, ms) = (mon.position(), mon.size());
                let mon_cx = mp.x as i64 + (ms.width as i64) / 2;
                let mon_cy = mp.y as i64 + (ms.height as i64) / 2;
                let win_cx = p.x as i64 + (os.width as i64) / 2;
                let win_cy = p.y as i64 + (os.height as i64) / 2;
                let nx = if win_cx > mon_cx {
                    p.x + os.width as i32 - new_outer_w
                } else {
                    p.x
                };
                let ny = if win_cy > mon_cy {
                    p.y + os.height as i32 - new_outer_h
                } else {
                    p.y
                };
                let max_x = (mp.x + ms.width as i32 - new_outer_w).max(mp.x);
                let max_y = (mp.y + ms.height as i32 - new_outer_h).max(mp.y);
                (nx.clamp(mp.x, max_x), ny.clamp(mp.y, max_y))
            } else {
                (p.x, p.y)
            };
            let new_pos = PhysicalPosition::new(new_x, new_y);
            let _ = w.set_position(new_pos);
            save_current_overlay_pos(
                ctx,
                new_pos,
                Some(PhysicalSize::new(new_outer_w as u32, new_outer_h as u32)),
            );
        }
    }
    json!({
        "mode": mode,
        "scale": scale_pct,
        "width": ov_w,
        "height": ov_h
    })
}

pub fn enforce_topmost_policy(ctx: &Arc<Ctx>, window: &tauri::Window) {
    let allow_topmost = is_mini(ctx)
        && (ctx.mini_pinned.load(Ordering::Acquire) || ctx.mini_overlay.load(Ordering::Acquire));
    if !allow_topmost {
        if window.is_always_on_top().unwrap_or(false) {
            let _ = window.set_always_on_top(false);
        }
        clear_native_topmost_window(window);
    }
}

pub fn enforce_window_mode(ctx: &Arc<Ctx>, window: &tauri::Window) {
    if ctx.mini_transitioning.load(Ordering::Acquire) || window.is_minimized().unwrap_or(false) {
        return;
    }
    if is_mini(ctx) {
        let scale = window.scale_factor().unwrap_or(1.0);
        let (lw, lh) = window
            .inner_size()
            .map(|s| (s.width as f64 / scale, s.height as f64 / scale))
            .unwrap_or((380.0, 160.0));
        if window.is_maximized().unwrap_or(false) || lw > 520.0 || lh > MINI_LYRICS_MAX.1 + 30.0 {
            let _ = ctx.mini.lock().unwrap().take();
            ctx.mini_pinned.store(false, Ordering::Release);
            ctx.mini_lyrics.store(false, Ordering::Release);
            ctx.overlay_from_full.store(false, Ordering::Release);
            let _guard = MiniTransitionGuard::enter(&ctx.mini_transitioning);
            clear_overlay_window(ctx, window);
            let _ = window.set_always_on_top(false);
            clear_native_topmost_window(window);
            let _ = window.set_max_size(None::<tauri::Size>);
            let _ = window.set_min_size(Some(tauri::LogicalSize::new(NORMAL_MIN.0, NORMAL_MIN.1)));
            let _ = window.set_maximizable(true);
            emit(&ctx.app, "onMiniModeChanged", "false");
            return;
        }
    }
    enforce_topmost_policy(ctx, window);
}

fn saved_normal_geometry(ctx: &Ctx) -> Option<(PhysicalPosition<i32>, PhysicalSize<u32>)> {
    let st = get(ctx, "window");
    let n = |k: &str| st.get(k).and_then(Value::as_i64);
    let (x, y, w, h) = (n("x")?, n("y")?, n("w")?, n("h")?);
    if w >= 800 && h >= 540 {
        Some((
            PhysicalPosition::new(x as i32, y as i32),
            PhysicalSize::new(w as u32, h as u32),
        ))
    } else {
        None
    }
}

pub fn toggle_mini(ctx: &Arc<Ctx>) -> bool {
    let _mode_guard = ctx.mini_mode_lock.lock().unwrap();
    toggle_mini_locked(ctx)
}

fn toggle_mini_locked(ctx: &Arc<Ctx>) -> bool {
    let Some(w) = ctx.app.get_webview_window("main") else {
        return false;
    };
    let entering = ctx.mini.lock().unwrap().is_none();
    let _guard = MiniTransitionGuard::enter(&ctx.mini_transitioning);
    if entering {
        let was_max = w.is_maximized().unwrap_or(false);
        let fallback_geom = saved_normal_geometry(ctx);
        if was_max {
            let _ = w.unmaximize();
        }
        let cur_inner_geom = || {
            w.outer_position()
                .ok()
                .zip(w.inner_size().or_else(|_| w.outer_size()).ok())
        };
        let geom = if was_max {
            fallback_geom.or_else(cur_inner_geom)
        } else {
            cur_inner_geom().or(fallback_geom)
        };
        let scale = w.scale_factor().unwrap_or(1.0);
        let (p, s) = geom.unwrap_or_else(|| {
            (
                PhysicalPosition::new(120, 80),
                PhysicalSize::new(
                    (1280.0 * scale).round() as u32,
                    (800.0 * scale).round() as u32,
                ),
            )
        });
        *ctx.mini.lock().unwrap() = Some((p, s, was_max));
        ctx.mini_pinned.store(false, Ordering::Release);
        ctx.mini_lyrics.store(false, Ordering::Release);
        let _ = w.set_always_on_top(false);
        clear_native_topmost_webview(&w);
        let _ = w.set_maximizable(false);
        let _ = w.set_max_size(Some(tauri::LogicalSize::new(MINI_MAX.0, MINI_MAX.1)));
        let _ = w.set_min_size(Some(tauri::LogicalSize::new(MINI_MIN.0, MINI_MIN.1)));
        let _ = w.set_size(tauri::LogicalSize::new(410.0, 160.0));
        emit(&ctx.app, "onMiniModeChanged", "true");
        true
    } else {
        let saved = ctx.mini.lock().unwrap().take();
        ctx.mini_pinned.store(false, Ordering::Release);
        ctx.mini_lyrics.store(false, Ordering::Release);
        ctx.overlay_from_full.store(false, Ordering::Release);
        clear_overlay(ctx, &w);
        let _ = w.set_always_on_top(false);
        clear_native_topmost_webview(&w);
        let _ = w.set_max_size(None::<tauri::Size>);
        let _ = w.set_min_size(Some(tauri::LogicalSize::new(NORMAL_MIN.0, NORMAL_MIN.1)));
        let _ = w.set_maximizable(true);
        if let Some((p, s, was_max)) = saved {
            let scale = w.scale_factor().unwrap_or(1.0);
            let s = PhysicalSize::new(
                s.width.max((NORMAL_MIN.0 * scale).round() as u32),
                s.height.max((NORMAL_MIN.1 * scale).round() as u32),
            );
            let _ = w.set_size(s);
            let _ = w.set_position(p);
            if was_max {
                let _ = w.maximize();
            }
        }
        emit(&ctx.app, "onMiniModeChanged", "false");
        false
    }
}

pub fn set_mini_lyrics(ctx: &Ctx, enabled: bool) -> bool {
    let _mode_guard = ctx.mini_mode_lock.lock().unwrap();
    let Some(w) = ctx.app.get_webview_window("main") else {
        return false;
    };
    if !is_mini(ctx) {
        return false;
    }
    ctx.mini_lyrics.store(enabled, Ordering::Release);
    if ctx.mini_overlay.load(Ordering::Acquire) {
        return true;
    }
    let _guard = MiniTransitionGuard::enter(&ctx.mini_transitioning);
    let scale = w.scale_factor().unwrap_or(1.0);
    let width = w
        .inner_size()
        .or_else(|_| w.outer_size())
        .map(|s| s.width as f64 / scale)
        .unwrap_or(380.0);
    apply_mini_limits_webview(&w, enabled);
    if enabled {
        let _ = w.set_size(tauri::LogicalSize::new(
            width.clamp(MINI_LYRICS_MIN.0, MINI_LYRICS_MAX.0),
            380.0,
        ));
    } else {
        let _ = w.set_size(tauri::LogicalSize::new(
            width.clamp(MINI_MIN.0, MINI_MAX.0),
            160.0,
        ));
    }
    true
}

/* ---------- media keys and global shortcuts ---------- */

pub fn sync_media_keys(ctx: &Arc<Ctx>) {
    let want = get(ctx, "mediaKeys").as_bool().unwrap_or(true)
        && ctx.media_keys_active.load(Ordering::Relaxed);
    let gs = ctx.app.global_shortcut();
    for (key, cmd) in [
        ("MediaPlayPause", "toggle"),
        ("MediaTrackNext", "next"),
        ("MediaTrackPrevious", "prev"),
        ("MediaStop", "stop"),
    ] {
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

fn is_dedicated_media_key_name(code: &str) -> bool {
    matches!(
        code,
        "MediaPlayPause"
            | "MediaStop"
            | "MediaTrackNext"
            | "MediaTrackPrevious"
            | "MediaPlay"
            | "MediaPause"
            | "MediaFastForward"
            | "MediaRewind"
            | "MediaSelect"
            | "AudioVolumeUp"
            | "AudioVolumeDown"
            | "AudioVolumeMute"
    )
}

fn is_reserved_overlay_chord(code: Code, ctrl: bool, shift: bool, alt: bool, meta: bool) -> bool {
    code == Code::KeyJ && ctrl && alt && !shift && !meta
}

fn sanitize_binding(v: &Value) -> Option<Value> {
    if v.is_null() {
        return Some(Value::Null);
    }
    let obj = v.as_object()?;
    let code_str = obj.get("code")?.as_str()?.trim();
    let Ok(code) = Code::from_str(code_str) else {
        return None;
    };
    let ctrl = obj.get("ctrl").and_then(Value::as_bool).unwrap_or(false);
    let shift = obj.get("shift").and_then(Value::as_bool).unwrap_or(false);
    let alt = obj.get("alt").and_then(Value::as_bool).unwrap_or(false);
    let meta = obj.get("meta").and_then(Value::as_bool).unwrap_or(false);
    // Require Ctrl, Alt, or Super/Meta unless the key is a dedicated hardware media key,
    // preventing bare keys (Space, letters, numpad) from hijacking normal typing system-wide.
    if !(ctrl || alt || meta || is_dedicated_media_key_name(code_str)) {
        return None;
    }
    if is_reserved_overlay_chord(code, ctrl, shift, alt, meta) {
        return None;
    }
    Some(json!({
        "code": code_str,
        "ctrl": ctrl,
        "shift": shift,
        "alt": alt,
        "meta": meta,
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
    let Some(code_str) = obj.get("code").and_then(Value::as_str).map(str::trim) else {
        return Err("missing key code".into());
    };
    let code = Code::from_str(code_str).map_err(|_| format!("unsupported key: {code_str}"))?;
    let ctrl = obj.get("ctrl").and_then(Value::as_bool).unwrap_or(false);
    let shift = obj.get("shift").and_then(Value::as_bool).unwrap_or(false);
    let alt = obj.get("alt").and_then(Value::as_bool).unwrap_or(false);
    let meta = obj.get("meta").and_then(Value::as_bool).unwrap_or(false);
    if !(ctrl || alt || meta || is_dedicated_media_key_name(code_str)) {
        return Err("Global shortcuts require Ctrl, Alt, or Win/Super modifier (except dedicated media keys)".into());
    }
    if is_reserved_overlay_chord(code, ctrl, shift, alt, meta) {
        return Err("Ctrl+Alt+J is reserved for exiting Overlay mode".into());
    }
    let mut mods = Modifiers::empty();
    if ctrl {
        #[cfg(target_os = "macos")]
        {
            mods |= Modifiers::SUPER;
        }
        #[cfg(not(target_os = "macos"))]
        {
            mods |= Modifiers::CONTROL;
        }
    }
    if shift {
        mods |= Modifiers::SHIFT;
    }
    if alt {
        mods |= Modifiers::ALT;
    }
    if meta {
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
                    invalid.push(json!({
                        "action": action,
                        "error": "Global shortcut requires Ctrl, Alt, or Win/Super modifier (or a dedicated media key)"
                    }));
                    merged.insert(
                        action.to_string(),
                        current.get(action).cloned().unwrap_or(Value::Null),
                    );
                }
            }
        } else {
            merged.insert(
                action.to_string(),
                current.get(action).cloned().unwrap_or(Value::Null),
            );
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
    ctx.global_shortcuts_suspended
        .store(suspended, Ordering::Relaxed);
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
        let Some(entry) = bindings.get(action) else {
            continue;
        };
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

pub fn register_overlay_shortcut(ctx: &Arc<Ctx>) {
    let sc = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyJ);
    if let Err(e) = ctx.app.global_shortcut().on_shortcut(sc, move |app, _, ev| {
        if ev.state() == ShortcutState::Pressed {
            let app = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                if let Some(ctx) = app.try_state::<Arc<Ctx>>() {
                    let ctx = ctx.inner().clone();
                    let next = !is_overlay(&ctx);
                    set_mini_overlay(&ctx, next);
                }
            });
        }
    }) {
        eprintln!("[jeem] failed to register overlay shortcut (Ctrl+Alt+J): {e}");
    }
}

pub fn install_launcher(ctx: &Ctx) -> Value {
    let Ok(exe) = std::env::current_exe() else {
        return json!({ "ok": false, "error": "Could not locate application executable" });
    };
    let work_dir = exe
        .parent()
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| ctx.data_dir.clone());

    #[cfg(windows)]
    {
        let desktop_lnk = ctx
            .app
            .path()
            .desktop_dir()
            .ok()
            .map(|d| d.join("Jeem.lnk"));
        let start_menu_lnk = std::env::var_os("APPDATA")
            .map(std::path::PathBuf::from)
            .map(|p| {
                p.join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs")
                    .join("Jeem.lnk")
            });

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
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ]);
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
    fn parses_modified_shortcuts_and_bare_media_keys_while_rejecting_bare_typing_keys() {
        let sc = parse_shortcut_value(&json!({
            "code": "F9", "ctrl": true, "shift": false, "alt": true, "meta": false
        }))
        .unwrap()
        .unwrap();
        assert_eq!(sc.key, Code::F9);
        assert!(sc.mods.contains(Modifiers::ALT));

        let media = parse_shortcut_value(&json!({
            "code": "MediaPlayPause", "ctrl": false, "shift": false, "alt": false, "meta": false
        }))
        .unwrap()
        .unwrap();
        assert_eq!(media.key, Code::MediaPlayPause);
        assert!(media.mods.is_empty());

        assert!(
            parse_shortcut_value(&json!({
                "code": "Space", "ctrl": false, "shift": false, "alt": false, "meta": false
            }))
            .is_err()
        );
        assert!(
            parse_shortcut_value(&json!({
                "code": "NumpadAdd", "ctrl": false, "shift": false, "alt": false, "meta": false
            }))
            .is_err()
        );
        assert!(
            parse_shortcut_value(&json!({
                "code": "KeyJ", "ctrl": true, "shift": false, "alt": true, "meta": false
            }))
            .is_err()
        );

        let unbound = parse_shortcut_value(&Value::Null).unwrap();
        assert!(unbound.is_none());
    }

    #[test]
    fn sanitize_rejects_unknown_or_unmodified_codes_and_preserves_null() {
        assert_eq!(sanitize_binding(&Value::Null), Some(Value::Null));
        assert!(sanitize_binding(&json!({ "code": "NotARealKey", "ctrl": true })).is_none());
        assert!(sanitize_binding(&json!({ "code": "KeyA" })).is_none());
        assert!(sanitize_binding(&json!({ "code": "Backquote", "shift": true })).is_none());
        assert!(
            sanitize_binding(&json!({ "code": "KeyJ", "ctrl": true, "alt": true })).is_none()
        );

        let valid =
            sanitize_binding(&json!({ "code": "Backquote", "ctrl": true, "shift": true })).unwrap();
        assert_eq!(valid["code"], "Backquote");
        assert_eq!(valid["ctrl"], true);
        assert_eq!(valid["shift"], true);

        let media = sanitize_binding(&json!({ "code": "MediaTrackNext" })).unwrap();
        assert_eq!(media["code"], "MediaTrackNext");
    }

    #[test]
    fn overlay_config_clamps_and_computes_full_and_cover_sizes() {
        assert_eq!(sanitize_overlay_config(None, None), ("full", 100));
        assert_eq!(
            sanitize_overlay_config(Some(&json!("cover")), Some(&json!(200))),
            ("cover", 150)
        );
        assert_eq!(
            sanitize_overlay_config(Some(&json!("unknown")), Some(&json!(25))),
            ("full", 70)
        );
        assert_eq!(compute_overlay_logical_size("full", 100), (250.0, 76.0));
        assert_eq!(compute_overlay_logical_size("cover", 100), (76.0, 76.0));
        assert_eq!(compute_overlay_logical_size("cover", 150), (114.0, 114.0));
        assert_eq!(compute_overlay_logical_size("full", 70), (175.0, 53.0));
    }
}
