# is3-status-rs

A Rust port of [arthurzam/is3-status](https://github.com/arthurzam/is3-status) — a status bar for the i3-bar protocol, used by [i3wm](https://i3wm.org/) and [Sway](https://swaywm.org/).

Drop-in replacement of the original C implementation, with the same configuration format and the same set of modules. Roughly the same line count as the C source (~3.7k LoC) and the same release-binary size envelope.

## Features

- i3-bar JSON protocol with `click_events` support
- INI-style config compatible with the original `is3-status.conf`
- 14 built-in modules (8 cross-platform, 6 Linux-only):

| Module | Source | Notes |
|---|---|---|
| `date` | system clock | Optional `timezone =` override |
| `load` | `/proc/loadavg` | |
| `memory` | `/proc/meminfo` | |
| `disk_usage` | `statvfs` | |
| `cpu_temperature` | `/sys/devices/virtual/thermal` | |
| `battery` | `/sys/class/power_supply` | |
| `backlight` | `/sys/class/backlight` | Wheel click adjusts brightness |
| `run_watch` | PID file | Process liveness watch |
| `eth` | `getifaddrs` | Linux only; interval polling |
| `volume_alsa` | ALSA mixer | Linux only; event-driven via `fdpoll` |
| `sway_language` | Sway IPC | Linux only |
| `x11_language` | X11 / xproto | Linux only |
| `mpris` | DBus | Linux only; subscribes to `PropertiesChanged` |
| `systemd_watch` | DBus systemd1 | Linux only |

## Build

```bash
cargo build --release
# ./target/release/is3-status
```

On macOS, the eight cross-platform modules build out of the box. The Linux-only modules are gated by `#[cfg(target_os = "linux")]` and require system libraries (`libasound2`, `libx11`, `libdbus`/systemd) when building for Linux.

## Usage

```bash
is3-status [path/to/config]
```

The config path is resolved in this order:

1. CLI argument
2. `$IS3_STATUS_CONFIG`
3. `$XDG_CONFIG_HOME/is3-status.conf`
4. `~/.config/is3-status.conf`
5. `~/.is3-status.conf`
6. `/etc/is3-status.conf`

### Sample config

```ini
interval = 1
color_bad = #FF0000
color_degraded = #FFFF00
color_good = #00FF00

[date]
format = %Y-%m-%d %H:%M:%S

[date jst]
format = %H:%M JST
timezone = Asia/Tokyo

[battery BAT0]
device = BAT0
format_charging = ⚡ %p%% %r
format_discharging = 🔋 %p%% %r
threshold_pct = 15

[memory]
format = %u/%t (%P%%)
threshold_critical = 5%
```

A minimal example lives in [`examples/sample.conf`](examples/sample.conf).

### Wiring into i3 / Sway

```
bar {
    status_command /usr/local/bin/is3-status ~/.config/is3-status.conf
}
```

## Architecture

```
src/
├── main.rs          # main loop: poll → recache → emit
├── core.rs          # ModuleBase, StatusModule, ModuleRun traits
├── ini_parser.rs    # config parser
├── fdpoll.rs        # epoll-style fd registry for event-driven modules
├── click_event.rs   # parses click events from stdin
├── vprint.rs        # %X placeholder formatter, byte/duration helpers
└── modules/         # one file per module, each exposes a factory()
```

Each module implements `StatusModule` (`init`, `recache`, `handle_click`) and is wrapped in a `GenericRun<M>` that fulfils the `ModuleRun` trait the main loop drives. Modules register themselves into the registry in `modules/mod.rs`.

## Differences from upstream C

| Behavior | C (upstream) | Rust port |
|---|---|---|
| `eth` link state | RTNETLINK event-driven | Polled at `interval` |
| `x11_language` Caps/Num lock toggle on click | Supported via XKB | Not implemented (would need `x11rb`'s `xkb` feature) |
| `mpris` position | Read once at init | Same — MPRIS doesn't emit `PropertiesChanged` for `Position` |
| `volume_alsa` write | Front-Left only | Mirrors to Front-Left + Front-Right |

Everything else (option keys, format placeholders, color thresholds, click bindings) is identical.

## License

GPL-3.0-only, same as the original. See [LICENSE](LICENSE).

## Credits

- Original C implementation: [Arthur Zamarin](https://github.com/arthurzam) — [arthurzam/is3-status](https://github.com/arthurzam/is3-status)
