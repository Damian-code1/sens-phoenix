use std::sync::{Arc, OnceLock};

use phoenix_api::{Cache, GatewayEvent, GatewayHandle, models::Snowflake};

use crate::backend::AppEvent;
use crate::saved_reminders::Entry;
use crate::types::notify_prefs::NotifyPrefs;
use crate::types::voice::VoiceControl;

pub trait GatewayHooks: Send + Sync {
    fn on_gateway(&self, notify: &NotifyPrefs, cache: &Cache, me: Snowflake, ev: &GatewayEvent);
    fn on_reminder_due(&self, cache: &Cache, entry: &Entry);
}

pub type Emit = Arc<dyn Fn(AppEvent) + Send + Sync>;

pub trait VoiceHooks: Send + Sync {
    fn on_gateway(&self, emit: &Emit, me: u64, ev: &GatewayEvent);
    fn join(&self, emit: &Emit, gw: &GatewayHandle, cache: &Cache, channel: Option<u64>) -> Result<(), String>;
    fn on_session(&self, emit: &Emit, gw: &GatewayHandle, resumed: bool);
    fn apply_control(&self, gw: Option<&GatewayHandle>, control: VoiceControl);
}

static VOICE: OnceLock<Box<dyn VoiceHooks>> = OnceLock::new();

pub fn install_voice(hooks: Box<dyn VoiceHooks>) {
    let _ = VOICE.set(hooks);
}

pub fn voice() -> Option<&'static dyn VoiceHooks> {
    VOICE.get().map(|h| h.as_ref())
}

static HOOKS: OnceLock<Box<dyn GatewayHooks>> = OnceLock::new();

pub fn install(hooks: Box<dyn GatewayHooks>) {
    let _ = HOOKS.set(hooks);
}

pub fn on_gateway(notify: &NotifyPrefs, cache: &Cache, me: Snowflake, ev: &GatewayEvent) {
    if let Some(h) = HOOKS.get() {
        h.on_gateway(notify, cache, me, ev);
    }
}

pub fn on_reminder_due(cache: &Cache, entry: &Entry) {
    if let Some(h) = HOOKS.get() {
        h.on_reminder_due(cache, entry);
    }
}
