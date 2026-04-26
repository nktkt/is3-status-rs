use std::io::{self, Write};
use std::sync::mpsc::{channel, TryRecvError};

use is3_status_rs::click_event::{self, Click};
use is3_status_rs::core::{general_get, ModuleRun};
use is3_status_rs::fdpoll;
use is3_status_rs::ini_parser;

fn main() {
    let arg_path = std::env::args().nth(1);
    let parsed = match ini_parser::parse(arg_path.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("config error: {}", e);
            std::process::exit(1);
        }
    };

    let interval = general_get(|g| g.interval).max(1);
    let mut runs = parsed.runs;

    for run in runs.iter_mut() {
        if !run.module_init() {
            eprintln!(
                "init failed for {}:{}",
                run.name(),
                run.instance().unwrap_or("")
            );
            std::process::exit(1);
        }
        run.recache();
        let cur = run.base().interval;
        if cur >= 0 && cur < interval {
            run.base_mut().interval = interval;
        }
    }

    {
        let stdout = io::stdout();
        let mut s = stdout.lock();
        let _ = s.write_all(b"{\"version\":1, \"click_events\":true}\n[\n[]\n");
        let _ = s.flush();
    }

    let (click_tx, click_rx) = channel::<Click>();
    click_event::spawn_reader(click_tx);

    let mut event_num: u64 = 0;
    loop {
        let poll_res = fdpoll::run_once(1000);
        if poll_res < 0 {
            break;
        }

        loop {
            match click_rx.try_recv() {
                Ok(c) => dispatch_click(&mut runs, c),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }

        for run in runs.iter_mut() {
            let i = run.base().interval;
            if poll_res > 0 || (i > 0 && event_num % (i as u64) == 0) {
                run.recache();
            }
        }

        emit(&runs);
        event_num = event_num.wrapping_add(1);
    }
}

fn dispatch_click(runs: &mut [Box<dyn ModuleRun>], c: Click) {
    for run in runs.iter_mut() {
        if run.name() != c.name {
            continue;
        }
        if run.instance().map(str::to_string) != c.instance {
            continue;
        }
        run.handle_click(c.event, c.modifiers);
        run.recache();
        return;
    }
}

fn emit(runs: &[Box<dyn ModuleRun>]) {
    let mut buf = String::with_capacity(512);
    buf.push(',');
    buf.push('[');

    for (i, run) in runs.iter().enumerate() {
        if i > 0 {
            buf.push(',');
        }
        buf.push_str("{\"name\":\"");
        buf.push_str(run.name());
        buf.push_str("\",\"markup\":\"none\"");
        if let Some(inst) = run.instance() {
            buf.push_str(",\"instance\":\"");
            buf.push_str(&escape(inst));
            buf.push('"');
        }
        if let Some(ft) = run.base().cached_fulltext.as_deref() {
            buf.push_str(",\"full_text\":\"");
            buf.push_str(&escape(ft));
            buf.push('"');
        }
        if let Some(c) = run.base().cached_color.as_deref() {
            buf.push_str(",\"color\":\"");
            buf.push_str(&escape(c));
            buf.push('"');
        }
        buf.push('}');
    }
    buf.push(']');
    buf.push('\n');

    let stdout = io::stdout();
    let mut s = stdout.lock();
    let _ = s.write_all(buf.as_bytes());
    let _ = s.flush();
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}
