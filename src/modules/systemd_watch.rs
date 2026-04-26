//! `systemd_watch` module — port of cmd_systemd_watch.c.
//!
//! Watches a systemd unit's `ActiveState` property. On init it calls
//! `org.freedesktop.systemd1.Manager.LoadUnit` to resolve the unit object
//! path, then re-fetches `ActiveState` on each `recache`. The C version
//! only fetched on poll; this Rust port additionally subscribes to
//! `PropertiesChanged` so updates are picked up promptly while still
//! honouring the configured `interval`.
//!
//! Options (matching C exactly):
//!   service       = unit name, e.g. "ssh.service" (required)
//!   use_user_bus  = 0/1 — connect to user bus instead of system bus (default 0)
//!   interval      = polling interval (base option)

#[cfg(target_os = "linux")]
pub use linux::factory;

#[cfg(target_os = "linux")]
mod linux {
    use std::sync::{Arc, Mutex};
    use std::thread;

    use futures_util::stream::StreamExt;
    use tokio::runtime::Builder;
    use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
    use zbus::zvariant::OwnedValue;
    use zbus::Connection;

    use crate::core::{
        general_get, parse_base_kv, GenericRun, ModuleBase, ModuleFactory, ModuleInstance,
        ModuleRun, StatusModule,
    };

    const SYSTEMD_DEST: &str = "org.freedesktop.systemd1";
    const MANAGER_PATH: &str = "/org/freedesktop/systemd1";
    const MANAGER_IFACE: &str = "org.freedesktop.systemd1.Manager";
    const UNIT_IFACE: &str = "org.freedesktop.systemd1.Unit";
    const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";

    enum Cmd {
        Refresh,
    }

    struct SystemdWatchModule {
        service_name: Option<String>,
        use_user_bus: i64,

        active_state: Arc<Mutex<Option<String>>>,
        cmd_tx: Option<UnboundedSender<Cmd>>,
        _rt_thread: Option<thread::JoinHandle<()>>,
        ready: bool,
    }

    impl Default for SystemdWatchModule {
        fn default() -> Self {
            Self {
                service_name: None,
                use_user_bus: 0,
                active_state: Arc::new(Mutex::new(None)),
                cmd_tx: None,
                _rt_thread: None,
                ready: false,
            }
        }
    }

    impl StatusModule for SystemdWatchModule {
        fn init(&mut self, _base: &mut ModuleBase) -> bool {
            let Some(service) = self.service_name.clone() else {
                return false;
            };
            let use_user_bus = self.use_user_bus != 0;

            let state = Arc::clone(&self.active_state);
            let (cmd_tx, mut cmd_rx) = unbounded_channel::<Cmd>();
            self.cmd_tx = Some(cmd_tx);

            // Channel for init result back to main thread.
            let (init_tx, init_rx) = std::sync::mpsc::channel::<bool>();

            let handle_res = thread::Builder::new()
                .name("systemd-watch-dbus".into())
                .spawn(move || {
                    let rt = match Builder::new_current_thread().enable_all().build() {
                        Ok(rt) => rt,
                        Err(e) => {
                            eprintln!("systemd_watch: failed to build runtime: {}", e);
                            let _ = init_tx.send(false);
                            return;
                        }
                    };
                    rt.block_on(async move {
                        let conn_res = if use_user_bus {
                            Connection::session().await
                        } else {
                            Connection::system().await
                        };
                        let conn = match conn_res {
                            Ok(c) => c,
                            Err(e) => {
                                eprintln!(
                                    "systemd_watch: failed to connect to {} bus: {}",
                                    if use_user_bus { "user" } else { "system" },
                                    e
                                );
                                let _ = init_tx.send(false);
                                return;
                            }
                        };

                        let unit_path = match load_unit(&conn, &service).await {
                            Ok(p) => p,
                            Err(e) => {
                                eprintln!("systemd_watch: LoadUnit failed: {}", e);
                                let _ = init_tx.send(false);
                                return;
                            }
                        };

                        // Initial fetch of ActiveState.
                        if let Ok(s) = get_active_state(&conn, &unit_path).await {
                            *state.lock().unwrap() = Some(s);
                        }
                        let _ = init_tx.send(true);

                        // Subscribe to PropertiesChanged on the unit path.
                        let rule = match zbus::MatchRule::builder()
                            .msg_type(zbus::message::Type::Signal)
                            .sender(SYSTEMD_DEST)
                            .and_then(|b| b.path(unit_path.as_str()))
                            .and_then(|b| b.interface(PROPS_IFACE))
                            .and_then(|b| b.member("PropertiesChanged"))
                            .map(|b| b.build())
                        {
                            Ok(r) => r,
                            Err(e) => {
                                eprintln!("systemd_watch: failed to build match rule: {}", e);
                                return;
                            }
                        };

                        let stream_res =
                            zbus::MessageStream::for_match_rule(rule, &conn, None).await;
                        let mut stream = match stream_res {
                            Ok(s) => s,
                            Err(e) => {
                                eprintln!("systemd_watch: failed to subscribe: {}", e);
                                return;
                            }
                        };

                        loop {
                            tokio::select! {
                                msg = stream.next() => {
                                    if msg.is_none() { break; }
                                    if let Ok(s) = get_active_state(&conn, &unit_path).await {
                                        *state.lock().unwrap() = Some(s);
                                    }
                                }
                                cmd = cmd_rx.recv() => {
                                    let Some(cmd) = cmd else { break };
                                    match cmd {
                                        Cmd::Refresh => {
                                            if let Ok(s) = get_active_state(&conn, &unit_path).await {
                                                *state.lock().unwrap() = Some(s);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    });
                });
            let handle = match handle_res {
                Ok(h) => h,
                Err(e) => {
                    eprintln!("systemd_watch: failed to spawn thread: {}", e);
                    return false;
                }
            };
            self._rt_thread = Some(handle);

            let ok = init_rx.recv().unwrap_or(false);
            self.ready = ok;
            ok
        }

        fn recache(&mut self, base: &mut ModuleBase) {
            if !self.ready {
                return;
            }
            // Trigger a fresh fetch in the background — analogous to the C
            // version which queried the property each recache.
            if let Some(tx) = self.cmd_tx.as_ref() {
                let _ = tx.send(Cmd::Refresh);
            }

            let snapshot = self.active_state.lock().unwrap().clone();
            match snapshot {
                Some(s) => {
                    if s != "active" {
                        if let Some(c) = general_get(|g| g.color_bad.clone()) {
                            base.set_color(&c);
                        }
                    } else {
                        base.clear_color();
                    }
                    base.set_text(s);
                }
                None => {
                    base.cached_fulltext = None;
                    base.clear_color();
                }
            }
        }
    }

    async fn load_unit(conn: &Connection, service: &str) -> zbus::Result<String> {
        let reply = conn
            .call_method(
                Some(SYSTEMD_DEST),
                MANAGER_PATH,
                Some(MANAGER_IFACE),
                "LoadUnit",
                &(service,),
            )
            .await?;
        let path: zbus::zvariant::OwnedObjectPath = reply.body().deserialize()?;
        Ok(path.as_str().to_string())
    }

    async fn get_active_state(conn: &Connection, unit_path: &str) -> zbus::Result<String> {
        let reply = conn
            .call_method(
                Some(SYSTEMD_DEST),
                unit_path,
                Some(PROPS_IFACE),
                "Get",
                &(UNIT_IFACE, "ActiveState"),
            )
            .await?;
        let v: OwnedValue = reply.body().deserialize()?;
        let s = String::try_from(v)?;
        Ok(s)
    }

    struct SystemdWatchInstance {
        module: SystemdWatchModule,
        base: ModuleBase,
    }

    impl ModuleInstance for SystemdWatchInstance {
        fn parse_option(&mut self, key: &str, value: &str) -> bool {
            match key {
                "service" => {
                    self.module.service_name = Some(value.to_string());
                    true
                }
                "use_user_bus" => {
                    self.module.use_user_bus = value.parse().unwrap_or(0);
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
                name: "systemd_watch",
                instance: None,
                base: self.base,
                module: self.module,
            })
        }
    }

    pub fn factory() -> ModuleFactory {
        ModuleFactory {
            name: "systemd_watch",
            build: || {
                Box::new(SystemdWatchInstance {
                    module: SystemdWatchModule::default(),
                    base: ModuleBase::default(),
                })
            },
        }
    }
}
