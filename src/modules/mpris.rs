//! `mpris` module — port of cmd_mpris.c (+ dbus_monitor.c).
//!
//! Subscribes to `org.mpris.MediaPlayer2.Player` PropertiesChanged signals on
//! the user session bus, tracking PlaybackStatus and Metadata (title/artist/
//! album/length). Click events forward to standard MPRIS player operations.
//!
//! Options (matching C):
//!   mpris_service  = D-Bus service name, e.g. org.mpris.MediaPlayer2.spotify (required)
//!   format_playing = format string when status == "Playing" (default "%T")
//!   format_paused  = format string when status == "Paused"  (default = format_stopped)
//!   format_stopped = format string otherwise               (default "Stopped")
//!
//! Format placeholders:
//!   %A = album, %a = artist, %t = title
//!   %p = position (mm:ss), %l = length (mm:ss)
//!   %T = "<artist> - <title>" (or whichever is present)
//!
//! Click events (matching C):
//!   left           = Previous
//!   left  + Shift/Ctrl = Seek to start (offset = -position)
//!   middle         = PlayPause
//!   middle + Shift/Ctrl = Stop
//!   right          = Next

#[cfg(target_os = "linux")]
pub use linux::factory;

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::Duration;

    use futures_util::stream::StreamExt;
    use tokio::runtime::Builder;
    use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
    use zbus::zvariant::{OwnedValue, Value};
    use zbus::Connection;

    use crate::core::{
        click_modifiers, general_get, parse_base_kv, ClickEvent, GenericRun, ModuleBase,
        ModuleFactory, ModuleInstance, ModuleRun, StatusModule,
    };
    use crate::vprint::{duration_hms, format_with};

    const PLAYER_PATH: &str = "/org/mpris/MediaPlayer2";
    const PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";

    #[derive(Default, Clone, Debug)]
    struct PlayerState {
        playback_status: Option<String>,
        title: Option<String>,
        artist: Option<String>,
        album: Option<String>,
        /// microseconds
        length: i64,
        /// microseconds (only updated on init / explicit fetch)
        position: i64,
    }

    enum Cmd {
        Call(&'static str),
        SeekToStart,
    }

    struct MprisModule {
        mpris_service: Option<String>,
        format_playing: Option<String>,
        format_paused: Option<String>,
        format_stopped: Option<String>,

        state: Arc<Mutex<PlayerState>>,
        cmd_tx: Option<UnboundedSender<Cmd>>,
        // Hold runtime alive for the connection thread.
        _rt_thread: Option<thread::JoinHandle<()>>,
    }

    impl Default for MprisModule {
        fn default() -> Self {
            Self {
                mpris_service: None,
                format_playing: None,
                format_paused: None,
                format_stopped: None,
                state: Arc::new(Mutex::new(PlayerState::default())),
                cmd_tx: None,
                _rt_thread: None,
            }
        }
    }

    impl StatusModule for MprisModule {
        fn init(&mut self, base: &mut ModuleBase) -> bool {
            let Some(service) = self.mpris_service.clone() else {
                return false;
            };

            // Apply C defaults.
            if self.format_stopped.is_none() {
                self.format_stopped = Some("Stopped".to_string());
            }
            if self.format_paused.is_none() {
                self.format_paused = self.format_stopped.clone();
            }
            if self.format_playing.is_none() {
                self.format_playing = Some("%T".to_string());
            }

            base.interval = -1;

            let state = Arc::clone(&self.state);
            let (cmd_tx, mut cmd_rx) = unbounded_channel::<Cmd>();
            self.cmd_tx = Some(cmd_tx);

            let svc = service.clone();
            let handle = thread::Builder::new()
                .name("mpris-dbus".into())
                .spawn(move || {
                    let rt = match Builder::new_current_thread().enable_all().build() {
                        Ok(rt) => rt,
                        Err(e) => {
                            eprintln!("mpris: failed to build runtime: {}", e);
                            return;
                        }
                    };
                    rt.block_on(async move {
                        let conn = match Connection::session().await {
                            Ok(c) => c,
                            Err(e) => {
                                eprintln!("mpris: failed to connect to user bus: {}", e);
                                return;
                            }
                        };

                        // Initial fetch of properties.
                        if let Ok(props) = fetch_all_properties(&conn, &svc).await {
                            let mut s = state.lock().unwrap();
                            apply_properties(&mut s, &props);
                        }

                        // Subscribe to PropertiesChanged on /org/mpris/MediaPlayer2.
                        let rule = match zbus::MatchRule::builder()
                            .msg_type(zbus::message::Type::Signal)
                            .sender(svc.as_str())
                            .and_then(|b| b.path(PLAYER_PATH))
                            .and_then(|b| b.interface("org.freedesktop.DBus.Properties"))
                            .and_then(|b| b.member("PropertiesChanged"))
                            .map(|b| b.build())
                        {
                            Ok(r) => r,
                            Err(e) => {
                                eprintln!("mpris: failed to build match rule: {}", e);
                                return;
                            }
                        };

                        let mut stream = match zbus::MessageStream::for_match_rule(
                            rule,
                            &conn,
                            None,
                        )
                        .await
                        {
                            Ok(s) => s,
                            Err(e) => {
                                eprintln!("mpris: failed to subscribe to signals: {}", e);
                                return;
                            }
                        };

                        loop {
                            tokio::select! {
                                msg = stream.next() => {
                                    if let Some(Ok(msg)) = msg {
                                        if let Ok((iface, changed, _invalidated)) = msg
                                            .body()
                                            .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
                                        {
                                            if iface == PLAYER_IFACE {
                                                let mut s = state.lock().unwrap();
                                                apply_properties(&mut s, &changed);
                                            }
                                        }
                                    }
                                }
                                cmd = cmd_rx.recv() => {
                                    let Some(cmd) = cmd else { break };
                                    match cmd {
                                        Cmd::Call(method) => {
                                            let _ = conn
                                                .call_method(
                                                    Some(svc.as_str()),
                                                    PLAYER_PATH,
                                                    Some(PLAYER_IFACE),
                                                    method,
                                                    &(),
                                                )
                                                .await;
                                        }
                                        Cmd::SeekToStart => {
                                            // Seek by -position microseconds.
                                            let pos = state.lock().unwrap().position;
                                            let offset: i64 = -pos;
                                            let _ = conn
                                                .call_method(
                                                    Some(svc.as_str()),
                                                    PLAYER_PATH,
                                                    Some(PLAYER_IFACE),
                                                    "Seek",
                                                    &(offset,),
                                                )
                                                .await;
                                        }
                                    }
                                }
                            }
                        }
                    });
                })
                .ok();
            self._rt_thread = handle;

            // Give the background task a brief moment to do the initial fetch
            // so the first recache has data; not strictly required.
            thread::sleep(Duration::from_millis(50));
            true
        }

        fn recache(&mut self, base: &mut ModuleBase) {
            let snapshot = self.state.lock().unwrap().clone();

            let (fmt_default, fmt_playing, fmt_paused, fmt_stopped) = (
                "Stopped",
                self.format_playing.as_deref().unwrap_or("%T"),
                self.format_paused
                    .as_deref()
                    .unwrap_or_else(|| self.format_stopped.as_deref().unwrap_or("Stopped")),
                self.format_stopped.as_deref().unwrap_or("Stopped"),
            );

            let output_format: &str = match snapshot.playback_status.as_deref() {
                Some("Playing") => {
                    if let Some(c) = general_get(|g| g.color_good.clone()) {
                        base.set_color(&c);
                    }
                    fmt_playing
                }
                Some("Paused") => {
                    if let Some(c) = general_get(|g| g.color_degraded.clone()) {
                        base.set_color(&c);
                    }
                    fmt_paused
                }
                Some(_) => {
                    base.clear_color();
                    fmt_stopped
                }
                None => {
                    base.clear_color();
                    fmt_default
                }
            };

            let text = format_with(output_format, |c, out| match c {
                b'A' => {
                    if let Some(s) = snapshot.album.as_deref() {
                        out.push_str(s);
                    }
                }
                b'a' => {
                    if let Some(s) = snapshot.artist.as_deref() {
                        out.push_str(s);
                    }
                }
                b't' => {
                    if let Some(s) = snapshot.title.as_deref() {
                        out.push_str(s);
                    }
                }
                b'p' => {
                    out.push_str(&duration_hms(snapshot.position / 1_000_000));
                }
                b'l' => {
                    out.push_str(&duration_hms(snapshot.length / 1_000_000));
                }
                b'T' => {
                    if let Some(artist) = snapshot.artist.as_deref() {
                        out.push_str(artist);
                        if snapshot.title.is_some() {
                            out.push_str(" - ");
                        }
                    }
                    if let Some(title) = snapshot.title.as_deref() {
                        out.push_str(title);
                    }
                }
                _ => {}
            });

            base.set_text(text);
        }

        fn handle_click(&mut self, _base: &mut ModuleBase, event: ClickEvent, modifiers: u32) {
            let Some(tx) = self.cmd_tx.as_ref() else {
                return;
            };
            let mod_mask = click_modifiers::SHIFT | click_modifiers::CONTROL;

            let cmd = match event {
                ClickEvent::Middle => {
                    if modifiers & mod_mask != 0 {
                        Cmd::Call("Stop")
                    } else {
                        Cmd::Call("PlayPause")
                    }
                }
                ClickEvent::Left => {
                    if modifiers & mod_mask != 0 {
                        Cmd::SeekToStart
                    } else {
                        Cmd::Call("Previous")
                    }
                }
                ClickEvent::Right => Cmd::Call("Next"),
                _ => return,
            };
            let _ = tx.send(cmd);
        }
    }

    /// Fetch all `org.mpris.MediaPlayer2.Player` properties via
    /// `org.freedesktop.DBus.Properties.GetAll`.
    async fn fetch_all_properties(
        conn: &Connection,
        service: &str,
    ) -> zbus::Result<HashMap<String, OwnedValue>> {
        let reply = conn
            .call_method(
                Some(service),
                PLAYER_PATH,
                Some("org.freedesktop.DBus.Properties"),
                "GetAll",
                &(PLAYER_IFACE,),
            )
            .await?;
        let body: HashMap<String, OwnedValue> = reply.body().deserialize()?;
        Ok(body)
    }

    fn apply_properties(state: &mut PlayerState, props: &HashMap<String, OwnedValue>) {
        if let Some(v) = props.get("PlaybackStatus") {
            if let Ok(s) = <&str>::try_from(v) {
                state.playback_status = if s.is_empty() { None } else { Some(s.to_string()) };
            }
        }
        if let Some(v) = props.get("Position") {
            if let Ok(n) = i64::try_from(v) {
                state.position = n;
            }
        }
        if let Some(v) = props.get("Metadata") {
            // Metadata is `a{sv}`; clone+convert to a HashMap<String, OwnedValue>.
            if let Ok(owned) = v.try_clone() {
                if let Ok(meta) = HashMap::<String, OwnedValue>::try_from(owned) {
                    apply_metadata(state, &meta);
                }
            }
        }
    }

    fn apply_metadata(state: &mut PlayerState, meta: &HashMap<String, OwnedValue>) {
        // mpris:length (int64, microseconds)
        if let Some(v) = meta.get("mpris:length") {
            if let Ok(n) = i64::try_from(v) {
                state.length = n;
            }
        }
        // xesam:title (string)
        if let Some(v) = meta.get("xesam:title") {
            if let Ok(s) = <&str>::try_from(v) {
                state.title = if s.is_empty() { None } else { Some(s.to_string()) };
            }
        }
        // xesam:album (string)
        if let Some(v) = meta.get("xesam:album") {
            if let Ok(s) = <&str>::try_from(v) {
                state.album = if s.is_empty() { None } else { Some(s.to_string()) };
            }
        }
        // xesam:artist (array of strings; take first non-empty).
        if let Some(v) = meta.get("xesam:artist") {
            let val: &Value<'_> = v;
            if let Value::Array(arr) = val {
                if let Some(first) = arr.inner().first() {
                    if let Ok(s) = <&str>::try_from(first) {
                        state.artist = if s.is_empty() { None } else { Some(s.to_string()) };
                    }
                }
            }
        }
    }

    struct MprisInstance {
        module: MprisModule,
        base: ModuleBase,
    }

    impl ModuleInstance for MprisInstance {
        fn parse_option(&mut self, key: &str, value: &str) -> bool {
            match key {
                "mpris_service" => {
                    self.module.mpris_service = Some(value.to_string());
                    true
                }
                "format_playing" => {
                    self.module.format_playing = Some(value.to_string());
                    true
                }
                "format_paused" => {
                    self.module.format_paused = Some(value.to_string());
                    true
                }
                "format_stopped" => {
                    self.module.format_stopped = Some(value.to_string());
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
                name: "mpris",
                instance: None,
                base: self.base,
                module: self.module,
            })
        }
    }

    pub fn factory() -> ModuleFactory {
        ModuleFactory {
            name: "mpris",
            build: || {
                Box::new(MprisInstance {
                    module: MprisModule::default(),
                    base: ModuleBase::default(),
                })
            },
        }
    }
}
