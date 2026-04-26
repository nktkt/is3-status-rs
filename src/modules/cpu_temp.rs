//! `cpu_temperature` module — port of cmd_cpu_temperature.c.
//!
//! Reads `/sys/devices/virtual/thermal/{device}/temp`. Placeholders:
//!   %c celsius, %f fahrenheit. Goes red above `high_threshold`.

use std::fs;

use crate::core::{
    general_get, parse_base_kv, GenericRun, ModuleBase, ModuleFactory, ModuleInstance, ModuleRun,
    StatusModule,
};
use crate::vprint::format_with;

#[derive(Default)]
struct CpuTempModule {
    format: String,
    device: String,
    high_threshold: i64,
}

impl StatusModule for CpuTempModule {
    fn init(&mut self, _base: &mut ModuleBase) -> bool {
        !self.format.is_empty() && !self.device.is_empty()
    }

    fn recache(&mut self, base: &mut ModuleBase) {
        let path = format!("/sys/devices/virtual/thermal/{}/temp", self.device);
        let curr_value: Option<i64> = fs::read_to_string(&path)
            .ok()
            .and_then(|s| s.trim().parse::<i64>().ok())
            .map(|v| v / 1000);

        let text = format_with(&self.format, |c, out| match curr_value {
            None => out.push_str("???"),
            Some(v) => {
                let val = if c == b'f' { v * 9 / 5 + 32 } else { v };
                out.push_str(&val.to_string());
            }
        });
        base.set_text(text);

        if self.high_threshold > 0 && curr_value.map_or(false, |v| self.high_threshold < v) {
            if let Some(c) = general_get(|g| g.color_bad.clone()) {
                base.set_color(&c);
            } else {
                base.clear_color();
            }
        } else {
            base.clear_color();
        }
    }
}

struct CpuTempInstance {
    module: CpuTempModule,
    base: ModuleBase,
}

impl ModuleInstance for CpuTempInstance {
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
            "high_threshold" => {
                self.module.high_threshold = value.parse().unwrap_or(0);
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
            name: "cpu_temperature",
            instance: None,
            base: self.base,
            module: self.module,
        })
    }
}

pub fn factory() -> ModuleFactory {
    ModuleFactory {
        name: "cpu_temperature",
        build: || {
            Box::new(CpuTempInstance {
                module: CpuTempModule::default(),
                base: ModuleBase::default(),
            })
        },
    }
}
