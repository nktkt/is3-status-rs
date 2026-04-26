//! `x11_language` module — Rust port of cmd_x11_language.c.
//!
//! Reads the X server's keyboard LED mask via `GetKeyboardControl` and uses
//! the bit pattern the original C source documented to pick a label:
//!
//!   index = ((led_mask >> 12) & 1) << 1 | (led_mask & 1)
//!
//!   index 0 -> language1 (default for group 1, lower case)
//!   index 1 -> language1 upper-cased (Caps Lock)
//!   index 2 -> language2 (group 2)
//!   index 3 -> language2 upper-cased
//!
//! When bit 1 of the LED mask is unset (Num Lock off) we paint with the
//! degraded color, matching the C source.
//!
//! This implementation polls periodically (per `interval`) instead of
//! subscribing to XKB notifications — the original C used the XKB extension
//! which is not enabled in the project's `x11rb` feature set.
//!
//! Click-event behavior from the C source (toggle Num/Caps Lock via
//! `XkbLockModifiers`) likewise required the XKB extension and is therefore
//! omitted in this port.
//!
//! Options:
//!   display    = X display string (defaults to `$DISPLAY`)
//!   language1  = label for language 1 (required)
//!   language2  = label for language 2 (defaults to `language1`)
//!   interval   = poll interval in seconds (base option)

use std::sync::{Arc, Mutex};

use x11rb::protocol::xproto::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use crate::core::{
    general_get, parse_base_kv, GenericRun, ModuleBase, ModuleFactory, ModuleInstance, ModuleRun,
    StatusModule,
};

#[derive(Default)]
struct X11LanguageModule {
    display: Option<String>,

    // Resolved at init() time; the four label slots indexed by the
    // 2-bit `(group_led, caps_led)` pattern derived from `led_mask`.
    labels: [String; 4],
    have_labels: bool,

    conn: Option<Arc<Mutex<RustConnection>>>,
}

fn upper(s: &str) -> String {
    // Match the C semantic of `*ptr &= ~0x20` — clear bit 5 of every byte.
    // For ASCII letters this is the standard upper-case operation; for
    // non-letters this can produce nonsense, but the C source did the same.
    s.bytes().map(|b| (b & !0x20) as char).collect()
}

impl StatusModule for X11LanguageModule {
    fn init(&mut self, base: &mut ModuleBase) -> bool {
        // language1 is required; language2 defaults to language1.
        let lan1 = match self.labels.first().filter(|s| !s.is_empty()) {
            Some(s) => s.clone(),
            None => {
                eprintln!("x11_language: language1 option is required");
                return false;
            }
        };
        let lan2 = if self.labels[2].is_empty() {
            lan1.clone()
        } else {
            self.labels[2].clone()
        };
        self.labels = [upper_pair(&lan1).0, upper_pair(&lan1).1, upper_pair(&lan2).0, upper_pair(&lan2).1];
        // The above shoehorns: index 0 = lan1 lower, 1 = lan1 upper,
        // 2 = lan2 lower, 3 = lan2 upper. upper_pair returns (def, upper).
        self.have_labels = true;

        let dpy = self.display.as_deref();
        let (conn, _screen) = match x11rb::connect(dpy) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("x11_language: cannot open display: {}", e);
                return false;
            }
        };
        self.conn = Some(Arc::new(Mutex::new(conn)));
        self.display = None;

        if base.interval == 0 {
            base.interval = 1;
        }
        true
    }

    fn recache(&mut self, base: &mut ModuleBase) {
        let Some(conn_arc) = self.conn.as_ref() else {
            return;
        };
        let Ok(conn) = conn_arc.lock() else { return };

        let reply = match conn.get_keyboard_control().map(|c| c.reply()) {
            Ok(Ok(r)) => r,
            _ => return,
        };
        let lan = reply.led_mask;

        // index := ((lan >> 12) & 1) << 1 | (lan & 1)
        let idx = ((((lan >> 12) & 1) << 1) | (lan & 1)) as usize;
        if let Some(s) = self.labels.get(idx) {
            base.set_text(s.clone());
        }

        if (lan & 0x2) == 0 {
            if let Some(c) = general_get(|g| g.color_degraded.clone()) {
                base.set_color(&c);
            } else {
                base.clear_color();
            }
        } else {
            base.clear_color();
        }
    }
}

fn upper_pair(s: &str) -> (String, String) {
    (s.to_string(), upper(s))
}

struct X11LanguageInstance {
    module: X11LanguageModule,
    base: ModuleBase,
}

impl ModuleInstance for X11LanguageInstance {
    fn parse_option(&mut self, key: &str, value: &str) -> bool {
        match key {
            "display" => {
                self.module.display = Some(value.to_string());
                true
            }
            "language1" => {
                // Stash the raw value in slot 0; init() will fill the
                // upper-case variants and slot 2.
                self.module.labels[0] = value.to_string();
                true
            }
            "language2" => {
                self.module.labels[2] = value.to_string();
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
            name: "x11_language",
            instance: None,
            base: self.base,
            module: self.module,
        })
    }
}

pub fn factory() -> ModuleFactory {
    ModuleFactory {
        name: "x11_language",
        build: || {
            Box::new(X11LanguageInstance {
                module: X11LanguageModule::default(),
                base: ModuleBase::default(),
            })
        },
    }
}
