//! Rate limit del login (en memoria, por IP + email).
//!
//! Ventana deslizante simple: `MAX_ATTEMPTS` fallos en `WINDOW` segundos por
//! clave. No pretende ser distribuido; para cloud multi-instancia se movería a
//! Redis o a la BD. En self-hosted es más que suficiente.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Ventana de conteo.
const WINDOW: Duration = Duration::from_secs(60);
/// Fallos permitidos por ventana.
const MAX_ATTEMPTS: usize = 5;

/// Limitador de intentos de login.
#[derive(Debug, Default)]
pub struct LoginLimiter {
    attempts: Mutex<HashMap<String, Vec<Instant>>>,
}

impl LoginLimiter {
    /// Crea el limitador.
    pub fn new() -> Self {
        Self::default()
    }

    /// ¿Puede intentarlo ahora? Si no, devuelve los segundos de espera.
    pub fn check(&self, key: &str) -> Result<(), u64> {
        let now = Instant::now();
        let guard = self
            .attempts
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let Some(timestamps) = guard.get(key) else {
            return Ok(());
        };
        let recent: Vec<&Instant> = timestamps
            .iter()
            .filter(|timestamp| now.duration_since(**timestamp) < WINDOW)
            .collect();
        if recent.len() < MAX_ATTEMPTS {
            return Ok(());
        }
        let oldest = recent.iter().min().copied();
        let retry_after = oldest
            .map(|oldest| WINDOW.saturating_sub(now.duration_since(*oldest)).as_secs() + 1)
            .unwrap_or(1);
        Err(retry_after.max(1))
    }

    /// Registra un fallo de credenciales.
    pub fn record_failure(&self, key: &str) {
        let now = Instant::now();
        let mut guard = self
            .attempts
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let entry = guard.entry(key.to_owned()).or_default();
        entry.retain(|timestamp| now.duration_since(*timestamp) < WINDOW);
        entry.push(now);
    }

    /// Limpia los fallos tras un login correcto.
    pub fn reset(&self, key: &str) {
        let mut guard = self
            .attempts
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        guard.remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cinco_fallos_bloquean() {
        let limiter = LoginLimiter::new();
        for _ in 0..MAX_ATTEMPTS {
            assert!(limiter.check("ip:email").is_ok());
            limiter.record_failure("ip:email");
        }
        assert!(limiter.check("ip:email").is_err());
        // Otra clave no se ve afectada.
        assert!(limiter.check("ip:otro@ejemplo.com").is_ok());
    }

    #[test]
    fn reset_limpia() {
        let limiter = LoginLimiter::new();
        for _ in 0..MAX_ATTEMPTS {
            limiter.record_failure("k");
        }
        assert!(limiter.check("k").is_err());
        limiter.reset("k");
        assert!(limiter.check("k").is_ok());
    }
}

/// Limitador de envío de códigos (recuperación/cambio).
#[derive(Debug, Default)]
pub struct CodeLimiter {
    sends: Mutex<HashMap<String, Vec<Instant>>>,
}

impl CodeLimiter {
    /// Crea el limitador.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registra un envío o devuelve los segundos de espera si se pasó del límite.
    pub fn allow(&self, key: &str) -> Result<(), u64> {
        let now = Instant::now();
        let window = Duration::from_secs(15 * 60);
        let mut guard = self.sends.lock().unwrap_or_else(|error| error.into_inner());
        let entry = guard.entry(key.to_owned()).or_default();
        entry.retain(|timestamp| now.duration_since(*timestamp) < window);
        if entry.len() >= 3 {
            let oldest = entry
                .iter()
                .min()
                .map(|oldest| window.saturating_sub(now.duration_since(*oldest)).as_secs() + 1)
                .unwrap_or(60);
            return Err(oldest.max(1));
        }
        entry.push(now);
        Ok(())
    }
}
