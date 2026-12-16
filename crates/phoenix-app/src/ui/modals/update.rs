use gpui::{Context, Window};

pub use phoenix_modals_ui::update::*;

use crate::app::PhoenixApp;

impl UpdateHost for PhoenixApp {
    fn restart_for_update(&mut self, exe: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        PhoenixApp::restart_for_update(self, exe, window, cx);
    }
}

impl PhoenixApp {
    pub fn announce_update(&mut self, release: crate::updater::ReleaseInfo, at_start: bool, cx: &mut Context<Self>) {
        let title = format!("{} {}", crate::t!("update.available_short"), release.tag);
        phoenix_desktop::notify::show_update(title.clone(), crate::t!("update.notify_body").to_string());
        if at_start && crate::actions::with_modal(|m| m.is_none()) {
            crate::actions::open_modal(crate::ui::modals::Modal::Update, None);
        } else {
            self.parity_toast(title, cx);
        }
        cx.notify();
    }
}
