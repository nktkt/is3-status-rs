//! `volume_alsa` module — port of cmd_volume_alsa.c.
//!
//! Options:
//!   device      = ALSA device name (default "default")
//!   format      = format string used when not muted (required); `%v`/`%V` -> volume %
//!   format_muted= optional format string used when the channel is muted
//!   mixer       = simple mixer element name (default "Master")
//!   mixer_idx   = simple mixer element index (default 0)
//!   wheel_step  = volume change per scroll in percent (default 2)
//!
//! Click-events:
//!   middle      -> toggle mute (if supported)
//!   wheel-up    -> raise volume by `wheel_step`%
//!   wheel-down  -> lower volume by `wheel_step`%

use std::sync::{Arc, Mutex};

use alsa::mixer::{Mixer, SelemChannelId, SelemId};
use alsa::poll::Descriptors;

use crate::core::{
    general_get, parse_base_kv, ClickEvent, GenericRun, ModuleBase, ModuleFactory, ModuleInstance,
    ModuleRun, StatusModule,
};
use crate::fdpoll;
use crate::vprint::format_with;

#[derive(Default)]
struct VolumeAlsaModule {
    format: String,
    format_muted: Option<String>,

    device: Option<String>,
    mixer_name: Option<String>,
    mixer_idx: i64,
    wheel_step: i64,

    mixer: Option<Arc<Mutex<Mixer>>>,
    selem_id: Option<SelemId>,

    volume_min: i64,
    volume_range: i64,
    supports_mute: bool,
}

impl VolumeAlsaModule {
    /// Returns (volume_percent, muted)
    fn read_state(&self) -> Option<(i32, bool)> {
        let mixer_arc = self.mixer.as_ref()?;
        let mixer = mixer_arc.lock().ok()?;
        let selem = mixer.find_selem(self.selem_id.as_ref()?)?;
        let raw = selem
            .get_playback_volume(SelemChannelId::FrontLeft)
            .ok()?;
        let pct = if self.volume_range > 0 {
            (((raw - self.volume_min) * 100 + self.volume_range / 2) / self.volume_range) as i32
        } else {
            0
        };
        let muted = if self.supports_mute {
            match selem.get_playback_switch(SelemChannelId::FrontLeft) {
                Ok(v) => v == 0,
                Err(_) => false,
            }
        } else {
            false
        };
        Some((pct, muted))
    }
}

impl StatusModule for VolumeAlsaModule {
    fn init(&mut self, base: &mut ModuleBase) -> bool {
        if self.format.is_empty() {
            return false;
        }
        if self.wheel_step <= 0 {
            self.wheel_step = 2;
        }

        let device = self.device.clone().unwrap_or_else(|| "default".to_string());
        let mixer = match Mixer::new(&device, false) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("ALSA: cannot open mixer for {}: {}", device, e);
                return false;
            }
        };

        let name = self.mixer_name.clone().unwrap_or_else(|| "Master".to_string());
        let sid = SelemId::new(&name, self.mixer_idx as u32);

        // Verify the simple element exists, capture range and mute support.
        {
            let selem = match mixer.find_selem(&sid) {
                Some(s) => s,
                None => {
                    eprintln!("ALSA: cannot find mixer element {} index {}", name, self.mixer_idx);
                    return false;
                }
            };
            self.supports_mute = selem.has_playback_switch();
            let (min, max) = selem.get_playback_volume_range();
            self.volume_min = min;
            self.volume_range = max - min;
        }

        // Collect mixer poll descriptors before moving Mixer into the Arc.
        let pollfds = match mixer.get() {
            Ok(v) => v,
            Err(e) => {
                eprintln!("ALSA: poll_descriptors failed: {}", e);
                return false;
            }
        };

        let mixer_arc = Arc::new(Mutex::new(mixer));

        for pfd in pollfds.iter() {
            let mixer_for_cb = Arc::clone(&mixer_arc);
            fdpoll::add(pfd.fd, move || {
                let mut had_events = false;
                if let Ok(m) = mixer_for_cb.lock() {
                    if let Ok(n) = m.handle_events() {
                        had_events = n > 0;
                    }
                }
                // Returning true triggers a recache pass in the main loop.
                had_events
            });
        }

        self.mixer = Some(mixer_arc);
        self.selem_id = Some(sid);

        // Drop one-shot config strings we no longer need.
        self.device = None;
        self.mixer_name = None;

        // Event-driven; main loop should not poll us periodically.
        base.interval = -1;
        true
    }

    fn recache(&mut self, base: &mut ModuleBase) {
        let Some((volume, muted)) = self.read_state() else {
            return;
        };

        base.clear_color();
        let format = if muted {
            base.set_color(
                &general_get(|g| g.color_degraded.clone())
                    .unwrap_or_else(|| "#ffff00".to_string()),
            );
            self.format_muted.as_deref().unwrap_or(&self.format)
        } else {
            &self.format
        };

        let text = format_with(format, |c, out| match c {
            b'v' | b'V' => {
                use std::fmt::Write;
                let _ = write!(out, "{}", volume);
            }
            _ => {}
        });
        base.set_text(text);
    }

    fn handle_click(&mut self, base: &mut ModuleBase, event: ClickEvent, _modifiers: u32) {
        let supports_mute = self.supports_mute;
        let wheel_step = self.wheel_step;
        let volume_min = self.volume_min;
        let volume_range = self.volume_range;

        let Some(mixer_arc) = self.mixer.as_ref().cloned() else {
            return;
        };
        if self.selem_id.is_none() {
            return;
        }

        // Scope the mixer lock so it is released before we call recache.
        {
            let mixer = match mixer_arc.lock() {
                Ok(m) => m,
                Err(_) => return,
            };
            let sid_ref = self.selem_id.as_ref().unwrap();
            let Some(selem) = mixer.find_selem(sid_ref) else {
                return;
            };

            match event {
                ClickEvent::Middle => {
                    if supports_mute {
                        if let Ok(cur) = selem.get_playback_switch(SelemChannelId::FrontLeft) {
                            let new = if cur == 0 { 1 } else { 0 };
                            for ch in &[
                                SelemChannelId::FrontLeft,
                                SelemChannelId::FrontRight,
                            ] {
                                let _ = selem.set_playback_switch(*ch, new);
                            }
                        }
                    }
                }
                ClickEvent::WheelUp | ClickEvent::WheelDown => {
                    let Ok(cur) = selem.get_playback_volume(SelemChannelId::FrontLeft) else {
                        return;
                    };
                    let change = (wheel_step * volume_range + 50) / 100;
                    let max = volume_min + volume_range;
                    let new = if event == ClickEvent::WheelUp {
                        (cur + change).min(max)
                    } else {
                        (cur - change).max(volume_min)
                    };
                    for ch in &[SelemChannelId::FrontLeft, SelemChannelId::FrontRight] {
                        let _ = selem.set_playback_volume(*ch, new);
                    }
                }
                _ => {}
            }
        }
        // Reflect new state immediately.
        self.recache(base);
    }
}

struct VolumeAlsaInstance {
    module: VolumeAlsaModule,
    base: ModuleBase,
}

impl ModuleInstance for VolumeAlsaInstance {
    fn parse_option(&mut self, key: &str, value: &str) -> bool {
        match key {
            "device" => {
                self.module.device = Some(value.to_string());
                true
            }
            "format" => {
                self.module.format = value.to_string();
                true
            }
            "format_muted" => {
                self.module.format_muted = Some(value.to_string());
                true
            }
            "mixer" => {
                self.module.mixer_name = Some(value.to_string());
                true
            }
            "mixer_idx" => {
                self.module.mixer_idx = value.parse().unwrap_or(0);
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
            name: "volume_alsa",
            instance: None,
            base: self.base,
            module: self.module,
        })
    }
}

pub fn factory() -> ModuleFactory {
    ModuleFactory {
        name: "volume_alsa",
        build: || {
            Box::new(VolumeAlsaInstance {
                module: VolumeAlsaModule::default(),
                base: ModuleBase::default(),
            })
        },
    }
}
