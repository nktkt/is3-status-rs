//! `date` module — port of cmd_date.c.
//!
//! Options:
//!   format = strftime-style format string (required)
//!   timezone = optional TZ override
//!   interval (base) = polling interval in seconds

use chrono::{Local, TimeZone};
use chrono_tz::Tz;

use crate::core::{
    parse_base_kv, GenericRun, ModuleBase, ModuleFactory, ModuleInstance, ModuleRun, StatusModule,
};

#[derive(Default)]
struct DateModule {
    format: String,
    timezone: Option<String>,
}

impl StatusModule for DateModule {
    fn init(&mut self, _base: &mut ModuleBase) -> bool {
        !self.format.is_empty()
    }

    fn recache(&mut self, base: &mut ModuleBase) {
        let formatted = match self.timezone.as_deref().and_then(|tz| tz.parse::<Tz>().ok()) {
            Some(tz) => {
                let now = chrono::Utc::now();
                tz.from_utc_datetime(&now.naive_utc())
                    .format(&self.format)
                    .to_string()
            }
            None => Local::now().format(&self.format).to_string(),
        };
        base.set_text(formatted);
    }
}

struct DateInstance {
    module: DateModule,
    base: ModuleBase,
}

impl ModuleInstance for DateInstance {
    fn parse_option(&mut self, key: &str, value: &str) -> bool {
        match key {
            "format" => {
                self.module.format = value.to_string();
                true
            }
            "timezone" => {
                self.module.timezone = Some(value.to_string());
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
            name: "date",
            instance: None,
            base: self.base,
            module: self.module,
        })
    }
}

pub fn factory() -> ModuleFactory {
    ModuleFactory {
        name: "date",
        build: || {
            Box::new(DateInstance {
                module: DateModule::default(),
                base: ModuleBase::default(),
            })
        },
    }
}
