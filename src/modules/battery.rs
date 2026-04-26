//! `battery` module — port of cmd_battery.c.
//!
//! Reads `/sys/devices/virtual/power_supply/{device}/uevent` and chooses one of
//! `format_missing` / `format_discharging` / `format_charging` / `format_full`
//! based on the parsed status. Placeholders: %b int pct, %B float pct, %t time.

use std::fs;

use crate::core::{
    general_get, parse_base_kv, GenericRun, ModuleBase, ModuleFactory, ModuleInstance, ModuleRun,
    StatusModule,
};
use crate::vprint::{duration_hms, format_with};

#[derive(Clone, Copy, PartialEq, Eq)]
enum BatStatus {
    Missing,
    Discharging,
    Charging,
    Full,
}

#[derive(Default)]
struct BatteryModule {
    format_missing: String,
    format_discharging: String,
    format_charging: String,
    format_full: Option<String>,
    device: String,
    last_full_capacity: bool,
    threshold_time: i64,
    threshold_pct: i64,
}

#[derive(Default)]
struct BatInfo {
    status: Option<BatStatus>,
    remaining_w: Option<i64>,
    remaining_ah: Option<i64>,
    present_rate: Option<i64>,
    #[allow(dead_code)]
    voltage: Option<i64>,
    full_capacity: Option<i64>,
    full_design: Option<i64>,
}

fn parse_uevent(path: &str) -> Option<BatInfo> {
    let contents = fs::read_to_string(path).ok()?;
    let mut info = BatInfo::default();
    for line in contents.lines() {
        let Some(rest) = line.strip_prefix("POWER_SUPPLY_") else {
            continue;
        };
        let Some((key, val)) = rest.split_once('=') else {
            continue;
        };
        match key {
            "STATUS" => {
                info.status = Some(match val {
                    "Full" => BatStatus::Full,
                    "Charging" => BatStatus::Charging,
                    _ => BatStatus::Discharging,
                });
            }
            "ENERGY_NOW" => info.remaining_w = val.parse().ok(),
            "CHARGE_NOW" => info.remaining_ah = val.parse().ok(),
            "CURRENT_NOW" | "POWER_NOW" => {
                info.present_rate = val.parse::<i64>().ok().map(|v| v.abs());
            }
            "VOLTAGE_NOW" => info.voltage = val.parse::<i64>().ok().map(|v| v.abs()),
            "ENERGY_FULL" | "CHARGE_FULL" => info.full_capacity = val.parse().ok(),
            "ENERGY_FULL_DESIGN" | "CHARGE_FULL_DESIGN" => info.full_design = val.parse().ok(),
            _ => {}
        }
    }
    Some(info)
}

impl StatusModule for BatteryModule {
    fn init(&mut self, _base: &mut ModuleBase) -> bool {
        if self.device.is_empty() {
            return false;
        }
        if self.format_missing.is_empty()
            || self.format_charging.is_empty()
            || self.format_discharging.is_empty()
        {
            return false;
        }
        if self.format_full.is_none() {
            self.format_full = Some(self.format_charging.clone());
        }
        true
    }

    fn recache(&mut self, base: &mut ModuleBase) {
        let path = format!(
            "/sys/devices/virtual/power_supply/{}/uevent",
            self.device
        );

        let mut status: BatStatus;
        let mut remaining: i64 = -1;
        let mut full_design: i64 = -1;
        let mut present_rate: i64 = -1;

        if let Some(info) = parse_uevent(&path) {
            status = info.status.unwrap_or(BatStatus::Discharging);
            full_design = if self.last_full_capacity {
                info.full_capacity.unwrap_or(-1)
            } else {
                info.full_design.unwrap_or(-1)
            };
            remaining = info.remaining_w.unwrap_or(-1);
            if remaining < 0 {
                remaining = info.remaining_ah.unwrap_or(-1);
            }
            present_rate = info.present_rate.unwrap_or(-1);
            if full_design <= 0 || remaining < 0 {
                status = BatStatus::Missing;
            }
        } else {
            status = BatStatus::Missing;
        }

        let mut remaining_pct = if full_design > 0 {
            remaining as f64 * 100.0 / full_design as f64
        } else {
            0.0
        };
        if self.last_full_capacity && remaining_pct > 100.0 {
            remaining_pct = 100.0;
        }

        let remaining_time = if present_rate > 0 {
            let val = match status {
                BatStatus::Charging => full_design - remaining,
                BatStatus::Discharging => remaining,
                _ => 0,
            };
            // Underlying values are in µAh/µWh and µA/µW; ratio*60 gives minutes.
            val * 60 / present_rate
        } else {
            0
        };

        let color_good = general_get(|g| g.color_good.clone());
        let color_degraded = general_get(|g| g.color_degraded.clone());
        let color_bad = general_get(|g| g.color_bad.clone());
        match status {
            BatStatus::Full => {
                if let Some(c) = color_good {
                    base.set_color(&c);
                } else {
                    base.clear_color();
                }
            }
            BatStatus::Charging => {
                if let Some(c) = color_degraded {
                    base.set_color(&c);
                } else {
                    base.clear_color();
                }
            }
            BatStatus::Discharging
                if (remaining_pct as i64) < self.threshold_pct
                    || remaining_time < self.threshold_time =>
            {
                if let Some(c) = color_bad {
                    base.set_color(&c);
                } else {
                    base.clear_color();
                }
            }
            _ => base.clear_color(),
        }

        let format = match status {
            BatStatus::Missing => &self.format_missing,
            BatStatus::Discharging => &self.format_discharging,
            BatStatus::Charging => &self.format_charging,
            BatStatus::Full => self.format_full.as_ref().unwrap_or(&self.format_charging),
        };
        // remaining_time is in minutes; duration_hms expects seconds.
        let remaining_secs = remaining_time.saturating_mul(60);
        let text = format_with(format, |c, out| match c {
            b'b' => out.push_str(&(remaining_pct as i64).to_string()),
            b'B' => out.push_str(&format!("{:.2}", remaining_pct)),
            b't' => out.push_str(&duration_hms(remaining_secs)),
            _ => {}
        });
        base.set_text(text);
    }
}

struct BatteryInstance {
    module: BatteryModule,
    base: ModuleBase,
}

impl ModuleInstance for BatteryInstance {
    fn parse_option(&mut self, key: &str, value: &str) -> bool {
        match key {
            "device" => {
                self.module.device = value.to_string();
                true
            }
            "format_charging" => {
                self.module.format_charging = value.to_string();
                true
            }
            "format_discharging" => {
                self.module.format_discharging = value.to_string();
                true
            }
            "format_full" => {
                self.module.format_full = Some(value.to_string());
                true
            }
            "format_missing" => {
                self.module.format_missing = value.to_string();
                true
            }
            "last_full_capacity" => {
                self.module.last_full_capacity = value.parse::<i64>().unwrap_or(0) != 0;
                true
            }
            "threshold_pct" => {
                self.module.threshold_pct = value.parse().unwrap_or(0);
                true
            }
            "threshold_time" => {
                self.module.threshold_time = value.parse().unwrap_or(0);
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
            name: "battery",
            instance: None,
            base: self.base,
            module: self.module,
        })
    }
}

pub fn factory() -> ModuleFactory {
    ModuleFactory {
        name: "battery",
        build: || {
            Box::new(BatteryInstance {
                module: BatteryModule::default(),
                base: ModuleBase::default(),
            })
        },
    }
}
