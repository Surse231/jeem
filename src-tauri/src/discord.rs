// Discord Rich Presence over the local IPC named pipe. Needs your own Discord application id:
// set "discordClientId" in settings.json (or the JEEM_DISCORD_CLIENT_ID environment variable).
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::mpsc::{Sender, channel};
use tokio::sync::oneshot;

use crate::{Ctx, shell};

const MAX_IPC_FRAME_BYTES: usize = 256 * 1024;
const IPC_IO_TIMEOUT: Duration = Duration::from_secs(3);

enum Msg {
    Update(Value),
    Clear,
    SyncEnabled,
    Reconnect(oneshot::Sender<bool>),
}

struct Handle {
    tx: Mutex<Option<Sender<Msg>>>,
    enabled: AtomicBool,
    connected: Arc<AtomicBool>,
}

static HANDLE: OnceLock<Handle> = OnceLock::new();

fn handle() -> &'static Handle {
    HANDLE.get_or_init(|| Handle {
        tx: Mutex::new(None),
        enabled: AtomicBool::new(true),
        connected: Arc::new(AtomicBool::new(false)),
    })
}

fn frame(op: u32, payload: &Value) -> Vec<u8> {
    let body = payload.to_string().into_bytes();
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&op.to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

fn truncate_discord_str(v: &str, max_utf16: usize) -> String {
    let mut out = String::new();
    let mut units = 0usize;
    for c in v.chars() {
        let w = c.len_utf16();
        if units + w > max_utf16 {
            break;
        }
        units += w;
        out.push(c);
    }
    while out.chars().count() < 2 {
        out.push(' ');
    }
    out
}

fn activity(info: &Value) -> Value {
    let text = |k: &str, d: &str, cap: usize| {
        let v = info
            .get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(d);
        truncate_discord_str(v, cap)
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let start = info
        .get("startTimestamp")
        .and_then(Value::as_u64)
        .filter(|s| *s > 0)
        .unwrap_or(now);
    let artist_in_status = info.get("artistInStatus").and_then(Value::as_bool) != Some(false);
    let state_str = if artist_in_status {
        text("artist", "Unknown Artist", 120)
    } else {
        truncate_discord_str(&format!("by {}", text("artist", "Unknown Artist", 116)), 120)
    };
    let mut act = json!({
        "type": 2,
        "details": text("title", "Unknown Track", 120),
        "state": state_str,
        "timestamps": { "start": start },
        "instance": false
    });
    if let Some(t) = info
        .get("thumbnail")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| {
            !t.is_empty()
                && t.len() <= 256
                && (t.starts_with("https://")
                    || (!t.contains("://") && !t.starts_with("data:") && !t.starts_with('/')))
        })
    {
        act["assets"] = json!({ "large_image": t });
    }
    if let Some(d) = info
        .get("duration")
        .and_then(Value::as_f64)
        .filter(|d| d.is_finite() && *d > 0.0)
    {
        act["timestamps"]["end"] = json!(start + d.floor() as u64);
    }
    if let Some(u) = info
        .get("url")
        .and_then(Value::as_str)
        .filter(|u| u.starts_with("https://") && u.len() <= 512)
    {
        act["buttons"] = json!([{ "label": "Listen", "url": u }]);
    }
    if artist_in_status {
        act["status_display_type"] = json!(1);
    }
    act
}

fn client_id(ctx: &Ctx) -> Option<String> {
    std::env::var("JEEM_DISCORD_CLIENT_ID")
        .ok()
        .or_else(|| shell::get(ctx, "discordClientId").as_str().map(String::from))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[cfg(windows)]
mod imp {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};

    pub type Pipe = NamedPipeClient;

    async fn write_frame_timed(pipe: &mut Pipe, bytes: &[u8]) -> std::io::Result<()> {
        tokio::time::timeout(IPC_IO_TIMEOUT, async {
            pipe.write_all(bytes).await?;
            pipe.flush().await
        })
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "Discord IPC write timed out"))?
    }

    pub async fn read_frame(pipe: &mut Pipe) -> std::io::Result<Value> {
        for _ in 0..4 {
            let mut head = [0u8; 8];
            tokio::time::timeout(IPC_IO_TIMEOUT, pipe.read_exact(&mut head))
                .await
                .map_err(|_| {
                    std::io::Error::new(std::io::ErrorKind::TimedOut, "Discord IPC read timed out")
                })??;
            let op = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
            let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
            if op == 2 || op > 4 || len > MAX_IPC_FRAME_BYTES {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "Discord IPC closed or invalid frame",
                ));
            }
            let mut body = vec![0u8; len];
            if len > 0 {
                tokio::time::timeout(IPC_IO_TIMEOUT, pipe.read_exact(&mut body))
                    .await
                    .map_err(|_| {
                        std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            "Discord IPC body timed out",
                        )
                    })??;
            }
            let val = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
            if op == 3 {
                // Reply to Discord PING with PONG and continue reading our response frame.
                write_frame_timed(pipe, &frame(4, &val)).await?;
                continue;
            }
            if val.get("evt").and_then(Value::as_str) == Some("ERROR") {
                return Err(std::io::Error::other("Discord IPC returned ERROR event"));
            }
            return Ok(val);
        }
        Err(std::io::Error::other("Too many Discord IPC control frames"))
    }

    pub async fn connect(client_id: &str) -> Option<Pipe> {
        for i in 0..10 {
            let path = format!(r"\\.\pipe\discord-ipc-{i}");
            let Ok(mut pipe) = ClientOptions::new().open(&path) else {
                continue;
            };
            if write_frame_timed(&mut pipe, &frame(0, &json!({ "v": 1, "client_id": client_id })))
                .await
                .is_err()
            {
                continue;
            }
            if let Ok(resp) = read_frame(&mut pipe).await
                && resp.get("evt").and_then(Value::as_str) == Some("READY")
            {
                return Some(pipe);
            }
        }
        None
    }

    pub async fn ping(pipe: &mut Pipe) -> bool {
        write_frame_timed(pipe, &frame(3, &json!({}))).await.is_ok()
            && read_frame(pipe).await.is_ok()
    }

    pub async fn set_activity(pipe: &mut Pipe, act: Option<Value>) -> bool {
        let nonce = format!(
            "{:x}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        let payload = json!({
            "cmd": "SET_ACTIVITY",
            "args": { "pid": std::process::id(), "activity": act },
            "nonce": nonce
        });
        write_frame_timed(pipe, &frame(1, &payload)).await.is_ok()
            && read_frame(pipe).await.is_ok()
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub struct Pipe;
    pub async fn connect(_client_id: &str) -> Option<Pipe> {
        let _ = (MAX_IPC_FRAME_BYTES, IPC_IO_TIMEOUT, frame(0, &Value::Null));
        None
    }
    pub async fn ping(_pipe: &mut Pipe) -> bool {
        false
    }
    pub async fn set_activity(_pipe: &mut Pipe, _act: Option<Value>) -> bool {
        false
    }
}

fn apply_msg(
    msg: Msg,
    last: &mut Option<Value>,
    dirty: &mut bool,
    pipe: &mut Option<imp::Pipe>,
    connected: &AtomicBool,
    replies: &mut Vec<oneshot::Sender<bool>>,
) {
    match msg {
        Msg::Update(info) => {
            *last = Some(info);
            *dirty = true;
        }
        Msg::Clear => {
            if last.take().is_some() || pipe.is_some() {
                *dirty = true;
            }
        }
        Msg::SyncEnabled => {
            *dirty = true;
        }
        Msg::Reconnect(reply) => {
            replies.push(reply);
            *pipe = None;
            connected.store(false, Ordering::Relaxed);
            if last.is_some() {
                *dirty = true;
            }
        }
    }
}

fn ensure_task(ctx: &Arc<Ctx>) -> Sender<Msg> {
    let h = handle();
    let mut guard = h.tx.lock().unwrap();
    if let Some(tx) = guard.as_ref() {
        return tx.clone();
    }
    let (tx, mut rx) = channel::<Msg>(32);
    *guard = Some(tx.clone());
    let ctx = ctx.clone();
    let connected = h.connected.clone();
    tauri::async_runtime::spawn(async move {
        let mut pipe: Option<imp::Pipe> = None;
        let mut last: Option<Value> = None;
        let mut dirty = false;
        loop {
            let mut replies = Vec::new();
            match tokio::time::timeout(Duration::from_secs(15), rx.recv()).await {
                Ok(Some(first)) => {
                    apply_msg(first, &mut last, &mut dirty, &mut pipe, &connected, &mut replies);
                    while let Ok(next) = rx.try_recv() {
                        apply_msg(next, &mut last, &mut dirty, &mut pipe, &connected, &mut replies);
                    }
                }
                Ok(None) => break,
                Err(_) => {
                    // Periodic idle check: verify live pipe via PING or retry reconnect if track is active.
                    if handle().enabled.load(Ordering::Relaxed)
                        && !dirty
                        && let Some(p) = pipe.as_mut()
                        && !imp::ping(p).await
                    {
                        pipe = None;
                        connected.store(false, Ordering::Relaxed);
                    }
                }
            }
            let enabled = handle().enabled.load(Ordering::Relaxed);
            if !enabled {
                if let Some(mut p) = pipe.take() {
                    let _ = imp::set_activity(&mut p, None).await;
                }
                connected.store(false, Ordering::Relaxed);
                dirty = false;
                continue;
            }
            if pipe.is_none()
                && last.is_some()
                && let Some(id) = client_id(&ctx)
            {
                pipe = imp::connect(&id).await;
                let ok = pipe.is_some();
                connected.store(ok, Ordering::Relaxed);
                if ok {
                    dirty = true;
                }
            }
            if dirty
                && let Some(p) = pipe.as_mut()
            {
                let payload = last.as_ref().map(activity);
                if imp::set_activity(p, payload.clone()).await {
                    dirty = false;
                } else {
                    // Broken pipe: drop immediately and attempt a one-shot reconnect right away.
                    pipe = None;
                    connected.store(false, Ordering::Relaxed);
                    if last.is_some()
                        && let Some(id) = client_id(&ctx)
                        && let Some(mut new_pipe) = imp::connect(&id).await
                    {
                        if imp::set_activity(&mut new_pipe, payload).await {
                            connected.store(true, Ordering::Relaxed);
                            pipe = Some(new_pipe);
                            dirty = false;
                        } else {
                            connected.store(false, Ordering::Relaxed);
                        }
                    }
                }
            }
            for reply in replies {
                let _ = reply.send(last.is_some() && !dirty && connected.load(Ordering::Relaxed));
            }
        }
    });
    tx
}

pub fn update(ctx: &Arc<Ctx>, info: Value) {
    if info.is_object() {
        let _ = ensure_task(ctx).try_send(Msg::Update(info));
    }
}

pub fn clear(ctx: &Arc<Ctx>) {
    let _ = ensure_task(ctx).try_send(Msg::Clear);
}

pub fn set_enabled(ctx: &Arc<Ctx>, on: bool) {
    handle().enabled.store(on, Ordering::Relaxed);
    let _ = ensure_task(ctx).try_send(Msg::SyncEnabled);
}

pub async fn reconnect(ctx: &Arc<Ctx>) -> bool {
    let (reply, result) = oneshot::channel();
    if !enabled() || ensure_task(ctx).try_send(Msg::Reconnect(reply)).is_err() {
        return false;
    }
    matches!(tokio::time::timeout(IPC_IO_TIMEOUT * 2, result).await, Ok(Ok(true)))
}

pub fn enabled() -> bool {
    handle().enabled.load(Ordering::Relaxed)
}

pub fn connected() -> bool {
    handle().connected.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_clamps_utf16_length_and_filters_unsafe_thumbnails() {
        let long_artist = "A".repeat(200);
        let act = activity(&json!({
            "title": "X",
            "artist": long_artist,
            "artistInStatus": false,
            "thumbnail": "http://127.0.0.1:38472/x.png"
        }));
        assert_eq!(act["details"].as_str().unwrap(), "X ");
        assert!(act["state"].as_str().unwrap().encode_utf16().count() <= 120);
        assert!(act.get("assets").is_none());

        let safe_act = activity(&json!({
            "title": "Starlight",
            "artist": "Muse",
            "thumbnail": "https://i.ytimg.com/vi/abc/hqdefault.jpg"
        }));
        assert_eq!(
            safe_act["assets"]["large_image"].as_str(),
            Some("https://i.ytimg.com/vi/abc/hqdefault.jpg")
        );
    }
}
