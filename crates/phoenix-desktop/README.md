# phoenix-desktop

Desktop platform glue. App state is reached only through the `DesktopHost` trait (`host.rs`), which `phoenix-app` implements in `desktop_host.rs`.

- `host.rs`: `DesktopHost` (voice view for sound cues, notification click targets, tray state and commands, quit) and `VoiceView`.
- `notify/`: notification rules (`should_notify`, `show_message`, thread, event, stage, reminder and friend toasts), content, D-Bus toasts and the gateway hooks. `spawn::<H>` wires toast clicks to `H::open_notification`.
- `sounds/`: sound gates, playback, message sounds, and `watch` (voice cues, ringtones, push to talk) generic over `H: DesktopHost`.
- `tts.rs`: text to speech engine (gating, formatting, spd-say, recording for tests). The per-message glue reading app state stays in the app.
- `shortcuts.rs`: shortcut table, zoom steps, history, navigation helpers and the keyboard shortcuts help card.
- `shortcut_nav.rs`: keyboard navigation between channels, unreads, mentions and servers, history steps, copying the channel link, collapsing all categories and jumping to the voice channel's server, generic over `ShortcutNavHost: DeepLinkHost`.
- `escape.rs`: the Escape key stack (ordered `Step`s run through `EscapeHost: ShortcutNavHost`), unread ack on Escape, mark server read, and the quit and restart-for-update flow over `QuitHost`.
- `keymap.rs`: the shortcut actions, `bind_keys` for a key context, `bind_quit::<H>` wired to `DesktopHost::quit`, and the help, history, last server and main window state. The action handlers that act on app state stay in the app.
- `keybinds.rs`: custom keybinds behind `KeybindHost`: recording, held keys, the Linux portal and Windows hotkey sync, global events and `stroke_string`. What each action does stays in the app.
- `message_keys.rs`: focused message state, read aloud, message stepping, composer pass-through keys, server digits and `dispatch_global`.
- `tray.rs`: tray state feed and command dispatch generic over `H: DesktopHost`. `tray/linux.rs` is the StatusNotifierItem D-Bus item, menu and icons; `tray/windows.rs` is the notification area icon, its native menu, and hiding and showing the main window.
- `updater.rs`, `local_update.rs`: release check, install and changelog, with GPUI spawn helpers generic over the view type.
- `streamer.rs`: streamer mode. Detects OBS, XSplit and the other streaming tools from `/proc`, toggles the mode, and draws the Twitch notice bar, generic over `H: StreamerHost` (local prefs read and write).
- `deeplink/`, `autostart.rs`, `activation.rs`, `sound_assets.rs`: `discord://` links, login autostart, window activation, sound files from the local install.

Depends on phoenix-api, phoenix-backend, phoenix-base, phoenix-i18n, phoenix-model, phoenix-text, phoenix-theme, phoenix-voice and phoenix-voice-session. Used by phoenix-app.

Test: `cargo test -p phoenix-desktop`.
- `splash` and `diagnostics`: the startup splash window and the debug info report.
- `main_window.rs`: main window options (centered maximized bounds, minimum size, icon, client decorations).
- `deeplink::route`: deep link routing and retries behind `DeepLinkHost`.
