use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use crate::core::{general_init, GeneralSettings, ModuleInstance, ModuleRun};
use crate::modules::registry;

pub struct ParsedConfig {
    pub general: GeneralSettings,
    pub runs: Vec<Box<dyn ModuleRun>>,
}

pub fn open_config(arg_path: Option<&str>) -> Option<PathBuf> {
    let candidates = config_candidates(arg_path);
    candidates.into_iter().find(|p| p.is_file())
}

fn config_candidates(arg_path: Option<&str>) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(p) = arg_path {
        v.push(PathBuf::from(p));
    }
    if let Ok(p) = std::env::var("IS3_STATUS_CONFIG") {
        if !p.is_empty() {
            v.push(PathBuf::from(p));
        }
    }
    if let Ok(p) = std::env::var("XDG_CONFIG_HOME") {
        if !p.is_empty() {
            v.push(PathBuf::from(p).join("is3-status.conf"));
        }
    }
    if let Ok(p) = std::env::var("HOME") {
        let home = PathBuf::from(p);
        v.push(home.join(".config/is3-status.conf"));
        v.push(home.join(".is3-status.conf"));
    }
    v.push(PathBuf::from("/etc/is3-status.conf"));
    v
}

pub fn parse(arg_path: Option<&str>) -> Result<ParsedConfig, String> {
    let path = open_config(arg_path).ok_or_else(|| "config not found".to_string())?;
    parse_file(&path)
}

pub fn parse_file(path: &Path) -> Result<ParsedConfig, String> {
    let f = File::open(path).map_err(|e| format!("open {}: {}", path.display(), e))?;
    let reader = BufReader::new(f);

    let mut general = GeneralSettings::defaults();
    let mut runs: Vec<Box<dyn ModuleRun>> = Vec::new();
    let mut current: Option<Box<dyn ModuleInstance>> = None;
    let mut current_name: Option<&'static str> = None;
    let mut current_instance: Option<String> = None;

    let registry = registry();

    for (lineno, line) in reader.lines().enumerate() {
        let line = line.map_err(|e| format!("line {}: {}", lineno + 1, e))?;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }

        if let Some(rest) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            // close prior section
            if let Some(inst) = current.take() {
                let mut run = inst.finalize();
                run.set_instance(current_instance.take());
                runs.push(run);
            }

            let (mod_name, instance) = match rest.find(char::is_whitespace) {
                Some(i) => (rest[..i].trim().to_string(), Some(rest[i..].trim().to_string())),
                None => (rest.trim().to_string(), None),
            };
            let factory = registry
                .iter()
                .find(|f| f.name == mod_name)
                .ok_or_else(|| format!("unknown module [{}]", mod_name))?;
            current = Some((factory.build)());
            current_name = Some(factory.name);
            current_instance = instance;
            continue;
        }

        let Some(eq) = trimmed.find('=') else {
            return Err(format!("bad line {}: {}", lineno + 1, line));
        };
        let key = trimmed[..eq].trim();
        let value = trimmed[eq + 1..].trim();

        if let Some(inst) = current.as_mut() {
            if !inst.parse_base(key, value) && !inst.parse_option(key, value) {
                eprintln!("unknown option [{}] in section {:?}", key, current_name);
            }
        } else {
            apply_general(&mut general, key, value);
        }
    }

    if let Some(inst) = current.take() {
        let mut run = inst.finalize();
        run.set_instance(current_instance.take());
        runs.push(run);
    }

    if runs.is_empty() {
        return Err("config has no module sections".to_string());
    }

    if general.interval <= 0 {
        general.interval = 1;
    }

    general_init(GeneralSettings {
        interval: general.interval,
        color_bad: general.color_bad.clone(),
        color_degraded: general.color_degraded.clone(),
        color_good: general.color_good.clone(),
    });

    Ok(ParsedConfig { general, runs })
}

fn apply_general(g: &mut GeneralSettings, key: &str, value: &str) {
    match key {
        "interval" => g.interval = value.parse().unwrap_or(1),
        "color_bad" => g.color_bad = Some(value.to_string()),
        "color_degraded" => g.color_degraded = Some(value.to_string()),
        "color_good" => g.color_good = Some(value.to_string()),
        _ => eprintln!("unknown general option [{}]", key),
    }
}

