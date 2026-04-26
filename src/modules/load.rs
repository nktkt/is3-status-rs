//! `load` module — port of cmd_load.c.
//!
//! Reads `/proc/loadavg` and exposes the three load averages via
//! `%1`, `%2`, `%3` placeholders.

use std::fs;

use crate::core::{
    parse_base_kv, GenericRun, ModuleBase, ModuleFactory, ModuleInstance, ModuleRun, StatusModule,
};
use crate::vprint::format_with;

#[derive(Default)]
struct LoadModule {
    format: String,
}

impl StatusModule for LoadModule {
    fn init(&mut self, _base: &mut ModuleBase) -> bool {
        !self.format.is_empty()
    }

    fn recache(&mut self, base: &mut ModuleBase) {
        let Ok(contents) = fs::read_to_string("/proc/loadavg") else {
            return;
        };
        let mut parts = contents.split_whitespace();
        let l1 = parts.next().unwrap_or("");
        let l2 = parts.next().unwrap_or("");
        let l3 = parts.next().unwrap_or("");
        let text = format_with(&self.format, |c, out| match c {
            b'1' => out.push_str(l1),
            b'2' => out.push_str(l2),
            b'3' => out.push_str(l3),
            _ => {}
        });
        base.set_text(text);
    }
}

struct LoadInstance {
    module: LoadModule,
    base: ModuleBase,
}

impl ModuleInstance for LoadInstance {
    fn parse_option(&mut self, key: &str, value: &str) -> bool {
        match key {
            "format" => {
                self.module.format = value.to_string();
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
            name: "load",
            instance: None,
            base: self.base,
            module: self.module,
        })
    }
}

pub fn factory() -> ModuleFactory {
    ModuleFactory {
        name: "load",
        build: || {
            Box::new(LoadInstance {
                module: LoadModule::default(),
                base: ModuleBase::default(),
            })
        },
    }
}
