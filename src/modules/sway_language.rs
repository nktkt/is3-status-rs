//! `sway_language` module — port of cmd_sway_language.c.
//!
//! Connects to the Sway IPC socket (`$SWAYSOCK`) using the i3-ipc framing
//! (`"i3-ipc"` magic, little-endian u32 length, u32 type, then JSON payload),
//! subscribes to `input` events, and on each event re-issues `GET_INPUTS` so
//! we can extract the current `xkb_active_layout_name` for the configured
//! `keyboard-name`.
//!
//! Options:
//!   keyboard-name = identifier of the input we follow (required)
//!   interval (base) = poll cadence; defaults to event-driven
//!
//! The status text is the raw layout name — no format string in the C
//! original.

use std::env;
use std::io::Write;
use std::os::unix::io::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};

use crate::core::{
    parse_base_kv, GenericRun, ModuleBase, ModuleFactory, ModuleInstance, ModuleRun, StatusModule,
};
use crate::fdpoll;

const IPC_MAGIC: &[u8; 6] = b"i3-ipc";
const IPC_HEADER_LEN: usize = 14;
const IPC_TYPE_SUBSCRIBE: u32 = 2;
const IPC_TYPE_GET_INPUTS: u32 = 100;

/// Shared state available to both the StatusModule (for recache / polling)
/// and the fdpoll handler (for event-driven updates).
struct Shared {
    socket: UnixStream,
    keyboard_name: String,
    layout: Option<String>,
}

#[derive(Default)]
struct SwayLanguageModule {
    keyboard_name: String,
    shared: Option<Arc<Mutex<Shared>>>,
}

fn write_message(sock: &mut UnixStream, msg_type: u32, payload: &[u8]) -> std::io::Result<()> {
    let mut header = [0u8; IPC_HEADER_LEN];
    header[..6].copy_from_slice(IPC_MAGIC);
    header[6..10].copy_from_slice(&(payload.len() as u32).to_ne_bytes());
    header[10..14].copy_from_slice(&msg_type.to_ne_bytes());
    sock.write_all(&header)?;
    if !payload.is_empty() {
        sock.write_all(payload)?;
    }
    Ok(())
}

/// Reads exactly `n` bytes from a non-blocking-able fd, busy-looping over
/// `WouldBlock`. The Sway IPC socket is left blocking outside the fdpoll
/// callback path, but we still treat partial reads defensively.
fn read_exact_blocking(fd: RawFd, buf: &mut [u8]) -> std::io::Result<()> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = unsafe {
            libc::read(
                fd,
                buf[filled..].as_mut_ptr() as *mut libc::c_void,
                buf.len() - filled,
            )
        };
        if n > 0 {
            filled += n as usize;
        } else if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "sway ipc closed",
            ));
        } else {
            let err = std::io::Error::last_os_error();
            match err.kind() {
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted => continue,
                _ => return Err(err),
            }
        }
    }
    Ok(())
}

fn read_message(fd: RawFd) -> std::io::Result<(u32, Vec<u8>)> {
    let mut header = [0u8; IPC_HEADER_LEN];
    read_exact_blocking(fd, &mut header)?;
    if &header[..6] != IPC_MAGIC {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "bad i3-ipc magic",
        ));
    }
    let size =
        u32::from_ne_bytes([header[6], header[7], header[8], header[9]]) as usize;
    let msg_type =
        u32::from_ne_bytes([header[10], header[11], header[12], header[13]]);
    let mut payload = vec![0u8; size];
    if size > 0 {
        read_exact_blocking(fd, &mut payload)?;
    }
    Ok((msg_type, payload))
}

/// Walk the JSON payload from `GET_INPUTS` (or an `input` event) and pick out
/// the `xkb_active_layout_name` of the input whose `identifier` matches.
fn parse_layout(payload: &[u8], keyboard_name: &str) -> Option<String> {
    let json: serde_json::Value = serde_json::from_slice(payload).ok()?;
    match &json {
        // GET_INPUTS replies with an array of inputs.
        serde_json::Value::Array(arr) => {
            for entry in arr {
                if let Some(layout) = match_input(entry, keyboard_name) {
                    return Some(layout);
                }
            }
            None
        }
        // Subscribed `input` events deliver a single object with a `change`
        // and `input` field.
        serde_json::Value::Object(map) => {
            if let Some(input) = map.get("input") {
                match_input(input, keyboard_name)
            } else {
                match_input(&json, keyboard_name)
            }
        }
        _ => None,
    }
}

fn match_input(value: &serde_json::Value, keyboard_name: &str) -> Option<String> {
    let obj = value.as_object()?;
    let id = obj.get("identifier")?.as_str()?;
    if id != keyboard_name {
        return None;
    }
    obj.get("xkb_active_layout_name")?
        .as_str()
        .map(str::to_string)
}

impl StatusModule for SwayLanguageModule {
    fn init(&mut self, base: &mut ModuleBase) -> bool {
        if self.keyboard_name.is_empty() {
            eprintln!("sway-language: keyboard-name option is required");
            return false;
        }
        let sock_path = match env::var("SWAYSOCK") {
            Ok(p) if !p.is_empty() => p,
            _ => {
                eprintln!("sway-language: empty SWAYSOCK");
                return false;
            }
        };

        let mut socket = match UnixStream::connect(&sock_path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("sway-language: connect({}) failed: {}", sock_path, e);
                return false;
            }
        };

        // SUBSCRIBE to input events.
        if let Err(e) = write_message(&mut socket, IPC_TYPE_SUBSCRIBE, br#"["input"]"#) {
            eprintln!("sway-language: subscribe failed: {}", e);
            return false;
        }

        let raw_fd = socket.as_raw_fd();
        let shared = Arc::new(Mutex::new(Shared {
            socket,
            keyboard_name: self.keyboard_name.clone(),
            layout: None,
        }));

        let shared_for_cb = Arc::clone(&shared);
        fdpoll::add(raw_fd, move || {
            // Drain one IPC message; the Sway socket is now non-blocking
            // courtesy of fdpoll::add. read_message will retry over
            // WouldBlock so we still synchronously consume a full message.
            let fd = match shared_for_cb.lock() {
                Ok(s) => s.socket.as_raw_fd(),
                Err(_) => return false,
            };
            match read_message(fd) {
                Ok((_msg_type, payload)) => {
                    if let Ok(mut s) = shared_for_cb.lock() {
                        if let Some(layout) = parse_layout(&payload, &s.keyboard_name) {
                            s.layout = Some(layout);
                        }
                    }
                    true
                }
                Err(_) => false,
            }
        });

        self.shared = Some(shared);
        // Event-driven; the main loop should not poll us periodically unless
        // the user explicitly set `interval`.
        if base.interval == 0 {
            base.interval = -1;
        }
        // Kick off an initial GET_INPUTS so we have something to display.
        self.recache(base);
        true
    }

    fn recache(&mut self, base: &mut ModuleBase) {
        if let Some(shared) = self.shared.as_ref() {
            // Issue a fresh GET_INPUTS request — the response is consumed by
            // the fdpoll handler.
            if let Ok(mut s) = shared.lock() {
                let _ = write_message(&mut s.socket, IPC_TYPE_GET_INPUTS, &[]);
            }
        }
        if let Some(shared) = self.shared.as_ref() {
            if let Ok(s) = shared.lock() {
                if let Some(layout) = &s.layout {
                    base.set_text(layout.clone());
                }
            }
        }
    }
}

struct SwayLanguageInstance {
    module: SwayLanguageModule,
    base: ModuleBase,
}

impl ModuleInstance for SwayLanguageInstance {
    fn parse_option(&mut self, key: &str, value: &str) -> bool {
        match key {
            "keyboard-name" => {
                self.module.keyboard_name = value.to_string();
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
            name: "sway_language",
            instance: None,
            base: self.base,
            module: self.module,
        })
    }
}

pub fn factory() -> ModuleFactory {
    ModuleFactory {
        name: "sway_language",
        build: || {
            Box::new(SwayLanguageInstance {
                module: SwayLanguageModule::default(),
                base: ModuleBase::default(),
            })
        },
    }
}
