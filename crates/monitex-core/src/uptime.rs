//! Cálculo de uptime.

/// Porcentaje de uptime (0–100) a partir de chequeos. `None` si no hay datos.
pub fn uptime_percent(checks_up: u64, checks_total: u64) -> Option<f64> {
    if checks_total == 0 {
        return None;
    }
    Some((checks_up as f64 / checks_total as f64) * 100.0)
}

/// Formatea un uptime para la UI: `99.98 %` o `—` sin datos.
pub fn format_uptime(checks_up: u64, checks_total: u64) -> String {
    match uptime_percent(checks_up, checks_total) {
        Some(percent) => format!("{percent:.2} %"),
        None => "—".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uptime_sin_datos() {
        assert_eq!(uptime_percent(0, 0), None);
        assert_eq!(format_uptime(0, 0), "—");
    }

    #[test]
    fn uptime_basico() {
        assert_eq!(uptime_percent(1, 1), Some(100.0));
        assert_eq!(uptime_percent(0, 5), Some(0.0));
        assert!((uptime_percent(99, 100).unwrap() - 99.0).abs() < f64::EPSILON);
        assert_eq!(format_uptime(9998, 10_000), "99.98 %");
    }
}
