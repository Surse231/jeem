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
