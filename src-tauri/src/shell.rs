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
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return json!({}),
        Err(e) => {
            eprintln!("Cannot read settings, keeping the file unchanged: {e}");
            return Value::Null;
        }
    };
    if let Ok(value @ Value::Object(_)) = serde_json::from_slice(&bytes) {
        return value;
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let backup = dir.join(format!("settings.json.corrupt-{ts}-{}.bak", std::process::id()));
    if let Err(e) = crate::atomic_write(&backup, &bytes) {
        eprintln!("Cannot back up settings, keeping the file unchanged: {e}");
        return Value::Null;
    }
    json!({})
}

pub fn get(ctx: &Ctx, key: &str) -> Value {
    ctx.settings
        .lock()
        .unwrap()
        .get(key)
        .cloned()
        .unwrap_or(Value::Null)
}

pub fn set(ctx: &Ctx, key: &str, value: Value) -> bool {
    set_many(ctx, [(key, value)])
}

pub fn set_many<const N: usize>(ctx: &Ctx, changes: [(&str, Value); N]) -> bool {
    let mut s = ctx.settings.lock().unwrap();
    if !s.is_object() {
        return false;
    }
    if N != 0 && changes.iter().all(|(k, v)| s.get(*k).unwrap_or(&Value::Null) == v) {
        return true;
    }
    let mut next = s.clone();
    let Some(entries) = next.as_object_mut() else { return false };
    for (key, value) in changes {
        if value.is_null() {
            entries.remove(key);
        } else {
            entries.insert(key.into(), value);
        }
    }
    match crate::identity::protect_settings(&mut next) {
        Ok(false) if N == 0 => return true,
        Err(err) => {
            eprintln!("Could not protect settings: {err}");
            return false;
        }
        _ => {}
    }
    if let Err(err) = crate::atomic_write(&ctx.data_dir.join("settings.json"), next.to_string().as_bytes()) {
        eprintln!("Could not save settings: {err}");
        return false;
    }
    *s = next;
    true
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
    let overlay_label = match app.try_state::<Arc<Ctx>>() {
        Some(ctx) => format_overlay_tray_label(&ctx),
        None => "Toggle Overlay Mode (Ctrl+Alt+J)".to_string(),
    };
    let overlay = MenuItem::with_id(
        app,
        "overlay",
        &overlay_label,
        true,
        None::<&str>,
    )?;
    if let Some(ctx) = app.try_state::<Arc<Ctx>>() {
        *ctx.overlay_tray_item.lock().unwrap() = Some(overlay.clone());
    }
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
            "quit" => {
                if app.try_state::<Arc<Ctx>>().is_some_and(|ctx| ctx.close_hook_ready.load(Ordering::Acquire)) {
                    emit(app, "onBeforeClose", "quit");
                } else {
                    app.exit(0);
                }
            }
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
    if !ctx.data_dir.join("first-run-done").exists() {
        return false;
    }
    get(ctx, "trayOnClose").as_bool().unwrap_or(false)
}

#[derive(Clone, Copy, Debug)]
pub struct NormalWindowSnap {
    pub pos: PhysicalPosition<i32>,
    pub size: PhysicalSize<u32>,
    pub scale: f64,
    pub maximized: bool,
    pub has_custom_rect: bool,
    pub monitor_pos: Option<PhysicalPosition<i32>>,
    pub monitor_size: Option<PhysicalSize<u32>>,
}

#[derive(Clone, Copy, Debug)]
pub struct MiniWindowSnap {
    pub pos: PhysicalPosition<i32>,
    pub size: PhysicalSize<u32>,
    pub scale: f64,
    pub monitor_pos: Option<PhysicalPosition<i32>>,
    pub monitor_size: Option<PhysicalSize<u32>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MonitorBox {
    pub name: String,
    pub pos: PhysicalPosition<i32>,
    pub size: PhysicalSize<u32>,
    pub work_pos: PhysicalPosition<i32>,
    pub work_size: PhysicalSize<u32>,
    pub scale: f64,
}

impl MonitorBox {
    fn from_tauri(m: &tauri::Monitor) -> Self {
        let pos = *m.position();
        let size = *m.size();
        let wa = m.work_area();
        let (work_pos, work_size) = if wa.size.width > 0 && wa.size.height > 0 {
            (wa.position, wa.size)
        } else {
            (pos, size)
        };
        let scale = clean_scale(m.scale_factor());
        Self {
            name: m.name().cloned().unwrap_or_default(),
            pos,
            size,
            work_pos,
            work_size,
            scale,
        }
    }

    pub fn key(&self) -> String {
        format!(
            "{}:{}:{}x{}",
            self.pos.x, self.pos.y, self.size.width, self.size.height
        )
    }

    pub fn same_bounds(&self, pos: PhysicalPosition<i32>, size: PhysicalSize<u32>) -> bool {
        self.pos.x == pos.x
            && self.pos.y == pos.y
            && self.size.width == size.width
            && self.size.height == size.height
    }
}

fn clean_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.1 {
        scale
    } else {
        1.0
    }
}

fn rect_monitor_overlap(m: &MonitorBox, x: i32, y: i32, w: u32, h: u32) -> i64 {
    let rx0 = x as i64;
    let ry0 = y as i64;
    let rx1 = rx0 + (w.max(1) as i64);
    let ry1 = ry0 + (h.max(1) as i64);
    let mx0 = m.pos.x as i64;
    let my0 = m.pos.y as i64;
    let mx1 = mx0 + (m.size.width as i64);
    let my1 = my0 + (m.size.height as i64);
    let ix = (rx1.min(mx1) - rx0.max(mx0)).max(0);
    let iy = (ry1.min(my1) - ry0.max(my0)).max(0);
    ix * iy
}

fn has_any_monitor_overlap(monitors: &[MonitorBox], x: i32, y: i32, w: u32, h: u32) -> bool {
    monitors
        .iter()
        .any(|m| rect_monitor_overlap(m, x, y, w, h) >= 2500)
}

fn best_monitor_for_rect(
    monitors: &[MonitorBox],
    x: i32,
    y: i32,
    w: u32,
    h: u32,
) -> Option<&MonitorBox> {
    if monitors.is_empty() {
        return None;
    }
    let mut best_overlap = 0i64;
    let mut best_idx = None;
    for (idx, m) in monitors.iter().enumerate() {
        let ov = rect_monitor_overlap(m, x, y, w, h);
        if ov > best_overlap {
            best_overlap = ov;
            best_idx = Some(idx);
        }
    }
    if let Some(idx) = best_idx {
        return Some(&monitors[idx]);
    }
    let cx = x as i64 + (w.max(1) as i64) / 2;
    let cy = y as i64 + (h.max(1) as i64) / 2;
    monitors.iter().min_by_key(|m| {
        let mx0 = m.pos.x as i64;
        let my0 = m.pos.y as i64;
        let mx1 = mx0 + (m.size.width as i64);
        let my1 = my0 + (m.size.height as i64);
        let nx = cx.clamp(mx0, mx1);
        let ny = cy.clamp(my0, my1);
        let dx = cx - nx;
        let dy = cy - ny;
        dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy))
    })
}

fn clamp_pos_in_work_area(
    mon: &MonitorBox,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
) -> PhysicalPosition<i32> {
    let max_x = (mon.work_pos.x + mon.work_size.width as i32 - w as i32).max(mon.work_pos.x);
    let max_y = (mon.work_pos.y + mon.work_size.height as i32 - h as i32).max(mon.work_pos.y);
    PhysicalPosition::new(
        x.clamp(mon.work_pos.x, max_x),
        y.clamp(mon.work_pos.y, max_y),
    )
}

fn default_normal_snap_on_monitor(mon: &MonitorBox, maximized: bool) -> NormalWindowSnap {
    let scale = clean_scale(mon.scale);
    let min_pw = (NORMAL_MIN.0 * scale).round() as u32;
    let min_ph = (NORMAL_MIN.1 * scale).round() as u32;
    let w = ((1280.0 * scale).round() as u32).clamp(min_pw, mon.work_size.width.max(min_pw));
    let h = ((800.0 * scale).round() as u32).clamp(min_ph, mon.work_size.height.max(min_ph));
    let cx = mon.work_pos.x + ((mon.work_size.width as i32 - w as i32).max(0) / 2);
    let cy = mon.work_pos.y + ((mon.work_size.height as i32 - h as i32).max(0) / 2);
    NormalWindowSnap {
        pos: PhysicalPosition::new(cx, cy),
        size: PhysicalSize::new(w, h),
        scale,
        maximized,
        has_custom_rect: false,
        monitor_pos: Some(mon.pos),
        monitor_size: Some(mon.size),
    }
}

fn relocate_normal_snap(
    snap: &NormalWindowSnap,
    monitors: &[MonitorBox],
    dst_mon: &MonitorBox,
) -> NormalWindowSnap {
    if !snap.has_custom_rect {
        return default_normal_snap_on_monitor(dst_mon, snap.maximized);
    }
    let dst_scale = clean_scale(dst_mon.scale);
    let src_mon = snap
        .monitor_pos
        .zip(snap.monitor_size)
        .and_then(|(mp, ms)| monitors.iter().find(|m| m.same_bounds(mp, ms)))
        .or_else(|| {
            best_monitor_for_rect(
                monitors,
                snap.pos.x,
                snap.pos.y,
                snap.size.width,
                snap.size.height,
            )
        });
    let src_scale = if snap.scale.is_finite() && snap.scale > 0.1 {
        snap.scale
    } else {
        src_mon.map(|m| clean_scale(m.scale)).unwrap_or(dst_scale)
    };

    let logical_w = (snap.size.width as f64 / src_scale).max(NORMAL_MIN.0);
    let logical_h = (snap.size.height as f64 / src_scale).max(NORMAL_MIN.1);
    let min_pw = (NORMAL_MIN.0 * dst_scale).round() as u32;
    let min_ph = (NORMAL_MIN.1 * dst_scale).round() as u32;
    let max_pw = dst_mon.work_size.width.max(min_pw);
    let max_ph = dst_mon.work_size.height.max(min_ph);
    let target_w = ((logical_w * dst_scale).round() as u32).clamp(min_pw, max_pw);
    let target_h = ((logical_h * dst_scale).round() as u32).clamp(min_ph, max_ph);

    let same_mon = src_mon.is_some_and(|m| m.same_bounds(dst_mon.pos, dst_mon.size));
    let target_pos = if same_mon {
        clamp_pos_in_work_area(dst_mon, snap.pos.x, snap.pos.y, target_w, target_h)
    } else if let Some(sm) = src_mon {
        let src_slack_x = (sm.work_size.width as i32 - snap.size.width as i32).max(0);
        let src_slack_y = (sm.work_size.height as i32 - snap.size.height as i32).max(0);
        let rx = if src_slack_x > 0 {
            ((snap.pos.x - sm.work_pos.x) as f64 / src_slack_x as f64).clamp(0.0, 1.0)
        } else {
            0.5
        };
        let ry = if src_slack_y > 0 {
            ((snap.pos.y - sm.work_pos.y) as f64 / src_slack_y as f64).clamp(0.0, 1.0)
        } else {
            0.5
        };
        let dst_slack_x = (dst_mon.work_size.width as i32 - target_w as i32).max(0);
        let dst_slack_y = (dst_mon.work_size.height as i32 - target_h as i32).max(0);
        let nx = dst_mon.work_pos.x + (rx * dst_slack_x as f64).round() as i32;
        let ny = dst_mon.work_pos.y + (ry * dst_slack_y as f64).round() as i32;
        clamp_pos_in_work_area(dst_mon, nx, ny, target_w, target_h)
    } else {
        let cx =
            dst_mon.work_pos.x + ((dst_mon.work_size.width as i32 - target_w as i32).max(0) / 2);
        let cy =
            dst_mon.work_pos.y + ((dst_mon.work_size.height as i32 - target_h as i32).max(0) / 2);
        clamp_pos_in_work_area(dst_mon, cx, cy, target_w, target_h)
    };

    NormalWindowSnap {
        pos: target_pos,
        size: PhysicalSize::new(target_w, target_h),
        scale: dst_scale,
        maximized: snap.maximized,
        has_custom_rect: true,
        monitor_pos: Some(dst_mon.pos),
        monitor_size: Some(dst_mon.size),
    }
}

fn relocate_mini_snap(
    snap: &MiniWindowSnap,
    monitors: &[MonitorBox],
    dst_mon: &MonitorBox,
    lyrics: bool,
) -> (PhysicalPosition<i32>, PhysicalSize<u32>) {
    let dst_scale = clean_scale(dst_mon.scale);
    let src_mon = snap
        .monitor_pos
        .zip(snap.monitor_size)
        .and_then(|(mp, ms)| monitors.iter().find(|m| m.same_bounds(mp, ms)))
        .or_else(|| {
            best_monitor_for_rect(
                monitors,
                snap.pos.x,
                snap.pos.y,
                snap.size.width,
                snap.size.height,
            )
        });
    let src_scale = if snap.scale.is_finite() && snap.scale > 0.1 {
        snap.scale
    } else {
        src_mon.map(|m| clean_scale(m.scale)).unwrap_or(dst_scale)
    };
    let (min_l, max_l) = if lyrics {
        (MINI_LYRICS_MIN, MINI_LYRICS_MAX)
    } else {
        (MINI_MIN, MINI_MAX)
    };
    let lw = (snap.size.width as f64 / src_scale).clamp(min_l.0, max_l.0);
    let lh = (snap.size.height as f64 / src_scale).clamp(min_l.1, max_l.1);
    let pw = (lw * dst_scale).round().max(1.0) as u32;
    let ph = (lh * dst_scale).round().max(1.0) as u32;

    let same_mon = src_mon.is_some_and(|m| m.same_bounds(dst_mon.pos, dst_mon.size));
    let pos = if same_mon {
        clamp_pos_in_work_area(dst_mon, snap.pos.x, snap.pos.y, pw, ph)
    } else if let Some(sm) = src_mon {
        let src_slack_x = (sm.work_size.width as i32 - snap.size.width as i32).max(0);
        let src_slack_y = (sm.work_size.height as i32 - snap.size.height as i32).max(0);
        let rx = if src_slack_x > 0 {
            ((snap.pos.x - sm.work_pos.x) as f64 / src_slack_x as f64).clamp(0.0, 1.0)
        } else {
            0.5
        };
        let ry = if src_slack_y > 0 {
            ((snap.pos.y - sm.work_pos.y) as f64 / src_slack_y as f64).clamp(0.0, 1.0)
        } else {
            0.5
        };
        let dst_slack_x = (dst_mon.work_size.width as i32 - pw as i32).max(0);
        let dst_slack_y = (dst_mon.work_size.height as i32 - ph as i32).max(0);
        let nx = dst_mon.work_pos.x + (rx * dst_slack_x as f64).round() as i32;
        let ny = dst_mon.work_pos.y + (ry * dst_slack_y as f64).round() as i32;
        clamp_pos_in_work_area(dst_mon, nx, ny, pw, ph)
    } else {
        let margin = (24.0 * dst_scale).round() as i32;
        clamp_pos_in_work_area(
            dst_mon,
            dst_mon.work_pos.x + dst_mon.work_size.width as i32 - pw as i32 - margin,
            dst_mon.work_pos.y + margin,
            pw,
            ph,
        )
    };
    (pos, PhysicalSize::new(pw, ph))
}

fn anchor_overlay_in_monitor(
    mon: &MonitorBox,
    x: i32,
    y: i32,
    old_w: i32,
    old_h: i32,
    new_w: i32,
    new_h: i32,
) -> PhysicalPosition<i32> {
    let mon_cx = mon.work_pos.x as i64 + (mon.work_size.width as i64) / 2;
    let mon_cy = mon.work_pos.y as i64 + (mon.work_size.height as i64) / 2;
    let win_cx = x as i64 + (old_w as i64) / 2;
    let win_cy = y as i64 + (old_h as i64) / 2;
    let nx = if win_cx > mon_cx {
        x + old_w - new_w
    } else {
        x
    };
    let ny = if win_cy > mon_cy {
        y + old_h - new_h
    } else {
        y
    };
    clamp_pos_in_work_area(mon, nx, ny, new_w.max(1) as u32, new_h.max(1) as u32)
}

fn monitors_from_webview(w: &tauri::WebviewWindow) -> Vec<MonitorBox> {
    w.available_monitors()
        .map(|list| list.iter().map(MonitorBox::from_tauri).collect())
        .unwrap_or_default()
}

fn monitors_from_window(w: &tauri::Window) -> Vec<MonitorBox> {
    w.available_monitors()
        .map(|list| list.iter().map(MonitorBox::from_tauri).collect())
        .unwrap_or_default()
}

fn current_monitor_from_webview(
    w: &tauri::WebviewWindow,
    monitors: &[MonitorBox],
) -> Option<MonitorBox> {
    if let Ok(Some(m)) = w.current_monitor() {
        let mb = MonitorBox::from_tauri(&m);
        if let Some(found) = monitors.iter().find(|c| c.same_bounds(mb.pos, mb.size)) {
            return Some(found.clone());
        }
        return Some(mb);
    }
    if let (Ok(p), Ok(s)) = (w.outer_position(), w.outer_size()) {
        return best_monitor_for_rect(monitors, p.x, p.y, s.width, s.height).cloned();
    }
    monitors.first().cloned()
}

fn current_monitor_from_window(w: &tauri::Window, monitors: &[MonitorBox]) -> Option<MonitorBox> {
    if let Ok(Some(m)) = w.current_monitor() {
        let mb = MonitorBox::from_tauri(&m);
        if let Some(found) = monitors.iter().find(|c| c.same_bounds(mb.pos, mb.size)) {
            return Some(found.clone());
        }
        return Some(mb);
    }
    if let (Ok(p), Ok(s)) = (w.outer_position(), w.outer_size()) {
        return best_monitor_for_rect(monitors, p.x, p.y, s.width, s.height).cloned();
    }
    monitors.first().cloned()
}

#[cfg(target_os = "windows")]
fn cursor_point() -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut pt = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut pt) } != 0 {
        Some((pt.x, pt.y))
    } else {
        None
    }
}

#[cfg(not(target_os = "windows"))]
fn cursor_point() -> Option<(i32, i32)> {
    None
}

fn cursor_monitor_box(monitors: &[MonitorBox]) -> Option<MonitorBox> {
    let (cx, cy) = cursor_point()?;
    best_monitor_for_rect(monitors, cx, cy, 1, 1).cloned()
}

fn saved_normal_snap(ctx: &Ctx) -> Option<NormalWindowSnap> {
    let st = get(ctx, "window");
    let maximized = st.get("max").and_then(Value::as_bool).unwrap_or(false);
    let n = |k: &str| st.get(k).and_then(Value::as_i64);
    if let (Some(x), Some(y), Some(w), Some(h)) = (n("x"), n("y"), n("w"), n("h")) {
        let scale = st
            .get("scale")
            .and_then(Value::as_f64)
            .map(clean_scale)
            .unwrap_or(1.0);
        if (w as f64 / scale) >= NORMAL_MIN.0 - 2.0 && (h as f64 / scale) >= NORMAL_MIN.1 - 2.0 {
            let monitor_pos = n("monX")
                .zip(n("monY"))
                .map(|(mx, my)| PhysicalPosition::new(mx as i32, my as i32));
            let monitor_size = n("monW")
                .zip(n("monH"))
                .filter(|(mw, mh)| *mw > 0 && *mh > 0)
                .map(|(mw, mh)| PhysicalSize::new(mw as u32, mh as u32));
            return Some(NormalWindowSnap {
                pos: PhysicalPosition::new(x as i32, y as i32),
                size: PhysicalSize::new(w as u32, h as u32),
                scale,
                maximized,
                has_custom_rect: true,
                monitor_pos,
                monitor_size,
            });
        }
    }
    None
}

fn write_normal_snap_to_settings(ctx: &Ctx, snap: &NormalWindowSnap) {
    let mut state = get(ctx, "window");
    if !state.is_object() {
        state = json!({});
    }
    state["max"] = json!(snap.maximized);
    if snap.has_custom_rect {
        state["x"] = json!(snap.pos.x);
        state["y"] = json!(snap.pos.y);
        state["w"] = json!(snap.size.width);
        state["h"] = json!(snap.size.height);
        state["scale"] = json!(snap.scale);
        if let (Some(mp), Some(ms)) = (snap.monitor_pos, snap.monitor_size) {
            state["monX"] = json!(mp.x);
            state["monY"] = json!(mp.y);
            state["monW"] = json!(ms.width);
            state["monH"] = json!(ms.height);
        }
    }
    set(ctx, "window", state);
}

pub fn track_normal_window(ctx: &Arc<Ctx>, window: &tauri::Window) {
    if ctx.mini_transitioning.load(Ordering::Acquire)
        || is_mini(ctx)
        || window.is_minimized().unwrap_or(false)
    {
        return;
    }
    let monitors = monitors_from_window(window);
    let cur_mon = current_monitor_from_window(window, &monitors);
    let maximized = window.is_maximized().unwrap_or(false);
    if !maximized {
        let scale = clean_scale(window.scale_factor().unwrap_or(1.0));
        if let (Ok(p), Ok(s)) = (
            window.outer_position(),
            window.inner_size().or_else(|_| window.outer_size()),
        ) && p.x > -25_000
            && p.y > -25_000
            && (s.width as f64 / scale) >= NORMAL_MIN.0 - 1.0
            && (s.height as f64 / scale) >= NORMAL_MIN.1 - 1.0
        {
            *ctx.last_normal.lock().unwrap() = Some(NormalWindowSnap {
                pos: p,
                size: s,
                scale,
                maximized: false,
                has_custom_rect: true,
                monitor_pos: cur_mon.as_ref().map(|m| m.pos),
                monitor_size: cur_mon.as_ref().map(|m| m.size),
            });
        }
    } else if let Some(mon) = cur_mon {
        let mut guard = ctx.last_normal.lock().unwrap();
        let next = if let Some(prev) = *guard {
            let mut relocated = relocate_normal_snap(&prev, &monitors, &mon);
            relocated.maximized = true;
            relocated
        } else if let Some(mut saved) = saved_normal_snap(ctx) {
            saved.maximized = true;
            relocate_normal_snap(&saved, &monitors, &mon)
        } else {
            default_normal_snap_on_monitor(&mon, true)
        };
        *guard = Some(next);
    }
}

pub fn on_scale_factor_changed(ctx: &Arc<Ctx>, window: &tauri::Window) {
    track_normal_window(ctx, window);
    if let Some(w) = ctx.app.get_webview_window("main") {
        let _ = w.eval("window.dispatchEvent(new Event('resize'))");
    }
}

pub fn save_window(ctx: &Ctx, window: &tauri::Window) {
    let monitors = monitors_from_window(window);
    let cur_mon = current_monitor_from_window(window, &monitors);

    // If closing while in Mini or Overlay mode, preserve the pre-mini normal geometry
    // relocated onto whichever monitor the window currently occupies.
    if let Some(mini_saved) = *ctx.mini.lock().unwrap() {
        let snap = if let Some(ref mon) = cur_mon {
            relocate_normal_snap(&mini_saved, &monitors, mon)
        } else {
            mini_saved
        };
        write_normal_snap_to_settings(ctx, &snap);
        return;
    }

    let maximized = window.is_maximized().unwrap_or(false);
    let minimized = window.is_minimized().unwrap_or(false);
    if !maximized && !minimized {
        let scale = clean_scale(window.scale_factor().unwrap_or(1.0));
        if let (Ok(p), Ok(s)) = (
            window.outer_position(),
            window.inner_size().or_else(|_| window.outer_size()),
        ) && p.x > -25_000
            && p.y > -25_000
            && (s.width as f64 / scale) >= NORMAL_MIN.0 - 1.0
            && (s.height as f64 / scale) >= NORMAL_MIN.1 - 1.0
        {
            let snap = NormalWindowSnap {
                pos: p,
                size: s,
                scale,
                maximized: false,
                has_custom_rect: true,
                monitor_pos: cur_mon.as_ref().map(|m| m.pos),
                monitor_size: cur_mon.as_ref().map(|m| m.size),
            };
            *ctx.last_normal.lock().unwrap() = Some(snap);
            write_normal_snap_to_settings(ctx, &snap);
            return;
        }
    }

    let base = (*ctx.last_normal.lock().unwrap()).or_else(|| saved_normal_snap(ctx));
    if let Some(mut snap) = base {
        if !minimized {
            snap.maximized = maximized;
            if let Some(ref mon) = cur_mon {
                snap = relocate_normal_snap(&snap, &monitors, mon);
                snap.maximized = maximized;
            }
        }
        write_normal_snap_to_settings(ctx, &snap);
    } else if let Some(ref mon) = cur_mon {
        let snap = default_normal_snap_on_monitor(mon, maximized);
        write_normal_snap_to_settings(ctx, &snap);
    } else {
        let mut state = get(ctx, "window");
        if !state.is_object() {
            state = json!({});
        }
        state["max"] = json!(maximized);
        set(ctx, "window", state);
    }
}

fn place_normal_on_monitor_webview(
    w: &tauri::WebviewWindow,
    snap: &NormalWindowSnap,
    monitors: &[MonitorBox],
    dst_mon: &MonitorBox,
) -> NormalWindowSnap {
    let mut relocated = relocate_normal_snap(snap, monitors, dst_mon);
    // Drop size constraints before cross-monitor placement so min_size never expands a small
    // corner overlay across into an adjacent monitor before moving.
    let _ = w.set_max_size(None::<tauri::Size>);
    let _ = w.set_min_size(None::<tauri::Size>);
    let _ = w.set_maximizable(true);
    let _ = w.set_position(relocated.pos);
    let live_scale = w
        .scale_factor()
        .ok()
        .map(clean_scale)
        .unwrap_or(dst_mon.scale);
    if (live_scale - relocated.scale).abs() > 0.01 {
        let lw = (relocated.size.width as f64 / relocated.scale).max(NORMAL_MIN.0);
        let lh = (relocated.size.height as f64 / relocated.scale).max(NORMAL_MIN.1);
        let min_pw = (NORMAL_MIN.0 * live_scale).round() as u32;
        let min_ph = (NORMAL_MIN.1 * live_scale).round() as u32;
        relocated.size = PhysicalSize::new(
            ((lw * live_scale).round() as u32).clamp(min_pw, dst_mon.work_size.width.max(min_pw)),
            ((lh * live_scale).round() as u32).clamp(min_ph, dst_mon.work_size.height.max(min_ph)),
        );
        relocated.scale = live_scale;
        relocated.pos = clamp_pos_in_work_area(
            dst_mon,
            relocated.pos.x,
            relocated.pos.y,
            relocated.size.width,
            relocated.size.height,
        );
    }
    let _ = w.set_size(relocated.size);
    let _ = w.set_position(relocated.pos);
    let _ = w.set_min_size(Some(tauri::LogicalSize::new(NORMAL_MIN.0, NORMAL_MIN.1)));
    if relocated.maximized {
        let _ = w.maximize();
    }
    relocated
}

pub fn restore_window(ctx: &Ctx, window: &tauri::WebviewWindow) {
    let _ = window.set_always_on_top(false);
    clear_native_topmost_webview(window);
    let monitors = monitors_from_webview(window);
    let st = get(ctx, "window");
    let want_max = st.get("max").and_then(Value::as_bool).unwrap_or(false);
    if let Some(mut snap) = saved_normal_snap(ctx) {
        snap.maximized = want_max;
        let target_mon = if has_any_monitor_overlap(
            &monitors,
            snap.pos.x,
            snap.pos.y,
            snap.size.width,
            snap.size.height,
        ) {
            best_monitor_for_rect(
                &monitors,
                snap.pos.x,
                snap.pos.y,
                snap.size.width,
                snap.size.height,
            )
            .cloned()
        } else {
            current_monitor_from_webview(window, &monitors)
        };
        if let Some(dst_mon) = target_mon {
            let applied = place_normal_on_monitor_webview(window, &snap, &monitors, &dst_mon);
            *ctx.last_normal.lock().unwrap() = Some(applied);
            return;
        }
    }
    if want_max {
        let _ = window.maximize();
    }
    if let Some(cur_mon) = current_monitor_from_webview(window, &monitors) {
        *ctx.last_normal.lock().unwrap() = Some(default_normal_snap_on_monitor(&cur_mon, want_max));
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
fn set_webview_transparent_bg(w: &tauri::WebviewWindow, transparent: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_COLOR, ICoreWebView2Controller2,
    };
    use windows_core::Interface;

    let win_bg = if transparent {
        None
    } else {
        Some(tauri::window::Color(0, 0, 0, 255))
    };
    let _ = w.as_ref().window().set_background_color(win_bg);
    let _ = w.with_webview(move |wv| unsafe {
        if let Ok(c2) = wv.controller().cast::<ICoreWebView2Controller2>() {
            let _ = c2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR {
                A: if transparent { 0 } else { 255 },
                R: 0,
                G: 0,
                B: 0,
            });
        }
    });
}

#[cfg(target_os = "windows")]
fn apply_dwm_cover_chrome(hwnd: *mut core::ffi::c_void, cover_transparent: bool) {
    use windows_sys::Win32::Graphics::Dwm::{
        DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND, DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT,
        DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT, DWMWCP_DONOTROUND,
        DwmEnableBlurBehindWindow, DwmSetWindowAttribute,
    };
    use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject};

    if hwnd.is_null() {
        return;
    }
    unsafe {
        if cover_transparent {
            let rgn = CreateRectRgn(0, 0, -1, -1);
            let bb = DWM_BLURBEHIND {
                dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
                fEnable: 1,
                hRgnBlur: rgn,
                fTransitionOnMaximized: 0,
            };
            let _ = DwmEnableBlurBehindWindow(hwnd, &bb);
            if !rgn.is_null() {
                let _ = DeleteObject(rgn);
            }
            let border = DWMWA_COLOR_NONE;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR as u32,
                (&border as *const u32).cast(),
                core::mem::size_of::<u32>() as u32,
            );
            let corner = DWMWCP_DONOTROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&corner as *const i32).cast(),
                core::mem::size_of::<i32>() as u32,
            );
        } else {
            let bb = DWM_BLURBEHIND {
                dwFlags: DWM_BB_ENABLE,
                fEnable: 0,
                hRgnBlur: core::ptr::null_mut(),
                fTransitionOnMaximized: 0,
            };
            let _ = DwmEnableBlurBehindWindow(hwnd, &bb);
            let corner = DWMWCP_DEFAULT;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&corner as *const i32).cast(),
                core::mem::size_of::<i32>() as u32,
            );
            let border = DWMWA_COLOR_DEFAULT;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR as u32,
                (&border as *const u32).cast(),
                core::mem::size_of::<u32>() as u32,
            );
        }
    }
}

#[cfg(target_os = "windows")]
fn apply_native_overlay(hwnd: *mut core::ffi::c_void, on: bool, cover_transparent: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongW, HWND_NOTOPMOST, HWND_TOPMOST, LWA_ALPHA, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetLayeredWindowAttributes, SetWindowLongW,
        SetWindowPos, WS_EX_LAYERED, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    };
    if hwnd.is_null() {
        return;
    }
    apply_dwm_cover_chrome(hwnd, on && cover_transparent);
    unsafe {
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if on {
            if cover_transparent {
                // If SetLayeredWindowAttributes(LWA_ALPHA) was previously latched in "full" mode,
                // briefly clear WS_EX_LAYERED so Win32 drops the uniform GDI alpha surface and
                // lets WebView2's DirectComposition visual render pure per-pixel alpha.
                if (ex & WS_EX_LAYERED) != 0 {
                    let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, (ex & !WS_EX_LAYERED) as i32);
                }
                let next = ex | WS_EX_LAYERED | WS_EX_TRANSPARENT;
                let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, next as i32);
            } else {
                let next = ex | WS_EX_LAYERED | WS_EX_TRANSPARENT;
                if next != ex {
                    let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, next as i32);
                }
                let _ = SetLayeredWindowAttributes(hwnd, 0, OVERLAY_ALPHA, LWA_ALPHA);
            }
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
fn apply_native_overlay(_hwnd: *mut core::ffi::c_void, _on: bool, _cover_transparent: bool) {}

#[cfg(target_os = "windows")]
fn schedule_native_overlay_hwnd(ctx: &Arc<Ctx>, hwnd_raw: isize, on: bool) {
    let ctx_clone = ctx.clone();
    let _ = ctx.app.run_on_main_thread(move || {
        if ctx_clone.mini_overlay.load(Ordering::Acquire) == on {
            let cover_transparent = on && overlay_config(&ctx_clone).0 == "cover";
            if let Some(w) = ctx_clone.app.get_webview_window("main") {
                set_webview_transparent_bg(&w, cover_transparent);
            }
            apply_native_overlay(
                hwnd_raw as *mut core::ffi::c_void,
                on,
                cover_transparent,
            );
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

fn resolve_overlay_pos_on_monitor(
    st: &Value,
    monitors: &[MonitorBox],
    dst_mon: &MonitorBox,
    new_outer_w: i32,
    new_outer_h: i32,
) -> Option<PhysicalPosition<i32>> {
    let mon_key = dst_mon.key();
    if let Some(entry) = st
        .get("byMonitor")
        .and_then(Value::as_object)
        .and_then(|m| m.get(&mon_key))
        && let (Some(x), Some(y)) = (
            entry.get("x").and_then(Value::as_i64).map(|v| v as i32),
            entry.get("y").and_then(Value::as_i64).map(|v| v as i32),
        )
    {
        let saved_w = entry
            .get("w")
            .and_then(Value::as_i64)
            .map(|v| v as i32)
            .unwrap_or(new_outer_w);
        let saved_h = entry
            .get("h")
            .and_then(Value::as_i64)
            .map(|v| v as i32)
            .unwrap_or(new_outer_h);
        return Some(anchor_overlay_in_monitor(
            dst_mon,
            x,
            y,
            saved_w,
            saved_h,
            new_outer_w,
            new_outer_h,
        ));
    }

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
    let src_mon = best_monitor_for_rect(
        monitors,
        x,
        y,
        saved_w.max(1) as u32,
        saved_h.max(1) as u32,
    )?;
    if src_mon.same_bounds(dst_mon.pos, dst_mon.size) {
        return Some(anchor_overlay_in_monitor(
            dst_mon,
            x,
            y,
            saved_w,
            saved_h,
            new_outer_w,
            new_outer_h,
        ));
    }

    // Saved position belonged to a different monitor: preserve relative corner/anchor on dst_mon
    // instead of teleporting the overlay away from the monitor where Jeem is open.
    let src_slack_x = (src_mon.work_size.width as i32 - saved_w).max(0);
    let src_slack_y = (src_mon.work_size.height as i32 - saved_h).max(0);
    let rx = if src_slack_x > 0 {
        ((x - src_mon.work_pos.x) as f64 / src_slack_x as f64).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let ry = if src_slack_y > 0 {
        ((y - src_mon.work_pos.y) as f64 / src_slack_y as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dst_slack_x = (dst_mon.work_size.width as i32 - new_outer_w).max(0);
    let dst_slack_y = (dst_mon.work_size.height as i32 - new_outer_h).max(0);
    let nx = dst_mon.work_pos.x + (rx * dst_slack_x as f64).round() as i32;
    let ny = dst_mon.work_pos.y + (ry * dst_slack_y as f64).round() as i32;
    Some(clamp_pos_in_work_area(
        dst_mon,
        nx,
        ny,
        new_outer_w.max(1) as u32,
        new_outer_h.max(1) as u32,
    ))
}

fn default_overlay_pos_on_monitor(
    mon: &MonitorBox,
    new_outer_w: i32,
    new_outer_h: i32,
) -> PhysicalPosition<i32> {
    let margin = (16.0 * clean_scale(mon.scale)).round() as i32;
    let nx = mon.work_pos.x + mon.work_size.width as i32 - new_outer_w - margin;
    let ny = mon.work_pos.y + margin;
    clamp_pos_in_work_area(
        mon,
        nx,
        ny,
        new_outer_w.max(1) as u32,
        new_outer_h.max(1) as u32,
    )
}

fn save_current_overlay_pos(
    ctx: &Ctx,
    mon: Option<&MonitorBox>,
    pos: PhysicalPosition<i32>,
    size: Option<PhysicalSize<u32>>,
) {
    let mut obj = get(ctx, "overlayPos");
    if !obj.is_object() {
        obj = json!({});
    }
    obj["x"] = json!(pos.x);
    obj["y"] = json!(pos.y);
    if let Some(s) = size {
        obj["w"] = json!(s.width);
        obj["h"] = json!(s.height);
    }
    if let Some(m) = mon {
        let key = m.key();
        obj["monKey"] = json!(key);
        if !obj.get("byMonitor").is_some_and(Value::is_object) {
            obj["byMonitor"] = json!({});
        }
        let mut entry = json!({ "x": pos.x, "y": pos.y });
        if let Some(s) = size {
            entry["w"] = json!(s.width);
            entry["h"] = json!(s.height);
        }
        if let Some(map) = obj.get_mut("byMonitor").and_then(Value::as_object_mut) {
            map.insert(m.key(), entry);
        }
    }
    set(ctx, "overlayPos", obj);
}

fn clear_overlay(ctx: &Arc<Ctx>, window: &tauri::WebviewWindow) {
    if !ctx.mini_overlay.swap(false, Ordering::AcqRel) {
        return;
    }
    let monitors = monitors_from_webview(window);
    let active_mon = current_monitor_from_webview(window, &monitors);
    if let Ok(pos) = window.outer_position() {
        save_current_overlay_pos(ctx, active_mon.as_ref(), pos, window.outer_size().ok());
    }
    let _ = window.set_ignore_cursor_events(false);
    let _ = window.set_shadow(true);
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
        let _ = window.set_max_size(None::<tauri::Size>);
        let _ = window.set_min_size(None::<tauri::Size>);
        if let Some(ref mon) = active_mon {
            if let Some(snap) = restore {
                let (pos, size) = relocate_mini_snap(&snap, &monitors, mon, lyrics);
                let _ = window.set_position(pos);
                let _ = window.set_size(size);
                let _ = window.set_position(pos);
            } else {
                let scale = clean_scale(mon.scale);
                let h = if lyrics { 380.0 } else { 160.0 };
                let pw = (410.0 * scale).round() as u32;
                let ph = (h * scale).round() as u32;
                let cur_p = window.outer_position().unwrap_or(mon.work_pos);
                let pos = clamp_pos_in_work_area(mon, cur_p.x, cur_p.y, pw, ph);
                let _ = window.set_position(pos);
                let _ = window.set_size(PhysicalSize::new(pw, ph));
                let _ = window.set_position(pos);
            }
        } else if let Some(snap) = restore {
            let _ = window.set_position(snap.pos);
            let _ = window.set_size(snap.size);
        } else {
            let h = if lyrics { 380.0 } else { 160.0 };
            let _ = window.set_size(tauri::LogicalSize::new(410.0, h));
        }
        apply_mini_limits_webview(window, lyrics);
    }
    emit(&ctx.app, "onMiniOverlayChanged", "false");
}

fn clear_overlay_window(ctx: &Arc<Ctx>, window: &tauri::Window) {
    if !ctx.mini_overlay.swap(false, Ordering::AcqRel) {
        return;
    }
    let monitors = monitors_from_window(window);
    let active_mon = current_monitor_from_window(window, &monitors);
    if let Ok(pos) = window.outer_position() {
        save_current_overlay_pos(ctx, active_mon.as_ref(), pos, window.outer_size().ok());
    }
    let _ = window.set_ignore_cursor_events(false);
    let _ = window.set_shadow(true);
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
        let _ = window.set_max_size(None::<tauri::Size>);
        let _ = window.set_min_size(None::<tauri::Size>);
        if let Some(ref mon) = active_mon {
            if let Some(snap) = restore {
                let (pos, size) = relocate_mini_snap(&snap, &monitors, mon, lyrics);
                let _ = window.set_position(pos);
                let _ = window.set_size(size);
                let _ = window.set_position(pos);
            } else {
                let scale = clean_scale(mon.scale);
                let h = if lyrics { 380.0 } else { 160.0 };
                let pw = (410.0 * scale).round() as u32;
                let ph = (h * scale).round() as u32;
                let cur_p = window.outer_position().unwrap_or(mon.work_pos);
                let pos = clamp_pos_in_work_area(mon, cur_p.x, cur_p.y, pw, ph);
                let _ = window.set_position(pos);
                let _ = window.set_size(PhysicalSize::new(pw, ph));
                let _ = window.set_position(pos);
            }
        } else if let Some(snap) = restore {
            let _ = window.set_position(snap.pos);
            let _ = window.set_size(snap.size);
        } else {
            let h = if lyrics { 380.0 } else { 160.0 };
            let _ = window.set_size(tauri::LogicalSize::new(410.0, h));
        }
        apply_mini_limits_window(window, lyrics);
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
        let monitors = monitors_from_webview(&w);
        let was_visible = w.is_visible().unwrap_or(true);
        let was_minimized = w.is_minimized().unwrap_or(false);
        // Capture the target monitor BEFORE unmaximizing so Win32's stale rcNormalPosition
        // on a secondary monitor can never hijack which screen the overlay/restore uses.
        let target_mon = if !was_visible || was_minimized {
            cursor_monitor_box(&monitors).or_else(|| current_monitor_from_webview(&w, &monitors))
        } else {
            current_monitor_from_webview(&w, &monitors)
        };
        let was_mini = is_mini(ctx);
        if !was_mini {
            if !toggle_mini_locked_on_monitor(ctx, target_mon.as_ref()) {
                return false;
            }
            wait_mini_settled(&w);
        }
        if !was_visible {
            let _ = w.show();
        }
        if was_minimized {
            let _ = w.unminimize();
        }
        let old_pos = w.outer_position().ok();
        let old_outer = w.outer_size().ok();
        let old_inner = w.inner_size().ok();
        let cur_scale = clean_scale(
            target_mon
                .as_ref()
                .map(|m| m.scale)
                .unwrap_or_else(|| w.scale_factor().unwrap_or(1.0)),
        );
        if was_mini {
            ctx.overlay_from_full.store(false, Ordering::Release);
            if let (Some(p), Some(s)) = (old_pos, old_inner.or(old_outer)) {
                *ctx.overlay_restore.lock().unwrap() = Some(MiniWindowSnap {
                    pos: p,
                    size: s,
                    scale: clean_scale(w.scale_factor().unwrap_or(cur_scale)),
                    monitor_pos: target_mon.as_ref().map(|m| m.pos),
                    monitor_size: target_mon.as_ref().map(|m| m.size),
                });
            }
        } else {
            ctx.overlay_from_full.store(true, Ordering::Release);
            *ctx.overlay_restore.lock().unwrap() = None;
        }
        let (ov_mode, _) = overlay_config(ctx);
        let is_cover_mode = ov_mode == "cover";
        let (ov_w, ov_h) = overlay_logical_size(ctx);
        let _ = w.set_max_size(None::<tauri::Size>);
        let _ = w.set_min_size(None::<tauri::Size>);
        let _ = w.set_shadow(!is_cover_mode);

        let border_w = if is_cover_mode {
            0
        } else {
            old_outer
                .zip(old_inner)
                .map(|(os, is)| os.width.saturating_sub(is.width))
                .unwrap_or(0)
        };
        let border_h = if is_cover_mode {
            0
        } else {
            old_outer
                .zip(old_inner)
                .map(|(os, is)| os.height.saturating_sub(is.height))
                .unwrap_or(0)
        };
        let new_inner_w = (ov_w * cur_scale).round().max(1.0) as u32;
        let new_inner_h = (ov_h * cur_scale).round().max(1.0) as u32;
        let new_outer_w = (new_inner_w + border_w) as i32;
        let new_outer_h = (new_inner_h + border_h) as i32;

        let target_pos = if was_mini {
            if let (Some(p), Some(os)) = (old_pos, old_outer) {
                if let Some(ref mon) = target_mon {
                    anchor_overlay_in_monitor(
                        mon,
                        p.x,
                        p.y,
                        os.width as i32,
                        os.height as i32,
                        new_outer_w,
                        new_outer_h,
                    )
                } else {
                    p
                }
            } else if let Some(ref mon) = target_mon {
                default_overlay_pos_on_monitor(mon, new_outer_w, new_outer_h)
            } else {
                PhysicalPosition::new(16, 16)
            }
        } else if let Some(ref mon) = target_mon {
            let st = get(ctx, "overlayPos");
            resolve_overlay_pos_on_monitor(&st, &monitors, mon, new_outer_w, new_outer_h)
                .unwrap_or_else(|| default_overlay_pos_on_monitor(mon, new_outer_w, new_outer_h))
        } else if let Some(p) = old_pos {
            p
        } else {
            PhysicalPosition::new(16, 16)
        };

        // Move to target monitor FIRST so live scale_factor reflects target_mon's DPI.
        let _ = w.set_position(target_pos);
        let live_scale = clean_scale(w.scale_factor().unwrap_or(cur_scale));
        let final_inner_w = (ov_w * live_scale).round().max(1.0) as u32;
        let final_inner_h = (ov_h * live_scale).round().max(1.0) as u32;
        let final_pos = if let Some(ref mon) = target_mon {
            clamp_pos_in_work_area(
                mon,
                target_pos.x,
                target_pos.y,
                final_inner_w + border_w,
                final_inner_h + border_h,
            )
        } else {
            target_pos
        };
        let _ = w.set_size(PhysicalSize::new(final_inner_w, final_inner_h));
        let _ = w.set_position(final_pos);
        let _ = w.set_min_size(Some(tauri::LogicalSize::new(ov_w, ov_h)));
        let _ = w.set_max_size(Some(tauri::LogicalSize::new(ov_w, ov_h)));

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
        let monitors = monitors_from_webview(&w);
        let active_mon = current_monitor_from_webview(&w, &monitors);
        let from_full = ctx.overlay_from_full.load(Ordering::Acquire);
        clear_overlay(ctx, &w);
        ctx.overlay_from_full.store(false, Ordering::Release);
        if from_full && is_mini(ctx) {
            toggle_mini_locked_on_monitor(ctx, active_mon.as_ref());
        }
        if !w.is_visible().unwrap_or(true) {
            let _ = w.show();
        }
        if w.is_minimized().unwrap_or(false) {
            let _ = w.unminimize();
        }
        let _ = w.set_focus();
        on_window_visibility_changed(ctx, true);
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
        let monitors = monitors_from_webview(&w);
        let active_mon = current_monitor_from_webview(&w, &monitors);
        let old_pos = w.outer_position().ok();
        let old_outer = w.outer_size().ok();
        let old_inner = w.inner_size().ok();
        let is_cover_mode = mode == "cover";
        let _ = w.set_max_size(None::<tauri::Size>);
        let _ = w.set_min_size(None::<tauri::Size>);
        let _ = w.set_shadow(!is_cover_mode);
        let scale = clean_scale(
            active_mon
                .as_ref()
                .map(|m| m.scale)
                .unwrap_or_else(|| w.scale_factor().unwrap_or(1.0)),
        );
        let new_inner_w = (ov_w * scale).round().max(1.0) as u32;
        let new_inner_h = (ov_h * scale).round().max(1.0) as u32;
        if let (Some(p), Some(os)) = (old_pos, old_outer) {
            let border_w = if is_cover_mode {
                0
            } else {
                old_inner
                    .map(|is| os.width.saturating_sub(is.width))
                    .unwrap_or(0)
            };
            let border_h = if is_cover_mode {
                0
            } else {
                old_inner
                    .map(|is| os.height.saturating_sub(is.height))
                    .unwrap_or(0)
            };
            let new_outer_w = (new_inner_w + border_w) as i32;
            let new_outer_h = (new_inner_h + border_h) as i32;
            let new_pos = if let Some(ref mon) = active_mon {
                anchor_overlay_in_monitor(
                    mon,
                    p.x,
                    p.y,
                    os.width as i32,
                    os.height as i32,
                    new_outer_w,
                    new_outer_h,
                )
            } else {
                p
            };
            let _ = w.set_position(new_pos);
            let _ = w.set_size(PhysicalSize::new(new_inner_w, new_inner_h));
            let _ = w.set_position(new_pos);
            save_current_overlay_pos(
                ctx,
                active_mon.as_ref(),
                new_pos,
                Some(PhysicalSize::new(new_outer_w as u32, new_outer_h as u32)),
            );
        } else {
            let _ = w.set_size(PhysicalSize::new(new_inner_w, new_inner_h));
        }
        let _ = w.set_min_size(Some(tauri::LogicalSize::new(ov_w, ov_h)));
        let _ = w.set_max_size(Some(tauri::LogicalSize::new(ov_w, ov_h)));
        schedule_native_overlay_webview(ctx, &w, true);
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
        let scale = clean_scale(window.scale_factor().unwrap_or(1.0));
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

pub fn toggle_mini(ctx: &Arc<Ctx>) -> bool {
    let _mode_guard = ctx.mini_mode_lock.lock().unwrap();
    toggle_mini_locked_on_monitor(ctx, None)
}

fn toggle_mini_locked_on_monitor(ctx: &Arc<Ctx>, preferred_mon: Option<&MonitorBox>) -> bool {
    let Some(w) = ctx.app.get_webview_window("main") else {
        return false;
    };
    let entering = ctx.mini.lock().unwrap().is_none();
    let _guard = MiniTransitionGuard::enter(&ctx.mini_transitioning);
    let monitors = monitors_from_webview(&w);

    if entering {
        // Capture current monitor and window state BEFORE unmaximize() so Windows' stale
        // rcNormalPosition on an old monitor cannot pull the saved state or mini-player away.
        let origin_mon = preferred_mon
            .cloned()
            .or_else(|| current_monitor_from_webview(&w, &monitors));
        let was_max = w.is_maximized().unwrap_or(false);
        let pre_scale = clean_scale(
            origin_mon
                .as_ref()
                .map(|m| m.scale)
                .unwrap_or_else(|| w.scale_factor().unwrap_or(1.0)),
        );
        let pre_unmax_geom = if !was_max {
            w.outer_position()
                .ok()
                .zip(w.inner_size().or_else(|_| w.outer_size()).ok())
                .filter(|(p, s)| {
                    p.x > -25_000
                        && p.y > -25_000
                        && (s.width as f64 / pre_scale) >= NORMAL_MIN.0 - 1.0
                        && (s.height as f64 / pre_scale) >= NORMAL_MIN.1 - 1.0
                })
        } else {
            None
        };

        if was_max {
            let _ = w.unmaximize();
        }

        let post_scale = clean_scale(w.scale_factor().unwrap_or(pre_scale));
        let post_unmax_snap = w
            .outer_position()
            .ok()
            .zip(w.inner_size().or_else(|_| w.outer_size()).ok())
            .filter(|(p, s)| {
                p.x > -25_000
                    && p.y > -25_000
                    && (s.width as f64 / post_scale) >= NORMAL_MIN.0 - 1.0
                    && (s.height as f64 / post_scale) >= NORMAL_MIN.1 - 1.0
            })
            .map(|(p, s)| {
                let mon_match = best_monitor_for_rect(&monitors, p.x, p.y, s.width, s.height);
                NormalWindowSnap {
                    pos: p,
                    size: s,
                    scale: mon_match.map(|m| clean_scale(m.scale)).unwrap_or(post_scale),
                    maximized: was_max,
                    has_custom_rect: true,
                    monitor_pos: mon_match.map(|m| m.pos),
                    monitor_size: mon_match.map(|m| m.size),
                }
            });

        let raw_snap = if let Some((p, s)) = pre_unmax_geom {
            NormalWindowSnap {
                pos: p,
                size: s,
                scale: pre_scale,
                maximized: false,
                has_custom_rect: true,
                monitor_pos: origin_mon.as_ref().map(|m| m.pos),
                monitor_size: origin_mon.as_ref().map(|m| m.size),
            }
        } else if let Some(mut mem) = *ctx.last_normal.lock().unwrap() {
            mem.maximized = was_max;
            mem
        } else if let Some(mut saved) = saved_normal_snap(ctx) {
            saved.maximized = was_max;
            saved
        } else if let Some(post) = post_unmax_snap {
            post
        } else if let Some(ref mon) = origin_mon {
            default_normal_snap_on_monitor(mon, was_max)
        } else {
            NormalWindowSnap {
                pos: PhysicalPosition::new(120, 80),
                size: PhysicalSize::new(
                    (1280.0 * pre_scale).round() as u32,
                    (800.0 * pre_scale).round() as u32,
                ),
                scale: pre_scale,
                maximized: was_max,
                has_custom_rect: false,
                monitor_pos: None,
                monitor_size: None,
            }
        };

        let saved_snap = if let Some(ref mon) = origin_mon {
            let mut s = relocate_normal_snap(&raw_snap, &monitors, mon);
            s.maximized = was_max;
            s
        } else {
            raw_snap
        };

        *ctx.last_normal.lock().unwrap() = Some(saved_snap);
        *ctx.mini.lock().unwrap() = Some(saved_snap);
        ctx.mini_pinned.store(false, Ordering::Release);
        ctx.mini_lyrics.store(false, Ordering::Release);
        let _ = w.set_always_on_top(false);
        clear_native_topmost_webview(&w);
        let _ = w.set_maximizable(false);
        let _ = w.set_max_size(None::<tauri::Size>);
        let _ = w.set_min_size(None::<tauri::Size>);

        if let Some(ref mon) = origin_mon {
            let m_scale = clean_scale(mon.scale);
            let mini_pw = (410.0 * m_scale).round().max(1.0) as u32;
            let mini_ph = (160.0 * m_scale).round().max(1.0) as u32;
            // Keep mini-player on origin_mon even if unmaximize() jumped to an old monitor.
            let post_mon = current_monitor_from_webview(&w, &monitors);
            let jumped_monitor = post_mon
                .as_ref()
                .is_none_or(|pm| !pm.same_bounds(mon.pos, mon.size));
            let base_pos = if !was_max && !jumped_monitor {
                w.outer_position().unwrap_or(saved_snap.pos)
            } else {
                let margin = (24.0 * m_scale).round() as i32;
                PhysicalPosition::new(
                    mon.work_pos.x + mon.work_size.width as i32 - mini_pw as i32 - margin,
                    mon.work_pos.y + margin,
                )
            };
            let target_pos = clamp_pos_in_work_area(mon, base_pos.x, base_pos.y, mini_pw, mini_ph);
            let _ = w.set_position(target_pos);
            let live_scale = clean_scale(w.scale_factor().unwrap_or(m_scale));
            let final_pw = (410.0 * live_scale).round().max(1.0) as u32;
            let final_ph = (160.0 * live_scale).round().max(1.0) as u32;
            let final_pos =
                clamp_pos_in_work_area(mon, target_pos.x, target_pos.y, final_pw, final_ph);
            let _ = w.set_size(PhysicalSize::new(final_pw, final_ph));
            let _ = w.set_position(final_pos);
        } else {
            let _ = w.set_size(tauri::LogicalSize::new(410.0, 160.0));
        }
        apply_mini_limits_webview(&w, false);
        emit(&ctx.app, "onMiniModeChanged", "true");
        true
    } else {
        // Capture active monitor where mini/overlay currently resides BEFORE clearing overlay
        // or applying min_size constraints, ensuring restore always opens on this exact monitor.
        let active_mon = preferred_mon
            .cloned()
            .or_else(|| current_monitor_from_webview(&w, &monitors));
        let saved = ctx.mini.lock().unwrap().take();
        ctx.mini_pinned.store(false, Ordering::Release);
        ctx.mini_lyrics.store(false, Ordering::Release);
        ctx.overlay_from_full.store(false, Ordering::Release);
        clear_overlay(ctx, &w);
        let _ = w.set_always_on_top(false);
        clear_native_topmost_webview(&w);

        if let Some(snap) = saved {
            if let Some(ref dst_mon) = active_mon {
                let applied = place_normal_on_monitor_webview(&w, &snap, &monitors, dst_mon);
                *ctx.last_normal.lock().unwrap() = Some(applied);
                write_normal_snap_to_settings(ctx, &applied);
            } else {
                let _ = w.set_max_size(None::<tauri::Size>);
                let _ = w.set_min_size(None::<tauri::Size>);
                let _ = w.set_maximizable(true);
                let scale = clean_scale(w.scale_factor().unwrap_or(1.0));
                let s = PhysicalSize::new(
                    snap.size.width.max((NORMAL_MIN.0 * scale).round() as u32),
                    snap.size.height.max((NORMAL_MIN.1 * scale).round() as u32),
                );
                let _ = w.set_position(snap.pos);
                let _ = w.set_size(s);
                let _ = w.set_position(snap.pos);
                let _ = w.set_min_size(Some(tauri::LogicalSize::new(NORMAL_MIN.0, NORMAL_MIN.1)));
                if snap.maximized {
                    let _ = w.maximize();
                }
            }
        } else if let Some(ref dst_mon) = active_mon {
            let fallback = (*ctx.last_normal.lock().unwrap())
                .or_else(|| saved_normal_snap(ctx))
                .unwrap_or_else(|| default_normal_snap_on_monitor(dst_mon, false));
            let applied = place_normal_on_monitor_webview(&w, &fallback, &monitors, dst_mon);
            *ctx.last_normal.lock().unwrap() = Some(applied);
        } else {
            let _ = w.set_max_size(None::<tauri::Size>);
            let _ = w.set_min_size(Some(tauri::LogicalSize::new(NORMAL_MIN.0, NORMAL_MIN.1)));
            let _ = w.set_maximizable(true);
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
    let monitors = monitors_from_webview(&w);
    let active_mon = current_monitor_from_webview(&w, &monitors);
    let scale = clean_scale(
        active_mon
            .as_ref()
            .map(|m| m.scale)
            .unwrap_or_else(|| w.scale_factor().unwrap_or(1.0)),
    );
    let width = w
        .inner_size()
        .or_else(|_| w.outer_size())
        .map(|s| s.width as f64 / scale)
        .unwrap_or(380.0);
    let (target_lw, target_lh) = if enabled {
        (width.clamp(MINI_LYRICS_MIN.0, MINI_LYRICS_MAX.0), 380.0)
    } else {
        (width.clamp(MINI_MIN.0, MINI_MAX.0), 160.0)
    };
    let _ = w.set_max_size(None::<tauri::Size>);
    let _ = w.set_min_size(None::<tauri::Size>);
    if let Some(ref mon) = active_mon {
        let pw = (target_lw * scale).round().max(1.0) as u32;
        let ph = (target_lh * scale).round().max(1.0) as u32;
        let cur_p = w.outer_position().unwrap_or(mon.work_pos);
        let clamped_p = clamp_pos_in_work_area(mon, cur_p.x, cur_p.y, pw, ph);
        let _ = w.set_position(clamped_p);
        let _ = w.set_size(PhysicalSize::new(pw, ph));
        let _ = w.set_position(clamped_p);
    } else {
        let _ = w.set_size(tauri::LogicalSize::new(target_lw, target_lh));
    }
    apply_mini_limits_webview(&w, enabled);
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

pub const GLOBAL_SHORTCUT_ACTIONS: [&str; 11] = [
    "overlay",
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
    if action == "overlay" {
        return json!({ "code": "KeyJ", "ctrl": true, "shift": false, "alt": true, "meta": false });
    }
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

fn format_key_code_label(code: &str) -> String {
    match code {
        "ArrowRight" => "Right".into(),
        "ArrowLeft" => "Left".into(),
        "ArrowUp" => "Up".into(),
        "ArrowDown" => "Down".into(),
        "Backquote" => "`".into(),
        "Minus" => "-".into(),
        "Equal" => "=".into(),
        "BracketLeft" => "[".into(),
        "BracketRight" => "]".into(),
        "Backslash" | "IntlBackslash" => "\\".into(),
        "Semicolon" => ";".into(),
        "Quote" => "'".into(),
        "Comma" => ",".into(),
        "Period" => ".".into(),
        "Slash" => "/".into(),
        "Backspace" => "Bksp".into(),
        "Delete" => "Del".into(),
        "Insert" => "Ins".into(),
        "PageUp" => "PgUp".into(),
        "PageDown" => "PgDn".into(),
        "NumpadAdd" => "Num +".into(),
        "NumpadSubtract" => "Num -".into(),
        "NumpadMultiply" => "Num *".into(),
        "NumpadDivide" => "Num /".into(),
        "NumpadDecimal" => "Num .".into(),
        "NumpadEnter" => "Num Enter".into(),
        "NumpadEqual" => "Num =".into(),
        _ if code.len() == 4 && code.starts_with("Key") => code[3..].to_string(),
        _ if code.len() == 6 && code.starts_with("Digit") => code[5..].to_string(),
        _ if code.len() == 7 && code.starts_with("Numpad") => format!("Num {}", &code[6..]),
        _ => code.to_string(),
    }
}

fn format_shortcut_label(v: &Value) -> Option<String> {
    let obj = v.as_object()?;
    let code_str = obj.get("code")?.as_str()?.trim();
    if code_str.is_empty() {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    if obj.get("ctrl").and_then(Value::as_bool).unwrap_or(false) {
        #[cfg(target_os = "macos")]
        parts.push("Cmd".into());
        #[cfg(not(target_os = "macos"))]
        parts.push("Ctrl".into());
    }
    if obj.get("alt").and_then(Value::as_bool).unwrap_or(false) {
        #[cfg(target_os = "macos")]
        parts.push("Opt".into());
        #[cfg(not(target_os = "macos"))]
        parts.push("Alt".into());
    }
    if obj.get("shift").and_then(Value::as_bool).unwrap_or(false) {
        parts.push("Shift".into());
    }
    if obj.get("meta").and_then(Value::as_bool).unwrap_or(false) {
        parts.push("Win".into());
    }
    parts.push(format_key_code_label(code_str));
    Some(parts.join("+"))
}

fn format_overlay_tray_label(ctx: &Ctx) -> String {
    let bindings = get_global_shortcut_bindings(ctx);
    match bindings.get("overlay").and_then(format_shortcut_label) {
        Some(lbl) => format!("Toggle Overlay Mode ({lbl})"),
        None => "Toggle Overlay Mode".into(),
    }
}

fn update_overlay_tray_label(ctx: &Ctx) {
    let label = format_overlay_tray_label(ctx);
    if let Some(item) = ctx.overlay_tray_item.lock().unwrap().as_ref() {
        let _ = item.set_text(&label);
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

fn sanitize_binding(v: &Value) -> Option<Value> {
    if v.is_null() {
        return Some(Value::Null);
    }
    let obj = v.as_object()?;
    let code_str = obj.get("code")?.as_str()?.trim();
    if Code::from_str(code_str).is_err() {
        return None;
    }
    let ctrl = obj.get("ctrl").and_then(Value::as_bool).unwrap_or(false);
    let shift = obj.get("shift").and_then(Value::as_bool).unwrap_or(false);
    let alt = obj.get("alt").and_then(Value::as_bool).unwrap_or(false);
    let meta = obj.get("meta").and_then(Value::as_bool).unwrap_or(false);
    // Require Ctrl, Alt, or Super/Meta unless the key is a dedicated hardware media key,
    // preventing bare keys (Space, letters, numpad) from hijacking normal typing system-wide.
    if !(ctrl || alt || meta || is_dedicated_media_key_name(code_str)) {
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
    if !set(ctx, "globalShortcutBindings", bindings.clone()) {
        return json!({ "ok": false, "saved": false, "bindings": current, "failed": [] });
    }
    let mut failed = sync_global_shortcuts(ctx);
    failed.extend(invalid);
    json!({ "ok": failed.is_empty(), "saved": true, "bindings": bindings, "failed": failed })
}

pub fn reset_global_shortcut_bindings(ctx: &Arc<Ctx>) -> Value {
    if !set(ctx, "globalShortcutBindings", Value::Null) {
        return json!({ "ok": false, "saved": false, "bindings": get_global_shortcut_bindings(ctx), "failed": [] });
    }
    let bindings = default_global_shortcut_bindings();
    let failed = sync_global_shortcuts(ctx);
    json!({ "ok": failed.is_empty(), "saved": true, "bindings": bindings, "failed": failed })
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
    if ctx.global_shortcuts_suspended.load(Ordering::Relaxed) {
        return Vec::new();
    }
    update_overlay_tray_label(ctx);
    let want_media = get(ctx, "globalShortcuts").as_bool().unwrap_or(false);
    let bindings = get_global_shortcut_bindings(ctx);
    let mut registered = Vec::new();
    let mut failed = Vec::new();
    for action in GLOBAL_SHORTCUT_ACTIONS {
        if action != "overlay" && !want_media {
            continue;
        }
        let Some(entry) = bindings.get(action) else {
            continue;
        };
        match parse_shortcut_value(entry) {
            Ok(Some(shortcut)) => {
                if registered.contains(&shortcut) {
                    continue;
                }
                if action == "overlay" {
                    match gs.on_shortcut(shortcut, move |app, _, ev| {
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
                        Ok(()) => registered.push(shortcut),
                        Err(e) => failed.push(json!({ "action": action, "error": e.to_string() })),
                    }
                } else {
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
    fn unreadable_settings_are_locked_and_invalid_bytes_are_backed_up_before_recovery() {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("jeem-settings-test-{}-{ts}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("settings.json");
        assert_eq!(load_settings(&dir), json!({}));
        std::fs::create_dir(&path).unwrap();
        assert!(load_settings(&dir).is_null());
        std::fs::remove_dir(&path).unwrap();
        let raw = [0xfe, 0xff, 0x00, 0x01];
        std::fs::write(&path, raw).unwrap();
        assert_eq!(load_settings(&dir), json!({}));
        assert_eq!(std::fs::read(&path).unwrap(), raw);
        let backup = std::fs::read_dir(&dir).unwrap()
            .flatten().find(|f| f.file_name().to_string_lossy().ends_with(".bak")).unwrap();
        assert_eq!(std::fs::read(backup.path()).unwrap(), raw);
        std::fs::write(&path, br#"{"globalShortcuts":true}"#).unwrap();
        assert_eq!(load_settings(&dir), json!({"globalShortcuts":true}));
        std::fs::remove_file(backup.path()).unwrap();
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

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
        let overlay_default = parse_shortcut_value(&json!({
            "code": "KeyJ", "ctrl": true, "shift": false, "alt": true, "meta": false
        }))
        .unwrap()
        .unwrap();
        assert_eq!(overlay_default.key, Code::KeyJ);
        assert!(overlay_default.mods.contains(Modifiers::ALT));

        let unbound = parse_shortcut_value(&Value::Null).unwrap();
        assert!(unbound.is_none());
    }

    #[test]
    fn sanitize_rejects_unknown_or_unmodified_codes_and_preserves_null() {
        assert_eq!(sanitize_binding(&Value::Null), Some(Value::Null));
        assert!(sanitize_binding(&json!({ "code": "NotARealKey", "ctrl": true })).is_none());
        assert!(sanitize_binding(&json!({ "code": "KeyA" })).is_none());
        assert!(sanitize_binding(&json!({ "code": "Backquote", "shift": true })).is_none());

        let overlay_chord =
            sanitize_binding(&json!({ "code": "KeyJ", "ctrl": true, "alt": true })).unwrap();
        assert_eq!(overlay_chord["code"], "KeyJ");
        assert_eq!(overlay_chord["ctrl"], true);
        assert_eq!(overlay_chord["alt"], true);

        let defs = default_global_shortcut_bindings();
        assert_eq!(defs["overlay"]["code"], "KeyJ");
        assert_eq!(defs["overlay"]["ctrl"], true);
        assert_eq!(defs["overlay"]["alt"], true);
        assert_eq!(
            format_shortcut_label(&defs["overlay"]).as_deref(),
            Some("Ctrl+Alt+J")
        );
        assert_eq!(format_shortcut_label(&Value::Null), None);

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

    fn make_mon(
        name: &str,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        taskbar_bottom: u32,
        scale: f64,
    ) -> MonitorBox {
        MonitorBox {
            name: name.into(),
            pos: PhysicalPosition::new(x, y),
            size: PhysicalSize::new(w, h),
            work_pos: PhysicalPosition::new(x, y),
            work_size: PhysicalSize::new(w, h - taskbar_bottom),
            scale,
        }
    }

    #[test]
    fn multi_monitor_overlap_handles_maximized_negative_frames_and_left_monitors() {
        let mon_left = make_mon("Left-1080p", -1920, 0, 1920, 1080, 48, 1.0);
        let mon_main = make_mon("Main-1440p", 0, 0, 2560, 1440, 60, 1.25);
        let mon_right = make_mon("Right-4K", 2560, 0, 3840, 2160, 72, 1.5);
        let monitors = vec![mon_left.clone(), mon_main.clone(), mon_right.clone()];

        // Win32 maximized window on primary monitor has (-8, -8) frame bleeding into Left monitor,
        // yet overlap area must firmly resolve to Main-1440p.
        let picked_max = best_monitor_for_rect(&monitors, -8, -8, 2576, 1456).unwrap();
        assert_eq!(picked_max.name, "Main-1440p");

        // Overlay near right edge of Left monitor (-266, 16) must NOT bleed into Main monitor.
        let picked_left_ov = best_monitor_for_rect(&monitors, -266, 16, 250, 76).unwrap();
        assert_eq!(picked_left_ov.name, "Left-1080p");

        // Unplugged far-right monitor falls back to nearest connected monitor (Right-4K).
        let picked_unplugged = best_monitor_for_rect(&monitors, 7000, 200, 1280, 800).unwrap();
        assert_eq!(picked_unplugged.name, "Right-4K");
        assert!(!has_any_monitor_overlap(&monitors, 7000, 200, 1280, 800));
    }

    #[test]
    fn relocate_normal_snap_preserves_monitor_rescales_dpi_and_respects_work_area() {
        let mon_1 = make_mon("Mon1-150", 0, 0, 2560, 1440, 72, 1.5);
        let mon_2 = make_mon("Mon2-100", 2560, 0, 1920, 1080, 48, 1.0);
        let monitors = vec![mon_1.clone(), mon_2.clone()];

        // Stale saved geometry from Mon2 (100% DPI, 1280x800 at centered work area)
        // relocated onto Mon1 (150% DPI) when user opened & exited overlay on Mon1:
        let stale_mon2 = NormalWindowSnap {
            pos: PhysicalPosition::new(2560 + 320, 116),
            size: PhysicalSize::new(1280, 800),
            scale: 1.0,
            maximized: true,
            has_custom_rect: true,
            monitor_pos: Some(mon_2.pos),
            monitor_size: Some(mon_2.size),
        };
        let on_mon1 = relocate_normal_snap(&stale_mon2, &monitors, &mon_1);
        assert_eq!(on_mon1.monitor_pos, Some(mon_1.pos));
        assert_eq!(on_mon1.scale, 1.5);
        // Logical 1280x800 scaled to 150% DPI = 1920x1200 physical
        assert_eq!(on_mon1.size, PhysicalSize::new(1920, 1200));
        assert!(on_mon1.pos.x >= mon_1.work_pos.x);
        assert!(
            on_mon1.pos.x + on_mon1.size.width as i32
                <= mon_1.work_pos.x + mon_1.work_size.width as i32
        );
        assert!(
            on_mon1.pos.y + on_mon1.size.height as i32
                <= mon_1.work_pos.y + mon_1.work_size.height as i32
        );
        assert!(on_mon1.maximized);
    }

    #[test]
    fn overlay_pos_never_teleports_to_another_monitor_and_preserves_per_monitor_memory() {
        let mon_1 = make_mon("Mon1", 0, 0, 1920, 1080, 48, 1.0);
        let mon_2 = make_mon("Mon2", 1920, 0, 1920, 1080, 48, 1.0);
        let monitors = vec![mon_1.clone(), mon_2.clone()];

        // Legacy overlayPos was saved at top-right of Mon2 (x = 3840 - 250 - 16 = 3574, y = 16).
        // Opening overlay while Jeem is on Mon1 must keep it on Mon1 (top-right: 1654, 16), NOT Mon2!
        let legacy_st = json!({ "x": 3574, "y": 16, "w": 250, "h": 76 });
        let p_on_mon1 =
            resolve_overlay_pos_on_monitor(&legacy_st, &monitors, &mon_1, 250, 76).unwrap();
        assert_eq!(p_on_mon1, PhysicalPosition::new(1654, 16));

        // Explicit per-monitor entry on Mon1 (e.g. top-left at 24, 24) takes precedence on Mon1
        // while Mon2 retains its own top-right entry.
        let mut by_mon = Map::new();
        by_mon.insert(mon_1.key(), json!({ "x": 24, "y": 24, "w": 250, "h": 76 }));
        by_mon.insert(mon_2.key(), json!({ "x": 3574, "y": 16, "w": 250, "h": 76 }));
        let multi_st = json!({
            "x": 3574,
            "y": 16,
            "w": 250,
            "h": 76,
            "byMonitor": Value::Object(by_mon)
        });
        assert_eq!(
            resolve_overlay_pos_on_monitor(&multi_st, &monitors, &mon_1, 76, 76).unwrap(),
            PhysicalPosition::new(24, 24)
        );
        // Right-half anchor on Mon2 keeps right edge aligned when switching from full (250) to cover (76)
        assert_eq!(
            resolve_overlay_pos_on_monitor(&multi_st, &monitors, &mon_2, 76, 76).unwrap(),
            PhysicalPosition::new(3574 + 250 - 76, 16)
        );
    }
}
