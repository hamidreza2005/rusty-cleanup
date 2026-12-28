/// `1536` -> `"1.5 KB"`. Binary units with the labels Windows uses.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    // 1023.95 would round to "1024.0", so step up slightly early.
    while value >= 1023.95 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Signed size, for growth: `"+1.5 KB"`.
pub fn delta(bytes: i64) -> String {
    let sign = if bytes < 0 { "-" } else { "+" };
    format!("{sign}{}", size(bytes.unsigned_abs()))
}

/// `1234567` -> `"1,234,567"`.
pub fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Unix seconds -> `"2026-12-28"`, shifted by `offset_secs` from UTC. Zero
/// means unknown.
pub fn date(unix: u32, offset_secs: i32) -> String {
    if unix == 0 {
        return String::new();
    }
    let (y, m, d) = civil_from_days((unix as i64 + offset_secs as i64).div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// Unix seconds -> `"2026-12-28 14:05"`, shifted by `offset_secs` from UTC.
pub fn date_time(unix: u32, offset_secs: i32) -> String {
    let t = unix as i64 + offset_secs as i64;
    let (y, m, d) = civil_from_days(t.div_euclid(86_400));
    let s = t.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", s / 3600, s % 3600 / 60)
}

/// Howard Hinnant's days-to-civil algorithm.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(size(0), "0 B");
        assert_eq!(size(1023), "1023 B");
        assert_eq!(size(1536), "1.5 KB");
        assert_eq!(size(1024 * 1024 - 1), "1.0 MB");
        assert_eq!(size(5 << 30), "5.0 GB");
        assert_eq!(delta(-1536), "-1.5 KB");
        assert_eq!(delta(0), "+0 B");
    }

    #[test]
    fn counts() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(1_234_567), "1,234,567");
    }

    #[test]
    fn dates() {
        assert_eq!(date(0, 3600), "");
        assert_eq!(date(1_709_164_800, 0), "2024-02-29");
        assert_eq!(date(1_798_416_000, 0), "2026-12-28");
        assert_eq!(date(1_798_416_000, -60), "2026-12-27");
        assert_eq!(date_time(1_798_416_000, -3600), "2026-12-27 23:00");
    }
}
