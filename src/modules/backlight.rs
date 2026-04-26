//! `backlight` module — port of cmd_backlight.c.
//!
//! Reads `/sys/class/backlight/{device}/brightness` (and `max_brightness`) and
//! exposes `%v` / `%V` as integer percentage. Click events adjust brightness
//! when the file is writable.

use std::fs;

use crate::core::{
    parse_base_kv, ClickEvent, GenericRun, ModuleBase, ModuleFactory, ModuleInstance, ModuleRun,
    StatusModule,
};
use crate::vprint::format_with;

#[derive(Default)]
struct BacklightModule {
    format: String,
    device: String,
    max_brightness: i64,
    wheel_step: i64,
    supports_changing: bool,
}

fn read_long(path: &str) -> Option<i64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn brightness_path(device: &str) -> String {
    format!("/sys/class/backlight/{}/brightness", device)
}

impl BacklightModule {
    fn render(&self, value: i64, base: &mut ModuleBase) {
        if value < 0 || self.max_brightness <= 0 {
            return;
        }
        // Match the C rounded-percent calculation.
        let pct = (value * 100 + self.max_brightness / 2) / self.max_brightness;
        let text = format_with(&self.format, |_, out| {
            out.push_str(&pct.to_string());
        });
        base.set_text(text);
    }
}

impl StatusModule for BacklightModule {
    fn init(&mut self, _base: &mut ModuleBase) -> bool {
        if self.wheel_step <= 0 {
            self.wheel_step = 2;
        }
        if self.format.is_empty() || self.device.is_empty() {
            return false;
        }
        let max_path = format!("/sys/class/backlight/{}/max_brightness", self.device);
        let Some(max) = read_long(&max_path) else {
            return false;
        };
        if max <= 0 {
            return false;
        }
        self.max_brightness = max;
        // Probe write access; we don't keep an fd open, we re-open on each write.
        let bpath = brightness_path(&self.device);
        self.supports_changing = fs::OpenOptions::new().write(true).open(&bpath).is_ok();
        true
    }

    fn recache(&mut self, base: &mut ModuleBase) {
        if let Some(v) = read_long(&brightness_path(&self.device)) {
            self.render(v, base);
        }
    }

    fn handle_click(&mut self, base: &mut ModuleBase, event: ClickEvent, _modifiers: u32) {
        if !self.supports_changing {
            return;
        }
        let path = brightness_path(&self.device);
        let new_value: i64 = match event {
            ClickEvent::Left => 0,
            ClickEvent::Right => self.max_brightness,
            ClickEvent::WheelUp | ClickEvent::WheelDown => {
                let Some(curr) = read_long(&path) else {
                    return;
                };
                let change = (self.wheel_step * self.max_brightness + 50) / 100;
                if event == ClickEvent::WheelUp {
                    (curr + change).min(self.max_brightness)
                } else {
                    (curr - change).max(0)
                }
            }
            _ => return,
        };
        if fs::write(&path, new_value.to_string()).is_ok() {
            self.render(new_value, base);
        }
    }
}

struct BacklightInstance {
    module: BacklightModule,
    base: ModuleBase,
}

impl ModuleInstance for BacklightInstance {
    fn parse_option(&mut self, key: &str, value: &str) -> bool {
        match key {
            "device" => {
                self.module.device = value.to_string();
                true
            }
            "format" => {
                self.module.format = value.to_string();
                true
            }
            "wheel_step" => {
                self.module.wheel_step = value.parse().unwrap_or(0);
                true
            }
            _ => false,
        }
    }
    fn parse_base(&mut self, key: &str, value: &str) -> bool {
        parse_base_kv(&mut self.base, key, value)
    }
    fn finalize(self: Box<Self>) -> Box<dyn ModuleRun> {
        Box::new(GenericRun {
            name: "backlight",
            instance: None,
            base: self.base,
            module: self.module,
        })
    }
}

pub fn factory() -> ModuleFactory {
    ModuleFactory {
        name: "backlight",
        build: || {
            Box::new(BacklightInstance {
                module: BacklightModule::default(),
                base: ModuleBase::default(),
            })
        },
    }
}
