//! Autenticación: contraseñas (argon2), tokens opacos y middleware.

use argon2::Argon2;
use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use axum::extract::{Request, State};
use axum::http::HeaderMap;
use axum::middleware::Next;
use axum::response::Response;
use base64::Engine as _;
use hmac::{Hmac, Mac};
use monitex_core::Store;
use monitex_core::account::Account;
use monitex_core::time::unix_ms;
use monitex_core::user::User;
use rand::RngCore;
use sha1::Sha1;
use sha2::{Digest, Sha256};

use crate::AppState;
use crate::error::ApiError;

/// Días de validez de una sesión.
pub const SESSION_DAYS: i64 = 30;

/// Contexto del request autenticado.
#[derive(Debug, Clone)]
pub struct AuthCtx {
    /// Usuario autenticado.
    pub user: User,
    /// Cuenta del usuario.
    pub account: Account,
    /// Hash del token usado (para el logout).
    pub token_hash: String,
}

/// Código numérico de 6 dígitos para email (o recuperación).
pub fn random_code() -> String {
    format!("{:06}", rand::random::<u32>() % 1_000_000)
}

/// Secreto TOTP nuevo (20 bytes aleatorios en base32).
pub fn new_totp_secret() -> String {
    let mut bytes = [0_u8; 20];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    data_encoding::BASE32_NOPAD.encode(&bytes)
}

/// URI `otpauth://` para añadir la cuenta a una app de autenticación.
pub fn totp_uri(account: &str, secret: &str) -> String {
    format!(
        "otpauth://totp/Monitex:{account}?secret={secret}&issuer=Monitex&algorithm=SHA1&digits=6&period=30"
    )
}

/// Código TOTP para un instante concreto (segundos Unix).
fn totp_at(secret: &str, unix_seconds: u64) -> Option<String> {
    let key = data_encoding::BASE32_NOPAD
        .decode(secret.trim().to_ascii_uppercase().as_bytes())
        .ok()?;
    let counter = unix_seconds / 30;
    let mut mac = Hmac::<Sha1>::new_from_slice(&key).ok()?;
    mac.update(&counter.to_be_bytes());
    let digest = mac.finalize().into_bytes();
    let offset = usize::from(digest[19] & 0x0f);
    let code = u32::from_be_bytes([
        digest[offset],
        digest[offset + 1],
        digest[offset + 2],
        digest[offset + 3],
    ]) & 0x7fff_ffff;
    Some(format!("{:06}", code % 1_000_000))
}

/// Código TOTP actual (para pruebas/CLI).
pub fn totp_now(secret: &str) -> Option<String> {
    totp_at(secret, (unix_ms() / 1000) as u64)
}

/// Verifica un código TOTP admitiendo ±1 paso de 30 s (RFC 6238).
pub fn verify_totp(secret: &str, code: &str) -> bool {
    let code = code.trim();
    if code.len() != 6 || !code.chars().all(|character| character.is_ascii_digit()) {
        return false;
    }
    let now = (unix_ms() / 1000) as u64;
    (-1_i64..=1).any(|step| {
        let instant = now.saturating_add_signed(step * 30);
        totp_at(secret, instant)
            .as_deref()
            .is_some_and(|generated| generated == code)
    })
}

/// Valida la fortaleza mínima de una contraseña nueva.
///
/// # Errores
/// Devuelve [`ApiError::Validation`] si es demasiado corta.
pub fn validate_password(password: &str) -> Result<(), ApiError> {
    if password.chars().count() < 8 {
        return Err(ApiError::Validation(
            "la contraseña debe tener al menos 8 caracteres".to_owned(),
        ));
    }
    Ok(())
}

/// Hashea una contraseña con argon2id.
///
/// # Errores
/// Devuelve [`ApiError::Internal`] si argon2 falla (no debería).
pub fn hash_password(password: &str) -> Result<String, ApiError> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|error| ApiError::internal(format!("argon2: {error}")))
}

/// Verifica una contraseña contra su hash.
pub fn verify_password(password: &str, hash: &str) -> bool {
    match PasswordHash::new(hash) {
        Ok(parsed) => Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok(),
        Err(_) => false,
    }
}

/// Genera un token opaco de 32 bytes (base64url sin padding).
pub fn generate_token() -> String {
    let mut bytes = [0_u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// Hash del token para guardarlo en la BD (nunca se guarda el token).
pub fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(digest)
}

/// Extrae el token del header `Authorization: Bearer ...`.
fn bearer_token(headers: &HeaderMap) -> Result<String, ApiError> {
    let value = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(ApiError::unauthorized)?;
    let token = value
        .strip_prefix("Bearer ")
        .or_else(|| value.strip_prefix("bearer "))
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .ok_or_else(ApiError::unauthorized)?;
    Ok(token.to_owned())
}

/// Middleware: resuelve el token y adjunta [`AuthCtx`] al request.
///
/// # Errores
/// Devuelve 401 si el token falta, está vencido o es inválido.
pub async fn require(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let token = bearer_token(request.headers())?;
    let token_hash = hash_token(&token);
    let context = state
        .store
        .session_context(&token_hash, unix_ms())
        .await?
        .ok_or_else(ApiError::unauthorized)?;
    request.extensions_mut().insert(AuthCtx {
        user: context.user,
        account: context.account,
        token_hash,
    });
    Ok(next.run(request).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_y_verify() {
        let hash = hash_password("contraseña-segura").expect("hash");
        assert!(hash.starts_with("$argon2"));
        assert!(verify_password("contraseña-segura", &hash));
        assert!(!verify_password("otra", &hash));
        assert!(!verify_password("x", "no-es-un-hash"));
    }

    #[test]
    fn tokens_son_unicos_y_largos() {
        let first = generate_token();
        let second = generate_token();
        assert_ne!(first, second);
        assert!(first.len() >= 40);
        assert_ne!(hash_token(&first), hash_token(&second));
        assert_eq!(hash_token(&first), hash_token(&first));
    }
}
