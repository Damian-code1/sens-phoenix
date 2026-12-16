use std::{sync::Arc, time::Duration};

use futures::{StreamExt, channel::mpsc};
use gpui::{
    Animation, AnimationExt, AnyElement, App, AppContext, Bounds, BoxShadow, Context, CursorStyle, FontWeight, Hsla, Image, ImageFormat, InteractiveElement, IntoElement,
    ParentElement, Render, StatefulInteractiveElement, Styled, Window, WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowDecorations, WindowOptions, div, hsla,
    img, linear_color_stop, linear_gradient, point, prelude::FluentBuilder, px, relative, size,
};
use windows::Win32::Globalization::GetUserDefaultUILanguage;

use crate::setup::{self, Installed, Places, Task};

const LOGO: &[u8] = include_bytes!("../../../packaging/icons/discord-phoenix.png");
const WIDTH: f32 = 600.;
const HEIGHT: f32 = 440.;
const LANG_SPANISH: u16 = 0x0A;

struct Text {
    updating: &'static str,
    tagline: &'static str,
    desktop: &'static str,
    install: &'static str,
    installing: &'static str,
    done: &'static str,
    done_hint: &'static str,
    restart_hint: &'static str,
    open: &'static str,
    close: &'static str,
    failed: &'static str,
    retry: &'static str,
    remove_title: &'static str,
    remove_hint: &'static str,
    remove: &'static str,
    removing: &'static str,
    removed: &'static str,
    removed_hint: &'static str,
}

const SPANISH: Text = Text {
    updating: "Actualizando…",
    tagline: "Cliente no oficial de Discord, ligero y rápido",
    desktop: "Crear acceso directo en el escritorio",
    install: "Instalar",
    installing: "Instalando…",
    done: "¡Todo listo!",
    done_hint: "Al cerrar la ventana, sigue en la bandeja del sistema.",
    restart_hint: "Sal de la versión abierta desde la bandeja para usar la nueva.",
    open: "Abrir",
    close: "Cerrar",
    failed: "No se pudo completar",
    retry: "Reintentar",
    remove_title: "¿Desinstalar?",
    remove_hint: "Antes, cierra la app desde la bandeja del sistema.",
    remove: "Desinstalar",
    removing: "Desinstalando…",
    removed: "Desinstalado",
    removed_hint: "Se quitaron la app y sus accesos directos.",
};

const ENGLISH: Text = Text {
    updating: "Updating…",
    tagline: "An unofficial Discord client, light and fast",
    desktop: "Create a desktop shortcut",
    install: "Install",
    installing: "Installing…",
    done: "All set!",
    done_hint: "Closing the window keeps it in the system tray.",
    restart_hint: "Quit the open version from the tray to use the new one.",
    open: "Open",
    close: "Close",
    failed: "Could not finish",
    retry: "Try again",
    remove_title: "Uninstall?",
    remove_hint: "Quit the app from the system tray first.",
    remove: "Uninstall",
    removing: "Uninstalling…",
    removed: "Uninstalled",
    removed_hint: "The app and its shortcuts were removed.",
};

fn text() -> &'static Text {
    // SAFETY: reads the interface language of the user, without any pointer.
    if unsafe { GetUserDefaultUILanguage() } & 0x3FF == LANG_SPANISH { &SPANISH } else { &ENGLISH }
}

#[derive(Clone, PartialEq)]
enum Stage {
    Ready,
    Working(f32),
    Done(Installed),
    Failed(String),
}

enum Report {
    Progress(f32),
    End(Result<Installed, String>),
}

struct Installer {
    stage: Stage,
    desktop: bool,
    task: Task,
    logo: Arc<Image>,
    t: &'static Text,
}

fn white(a: f32) -> Hsla {
    hsla(0., 0., 1., a)
}

fn violet(a: f32) -> Hsla {
    hsla(0.70, 0.95, 0.72, a)
}

fn blue(a: f32) -> Hsla {
    hsla(0.60, 0.95, 0.64, a)
}

fn pink(a: f32) -> Hsla {
    hsla(0.87, 0.90, 0.68, a)
}

fn glow(color: Hsla, blur: f32, spread: f32) -> BoxShadow {
    BoxShadow { color, offset: point(px(0.), px(0.)), blur_radius: px(blur), spread_radius: px(spread), inset: false }
}

fn orb(id: &'static str, x: f32, y: f32, drift: (f32, f32), color: Hsla, seconds: u64) -> AnyElement {
    div()
        .absolute()
        .size(px(40.))
        .rounded_full()
        .shadow(vec![glow(color, 120., 70.), glow(color, 60., 20.)])
        .with_animation(id, Animation::new(Duration::from_secs(seconds)).repeat(), move |d, t| {
            let a = t * std::f32::consts::TAU;
            d.left(px(x + drift.0 * a.cos())).top(px(y + drift.1 * a.sin()))
        })
        .into_any_element()
}

impl Installer {
    fn start(&mut self, cx: &mut Context<Self>) {
        self.stage = Stage::Working(0.);
        cx.notify();
        let (tx, mut rx) = mpsc::unbounded();
        let (desktop, task) = (self.desktop && self.task == Task::Install, self.task.clone());
        std::thread::spawn(move || {
            let progress = tx.clone();
            let result = Places::of_user().and_then(|p| {
                match task {
                    Task::Uninstall => return setup::uninstall(&p).map(|()| Installed { old_still_running: false }),
                    Task::Update { running: Some(pid), .. } => setup::wait_for_exit(pid),
                    _ => {}
                }
                setup::install(&p, desktop, |v| drop(progress.unbounded_send(Report::Progress(v))))
            });
            let _ = tx.unbounded_send(Report::End(result.map_err(|e| e.to_string())));
        });
        cx.spawn(async move |this, cx| {
            while let Some(r) = rx.next().await {
                let alive = this.update(cx, |this, cx| {
                    if matches!((&r, &this.task), (Report::End(Ok(_)), Task::Update { .. })) {
                        this.open(cx);
                        return;
                    }
                    this.stage = match r {
                        Report::Progress(v) => Stage::Working(v),
                        Report::End(Ok(i)) => Stage::Done(i),
                        Report::End(Err(e)) => Stage::Failed(e),
                    };
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn removing(&self) -> bool {
        self.task == Task::Uninstall
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.removing()
            && matches!(self.stage, Stage::Done(_))
            && let Ok(p) = Places::of_user()
        {
            setup::remove_self_later(&p);
        }
        cx.quit();
    }

    fn link(&self) -> Option<&str> {
        match &self.task {
            Task::Update { link, .. } => link.as_deref(),
            _ => None,
        }
    }

    fn open(&mut self, cx: &mut Context<Self>) {
        match Places::of_user().and_then(|p| setup::launch(&p, self.link())) {
            Ok(()) => cx.quit(),
            Err(e) => {
                self.stage = Stage::Failed(e.to_string());
                cx.notify();
            }
        }
    }

    fn button(&self, id: &'static str, label: &'static str, primary: bool, cx: &mut Context<Self>, on: fn(&mut Self, &mut Context<Self>)) -> AnyElement {
        div()
            .id(id)
            .h(px(44.))
            .px(px(34.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(22.))
            .border_1()
            .border_color(white(if primary { 0.38 } else { 0.22 }))
            .cursor(CursorStyle::PointingHand)
            .text_size(px(15.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(white(1.))
            .map(|d| {
                if primary {
                    d.bg(linear_gradient(120., linear_color_stop(violet(0.92), 0.), linear_color_stop(blue(0.92), 1.)))
                        .shadow(vec![glow(violet(0.45), 26., 0.)])
                        .hover(|d| d.bg(linear_gradient(120., linear_color_stop(pink(0.95), 0.), linear_color_stop(violet(0.95), 1.))))
                } else {
                    d.bg(white(0.08)).hover(|d| d.bg(white(0.16)))
                }
            })
            .active(|d| d.opacity(0.8))
            .on_click(cx.listener(move |this, _, _, cx| on(this, cx)))
            .child(label)
            .into_any_element()
    }

    fn checkbox(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("desktop")
            .flex()
            .items_center()
            .gap(px(10.))
            .cursor(CursorStyle::PointingHand)
            .on_click(cx.listener(|this, _, _, cx| {
                this.desktop = !this.desktop;
                cx.notify();
            }))
            .child(
                div()
                    .size(px(20.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(white(0.4))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.))
                    .text_color(white(1.))
                    .map(|d| if self.desktop { d.bg(violet(0.9)).child("✓") } else { d.bg(white(0.08)) }),
            )
            .child(div().text_size(px(14.)).text_color(white(0.86)).child(self.t.desktop))
            .into_any_element()
    }

    fn title(&self, title: &'static str, hint: String) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .child(div().text_size(px(27.)).line_height(px(34.)).font_weight(FontWeight::BOLD).text_color(white(1.)).child(title))
            .child(div().max_w(px(400.)).text_center().text_size(px(14.)).line_height(px(20.)).text_color(white(0.72)).child(hint))
            .into_any_element()
    }

    fn bar(&self, value: f32) -> AnyElement {
        div()
            .w(px(340.))
            .h(px(10.))
            .rounded_full()
            .bg(white(0.12))
            .border_1()
            .border_color(white(0.16))
            .overflow_hidden()
            .child(div().h_full().w(relative(value.clamp(0.03, 1.))).rounded_full().bg(linear_gradient(90., linear_color_stop(pink(1.), 0.), linear_color_stop(blue(1.), 1.))))
            .into_any_element()
    }

    fn content(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = self.t;
        let row = |items: Vec<AnyElement>| div().flex().gap(px(12.)).children(items).into_any_element();
        match &self.stage {
            Stage::Ready if self.removing() => vec![
                self.title(t.remove_title, t.remove_hint.into()),
                row(vec![self.button("close", t.close, false, cx, Self::close), self.button("go", t.remove, true, cx, Self::start)]),
            ],
            Stage::Ready => vec![self.title(setup::NAME, t.tagline.into()), self.checkbox(cx), self.button("go", t.install, true, cx, Self::start)],
            Stage::Working(v) => {
                let (title, hint) = match self.task {
                    Task::Uninstall => (t.removing, String::new()),
                    Task::Update { .. } => (t.updating, format!("{:.0} %", v * 100.)),
                    Task::Install => (t.installing, format!("{:.0} %", v * 100.)),
                };
                vec![self.title(title, hint), self.bar(*v)]
            }
            Stage::Done(_) if self.removing() => vec![self.title(t.removed, t.removed_hint.into()), self.button("close", t.close, true, cx, Self::close)],
            Stage::Done(i) => vec![
                self.title(t.done, if i.old_still_running { t.restart_hint } else { t.done_hint }.into()),
                row(vec![self.button("close", t.close, false, cx, Self::close), self.button("open", t.open, true, cx, Self::open)]),
            ],
            Stage::Failed(e) => vec![
                self.title(t.failed, e.clone()),
                row(vec![self.button("close", t.close, false, cx, Self::close), self.button("go", t.retry, true, cx, Self::start)]),
            ],
        }
    }
}

impl Render for Installer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.content(cx);
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .font_family("Segoe UI")
            .bg(linear_gradient(150., linear_color_stop(hsla(0.71, 0.55, 0.16, 0.62), 0.), linear_color_stop(hsla(0.62, 0.60, 0.10, 0.70), 1.)))
            .child(orb("orb-violet", 40., 30., (26., 18.), violet(0.34), 14))
            .child(orb("orb-blue", 480., 300., (30., 22.), blue(0.34), 18))
            .child(orb("orb-pink", 440., 10., (22., 26.), pink(0.24), 22))
            .child(div().absolute().inset_0().window_control_area(WindowControlArea::Drag))
            .child(
                div().absolute().inset_0().flex().items_center().justify_center().child(
                    div()
                        .w(px(500.))
                        .h(px(350.))
                        .rounded(px(28.))
                        .border_1()
                        .border_color(white(0.24))
                        .bg(linear_gradient(165., linear_color_stop(white(0.17), 0.), linear_color_stop(white(0.05), 1.)))
                        .shadow(vec![BoxShadow { color: hsla(0., 0., 0., 0.35), offset: point(px(0.), px(14.)), blur_radius: px(44.), spread_radius: px(-8.), inset: false }])
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(22.))
                        .child(div().rounded(px(24.)).shadow(vec![glow(violet(0.5), 40., -4.)]).child(img(self.logo.clone()).size(px(88.))))
                        .children(content),
                ),
            )
            .child(
                div()
                    .id("x")
                    .absolute()
                    .top(px(8.))
                    .right(px(8.))
                    .size(px(30.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.))
                    .text_color(white(0.8))
                    .cursor(CursorStyle::PointingHand)
                    .hover(|d| d.bg(white(0.16)))
                    .when(!matches!(self.stage, Stage::Working(_)), |d| d.on_click(cx.listener(|this, _, _, cx| this.close(cx))))
                    .child("✕"),
            )
    }
}

pub fn run(task: Task) {
    gpui_platform::application().run(move |cx: &mut App| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(WIDTH), px(HEIGHT)), cx))),
            titlebar: None,
            is_resizable: false,
            is_minimizable: false,
            window_decorations: Some(WindowDecorations::Client),
            window_background: WindowBackgroundAppearance::Blurred,
            ..Default::default()
        };
        let opened = cx.open_window(options, |window, cx| {
            window.set_window_title(setup::NAME);
            cx.new(|cx| {
                let mut installer = Installer {
                    stage: Stage::Ready,
                    desktop: true,
                    task: task.clone(),
                    logo: Arc::new(Image::from_bytes(ImageFormat::Png, LOGO.to_vec())),
                    t: text(),
                };
                if matches!(task, Task::Update { .. }) {
                    installer.start(cx);
                }
                installer
            })
        });
        if opened.is_err() {
            cx.quit();
        }
        cx.activate(true);
    });
}
