//! `disk_usage` module — port of cmd_disk_usage.c.
//!
//! Uses statvfs(3); placeholders %a/%A available, %f/%F free,
//! %t total, %u/%U used. Uppercase = percent of total, lowercase = bytes.

use nix::sys::statvfs::statvfs;

use crate::core::{
    general_get, parse_base_kv, parse_byte_threshold, GenericRun, ModuleBase, ModuleFactory,
    ModuleInstance, ModuleRun, StatusModule,
};
use crate::vprint::{format_with, human_bytes};

#[derive(Default)]
struct DiskUsageModule {
    format: String,
    path: String,
    use_decimal: bool,
    threshold_degraded: i64,
    threshold_critical: i64,
}

fn render_value(
    raw: u64,
    total_blocks: u64,
    block_size: u64,
    as_percent: bool,
    decimal: bool,
    out: &mut String,
) {
    if as_percent {
        if total_blocks == 0 {
            out.push_str("0.00%");
            return;
        }
        let pct = raw as f64 * 100.0 / total_blocks as f64;
        out.push_str(&format!("{:.2}%", pct));
    } else {
        let bytes = raw.saturating_mul(block_size);
        out.push_str(&human_bytes(bytes, decimal));
    }
}

impl StatusModule for DiskUsageModule {
    fn init(&mut self, _base: &mut ModuleBase) -> bool {
        if self.format.is_empty() {
            return false;
        }
        if self.path.is_empty() {
            self.path = "/".to_string();
        }
        true
    }

    fn recache(&mut self, base: &mut ModuleBase) {
        let Ok(buf) = statvfs(self.path.as_str()) else {
            return;
        };
        let blocks = buf.blocks() as u64;
        let bavail = buf.blocks_available() as u64;
        let bfree = buf.blocks_free() as u64;
        let bsize = buf.fragment_size() as u64;
        let used = blocks.saturating_sub(bfree);
        let decimal = self.use_decimal;

        let text = format_with(&self.format, |c, out| {
            let (val, percent) = match c {
                b'a' => (bavail, false),
                b'A' => (bavail, true),
                b'f' => (bfree, false),
                b'F' => (bfree, true),
                b't' => (blocks, false),
                b'u' => (used, false),
                b'U' => (used, true),
                _ => return,
            };
            render_value(val, blocks, bsize, percent, decimal, out);
        });
        base.set_text(text);

        // Threshold semantics preserved from C: positive => f_bfree * f_blocks < threshold,
        // negative => f_bfree * 100 < (-threshold) * f_blocks (percent).
        let trip = |threshold: i64| -> bool {
            if threshold == 0 {
                false
            } else if threshold > 0 {
                bfree.saturating_mul(blocks) < threshold as u64
            } else {
                bfree.saturating_mul(100) < (-threshold) as u64 * blocks
            }
        };

        let bad = general_get(|g| g.color_bad.clone());
        let degraded = general_get(|g| g.color_degraded.clone());
        if trip(self.threshold_critical) {
            if let Some(c) = bad {
                base.set_color(&c);
            } else {
                base.clear_color();
            }
        } else if trip(self.threshold_degraded) {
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

struct DiskUsageInstance {
    module: DiskUsageModule,
    base: ModuleBase,
}

impl ModuleInstance for DiskUsageInstance {
    fn parse_option(&mut self, key: &str, value: &str) -> bool {
        match key {
            "format" => {
                self.module.format = value.to_string();
                true
            }
            "path" => {
                self.module.path = value.to_string();
                true
            }
            "use_decimal" => {
                self.module.use_decimal = value.parse::<i64>().unwrap_or(0) != 0;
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
            name: "disk_usage",
            instance: None,
            base: self.base,
            module: self.module,
        })
    }
}

pub fn factory() -> ModuleFactory {
    ModuleFactory {
        name: "disk_usage",
        build: || {
            Box::new(DiskUsageInstance {
                module: DiskUsageModule::default(),
                base: ModuleBase::default(),
            })
        },
    }
}
