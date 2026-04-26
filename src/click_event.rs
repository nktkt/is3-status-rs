use crate::core::{click_modifiers, ClickEvent};
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::sync::mpsc::Sender;
use std::thread;

#[derive(Debug, Clone)]
pub struct Click {
    pub name: String,
    pub instance: Option<String>,
    pub event: ClickEvent,
    pub modifiers: u32,
}

pub fn spawn_reader(tx: Sender<Click>) {
    thread::Builder::new()
        .name("click-reader".into())
        .spawn(move || {
            let stdin = std::io::stdin();
            let reader = BufReader::new(stdin.lock());
            for line in reader.lines().map_while(Result::ok) {
                let line = line.trim_start_matches([',', '[']);
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                let Ok(v) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                let Some(click) = parse(&v) else { continue };
                let _ = tx.send(click);
            }
        })
        .expect("spawn click-reader");
}

fn parse(v: &Value) -> Option<Click> {
    let name = v.get("name")?.as_str()?.to_string();
    let instance = v.get("instance").and_then(|x| x.as_str()).map(str::to_string);
    let button = v.get("button")?.as_u64()? as u32;
    let event = ClickEvent::from_u32(button)?;
    let modifiers = v
        .get("modifiers")
        .and_then(|m| m.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.as_str())
                .map(modifier_bit)
                .fold(0u32, |a, b| a | b)
        })
        .unwrap_or(0);
    Some(Click {
        name,
        instance,
        event,
        modifiers,
    })
}

fn modifier_bit(s: &str) -> u32 {
    match s {
        "Shift" => click_modifiers::SHIFT,
        "Control" => click_modifiers::CONTROL,
        "Mod1" => click_modifiers::MOD1,
        "Mod2" => click_modifiers::MOD2,
        "Mod3" => click_modifiers::MOD3,
        "Mod4" => click_modifiers::MOD4,
        "Mod5" => click_modifiers::MOD5,
        _ => 0,
    }
}
