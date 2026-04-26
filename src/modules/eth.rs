//! `eth` module — port of cmd_eth.c.
//!
//! Options:
//!   interface = interface name (required, e.g. "eth0", "wlan0")
//!   format_up = format string when interface is up (default "%a")
//!   format_down = format string when interface is down (optional)
//!   interval (base) = polling interval in seconds
//!
//! Format placeholders:
//!   %a / %A : prefer IPv4, fall back to IPv6
//!   %4      : IPv4 only
//!   %6      : IPv6 only
//!
//! NOTE: The C version subscribes to RTNETLINK for link-state and address
//! changes. To keep the dependency footprint small and the code simple, the
//! Rust port re-reads `getifaddrs()` on every `interval` tick instead of
//! reacting to netlink events. Set `interval` to a small value if you want
//! near-real-time updates.

use crate::core::{ModuleFactory, ModuleInstance};

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::CStr;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use crate::core::{
        general_get, parse_base_kv, GenericRun, ModuleBase, ModuleInstance, ModuleRun,
        StatusModule,
    };
    use crate::vprint::format_with;

    #[derive(Default)]
    pub(super) struct EthModule {
        interface: String,
        format_up: String,
        format_down: Option<String>,
    }

    struct IfState {
        is_down: bool,
        ip4: Option<String>,
        ip6: Option<String>,
    }

    fn read_iface(target: &str) -> IfState {
        let mut state = IfState {
            is_down: true,
            ip4: None,
            ip6: None,
        };

        let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
        let rc = unsafe { libc::getifaddrs(&mut head) };
        if rc != 0 || head.is_null() {
            return state;
        }

        let mut cur = head;
        while !cur.is_null() {
            let entry = unsafe { &*cur };
            if entry.ifa_name.is_null() {
                cur = entry.ifa_next;
                continue;
            }
            let name = unsafe { CStr::from_ptr(entry.ifa_name) };
            if name.to_bytes() == target.as_bytes() {
                let up = (entry.ifa_flags & libc::IFF_UP as u32) != 0;
                let running = (entry.ifa_flags & libc::IFF_RUNNING as u32) != 0;
                if up && running {
                    state.is_down = false;
                }

                if !entry.ifa_addr.is_null() {
                    let family = unsafe { (*entry.ifa_addr).sa_family } as i32;
                    if family == libc::AF_INET {
                        let sa = entry.ifa_addr as *const libc::sockaddr_in;
                        let raw = unsafe { (*sa).sin_addr.s_addr };
                        // sin_addr is in network byte order; Ipv4Addr::from
                        // takes host-order octets via u32::from_be.
                        let ip = Ipv4Addr::from(u32::from_be(raw));
                        if state.ip4.is_none() {
                            state.ip4 = Some(IpAddr::V4(ip).to_string());
                        }
                    } else if family == libc::AF_INET6 {
                        let sa = entry.ifa_addr as *const libc::sockaddr_in6;
                        let bytes = unsafe { (*sa).sin6_addr.s6_addr };
                        let ip = Ipv6Addr::from(bytes);
                        // Skip link-local ::1 / fe80:: only if we already
                        // have a non-link-local? Match C exactly: take the
                        // first IPv6 reported by the kernel.
                        if state.ip6.is_none() {
                            state.ip6 = Some(IpAddr::V6(ip).to_string());
                        }
                    }
                }
            }
            cur = entry.ifa_next;
        }

        unsafe { libc::freeifaddrs(head) };
        state
    }

    impl StatusModule for EthModule {
        fn init(&mut self, _base: &mut ModuleBase) -> bool {
            if self.interface.is_empty() {
                return false;
            }
            if self.format_up.is_empty() {
                self.format_up = "%a".to_string();
            }
            true
        }

        fn recache(&mut self, base: &mut ModuleBase) {
            let state = read_iface(&self.interface);

            let fmt = if state.is_down {
                self.format_down
                    .as_deref()
                    .unwrap_or(self.format_up.as_str())
            } else {
                self.format_up.as_str()
            };

            let mut no_ip = false;
            let text = format_with(fmt, |c, out| {
                let addr: Option<&str> = match c {
                    b'a' | b'A' => state
                        .ip4
                        .as_deref()
                        .or(state.ip6.as_deref()),
                    b'4' => state.ip4.as_deref(),
                    b'6' => state.ip6.as_deref(),
                    _ => None,
                };
                match addr {
                    Some(s) => out.push_str(s),
                    None => {
                        no_ip = true;
                        out.push_str("no IP");
                    }
                }
            });
            base.set_text(text);

            let color = if state.is_down {
                general_get(|g| g.color_bad.clone())
            } else if no_ip {
                general_get(|g| g.color_degraded.clone())
            } else {
                general_get(|g| g.color_good.clone())
            };
            match color {
                Some(c) => base.set_color(&c),
                None => base.clear_color(),
            }
        }
    }

    pub(super) struct EthInstance {
        module: EthModule,
        base: ModuleBase,
    }

    impl EthInstance {
        pub(super) fn new() -> Self {
            Self {
                module: EthModule::default(),
                base: ModuleBase::default(),
            }
        }
    }

    impl ModuleInstance for EthInstance {
        fn parse_option(&mut self, key: &str, value: &str) -> bool {
            match key {
                "interface" => {
                    self.module.interface = value.to_string();
                    true
                }
                "format_up" => {
                    self.module.format_up = value.to_string();
                    true
                }
                "format_down" => {
                    self.module.format_down = Some(value.to_string());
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
                name: "eth",
                instance: None,
                base: self.base,
                module: self.module,
            })
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use crate::core::{
        parse_base_kv, GenericRun, ModuleBase, ModuleInstance, ModuleRun, StatusModule,
    };

    #[derive(Default)]
    pub(super) struct EthModule;

    impl StatusModule for EthModule {
        fn recache(&mut self, base: &mut ModuleBase) {
            base.set_text("n/a");
        }
    }

    pub(super) struct EthInstance {
        module: EthModule,
        base: ModuleBase,
    }

    impl EthInstance {
        pub(super) fn new() -> Self {
            Self {
                module: EthModule::default(),
                base: ModuleBase::default(),
            }
        }
    }

    impl ModuleInstance for EthInstance {
        fn parse_option(&mut self, _key: &str, _value: &str) -> bool {
            true
        }
        fn parse_base(&mut self, key: &str, value: &str) -> bool {
            parse_base_kv(&mut self.base, key, value)
        }
        fn finalize(self: Box<Self>) -> Box<dyn ModuleRun> {
            Box::new(GenericRun {
                name: "eth",
                instance: None,
                base: self.base,
                module: self.module,
            })
        }
    }
}

pub fn factory() -> ModuleFactory {
    ModuleFactory {
        name: "eth",
        build: || {
            let inst: Box<dyn ModuleInstance> = Box::new(imp::EthInstance::new());
            inst
        },
    }
}
