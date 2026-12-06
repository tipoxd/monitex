//! Formato de fechas, duraciones y latencias para la UI.

use monitex_core::time::unix_ms;

/// Hora UTC `HH:MM:SS` de un instante en ms.
pub fn clock(ts: i64) -> String {
    let seconds = ts.div_euclid(1_000);
    match time::OffsetDateTime::from_unix_timestamp(seconds) {
        Ok(datetime) => format!(
            "{:02}:{:02}:{:02}",
            datetime.hour(),
            datetime.minute(),
            datetime.second()
        ),
        Err(_) => "--:--:--".to_owned(),
    }
}

/// Fecha y hora UTC `YYYY-MM-DD HH:MM` de un instante en ms.
pub fn datetime(ts: i64) -> String {
    let seconds = ts.div_euclid(1_000);
    match time::OffsetDateTime::from_unix_timestamp(seconds) {
        Ok(value) => format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            value.year(),
            u8::from(value.month()),
            value.day(),
            value.hour(),
            value.minute()
        ),
        Err(_) => "—".to_owned(),
    }
}

/// Fecha UTC `YYYY-MM-DD` de un instante en ms.
pub fn date(ts: i64) -> String {
    let seconds = ts.div_euclid(1_000);
    match time::OffsetDateTime::from_unix_timestamp(seconds) {
        Ok(value) => format!(
            "{:04}-{:02}-{:02}",
            value.year(),
            u8::from(value.month()),
            value.day()
        ),
        Err(_) => "—".to_owned(),
    }
}

/// Antigüedad legible: `hace 12 s`, `hace 3 min`, `hace 2 h`.
pub fn age(ts: i64) -> String {
    let delta = (unix_ms() - ts).max(0);
    let seconds = delta / 1_000;
    if seconds < 60 {
        format!("hace {seconds} s")
    } else if seconds < 3_600 {
        format!("hace {} min", seconds / 60)
    } else if seconds < 86_400 {
        format!("hace {} h", seconds / 3_600)
    } else {
        format!("hace {} d", seconds / 86_400)
    }
}

/// Latencia legible (`182 ms`, `1.20 s`).
pub fn latency(ms: u32) -> String {
    if ms < 1_000 {
        format!("{ms} ms")
    } else {
        format!("{:.2} s", f64::from(ms) / 1_000.0)
    }
}

/// Duración legible (`1 s`, `7 min 42 s`, `2 h 5 min`).
pub fn duration(ms: i64) -> String {
    monitex_core::format_duration_ms(ms.max(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hora_y_latencia() {
        assert_eq!(clock(0), "00:00:00");
        assert_eq!(latency(182), "182 ms");
        assert_eq!(latency(1_500), "1.50 s");
        assert!(duration(462_000).contains("7 min"));
        assert!(datetime(0).starts_with("1970-01-01"));
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(86_400_000), "1970-01-02");
    }
}
