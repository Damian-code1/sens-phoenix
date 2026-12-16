use std::{
    cell::RefCell,
    collections::HashMap,
    sync::atomic::{AtomicIsize, Ordering},
    time::Duration,
};

use futures::channel::mpsc;
use gpui::{AnyWindowHandle, App, Window};
use image::{Rgba, RgbaImage};
use parking_lot::Mutex;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use ::windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{
                NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
                Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW, GetCursorPos,
                GetMessageW, GetSystemMetrics, HICON, IsWindowVisible, KillTimer, LR_DEFAULTCOLOR, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG,
                PostMessageW, RegisterClassW, RegisterWindowMessageW, SM_CXSMICON, SW_HIDE, SW_SHOW, SetForegroundWindow, SetTimer, ShowWindowAsync,
                TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WINDOW_EX_STYLE, WM_APP, WM_CONTEXTMENU,
                WM_NULL, WM_TIMER, WM_USER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
            },
        },
    },
    core::{HSTRING, PCWSTR, w},
};

use super::*;

const TOOLTIP: &str = "Discord Phoenix";
const ICON_ID: u32 = 1;
const WM_TRAY: u32 = WM_APP + 1;
const WM_STATE: u32 = WM_APP + 2;
const NIN_SELECT: u32 = WM_USER;
const NIN_KEYSELECT: u32 = WM_USER + 1;
const RETRY_TIMER: usize = 1;
const RETRY_MS: u32 = 2000;
const ICON_VERSION: u32 = 0x0003_0000;
const SHOW_STEP: Duration = Duration::from_millis(10);
const SHOW_STEPS: u32 = 50;

static OWNER: AtomicIsize = AtomicIsize::new(0);
static LATEST: Mutex<Option<TrayState>> = Mutex::new(None);

struct Tray {
    tx: mpsc::UnboundedSender<Cmd>,
    labels: Labels,
    icons: HashMap<&'static str, HICON>,
    state: TrayState,
    taskbar_created: u32,
}

thread_local! {
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Dot,
    Slash,
    Cross,
}

fn badge(name: &str) -> Option<([u8; 3], Mark)> {
    match name {
        "tray-unread" => Some(([242, 63, 67], Mark::Dot)),
        "tray-connected" => Some(([36, 128, 70], Mark::Dot)),
        "tray-speaking" => Some(([67, 226, 126], Mark::Dot)),
        "tray-muted" => Some(([218, 55, 60], Mark::Slash)),
        "tray-deafened" => Some(([218, 55, 60], Mark::Cross)),
        _ => None,
    }
}

const SAMPLES: u32 = 4;

pub fn icon_image(name: &str, size: u32) -> Option<RgbaImage> {
    let base = image::load_from_memory_with_format(crate::WINDOW_ICON_PNG, image::ImageFormat::Png).ok()?.to_rgba8();
    let mut img = image::imageops::resize(&base, size, size, image::imageops::FilterType::Lanczos3);
    let Some((color, mark)) = badge(name) else { return Some(img) };
    let (center, radius, gap, stroke) = (0.71, 0.29, 0.07, 0.055);
    for (x, y, px) in img.enumerate_pixels_mut() {
        let (mut cleared, mut filled, mut white) = (0u32, 0u32, 0u32);
        for i in 0..SAMPLES * SAMPLES {
            let at = |p: u32, s: u32| (f64::from(p) + (f64::from(s) + 0.5) / f64::from(SAMPLES)) / f64::from(size) - center;
            let (dx, dy) = (at(x, i % SAMPLES), at(y, i / SAMPLES));
            let d = dx.hypot(dy);
            cleared += u32::from(d < radius + gap);
            if d >= radius {
                continue;
            }
            let inside = d < radius * 0.68;
            let rising = (dx + dy).abs() < stroke * std::f64::consts::SQRT_2;
            let falling = (dx - dy).abs() < stroke * std::f64::consts::SQRT_2;
            if inside && (mark != Mark::Dot && rising || mark == Mark::Cross && falling) {
                white += 1;
            } else {
                filled += 1;
            }
        }
        if cleared == 0 {
            continue;
        }
        let total = f64::from(SAMPLES * SAMPLES);
        let kept = f64::from(px[3]) / 255. * (1. - f64::from(cleared) / total);
        let (fill, mark) = (f64::from(filled) / total, f64::from(white) / total);
        let alpha = kept + fill + mark;
        if alpha <= 0. {
            *px = Rgba([0; 4]);
            continue;
        }
        let mix = |c: usize| ((f64::from(px[c]) * kept + f64::from(color[c]) * fill + 255. * mark) / alpha).round() as u8;
        *px = Rgba([mix(0), mix(1), mix(2), (alpha * 255.).round().min(255.) as u8]);
    }
    Some(img)
}

fn load_icon(name: &str, size: u32) -> Option<HICON> {
    let mut png = std::io::Cursor::new(Vec::new());
    icon_image(name, size)?.write_to(&mut png, image::ImageFormat::Png).ok()?;
    // SAFETY: the buffer holds a complete PNG icon image and outlives the call, which copies it.
    unsafe { CreateIconFromResourceEx(png.get_ref(), true, ICON_VERSION, size as i32, size as i32, LR_DEFAULTCOLOR) }
        .inspect_err(|e| tracing::warn!(error = %e, name, "tray icon image refused"))
        .ok()
}

fn load_icons() -> HashMap<&'static str, HICON> {
    // SAFETY: reads a system metric, without any pointer.
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 256) as u32;
    ICON_NAMES.iter().filter_map(|&n| Some((n, load_icon(n, size)?))).collect()
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: ICON_ID, ..Default::default() }
}

fn filled(hwnd: HWND, tray: &Tray) -> NOTIFYICONDATAW {
    let mut d = data(hwnd);
    d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    d.uCallbackMessage = WM_TRAY;
    d.hIcon = tray.icons.get(tray.state.icon()).or_else(|| tray.icons.get("tray")).copied().unwrap_or_default();
    let tip = tooltip(tray.state.count);
    for (to, from) in d.szTip.iter_mut().zip(tip.encode_utf16().take(127)) {
        *to = from;
    }
    d
}

fn tooltip(count: u32) -> String {
    if count == 0 { TOOLTIP.to_owned() } else { format!("{TOOLTIP} ({count})") }
}

fn add(hwnd: HWND) {
    let Some(mut d) = TRAY.with_borrow(|t| t.as_ref().map(|t| filled(hwnd, t))) else { return };
    // SAFETY: `d` is a fully initialised structure of the size it declares and `hwnd` is this thread's live window.
    let added = unsafe { Shell_NotifyIconW(NIM_ADD, &d).as_bool() || Shell_NotifyIconW(NIM_MODIFY, &d).as_bool() };
    RUNNING.store(added, Ordering::Relaxed);
    // SAFETY: same structure, and the timer belongs to this thread's live window.
    unsafe {
        if added {
            d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
            let _ = KillTimer(Some(hwnd), RETRY_TIMER);
        } else {
            SetTimer(Some(hwnd), RETRY_TIMER, RETRY_MS, None);
        }
    }
}

fn update(hwnd: HWND) {
    let Some(next) = *LATEST.lock() else { return };
    let d = TRAY.with_borrow_mut(|t| {
        let t = t.as_mut()?;
        let visible = t.state.icon() != next.icon() || t.state.count != next.count;
        t.state = next;
        visible.then(|| filled(hwnd, t))
    });
    if let Some(d) = d
        && running()
    {
        // SAFETY: `d` is a fully initialised structure of the size it declares.
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) };
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Entry {
    Separator,
    Item { id: i32, label: String, checked: bool, enabled: bool },
}

fn entries(s: &TrayState, l: &Labels) -> Vec<Entry> {
    let item = |id, label: &str, checked, enabled| Entry::Item { id, label: label.replace('&', "&&"), checked, enabled };
    let named = |m: MuteLabel| match m {
        MuteLabel::Mute => &l.mute,
        MuteLabel::Suppressed => &l.suppressed,
        MuteLabel::ServerMuted => &l.server_muted,
        MuteLabel::Deafen => &l.deafen,
        MuteLabel::ServerDeafened => &l.server_deafened,
    };
    menu_ids(s)
        .into_iter()
        .map(|id| match id {
            ID_OPEN => item(id, &l.open, false, true),
            ID_MUTE => {
                let (label, enabled) = mute_item(s);
                item(id, named(label), s.muted || s.server_mute || s.suppress, enabled)
            }
            ID_DEAFEN => {
                let (label, enabled) = deafen_item(s);
                item(id, named(label), s.deafened || s.server_deaf, enabled)
            }
            ID_VOICE_SETTINGS => item(id, &l.voice_settings, false, true),
            ID_UPDATES => item(id, &l.check_updates, false, true),
            ID_ACK => item(id, &l.acknowledgements, false, true),
            ID_QUIT => item(id, &l.quit, false, true),
            _ => Entry::Separator,
        })
        .collect()
}

fn send(cmd: Cmd) {
    TRAY.with_borrow(|t| {
        if let Some(t) = t {
            let _ = t.tx.unbounded_send(cmd);
        }
    });
}

fn open_menu(hwnd: HWND) {
    let list = TRAY.with_borrow(|t| t.as_ref().map(|t| entries(&t.state, &t.labels))).unwrap_or_default();
    // SAFETY: the menu is created, filled, shown and destroyed here on the thread that owns `hwnd`, and every label outlives its call.
    let picked = unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        for e in &list {
            let _ = match e {
                Entry::Separator => AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()),
                Entry::Item { id, label, checked, enabled } => {
                    let mut flags = MF_STRING;
                    if *checked {
                        flags |= MF_CHECKED;
                    }
                    if !enabled {
                        flags |= MF_GRAYED;
                    }
                    AppendMenuW(menu, flags, *id as usize, &HSTRING::from(label.as_str()))
                }
            };
        }
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let _ = SetForegroundWindow(hwnd);
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, at.x, at.y, None, hwnd, None);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        picked.0
    };
    if let Some(cmd) = command(picked) {
        send(cmd);
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => match lparam.0 as u32 & 0xFFFF {
            NIN_SELECT | NIN_KEYSELECT => send(Cmd::Open),
            WM_CONTEXTMENU => open_menu(hwnd),
            _ => {}
        },
        WM_STATE => update(hwnd),
        WM_TIMER if wparam.0 == RETRY_TIMER => add(hwnd),
        m if m != 0 && TRAY.with(|t| t.try_borrow().is_ok_and(|t| t.as_ref().is_some_and(|t| t.taskbar_created == m))) => add(hwnd),
        // SAFETY: forwards the message exactly as it was received.
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
}

fn run(tx: mpsc::UnboundedSender<Cmd>, labels: Labels) -> ::windows::core::Result<()> {
    let class = w!("PhoenixTrayWindow");
    // SAFETY: the class name is static, the window is created and pumped on this thread, and `procedure` has the required signature.
    unsafe {
        let instance = HINSTANCE::from(GetModuleHandleW(None)?);
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: instance, lpszClassName: class, ..Default::default() });
        let style: WINDOW_EX_STYLE = WS_EX_TOOLWINDOW;
        let hwnd = CreateWindowExW(style, class, w!("Discord Phoenix tray"), WS_POPUP, 0, 0, 0, 0, None, None, Some(instance), None)?;
        TRAY.set(Some(Tray { tx, labels, icons: load_icons(), state: LATEST.lock().unwrap_or_default(), taskbar_created }));
        OWNER.store(hwnd.0 as isize, Ordering::Release);
        add(hwnd);
        update(hwnd);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

fn owner() -> Option<HWND> {
    let h = OWNER.load(Ordering::Acquire);
    (h != 0).then_some(HWND(h as *mut _))
}

pub(super) fn start(tx: mpsc::UnboundedSender<Cmd>, labels: Labels) -> Option<Push> {
    std::thread::Builder::new()
        .name("phoenix-tray".into())
        .spawn(move || {
            if let Err(e) = run(tx, labels) {
                tracing::warn!("tray icon unavailable: {e}");
            }
            RUNNING.store(false, Ordering::Relaxed);
        })
        .ok()?;
    Some(Box::new(|st| {
        *LATEST.lock() = Some(st);
        if let Some(h) = owner() {
            // SAFETY: posting carries no pointer, and a stale handle only makes the call fail.
            let _ = unsafe { PostMessageW(Some(h), WM_STATE, WPARAM(0), LPARAM(0)) };
        }
    }))
}

pub(super) fn remove() {
    RUNNING.store(false, Ordering::Relaxed);
    if let Some(h) = owner() {
        // SAFETY: the structure is initialised and names the icon by window and id, which any thread may delete.
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &data(h)) };
    }
}

fn handle_of(window: &Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut _)),
        _ => None,
    }
}

pub(super) fn hide(window: &Window) {
    if let Some(h) = handle_of(window) {
        // SAFETY: `h` is the live handle of `window`.
        let _ = unsafe { ShowWindowAsync(h, SW_HIDE) };
    }
}

fn shown(h: HWND) -> bool {
    // SAFETY: only queries the state of a window handle.
    unsafe { IsWindowVisible(h).as_bool() }
}

pub(super) fn show(main: AnyWindowHandle, cx: &mut App) {
    let Ok(Some(h)) = main.update(cx, |_, window, _| handle_of(window)) else { return };
    if !shown(h) {
        // SAFETY: `h` is the live handle of the main window.
        let _ = unsafe { ShowWindowAsync(h, SW_SHOW) };
    }
    let h = h.0 as isize;
    cx.spawn(async move |cx| {
        for _ in 0..SHOW_STEPS {
            if shown(HWND(h as *mut _)) {
                break;
            }
            cx.background_executor().timer(SHOW_STEP).await;
        }
        let _ = main.update(cx, |_, window, _| {
            window.activate_window();
            window.refresh();
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels() -> Labels {
        Labels {
            open: "Open".into(),
            mute: "Mute".into(),
            deafen: "Deafen".into(),
            suppressed: "Suppressed".into(),
            server_muted: "Server Muted".into(),
            server_deafened: "Server Deafened".into(),
            voice_settings: "Voice & Video".into(),
            check_updates: "Updates".into(),
            acknowledgements: "Ack".into(),
            quit: "Quit".into(),
        }
    }

    #[test]
    fn every_state_has_its_own_icon_at_every_tray_size() {
        for size in [16, 20, 24, 32] {
            let images: Vec<_> = ICON_NAMES.iter().map(|n| icon_image(n, size).expect("icon")).collect();
            for (i, a) in images.iter().enumerate() {
                assert_eq!(a.dimensions(), (size, size));
                assert!(images[i + 1..].iter().all(|b| a != b), "{} at {size}px is not unique", ICON_NAMES[i]);
            }
        }
    }

    #[test]
    fn windows_accepts_every_icon() {
        for n in ICON_NAMES {
            assert!(load_icon(n, 16).is_some_and(|h| !h.is_invalid()), "{n}");
        }
    }

    #[test]
    fn the_menu_locks_server_states_and_escapes_mnemonics() {
        let s = TrayState { connected: true, server_mute: true, ..Default::default() };
        let list = entries(&s, &labels());
        assert!(list.contains(&Entry::Item { id: ID_MUTE, label: "Server Muted".into(), checked: true, enabled: false }));
        assert!(list.contains(&Entry::Item { id: ID_DEAFEN, label: "Deafen".into(), checked: false, enabled: true }));
        assert!(list.contains(&Entry::Item { id: ID_VOICE_SETTINGS, label: "Voice && Video".into(), checked: false, enabled: true }));
        assert_eq!(list.len(), menu_ids(&s).len());
    }

    #[test]
    fn the_tooltip_counts_mentions() {
        assert_eq!(tooltip(0), "Discord Phoenix");
        assert_eq!(tooltip(3), "Discord Phoenix (3)");
    }
}
