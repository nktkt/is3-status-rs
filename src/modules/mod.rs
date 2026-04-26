use crate::core::ModuleFactory;

pub mod date;
pub mod load;
pub mod memory;
pub mod disk_usage;
pub mod cpu_temp;
pub mod battery;
pub mod backlight;
pub mod run_watch;

#[cfg(target_os = "linux")]
pub mod eth;
#[cfg(target_os = "linux")]
pub mod volume_alsa;
#[cfg(target_os = "linux")]
pub mod sway_language;
#[cfg(target_os = "linux")]
pub mod x11_language;
#[cfg(target_os = "linux")]
pub mod mpris;
#[cfg(target_os = "linux")]
pub mod systemd_watch;

pub fn registry() -> Vec<ModuleFactory> {
    let mut v: Vec<ModuleFactory> = Vec::new();
    v.push(date::factory());
    v.push(load::factory());
    v.push(memory::factory());
    v.push(disk_usage::factory());
    v.push(cpu_temp::factory());
    v.push(battery::factory());
    v.push(backlight::factory());
    v.push(run_watch::factory());

    #[cfg(target_os = "linux")]
    {
        v.push(eth::factory());
        v.push(volume_alsa::factory());
        v.push(sway_language::factory());
        v.push(x11_language::factory());
        v.push(mpris::factory());
        v.push(systemd_watch::factory());
    }

    v
}
