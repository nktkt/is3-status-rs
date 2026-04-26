//! `memory` module — port of cmd_memory.c.
//!
//! Reads `/proc/meminfo` and exposes:
//!   %A/%a available, %F/%f free, %S/%s shared, %T/%t total, %U/%u used.
//! Uppercase = percent of total, lowercase = absolute bytes.

use std::fs;

use crate::core::{
    general_get, parse_base_kv, parse_byte_threshold, GenericRun, ModuleBase, ModuleFactory,
    ModuleInstance, ModuleRun, StatusModule,
};
use crate::vprint::{format_with, human_bytes};

#[derive(Default)]
struct MemoryInfo {
    total: i64,
    available: i64,
    free: i64,
    buffers: i64,
    cached: i64,
    shared: i64,
}

#[derive(Default)]
struct MemoryModule {
    format: String,
    use_decimal: bool,
    use_method_classical: bool,
    threshold_degraded: i64,
    threshold_critical: i64,
}

fn parse_meminfo() -> Option<MemoryInfo> {
    let contents = fs::read_to_string("/proc/meminfo").ok()?;
    let mut info = MemoryInfo::default();
    for line in contents.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let val_kb: i64 = rest
            .trim()
            .split_whitespace()
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let bytes = val_kb * 1024;
        match key {
            "MemTotal" => info.total = bytes,
            "MemAvailable" => info.available = bytes,
            "MemFree" => info.free = bytes,
            "Buffers" => info.buffers = bytes,
            "Cached" => info.cached = bytes,
            "Shmem" => info.shared = bytes,
            _ => {}
        }
    }
    Some(info)
}

fn render_value(value: i64, total: i64, as_percent: bool, decimal: bool, out: &mut String) {
    if as_percent {
        if total <= 0 {
            out.push_str("0.00%");
            return;
        }
        let pct = value as f64 * 100.0 / total as f64;
        out.push_str(&format!("{:.2}%", pct));
    } else {
        let v = value.max(0) as u64;
        out.push_str(&human_bytes(v, decimal));
    }
}

fn threshold_triggered(threshold: i64, ram_free: i64, ram_total: i64) -> bool {
    if threshold == 0 {
        return false;
    }
    if threshold > 0 {
        ram_free < threshold
    } else {
        ram_free < (-threshold) * ram_total / 100
    }
}

impl StatusModule for MemoryModule {
    fn init(&mut self, _base: &mut ModuleBase) -> bool {
        !self.format.is_empty()
    }

    fn recache(&mut self, base: &mut ModuleBase) {
        let Some(info) = parse_meminfo() else {
            return;
        };
        let used = if self.use_method_classical {
            info.total - (info.free + info.buffers + info.cached)
        } else {
            info.total - info.available
        };
        let decimal = self.use_decimal;
        let total = info.total;
        let text = format_with(&self.format, |c, out| {
            let (val, percent) = match c {
                b'a' => (info.available, false),
                b'A' => (info.available, true),
                b'f' => (info.free, false),
                b'F' => (info.free, true),
                b's' => (info.shared, false),
                b'S' => (info.shared, true),
                b't' => (info.total, false),
                b'T' => (info.total, true),
                b'u' => (used, false),
                b'U' => (used, true),
                _ => return,
            };
            render_value(val, total, percent, decimal, out);
        });
        base.set_text(text);

        let bad = general_get(|g| g.color_bad.clone());
        let degraded = general_get(|g| g.color_degraded.clone());
        if threshold_triggered(self.threshold_critical, info.free, info.total) {
            if let Some(c) = bad {
                base.set_color(&c);
            } else {
                base.clear_color();
            }
        } else if threshold_triggered(self.threshold_degraded, info.free, info.total) {
            if let Some(c) = degraded {
                base.set_color(&c);
            } else {
                base.clear_color();
            }
        } else {
            base.clear_color();
        }
    }
}

struct MemoryInstance {
    module: MemoryModule,
    base: ModuleBase,
}

impl ModuleInstance for MemoryInstance {
    fn parse_option(&mut self, key: &str, value: &str) -> bool {
        match key {
            "format" => {
                self.module.format = value.to_string();
                true
            }
            "use_decimal" => {
                self.module.use_decimal = value.parse::<i64>().unwrap_or(0) != 0;
                true
            }
            "use_method_classical" => {
                self.module.use_method_classical = value.parse::<i64>().unwrap_or(0) != 0;
                true
            }
            "threshold_critical" => {
                if let Some(v) = parse_byte_threshold(value) {
                    self.module.threshold_critical = v;
                }
                true
            }
            "threshold_degraded" => {
                if let Some(v) = parse_byte_threshold(value) {
                    self.module.threshold_degraded = v;
                }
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
            name: "memory",
            instance: None,
            base: self.base,
            module: self.module,
        })
    }
}

pub fn factory() -> ModuleFactory {
    ModuleFactory {
        name: "memory",
        build: || {
            Box::new(MemoryInstance {
                module: MemoryModule::default(),
                base: ModuleBase::default(),
            })
        },
    }
}
