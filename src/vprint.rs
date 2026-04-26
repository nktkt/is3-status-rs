use std::fmt::Write;

/// Format a status string by replacing `%X` placeholders.
///
/// Each placeholder gets one byte name. The caller supplies a closure that
/// receives the placeholder byte and writes its value into the buffer.
pub fn format_with<F>(fmt: &str, mut writer: F) -> String
where
    F: FnMut(u8, &mut String),
{
    let mut out = String::with_capacity(fmt.len() + 16);
    let bytes = fmt.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'%' && i + 1 < bytes.len() {
            let c = bytes[i + 1];
            if c == b'%' {
                out.push('%');
            } else {
                writer(c, &mut out);
            }
            i += 2;
        } else {
            out.push(b as char);
            i += 1;
        }
    }
    out
}

/// Render a byte count with the most natural unit, max 3 significant digits.
pub fn human_bytes(value: u64, decimal: bool) -> String {
    let units_dec = ["B", "KB", "MB", "GB", "TB", "PB"];
    let units_bin = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    let base = if decimal { 1000.0_f64 } else { 1024.0_f64 };

    let mut v = value as f64;
    let mut idx = 0;
    while v >= base && idx < units_dec.len() - 1 {
        v /= base;
        idx += 1;
    }

    let mut s = String::new();
    if v >= 100.0 {
        write!(&mut s, "{:.0}", v).unwrap();
    } else if v >= 10.0 {
        write!(&mut s, "{:.1}", v).unwrap();
    } else {
        write!(&mut s, "{:.2}", v).unwrap();
    }
    s.push_str(if decimal { units_dec[idx] } else { units_bin[idx] });
    s
}

/// HH:MM:SS / MM:SS for a duration in seconds.
pub fn duration_hms(secs: i64) -> String {
    let s = secs.max(0);
    let h = s / 3600;
    let m = (s / 60) % 60;
    let sec = s % 60;
    if h > 0 {
        format!("{}:{:02}:{:02}", h, m, sec)
    } else {
        format!("{}:{:02}", m, sec)
    }
}
