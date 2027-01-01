//! Device capabilities and display changes. The stack is the same in both
//! directions. Only the canvases, hit regions and transient gestures expire.

use super::*;
use crate::rotation::Rotation;
use skyward_config::DeviceConfig;

impl App {
    /// Apply after loading preferences, before the first frame.
    pub fn configure_device(&mut self, cfg: &DeviceConfig) {
        self.state.supports_vibration = cfg.device.supports_vibration.unwrap_or(cfg.haptics.is_some());
        self.state.tablet = cfg.device.tablet;
        self.state.minimum_brightness = match (cfg.display.minimum_brightness, cfg.display.normal_brightness) {
            (Some(bottom), Some(top)) => (bottom as f32 / top as f32).clamp(0.0, 1.0),
            _ => MIN_BRIGHTNESS,
        };
        if cfg.display.minimum_brightness.is_some() {
            self.state.brightness = self.state.brightness.clamp(self.state.minimum_brightness, 1.0);
        }
        self.resize(self.w, self.h);
        self.refresh();
    }

    /// Fit open documents to the new pane. A live shell may need one PTY
    /// update, dispatched by the same route as changing the terminal font.
    pub fn resize(&mut self, width: u32, height: u32) -> Option<Effect> {
        let split = crate::theme::split_for(width, height, self.px_per_dp, self.state.tablet);
        // Device configuration can arrive after a generic landscape split was created.
        if (self.w, self.h) == (width, height)
            && self.split.as_ref().map(|sp| sp.tablet) == split.then_some(self.state.tablet)
        {
            return None;
        }

        self.end_turn();
        self.drop_button();
        self.chord = None;
        self.finger = None;
        self.field = None;
        if matches!(self.drag, Drag::Pattern) {
            self.state.pattern.clear();
        }
        self.drag = Drag::Idle;
        self.tracker = Tracker::default();
        self.state.confirm = 0.0;
        self.slider_haptic = None;
        self.last_tap = None;
        self.morph = None;
        self.cue = None;
        self.charge_art = None;
        self.charge_canvas = None;
        self.keep_keys_of_page();
        for k in 0..self.key_holds.len() {
            // A held Shift/Ctrl must not survive the gesture it belonged to.
            self.key_left(k, 0);
        }
        self.let_keys_go();
        self.reset_split_caches();
        self.w = width;
        self.h = height;
        let old = self.split.take();
        self.split = split.then(|| {
            let mut next = split::Split::new(width, height, self.px_per_dp, self.state.tablet);
            if let Some(old) = old {
                next.key_pane = old.key_pane;
                next.before_search = old.before_search;
                next.scroll = old.scroll;
            } else if self.stack.len() > 1 {
                next.key_pane = Pane::Detail;
            }
            next
        });
        if self.split_active() && self.stack.len() == 1 {
            self.stack.push((Screen::About, 0.0, Focus::Unset));
        }
        let glow = self.glow.take();
        self.settle_page();
        self.glow = glow;
        self.refresh();
        if self.state.editor.is_some() {
            self.fit_editor();
        }
        self.term.as_ref()?;
        self.fit_term()
    }

    /// Fastbootd uses the native panel without changing the saved direction.
    pub fn rotation(&self) -> Rotation {
        if self.state.tablet && self.screen() != Screen::Fastboot { self.state.rotation } else { Rotation::Native }
    }

    pub fn rotation_enabled(&self) -> bool {
        self.state.tablet && self.state.auto_rotate && self.display_on && self.screen() != Screen::Fastboot
    }

    /// Commit a stable reading only between complete input reports. A lifted
    /// slot may be replaced by a new contact in the very same report.
    pub fn follow_rotation(&mut self, direction: Option<Rotation>) {
        if !self.rotation_enabled() {
            self.pending_rotation = None;
            return;
        }
        if let Some(direction) = direction {
            self.pending_rotation = Some(direction);
        }
        if self.contacts.is_empty() && let Some(direction) = self.pending_rotation.take() {
            self.state.rotation = direction;
        }
    }
}
