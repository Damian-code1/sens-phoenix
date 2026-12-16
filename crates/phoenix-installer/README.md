# phoenix-installer

The Windows installer of Sen's Phoenix Client: one GPUI window on an acrylic backdrop, per user, without administrator rights.

- `payload.rs`: the client is appended to the installer as `gzip data`, its unpacked length, its packed length and the `PHXPACK1` mark. `uninstall.exe` is the same program without that tail.
- `setup.rs`: unpacks into `%LOCALAPPDATA%\Programs\Sens Phoenix Client`, writes the Desktop and Start menu shortcuts and the entry in Installed apps, and removes all of it again.
- `ui.rs`: the window.

`scripts/windows/build-installer.ps1` builds the client and the installer and joins them in `dist/`.
