use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::Ctx;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

struct ToolSource {
    url: &'static str,
    sha256_url: &'static str,
    sha256_filename: Option<&'static str>,
}

const YTDLP_SOURCES: [ToolSource; 1] = [ToolSource {
    url: "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe",
    sha256_url: "https://github.com/yt-dlp/yt-dlp/releases/latest/download/SHA2-256SUMS",
    sha256_filename: Some("yt-dlp.exe"),
}];

const FFMPEG_SOURCES: [ToolSource; 2] = [
    ToolSource {
        url: "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip",
        sha256_url: "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip.sha256",
        sha256_filename: None,
    },
    ToolSource {
        url: "https://github.com/BtbN/FFmpeg-Builds/releases/latest/download/ffmpeg-master-latest-win64-gpl.zip",
        sha256_url: "https://github.com/BtbN/FFmpeg-Builds/releases/latest/download/checksums.sha256",
        sha256_filename: Some("ffmpeg-master-latest-win64-gpl.zip"),
    },
];

#[derive(Default, Clone)]
pub struct ToolState {
    pub status: String,
    pub tool: String,
    pub percent: u32,
    pub error: String,
}

pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

pub fn ytdlp_command(ctx: &Ctx) -> Command {
    let mut cmd = command(tool_path(ctx, "yt-dlp"));
    cmd.arg("--ignore-config");
    if let Some(proxy) = crate::net::active_proxy_url(ctx) {
        cmd.args(["--proxy", &proxy]);
    }
    cmd
}

/// Terminates a child process and all of its descendants (e.g. PyInstaller inner `yt-dlp.exe` and `ffmpeg.exe`).
pub fn kill_process_tree(pid: u32) {
    #[cfg(windows)]
    {
        use std::process::Stdio;
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        let taskkill = Path::new(&root).join("System32").join("taskkill.exe");
        let prog = if taskkill.exists() {
            taskkill
        } else {
            PathBuf::from("taskkill.exe")
        };
        let mut tk = command(prog);
        tk.args(["/F", "/T", "/PID", &pid.to_string()]);
        let _ = tk
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
    }
}

pub fn run_cmd(cmd: Command) -> Result<String, String> {
    run_cmd_timeout(cmd, std::time::Duration::from_secs(90))
}

const MAX_TOOL_PIPE_BYTES: u64 = 32 * 1024 * 1024;

fn spawn_with_timeout(mut cmd: Command, timeout: std::time::Duration) -> Result<std::process::Output, String> {
    use std::process::Stdio;
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("Cannot start tool: {e}"))?;
    let pid = child.id();
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let out_handle = std::thread::spawn(move || {
        let mut b = Vec::new();
        if let Some(p) = out_pipe.take() {
            let _ = p.take(MAX_TOOL_PIPE_BYTES).read_to_end(&mut b);
        }
        b
    });
    let err_handle = std::thread::spawn(move || {
        let mut b = Vec::new();
        if let Some(p) = err_pipe.take() {
            let _ = p.take(MAX_TOOL_PIPE_BYTES).read_to_end(&mut b);
        }
        b
    });
    let started = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if started.elapsed() >= timeout {
                    kill_process_tree(pid);
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_handle.join();
                    let _ = err_handle.join();
                    return Err("Tool timed out".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(e) => {
                kill_process_tree(pid);
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_handle.join();
                let _ = err_handle.join();
                return Err(format!("Tool wait failed: {e}"));
            }
        }
    };
    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    Ok(std::process::Output { status, stdout, stderr })
}

pub fn run_cmd_timeout(cmd: Command, timeout: std::time::Duration) -> Result<String, String> {
    let out = spawn_with_timeout(cmd, timeout)?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let tail: Vec<&str> = err.lines().rev().take(4).collect();
        return Err(tail.into_iter().rev().collect::<Vec<_>>().join("\n"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn run_cmd_stderr_any(cmd: Command, timeout: std::time::Duration) -> Option<String> {
    let out = spawn_with_timeout(cmd, timeout).ok()?;
    Some(String::from_utf8_lossy(&out.stderr).to_string())
}

fn find_in_system_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let exe_name = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(&exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn resolve_tool_path(ctx: &Ctx, name: &str) -> Option<PathBuf> {
    // 1. User-updated binary in data_dir/tools takes top priority.
    let user_bin = ctx.tools_dir.join(format!("{name}.exe"));
    if user_bin.is_file() {
        return Some(user_bin);
    }
    // Recover from an interrupted `yt-dlp -U` self-rename if `.exe.old` was left behind.
    let old_bin = ctx.tools_dir.join(format!("{name}.exe.old"));
    if old_bin.is_file() {
        if std::fs::rename(&old_bin, &user_bin).is_ok() && user_bin.is_file() {
            return Some(user_bin);
        }
        return Some(old_bin);
    }
    // 2. Bundled Tauri sidecar next to current_exe() or dev-mode src-tauri/binaries/.
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        for cand in [
            exe_dir.join(format!("{name}.exe")),
            exe_dir.join(format!("{name}-x86_64-pc-windows-msvc.exe")),
        ] {
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let dev_sidecar = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("binaries")
        .join(format!("{name}-x86_64-pc-windows-msvc.exe"));
    if dev_sidecar.is_file() {
        return Some(dev_sidecar);
    }
    // 3. System PATH fallback.
    find_in_system_path(name)
}

pub fn tool_path(ctx: &Ctx, name: &str) -> PathBuf {
    resolve_tool_path(ctx, name).unwrap_or_else(|| PathBuf::from(name))
}

pub fn installed(ctx: &Ctx, name: &str) -> bool {
    resolve_tool_path(ctx, name).is_some()
}

pub fn status(ctx: &Ctx) -> Value {
    let st = ctx.tool_state.lock().unwrap().clone();
    let yt = installed(ctx, "yt-dlp");
    let ff = installed(ctx, "ffmpeg");
    let step = if st.status == "downloading" { format!("downloading {}", st.tool) } else { String::new() };
    json!({
        "ytDlp": yt, "ytdlp": yt, "ffmpeg": ff,
        "percent": st.percent, "step": step, "error": st.error,
        "progress": { "status": st.status, "tool": st.tool, "percent": st.percent, "error": st.error },
        "ffmpegOptional": false, "ffmpegError": ""
    })
}

fn set_state(ctx: &Ctx, f: impl FnOnce(&mut ToolState)) {
    f(&mut ctx.tool_state.lock().unwrap());
}

fn sha256_file_hex(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn parse_expected_sha256(text: &str, filename: Option<&str>) -> Option<String> {
    let is_sha = |s: &str| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit());
    match filename {
        Some(target) => {
            for line in text.lines() {
                let mut parts = line.split_whitespace();
                let Some(hash) = parts.next() else { continue };
                let Some(name) = parts.next() else { continue };
                let clean = name.trim_start_matches('*');
                if is_sha(hash) && (clean.eq_ignore_ascii_case(target) || clean.ends_with(&format!("/{target}"))) {
                    return Some(hash.to_ascii_lowercase());
                }
            }
            None
        }
        None => text
            .split_whitespace()
            .find(|tok| is_sha(tok))
            .map(|s| s.to_ascii_lowercase()),
    }
}

async fn verify_sha256(ctx: &Ctx, dest: &Path, src: &ToolSource) -> Result<(), String> {
    let resp = ctx
        .client
        .get(src.sha256_url)
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| format!("Checksum fetch failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Checksum fetch failed (HTTP {})", resp.status().as_u16()));
    }
    let body = resp.text().await.map_err(|e| format!("Checksum read failed: {e}"))?;
    let expected = parse_expected_sha256(&body, src.sha256_filename)
        .ok_or_else(|| "Could not parse expected SHA-256 checksum".to_string())?;
    let path = dest.to_path_buf();
    let actual = tauri::async_runtime::spawn_blocking(move || sha256_file_hex(&path))
        .await
        .map_err(|e| e.to_string())??;
    if actual != expected {
        return Err("Downloaded binary failed SHA-256 integrity verification".into());
    }
    Ok(())
}

async fn download(ctx: &Ctx, sources: &[ToolSource], dest: &Path, tool: &str) -> Result<(), String> {
    let mut last_err = String::from("No download source");
    for src in sources {
        match download_one(ctx, src.url, dest, tool).await {
            Ok(()) => match verify_sha256(ctx, dest, src).await {
                Ok(()) => return Ok(()),
                Err(e) => {
                    let _ = std::fs::remove_file(dest);
                    last_err = e;
                }
            },
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

const MAX_TOOL_DOWNLOAD_BYTES: u64 = 250 * 1024 * 1024;

async fn download_one(ctx: &Ctx, url: &str, dest: &Path, tool: &str) -> Result<(), String> {
    let mut resp = ctx.client.get(url).send().await.map_err(|e| format!("Network error: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Download failed (HTTP {})", resp.status().as_u16()));
    }
    let total = resp.content_length().unwrap_or(0);
    if total > MAX_TOOL_DOWNLOAD_BYTES {
        return Err("Tool archive exceeds size limit".into());
    }
    let mut file = std::fs::File::create(dest).map_err(|e| e.to_string())?;
    let mut got: u64 = 0;
    while let Some(chunk) = resp.chunk().await.map_err(|e| format!("Network error: {e}"))? {
        got += chunk.len() as u64;
        if got > MAX_TOOL_DOWNLOAD_BYTES {
            return Err("Tool archive exceeds size limit".into());
        }
        file.write_all(&chunk).map_err(|e| e.to_string())?;
        if let Some(quot) = (got * 100).checked_div(total) {
            let p = quot.min(100) as u32;
            set_state(ctx, |s| {
                s.tool = tool.to_string();
                s.percent = p;
            });
        }
    }
    file.flush().map_err(|e| e.to_string())?;
    Ok(())
}

fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let p = entry.path();
        if ft.is_dir() {
            if let Some(found) = find_file(&p, name) {
                return Some(found);
            }
        } else if ft.is_file() && p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name)) {
            return Some(p);
        }
    }
    None
}

fn rename_with_retry(from: &Path, to: &Path) -> Result<(), String> {
    let mut last_err = String::new();
    for attempt in 0..4 {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = e.to_string();
                if attempt < 3 {
                    std::thread::sleep(std::time::Duration::from_millis(150));
                }
            }
        }
    }
    Err(last_err)
}

const YTDLP_UPDATE_EVERY_SECS: u64 = 24 * 60 * 60;

pub fn spawn_ytdlp_updater(ctx: Arc<Ctx>) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(20)).await;
        loop {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let last = crate::shell::get(&ctx, "ytdlpUpdatedAt").as_u64().unwrap_or(0);
            let user_ytdlp = ctx.tools_dir.join("yt-dlp.exe");
            let busy = ctx.tool_state.lock().unwrap().status == "downloading";
            if !busy && user_ytdlp.is_file() && now.saturating_sub(last) >= YTDLP_UPDATE_EVERY_SECS {
                let ctx2 = ctx.clone();
                let res = tauri::async_runtime::spawn_blocking(move || {
                    let mut cmd = ytdlp_command(&ctx2);
                    cmd.arg("-U");
                    run_cmd(cmd)
                })
                .await;
                match res {
                    Ok(Ok(out)) => {
                        eprintln!("[jeem] yt-dlp update: {}", out.lines().last().unwrap_or("").trim());
                        crate::shell::set(&ctx, "ytdlpUpdatedAt", json!(now));
                    }
                    Ok(Err(e)) => eprintln!("[jeem] yt-dlp update failed: {e}"),
                    Err(e) => eprintln!("[jeem] yt-dlp update failed: {e}"),
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(60 * 60)).await;
        }
    });
}

pub async fn install(ctx: Arc<Ctx>) {
    {
        let mut st = ctx.tool_state.lock().unwrap();
        if st.status == "downloading" {
            return;
        }
        *st = ToolState { status: "downloading".into(), ..Default::default() };
    }
    struct ResetGuard(Arc<Ctx>);
    impl Drop for ResetGuard {
        fn drop(&mut self) {
            let mut st = self.0.tool_state.lock().unwrap();
            if st.status == "downloading" {
                st.status = "error".into();
                if st.error.is_empty() {
                    st.error = "Download interrupted".into();
                }
            }
        }
    }
    let _guard = ResetGuard(ctx.clone());
    let result = install_inner(&ctx).await;
    match result {
        Ok(()) => set_state(&ctx, |s| *s = ToolState { status: "ready".into(), percent: 100, ..Default::default() }),
        Err(e) => set_state(&ctx, |s| {
            s.status = "error".into();
            s.error = e;
        }),
    }
}

async fn install_inner(ctx: &Arc<Ctx>) -> Result<(), String> {
    let dir = ctx.tools_dir.clone();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    let pid = std::process::id();
    if !installed(ctx, "yt-dlp") {
        set_state(ctx, |s| {
            s.tool = "yt-dlp".into();
            s.percent = 0;
        });
        let part = dir.join(format!("yt-dlp.{pid}.exe.part"));
        if let Err(e) = download(ctx, &YTDLP_SOURCES, &part, "yt-dlp").await {
            let _ = std::fs::remove_file(&part);
            return Err(format!("yt-dlp: {e}"));
        }
        if let Err(e) = rename_with_retry(&part, &dir.join("yt-dlp.exe")) {
            let _ = std::fs::remove_file(&part);
            return Err(format!("yt-dlp: {e}"));
        }
    }

    if !installed(ctx, "ffmpeg") {
        set_state(ctx, |s| {
            s.tool = "ffmpeg".into();
            s.percent = 0;
        });
        let zip = dir.join(format!("ffmpeg.{pid}.zip.part"));
        if let Err(e) = download(ctx, &FFMPEG_SOURCES, &zip, "ffmpeg").await {
            let _ = std::fs::remove_file(&zip);
            return Err(format!("ffmpeg: {e}"));
        }
        let dir2 = dir.clone();
        tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
            let tmp = dir2.join(format!("ffmpeg-unpack-{pid}"));
            let _ = std::fs::remove_dir_all(&tmp);
            let res = (|| -> Result<(), String> {
                std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
                let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
                let mut cmd = command(Path::new(&root).join("System32").join("tar.exe"));
                cmd.arg("-xf").arg(&zip).arg("-C").arg(&tmp);
                run_cmd(cmd)?;
                let found = find_file(&tmp, "ffmpeg.exe").ok_or("ffmpeg.exe not found in the archive")?;
                rename_with_retry(&found, &dir2.join("ffmpeg.exe"))?;
                Ok(())
            })();
            let _ = std::fs::remove_dir_all(&tmp);
            let _ = std::fs::remove_file(&zip);
            res
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("ffmpeg: {e}"))?;
    }
    Ok(())
}
