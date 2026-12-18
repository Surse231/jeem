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
    pub force: bool,
    pub ytdlp_done: bool,
    pub ffmpeg_done: bool,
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

const MIN_TOOL_BINARY_BYTES: u64 = 64 * 1024;

pub fn is_usable_binary(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() < MIN_TOOL_BINARY_BYTES {
        return false;
    }
    #[cfg(windows)]
    {
        let Ok(mut f) = std::fs::File::open(path) else {
            return false;
        };
        let mut hdr = [0u8; 2];
        if f.read_exact(&mut hdr).is_err() || hdr != *b"MZ" {
            return false;
        }
    }
    true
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
        if is_usable_binary(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Managed binary stored inside Jeem's own `data_dir/tools` directory.
pub fn managed_tool_path(ctx: &Ctx, name: &str) -> Option<PathBuf> {
    managed_tool_path_in_dir(&ctx.tools_dir, name)
}

fn managed_tool_path_in_dir(tools_dir: &Path, name: &str) -> Option<PathBuf> {
    let user_bin = tools_dir.join(format!("{name}.exe"));
    if is_usable_binary(&user_bin) {
        return Some(user_bin);
    }
    // Recover from an interrupted `yt-dlp -U` self-rename if a valid `.exe.old` was left behind.
    let old_bin = tools_dir.join(format!("{name}.exe.old"));
    if is_usable_binary(&old_bin) {
        if user_bin.exists() {
            let _ = std::fs::remove_file(&user_bin);
        }
        if std::fs::rename(&old_bin, &user_bin).is_ok() && is_usable_binary(&user_bin) {
            return Some(user_bin);
        }
        return Some(old_bin);
    }
    None
}

pub fn resolve_tool_path(ctx: &Ctx, name: &str) -> Option<PathBuf> {
    // 1. Managed binary in data_dir/tools takes top priority.
    if let Some(p) = managed_tool_path(ctx, name) {
        return Some(p);
    }
    // 2. Runtime fallback while managed tools are still downloading in the background:
    //    sidecar next to current_exe(), debug binaries/, or usable system PATH binary.
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        for cand in [
            exe_dir.join(format!("{name}.exe")),
            exe_dir.join(format!("{name}-x86_64-pc-windows-msvc.exe")),
        ] {
            if is_usable_binary(&cand) {
                return Some(cand);
            }
        }
    }
    #[cfg(debug_assertions)]
    {
        let dev_sidecar = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("binaries")
            .join(format!("{name}-x86_64-pc-windows-msvc.exe"));
        if is_usable_binary(&dev_sidecar) {
            return Some(dev_sidecar);
        }
    }
    // 3. System PATH fallback (must also be a valid non-stub binary).
    find_in_system_path(name)
}

pub fn tool_path(ctx: &Ctx, name: &str) -> PathBuf {
    resolve_tool_path(ctx, name).unwrap_or_else(|| PathBuf::from(name))
}

/// Checks whether Jeem's managed copy of `name` is installed and valid inside `data_dir/tools`.
/// Keeping this scoped to `data_dir/tools` guarantees first-run tool setup is never silently
/// skipped due to stale/broken binaries elsewhere on the machine.
pub fn installed(ctx: &Ctx, name: &str) -> bool {
    managed_tool_path(ctx, name).is_some()
}

pub fn status_from_parts(yt_disk: bool, ff_disk: bool, yt_fallback: bool, ff_fallback: bool, st: &ToolState) -> Value {
    let in_force_flow = st.force && matches!(st.status.as_str(), "downloading" | "error");
    let yt = if in_force_flow { st.ytdlp_done } else { yt_disk };
    let ff = if in_force_flow { st.ffmpeg_done } else { ff_disk };
    let step = if st.status == "downloading" && !st.tool.is_empty() {
        format!("downloading {}", st.tool)
    } else {
        String::new()
    };
    json!({
        "ytDlp": yt, "ytdlp": yt, "ffmpeg": ff,
        "ytDlpDisk": yt_disk, "ffmpegDisk": ff_disk,
        "ytDlpFallback": yt_fallback, "ffmpegFallback": ff_fallback,
        "force": st.force,
        "percent": st.percent, "step": step, "error": st.error,
        "progress": {
            "status": st.status,
            "tool": st.tool,
            "percent": st.percent,
            "error": st.error,
            "force": st.force
        },
        "ffmpegOptional": false, "ffmpegError": ""
    })
}

pub fn status(ctx: &Ctx) -> Value {
    let st = ctx.tool_state.lock().unwrap().clone();
    let yt_disk = installed(ctx, "yt-dlp");
    let ff_disk = installed(ctx, "ffmpeg");
    let yt_fb = yt_disk || resolve_tool_path(ctx, "yt-dlp").is_some();
    let ff_fb = ff_disk || resolve_tool_path(ctx, "ffmpeg").is_some();
    status_from_parts(yt_disk, ff_disk, yt_fb, ff_fb, &st)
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

fn cleanup_stale_temp_files(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let s = name.to_string_lossy();
        if s.ends_with(".replacing") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Replaces `to` with `from`, retrying transient locks and displacing an existing mapped `.exe`
/// on Windows if a running child process temporarily holds `to` open.
fn replace_binary_with_retry(from: &Path, to: &Path) -> Result<(), String> {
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
    if to.exists() {
        let fname = to.file_name().unwrap_or_default().to_string_lossy();
        let displaced = to.with_file_name(format!("{fname}.{}.replacing", std::process::id()));
        let _ = std::fs::remove_file(&displaced);
        if std::fs::rename(to, &displaced).is_ok() {
            match std::fs::rename(from, to) {
                Ok(()) => {
                    let _ = std::fs::remove_file(&displaced);
                    return Ok(());
                }
                Err(e) => {
                    last_err = e.to_string();
                    let _ = std::fs::rename(&displaced, to);
                }
            }
        }
    }
    Err(last_err)
}

fn extract_zip_archive(zip: &Path, tmp: &Path) -> Result<(), String> {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let tar_path = Path::new(&root).join("System32").join("tar.exe");
    if tar_path.is_file() {
        let mut cmd = command(&tar_path);
        cmd.arg("-xf").arg(zip).arg("-C").arg(tmp);
        if run_cmd(cmd).is_ok() {
            return Ok(());
        }
    }
    #[cfg(windows)]
    {
        let mut ps = command("powershell.exe");
        ps.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            "Add-Type -AssemblyName System.IO.Compression.FileSystem; [System.IO.Compression.ZipFile]::ExtractToDirectory($env:JEEM_ZIP, $env:JEEM_DEST)",
        ]);
        ps.env("JEEM_ZIP", zip);
        ps.env("JEEM_DEST", tmp);
        return run_cmd(ps).map(|_| ());
    }
    #[cfg(not(windows))]
    {
        Err("Failed to unpack archive".into())
    }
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
            if !busy && is_usable_binary(&user_ytdlp) && now.saturating_sub(last) >= YTDLP_UPDATE_EVERY_SECS {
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

/// Synchronously transitions `tool_state` into `"downloading"` (eliminating status poll races)
/// and spawns the background downloader. When `force` is true, both `yt-dlp` and `ffmpeg`
/// are freshly downloaded and replaced even if already installed.
pub fn start_install(ctx: Arc<Ctx>, force: bool) -> bool {
    let yt_ok = installed(&ctx, "yt-dlp");
    let ff_ok = installed(&ctx, "ffmpeg");
    let need_yt = force || !yt_ok;
    let need_ff = force || !ff_ok;
    {
        let mut st = ctx.tool_state.lock().unwrap();
        if st.status == "downloading" {
            return false;
        }
        if !need_yt && !need_ff {
            *st = ToolState {
                status: "ready".into(),
                percent: 100,
                ytdlp_done: true,
                ffmpeg_done: true,
                ..Default::default()
            };
            return false;
        }
        *st = ToolState {
            status: "downloading".into(),
            tool: if need_yt { "yt-dlp".into() } else { "ffmpeg".into() },
            percent: 0,
            error: String::new(),
            force,
            ytdlp_done: !need_yt,
            ffmpeg_done: !need_ff,
        };
    }
    tauri::async_runtime::spawn(run_install_task(ctx, force));
    true
}

async fn run_install_task(ctx: Arc<Ctx>, force: bool) {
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
    let result = install_inner(&ctx, force).await;
    match result {
        Ok(()) => set_state(&ctx, |s| {
            *s = ToolState {
                status: "ready".into(),
                percent: 100,
                ytdlp_done: true,
                ffmpeg_done: true,
                ..Default::default()
            };
        }),
        Err(e) => {
            crate::server::log_line(&ctx, &format!("tools install failed (force={force}): {e}"));
            set_state(&ctx, |s| {
                s.status = "error".into();
                s.error = e;
            });
        }
    }
}

async fn install_inner(ctx: &Arc<Ctx>, force: bool) -> Result<(), String> {
    let dir = ctx.tools_dir.clone();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    cleanup_stale_temp_files(&dir);

    let pid = std::process::id();
    if force || !installed(ctx, "yt-dlp") {
        set_state(ctx, |s| {
            s.tool = "yt-dlp".into();
            s.percent = 0;
        });
        let part = dir.join(format!("yt-dlp.{pid}.exe.part"));
        if let Err(e) = download(ctx, &YTDLP_SOURCES, &part, "yt-dlp").await {
            let _ = std::fs::remove_file(&part);
            return Err(format!("yt-dlp: {e}"));
        }
        if !is_usable_binary(&part) {
            let _ = std::fs::remove_file(&part);
            return Err("yt-dlp: Downloaded file is not a valid Windows executable".into());
        }
        if let Err(e) = replace_binary_with_retry(&part, &dir.join("yt-dlp.exe")) {
            let _ = std::fs::remove_file(&part);
            return Err(format!("yt-dlp: {e}"));
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        crate::shell::set(ctx, "ytdlpUpdatedAt", json!(now));
        set_state(ctx, |s| {
            s.ytdlp_done = true;
            s.percent = 100;
        });
    }

    if force || !installed(ctx, "ffmpeg") {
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
                extract_zip_archive(&zip, &tmp)?;
                let found = find_file(&tmp, "ffmpeg.exe").ok_or("ffmpeg.exe not found in the archive")?;
                if !is_usable_binary(&found) {
                    return Err("Extracted ffmpeg.exe is invalid or corrupted".into());
                }
                replace_binary_with_retry(&found, &dir2.join("ffmpeg.exe"))?;
                Ok(())
            })();
            let _ = std::fs::remove_dir_all(&tmp);
            let _ = std::fs::remove_file(&zip);
            res
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("ffmpeg: {e}"))?;
        set_state(ctx, |s| {
            s.ffmpeg_done = true;
            s.percent = 100;
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("jeem-tools-test-{label}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn usable_binary_rejects_empty_stub_and_non_pe_files() {
        let dir = unique_temp_dir("usable");
        let empty = dir.join("yt-dlp.exe");
        std::fs::write(&empty, b"").unwrap();
        assert!(!is_usable_binary(&empty));

        let small_mz = dir.join("small.exe");
        std::fs::write(&small_mz, b"MZtoo-small").unwrap();
        assert!(!is_usable_binary(&small_mz));

        let big_non_pe = dir.join("notpe.exe");
        std::fs::write(&big_non_pe, vec![b'X'; 70 * 1024]).unwrap();
        assert!(!is_usable_binary(&big_non_pe));

        let valid_pe = dir.join("valid.exe");
        let mut bytes = vec![0u8; 70 * 1024];
        bytes[0] = b'M';
        bytes[1] = b'Z';
        std::fs::write(&valid_pe, &bytes).unwrap();
        assert!(is_usable_binary(&valid_pe));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn managed_tool_recovers_valid_old_binary_over_corrupt_target() {
        let dir = unique_temp_dir("recover");
        let corrupt = dir.join("yt-dlp.exe");
        std::fs::write(&corrupt, b"").unwrap();
        assert!(managed_tool_path_in_dir(&dir, "yt-dlp").is_none());

        let old = dir.join("yt-dlp.exe.old");
        let mut bytes = vec![0u8; 70 * 1024];
        bytes[0] = b'M';
        bytes[1] = b'Z';
        std::fs::write(&old, &bytes).unwrap();

        let recovered = managed_tool_path_in_dir(&dir, "yt-dlp").expect("should recover .exe.old");
        assert_eq!(recovered, corrupt);
        assert!(is_usable_binary(&corrupt));
        assert!(!old.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replace_binary_overwrites_existing_executable_atomically() {
        let dir = unique_temp_dir("replace");
        let target = dir.join("ffmpeg.exe");
        let part = dir.join("ffmpeg.part");
        std::fs::write(&target, b"old-content").unwrap();
        std::fs::write(&part, b"new-content").unwrap();

        replace_binary_with_retry(&part, &target).expect("replace should succeed");
        assert!(!part.exists());
        assert_eq!(std::fs::read(&target).unwrap(), b"new-content");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn status_from_parts_masks_disk_flags_during_force_reinstall() {
        let downloading = ToolState {
            status: "downloading".into(),
            tool: "yt-dlp".into(),
            percent: 42,
            error: String::new(),
            force: true,
            ytdlp_done: false,
            ffmpeg_done: false,
        };
        let v = status_from_parts(true, true, true, true, &downloading);
        assert_eq!(v["ytDlp"], json!(false));
        assert_eq!(v["ffmpeg"], json!(false));
        assert_eq!(v["ytDlpDisk"], json!(true));
        assert_eq!(v["ffmpegDisk"], json!(true));
        assert_eq!(v["progress"]["status"], json!("downloading"));
        assert_eq!(v["percent"], json!(42));

        let step2 = ToolState {
            status: "downloading".into(),
            tool: "ffmpeg".into(),
            percent: 15,
            error: String::new(),
            force: true,
            ytdlp_done: true,
            ffmpeg_done: false,
        };
        let v2 = status_from_parts(true, true, true, true, &step2);
        assert_eq!(v2["ytDlp"], json!(true));
        assert_eq!(v2["ffmpeg"], json!(false));

        let done = ToolState {
            status: "ready".into(),
            percent: 100,
            ytdlp_done: true,
            ffmpeg_done: true,
            ..Default::default()
        };
        let v3 = status_from_parts(true, true, true, true, &done);
        assert_eq!(v3["ytDlp"], json!(true));
        assert_eq!(v3["ffmpeg"], json!(true));
    }
}
