//! `run_watch` module — port of cmd_run_watch.c.
//!
//! Watches a PID file. Reads the PID from `path` and probes liveness via
//! `kill(pid, 0)`; the process is considered alive if the call succeeds or
//! errors with `EPERM` (we know it exists but we can't signal it).
//!
//! Options:
//!   path = path to the PID file (required)
//!   text_up = displayed when the process is running (default "Running")
//!   text_down = displayed when not running (default "Not Running")
//!   interval (base) = polling interval in seconds

use std::fs;

use crate::core::{
    parse_base_kv, GenericRun, ModuleBase, ModuleFactory, ModuleInstance, ModuleRun, StatusModule,
};

struct RunWatchModule {
    path: String,
    text_up: String,
    text_down: String,
}

impl Default for RunWatchModule {
    fn default() -> Self {
        Self {
            path: String::new(),
            text_up: String::new(),
            text_down: String::new(),
        }
    }
}

fn pid_alive(pid: libc::pid_t) -> bool {
    if pid <= 0 {
        return false;
    }
    // kill(pid, 0) returns 0 if we are allowed to signal the process,
    // or fails with EPERM if the process exists but we lack permission.
    // Either case means the process is alive.
    let rc = unsafe { libc::kill(pid, 0) };
    if rc == 0 {
        return true;
    }
    let err = std::io::Error::last_os_error();
    err.raw_os_error() == Some(libc::EPERM)
}

impl StatusModule for RunWatchModule {
    fn init(&mut self, _base: &mut ModuleBase) -> bool {
        if self.path.is_empty() {
            return false;
        }
        if self.text_down.is_empty() {
            self.text_down = "Not Running".to_string();
        }
        if self.text_up.is_empty() {
            self.text_up = "Running".to_string();
        }
        true
    }

    fn recache(&mut self, base: &mut ModuleBase) {
        let mut alive = false;
        if let Ok(contents) = fs::read_to_string(&self.path) {
            let trimmed = contents.trim();
            // atol() in C stops at the first non-numeric byte; strip there.
            let end = trimmed
                .find(|c: char| !c.is_ascii_digit() && c != '-' && c != '+')
                .unwrap_or(trimmed.len());
            if let Ok(pid) = trimmed[..end].parse::<libc::pid_t>() {
                alive = pid_alive(pid);
            }
        }
        let text = if alive { &self.text_up } else { &self.text_down };
        base.set_text(text.clone());
    }
}

struct RunWatchInstance {
    module: RunWatchModule,
    base: ModuleBase,
}

impl ModuleInstance for RunWatchInstance {
    fn parse_option(&mut self, key: &str, value: &str) -> bool {
        match key {
            "path" => {
                self.module.path = value.to_string();
                true
            }
            "text_up" => {
                self.module.text_up = value.to_string();
                true
            }
            "text_down" => {
                self.module.text_down = value.to_string();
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
            name: "run_watch",
            instance: None,
            base: self.base,
            module: self.module,
        })
    }
}

pub fn factory() -> ModuleFactory {
    ModuleFactory {
        name: "run_watch",
        build: || {
            Box::new(RunWatchInstance {
                module: RunWatchModule::default(),
                base: ModuleBase::default(),
            })
        },
    }
}
