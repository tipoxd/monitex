//! Usuarios y sesiones de la API.

use serde::{Deserialize, Serialize};

use crate::account::Account;
use crate::ids::AccountId;
use crate::time::Timestamp;

/// Usuario que puede entrar a la API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    /// Identificador.
    pub id: i64,
    /// Cuenta a la que pertenece.
    pub account_id: AccountId,
    /// Email de acceso.
    pub email: String,
    /// Rol (`owner` en v1).
    pub role: String,
    /// Creación.
    pub created_at: Timestamp,
}

/// Contexto resuelto a partir de un token de sesión.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionContext {
    /// Usuario autenticado.
    pub user: User,
    /// Cuenta del usuario.
    pub account: Account,
    /// Expiración de la sesión.
    pub expires_at: Timestamp,
}

/// Rol de propietario (único en v1).
pub const ROLE_OWNER: &str = "owner";
