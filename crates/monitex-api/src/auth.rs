//! Autenticación: contraseñas (argon2), tokens opacos y middleware.

use argon2::Argon2;
use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use axum::extract::{Request, State};
use axum::http::HeaderMap;
use axum::middleware::Next;
use axum::response::Response;
use base64::Engine as _;
use monitex_core::Store;
use monitex_core::account::Account;
use monitex_core::time::unix_ms;
use monitex_core::user::User;
use rand::RngCore;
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
