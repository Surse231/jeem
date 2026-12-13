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
