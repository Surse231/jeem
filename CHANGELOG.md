# Jeem 0.7.4

- Improved recovery from playback errors and queue handling.
- Improved offline downloads and local library scanning.
- Improved music import from links and filtering in collections.

---

# Jeem 0.7.3

- Added a sleep timer with gradual fade-out and improved playback, volume, and shortcut controls.
- Added profile backup and restore with .rfacc files and improved Google Drive profile sync.
- Improved playlist editing and sorting, service icons, and music source selection.
- Refined settings, track banner effects, and profile dialogs.

---

# Jeem 0.7.2

## Playlist streaming & DRM error fix, accurate queue matching & localized OTA notes

- Fixed `ERROR: [DRM] The requested site is known to use DRM protection` when playing or downloading tracks from **Search → Playlists** and Deezer imports: catalog URLs (`deezer.com`, `spotify.com`, `music.apple.com`, `music.yandex.*`, etc.) are never passed directly to `yt-dlp` and instead resolve seamlessly via YouTube Music / YouTube metadata matching.
- Added automatic startup self-healing for previously saved Favorites, Playlists, and History items that contained legacy catalog URLs, plus proper filtering of 11-character `dz-` / `ym-` / `am-` catalog IDs.
- Improved playlist track matching and search resilience: removed unverified top-1 search overwrites during next-track preloading, added exact matching for `Artist - Title` YouTube uploads on label channels, added YouTube Music public playlists fallback when Deezer playlist search is unreachable, and preserved track album tags inside public playlist views.
- Localized in-app OTA update release notes and stream error messages to match each user's selected UI language.

---

# Jeem 0.7.1

## Community profile banners & automatic profile media sync

- Added custom profile banners across **Community**: opening any friend's or listener's profile now displays their profile banner with safe WebP/JPEG validation and automatic fallback to the Jeem wave header.
- Removed manual upload checkboxes in **Community → My profile** and onboarding: your local Jeem profile avatar and banner now sync automatically to your cloud profile on startup, when creating a profile, and whenever you update or reset them in your Jeem profile.
- Updated **My profile** in Community with a full-bleed hero banner preview matching friend profile cards.

---

# Jeem 0.7.0

## Multi-monitor, floating disc overlay & custom overlay shortcuts

- Added multi-monitor and per-monitor DPI support for the main window, mini-player, and player overlay: exiting overlay or mini-player restores the window onto the active monitor (including maximized state, taskbar `work_area` bounds, per-monitor `byMonitor` position memory, `Win+Shift+Left/Right` tracking, and automatic HiDPI canvas redraws).
- Made **Cover only** overlay mode a borderless floating spinning disc using per-pixel WebView2 and DWM DirectComposition transparency without the dark square card, Windows 11 border, or rectangular drop shadow while keeping click-through (`WS_EX_LAYERED | WS_EX_TRANSPARENT`).
- Added rebindable **Player Overlay** shortcuts in both **In-app** (`O` by default) and **Global (background)** (`Ctrl + Alt + J` by default, always active so click-through overlay can always be toggled) with live shortcut badge updates across settings, tooltips, and the system tray menu.

## Lightweight installer, component manager & window controls

- Removed bundled stale `externalBin` sidecars from the installer (reducing installer size back from ~56 MB to ~4.4 MB) so fresh `yt-dlp` and `ffmpeg` binaries are automatically downloaded and auto-updated in `%LOCALAPPDATA%\com.jeem.app\tools`.
- Reworked **Settings → Files & Cache → Required components** with per-tool status (`yt-dlp` and `ffmpeg`), cold-start retry, PE header verification, manual **Download / Reinstall** (`?force=1`), and an **Open folder** button.
- Fixed the top-right close (`✕`) button across first-run and upgraded profiles: changed implicit `trayOnClose` fallback to `false`, delegated window controls early in `<head>` with synchronous storage flush, made `welcome.html` font loading non-blocking with a full corner `46×46` hit zone, and fixed non-English `applyI18n` settings recursion.

## Search scrolling, modals & Community

- Upgraded horizontal playlist and album shelves in Search to match Home page scrolling: 1:1 pointer drag with momentum glide, accumulated wheel impulse via `requestAnimationFrame`, `‹ / ›` header navigation arrows, and wheel scrolling from anywhere inside opened search playlists.
- Fixed the avatar crop and zoom editor opening behind the **Edit Profile** dialog with automatic nested-modal `z-index` stacking and topmost-modal `Esc` / focus handling.
- Refined sequential `#0`, `#1`, `#2…` friend codes in Community (`jeem.people_code_seq` starting at `0`, clean search placeholder, preserved existing single-character nicknames) and added an owner-only (`#0`) **Jeem Overview** analytics tab.

---

# Jeem 0.6.9

## Hotfix: Sidebar & player bar UI

- Fixed a v0.6.8 layout regression where legacy saved sidebar widths (`260`/`288`) activated the retired expanded-sidebar state, widening the left rail into an empty panel with dark unstyled labels and hiding the **Liked songs** and **Settings** navigation items.
- Fixed the player timeline progress bar disappearing when restoring a paused session on startup or resizing the window while paused.

---

# Jeem 0.6.8

## Wave Home & Recommendations v2

- Added the Wave Home experience with an interactive cursor-reactive visualizer, hold-to-tune mood selector, and independent persistent queues for **For you**, **Discoveries**, and time-of-day mixes (**Morning**, **Day**, **Evening**, **Night**) with automatic 05:00 handoff.
- Rebuilt the recommendation engine (`rank.rs` & `vibe.rs`) with 6 parallel radio slots, composite multi-signal scoring, greedy MMR artist/source diversification, negative track feedback filtering, automatic alt-version suppression (*sped up*, *slowed*, *nightcore*, *8D*, *karaoke*), and dual-catalog matching for **Listened to alongside**.
- Added **Trending** charts, **New Releases** shelves, horizontal drag-to-scroll rails, and session-aware background taste updates without UI flicker.

## Community moderation & profiles

- Added sequential `#0` public user codes and direct `#code` search alongside legacy friend codes.
- Added client- and database-level nickname moderation blocking impersonation/homoglyphs, URLs/handles, and RU/EN profanity, plus accidental account exit confirmation and strict sanitization for shared peer tracks.

## Audio engine, downloads & bundled tools

- Fixed crossfade tail volume/mute desynchronization, Volume Normalizer compressor makeup gain balance, `AudioContext` interruption recovery, and audio output device routing (`setSinkId`).
- Added direct track downloads from streaming catalogs (including SoundCloud HLS streams and long DJ mixes/podcasts), bundled `yt-dlp` and `ffmpeg` sidecar binaries, and reliable child process-tree cleanup on Windows.

## Security, sync & UI polish

- Hardened local IPC/HTTP security: single-use bootstrap auth exchange, isolated media session cookies, DNS-pinned SSRF protection across HTTP redirects and authenticated SOCKS5 proxy bridges, DPAPI secret storage, and atomic SHA-256 verified file writes.
- Hardened Google Drive Sync against empty-library overwrites, fixed Cyrillic/Unicode artist blocking, preserved custom synced LRC timestamps, and improved Last.fm, Spotify, Apple Music, VK, Yandex Music, and Discord Rich Presence reliability.
- Restored sidebar drag-resizing and alphabetical playlist/track sorting, kept frameless window controls clickable above open modals, polished light theme contrast across all UI styles, and completed missing Russian translations.

---

# Jeem 0.6.7

## Community redesign & friend profiles

- Redesigned the Community screen with cleaner typography, concentric card surfaces, segmented navigation, ranked badges, and full support for dark/light themes and all Jeem UI styles (`flow`, `glass`, `minimal`, `studio`).
- Fixed visual bugs including primary button hover contrast, leaderboard self-row alignment, header refresh icon rendering, and error screen layout.
- Added full friend profiles: click any friend or leaderboard user to view their profile banner, listening stats, streak, "Now playing" indicator, favorite track, top 5 artists (opens artist page), top 5 tracks, and recent plays (click to play directly in Jeem).
- Added opt-in "Show musical showcase to friends" privacy toggle, client-side caching, throttled showcase sync, and database indexes built for 1000+ users.
- Temporarily removed Community chat and background message polling.

## Performance, proxy & reliability

- Added WebView2 low-memory mode and background suspension on Windows when minimized or hidden.
- Added HTTP/HTTPS/SOCKS5 proxy management with SSRF-safe redirect handling and safer tool/yt-dlp invocation.
- Improved welcome flow, crossfade defaults, YouTube Music handling, and local library behavior.

---

# Jeem 0.6.6

## Custom keyboard shortcuts

- Rebind any in-app shortcut (17 actions) or global background hotkey (10 actions) to any key or modifier combination (`Ctrl`, `Alt`, `Shift`, `Win`/`Cmd`), including function keys, Numpad, navigation keys, and layout-independent letter keys.
- Live modifier preview while recording, `Esc` to cancel without closing the modal, automatic conflict reassignment, per-row clear/reset buttons, and full reset to defaults.
- Quick access from **Settings → General → Window & System** as well as **About**, with global shortcuts safely suspended during capture and synced immediately to Windows.

## Offline library & playlist imports

- Added a setting to toggle automatic offline saving for liked tracks.
- Improved playlist import reliability with gzip response decoding, short-link expansion (`spotify.link`, `spoti.fi`, `deezer.page.link`), Apple Music and Yandex Music routing, Spotify `/items` fallback, longer timeouts, and localized error messages.

---

# Jeem 0.6.5 · The Community Update

## Community

- Create a cloud profile with a nickname and optional photo. Find friends by name or copy your public code with one click.
- Accept invitations to start a private chat. Removing a friend closes access to the conversation for both people.
- Join the monthly and all-time charts. Rankings use listening time and display the number of plays. A play counts after 30 seconds. Participation is off by default.

Keep a separate copy of your private recovery key. It grants access to your profile and chats. Only share the short public friend code. Windows protects the saved recovery key with DPAPI. If you used the preview, Jeem migrates the saved key on first access.

Community uses Supabase. The service stores messages and friend relationships. Messages are not end-to-end encrypted. The charts receive listening time and play counts without track names. Leaving the charts hides existing totals and stops new reports.

## Music and library

- Explore a single home page with an interactive Wave and continuous personal mixes.
- Review favorite artists, recent plays and listening statistics on your local profile.
- Sort favorites by addition date or original order. Pinned tracks stay first and Jeem remembers your selection.
- Scroll through large libraries with row heights that adapt to the layout.
- Give feedback on any song from the player. Open audio controls next to volume.
- Adjust audio with wave-shaped sliders and open lyrics with the current line already in position.
- Previously saved artwork, title and lyrics edits remain available. Their editors have been removed from the interface.

## Reliability and security

- Reuse prepared audio streams and refresh upcoming links before they expire.
- Keep the now-playing resize handle behind the audio panel.
- Check local IPC requests before reading the body and limit session headers to the local API.
- Update the Windows build's JSON, URL and cookie dependencies.
