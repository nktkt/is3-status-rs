use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickEvent {
    Left = 1,
    Middle = 2,
    Right = 3,
    WheelUp = 4,
    WheelDown = 5,
}

impl ClickEvent {
    pub fn from_u32(v: u32) -> Option<Self> {
        match v {
            1 => Some(Self::Left),
            2 => Some(Self::Middle),
            3 => Some(Self::Right),
            4 => Some(Self::WheelUp),
            5 => Some(Self::WheelDown),
            _ => None,
        }
    }
}

pub mod click_modifiers {
    pub const SHIFT: u32 = 1 << 0;
    pub const CONTROL: u32 = 1 << 1;
    pub const MOD1: u32 = 1 << 2;
    pub const MOD2: u32 = 1 << 3;
    pub const MOD3: u32 = 1 << 4;
    pub const MOD4: u32 = 1 << 5;
    pub const MOD5: u32 = 1 << 6;
}

#[derive(Default, Debug)]
pub struct ModuleBase {
    pub interval: i64,
    pub cached_fulltext: Option<String>,
    pub cached_color: Option<String>,
}

impl ModuleBase {
    pub fn set_color(&mut self, color: &str) {
        self.cached_color = Some(color.to_string());
    }
    pub fn clear_color(&mut self) {
        self.cached_color = None;
    }
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.cached_fulltext = Some(text.into());
    }
}

pub trait StatusModule: Send {
    fn init(&mut self, base: &mut ModuleBase) -> bool {
        let _ = base;
        true
    }
    fn recache(&mut self, base: &mut ModuleBase);
    fn handle_click(&mut self, base: &mut ModuleBase, event: ClickEvent, modifiers: u32) {
        let _ = (base, event, modifiers);
    }
}

#[derive(Debug, Default)]
pub struct GeneralSettings {
    pub interval: i64,
    pub color_bad: Option<String>,
    pub color_degraded: Option<String>,
    pub color_good: Option<String>,
}

impl GeneralSettings {
    pub fn defaults() -> Self {
        Self {
            interval: 1,
            color_bad: None,
            color_degraded: None,
            color_good: None,
        }
    }
}

pub static GENERAL: Mutex<Option<GeneralSettings>> = Mutex::new(None);

pub fn general_get<R>(f: impl FnOnce(&GeneralSettings) -> R) -> R {
    let guard = GENERAL.lock().unwrap();
    let g = guard.as_ref().expect("general settings not initialized");
    f(g)
}

pub fn general_init(s: GeneralSettings) {
    *GENERAL.lock().unwrap() = Some(s);
}

pub trait OptionParse {
    fn parse_option(&mut self, key: &str, value: &str) -> bool;
}

pub type ModuleBuilder = fn() -> Box<dyn ModuleInstance>;

pub trait ModuleInstance: Send {
    fn parse_option(&mut self, key: &str, value: &str) -> bool;
    fn parse_base(&mut self, key: &str, value: &str) -> bool;
    fn finalize(self: Box<Self>) -> Box<dyn ModuleRun>;
}

pub trait ModuleRun: Send {
    fn name(&self) -> &str;
    fn instance(&self) -> Option<&str>;
    fn set_instance(&mut self, name: Option<String>);
    fn base(&self) -> &ModuleBase;
    fn base_mut(&mut self) -> &mut ModuleBase;
    fn module_init(&mut self) -> bool;
    fn recache(&mut self);
    fn handle_click(&mut self, event: ClickEvent, modifiers: u32);
}

pub struct ModuleFactory {
    pub name: &'static str,
    pub build: ModuleBuilder,
}

pub struct GenericRun<M: StatusModule + 'static> {
    pub name: &'static str,
    pub instance: Option<String>,
    pub base: ModuleBase,
    pub module: M,
}

impl<M: StatusModule + 'static> ModuleRun for GenericRun<M> {
    fn name(&self) -> &str {
        self.name
    }
    fn instance(&self) -> Option<&str> {
        self.instance.as_deref()
    }
    fn set_instance(&mut self, name: Option<String>) {
        self.instance = name;
    }
    fn base(&self) -> &ModuleBase {
        &self.base
    }
    fn base_mut(&mut self) -> &mut ModuleBase {
        &mut self.base
    }
    fn module_init(&mut self) -> bool {
        self.module.init(&mut self.base)
    }
    fn recache(&mut self) {
        self.module.recache(&mut self.base);
    }
    fn handle_click(&mut self, event: ClickEvent, modifiers: u32) {
        self.module.handle_click(&mut self.base, event, modifiers);
    }
}

pub fn parse_base_kv(base: &mut ModuleBase, key: &str, value: &str) -> bool {
    match key {
        "interval" => {
            base.interval = value.parse().unwrap_or(0);
            true
        }
        _ => false,
    }
}

pub fn parse_byte_threshold(value: &str) -> Option<i64> {
    let t = value.trim();
    if let Some(rest) = t.strip_suffix('%') {
        return rest.trim().parse::<i64>().ok().map(|v| -v.abs());
    }
    let bytes = parse_byte_size(t)?;
    Some(bytes as i64)
}

pub fn parse_byte_size(s: &str) -> Option<u64> {
    let s = s.trim();
    let (num_part, suf) = s
        .find(|c: char| c.is_ascii_alphabetic())
        .map(|i| (&s[..i], &s[i..]))
        .unwrap_or((s, ""));
    let num: f64 = num_part.trim().parse().ok()?;
    let mult = match suf.trim() {
        "" | "B" => 1u64,
        "K" | "KB" => 1_000,
        "Ki" | "KiB" => 1 << 10,
        "M" | "MB" => 1_000_000,
        "Mi" | "MiB" => 1 << 20,
        "G" | "GB" => 1_000_000_000,
        "Gi" | "GiB" => 1 << 30,
        "T" | "TB" => 1_000_000_000_000,
        "Ti" | "TiB" => 1u64 << 40,
        _ => return None,
    };
    Some((num * mult as f64) as u64)
}
