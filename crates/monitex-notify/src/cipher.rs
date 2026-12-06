//! Cifrado de secretos con XChaCha20-Poly1305.
//!
//! La clave maestra (32 bytes) se pasa en base64 por `MONITEX_SECRET_KEY` o se
//! guarda en un archivo `secrets.key` con permisos `0600`. Si no existe, se
//! genera en el primer uso.
//!
//! Formato del blob: `nonce (24 bytes) || ciphertext || tag`.

use std::path::{Path, PathBuf};

use base64::Engine as _;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand::RngCore;

use crate::NotifyError;

/// Tamaño de la clave maestra.
pub const KEY_SIZE: usize = 32;
/// Tamaño del nonce de XChaCha20.
pub const NONCE_SIZE: usize = 24;
/// Variable de entorno con la clave maestra en base64.
pub const KEY_ENV: &str = "MONITEX_SECRET_KEY";

/// Cifrador simétrico con clave maestra.
#[derive(Clone)]
pub struct Cipher {
    key: [u8; KEY_SIZE],
}

impl std::fmt::Debug for Cipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Cipher(***)")
    }
}

impl Cipher {
    /// Crea el cifrador desde 32 bytes crudos.
    ///
    /// # Errores
    /// Devuelve [`NotifyError::Cipher`] si la longitud no es de 32 bytes.
    pub fn from_key_bytes(bytes: &[u8]) -> Result<Self, NotifyError> {
        let key: [u8; KEY_SIZE] = bytes
            .try_into()
            .map_err(|_| NotifyError::Cipher(format!("la clave debe tener {KEY_SIZE} bytes")))?;
        Ok(Self { key })
    }

    /// Crea el cifrador desde una clave en base64.
    ///
    /// # Errores
    /// Devuelve [`NotifyError::Cipher`] si el base64 o la longitud son inválidos.
    pub fn from_base64(encoded: &str) -> Result<Self, NotifyError> {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded.trim())
            .map_err(|error| NotifyError::Cipher(format!("base64 inválido: {error}")))?;
        Self::from_key_bytes(&bytes)
    }

    /// Carga la clave desde `MONITEX_SECRET_KEY` o, si no está, desde `path`
    /// (generándola si el archivo no existe).
    ///
    /// # Errores
    /// Devuelve [`NotifyError::Cipher`] si no se puede leer/escribir la clave.
    pub fn from_env_or_file(path: impl AsRef<Path>) -> Result<Self, NotifyError> {
        match std::env::var(KEY_ENV) {
            Ok(value) if !value.trim().is_empty() => Self::from_base64(&value),
            _ => Self::load_or_create(path),
        }
    }

    /// Carga la clave del archivo o la crea con permisos `0600`.
    ///
    /// # Errores
    /// Devuelve [`NotifyError::Cipher`] si el archivo es inválido o no se
    /// puede escribir.
    pub fn load_or_create(path: impl AsRef<Path>) -> Result<Self, NotifyError> {
        let path = path.as_ref();
        if path.exists() {
            let encoded = std::fs::read_to_string(path)
                .map_err(|error| NotifyError::Cipher(error.to_string()))?;
            return Self::from_base64(&encoded);
        }
        let mut key = [0_u8; KEY_SIZE];
        rand::rngs::OsRng.fill_bytes(&mut key);
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|error| NotifyError::Cipher(error.to_string()))?;
        }
        let encoded = base64::engine::general_purpose::STANDARD.encode(key);
        std::fs::write(path, format!("{encoded}\n"))
            .map_err(|error| NotifyError::Cipher(error.to_string()))?;
        restrict_permissions(path)?;
        tracing::warn!(
            archivo = %path.display(),
            "clave maestra generada; guárdala con el backup (sin ella no se descifran los canales)"
        );
        Self::from_key_bytes(&key)
    }

    /// Ruta por defecto de `secrets.key` para una base de datos dada.
    pub fn default_key_path(db_path: impl AsRef<Path>) -> PathBuf {
        let db_path = db_path.as_ref();
        db_path
            .parent()
            .map(|parent| parent.join("secrets.key"))
            .unwrap_or_else(|| PathBuf::from("secrets.key"))
    }

    /// Cifra `plaintext`; el resultado incluye el nonce delante.
    ///
    /// # Errores
    /// Devuelve [`NotifyError::Cipher`] si el cifrado falla.
    pub fn encrypt(&self, plaintext: &[u8]) -> Result<Vec<u8>, NotifyError> {
        let cipher = XChaCha20Poly1305::new_from_slice(&self.key)
            .map_err(|error| NotifyError::Cipher(error.to_string()))?;
        let mut nonce_bytes = [0_u8; NONCE_SIZE];
        rand::rngs::OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = XNonce::from_slice(&nonce_bytes);
        let ciphertext = cipher
            .encrypt(nonce, plaintext)
            .map_err(|error| NotifyError::Cipher(error.to_string()))?;
        let mut blob = Vec::with_capacity(NONCE_SIZE + ciphertext.len());
        blob.extend_from_slice(&nonce_bytes);
        blob.extend_from_slice(&ciphertext);
        Ok(blob)
    }

    /// Descifra un blob producido por [`Cipher::encrypt`].
    ///
    /// # Errores
    /// Devuelve [`NotifyError::Cipher`] si el blob está truncado, fue
    /// manipulado o la clave no es la correcta.
    pub fn decrypt(&self, blob: &[u8]) -> Result<Vec<u8>, NotifyError> {
        if blob.len() <= NONCE_SIZE {
            return Err(NotifyError::Cipher("blob demasiado corto".to_owned()));
        }
        let (nonce_bytes, ciphertext) = blob.split_at(NONCE_SIZE);
        let cipher = XChaCha20Poly1305::new_from_slice(&self.key)
            .map_err(|error| NotifyError::Cipher(error.to_string()))?;
        cipher
            .decrypt(XNonce::from_slice(nonce_bytes), ciphertext)
            .map_err(|_| {
                NotifyError::Cipher(
                    "no se pudo descifrar (clave incorrecta o dato corrupto)".to_owned(),
                )
            })
    }
}

#[cfg(unix)]
fn restrict_permissions(path: &Path) -> Result<(), NotifyError> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|error| NotifyError::Cipher(error.to_string()))
}

#[cfg(not(unix))]
fn restrict_permissions(_path: &Path) -> Result<(), NotifyError> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NotifyError;

    fn cipher() -> Cipher {
        Cipher::from_key_bytes(&[7_u8; KEY_SIZE]).expect("cipher")
    }

    #[test]
    fn ida_y_vuelta() {
        let cipher = cipher();
        let blob = cipher.encrypt(b"token-secreto:123").expect("encrypt");
        assert!(blob.len() > NONCE_SIZE);
        let plain = cipher.decrypt(&blob).expect("decrypt");
        assert_eq!(plain, b"token-secreto:123");
    }

    #[test]
    fn dos_cifrados_difieren_por_nonce() {
        let cipher = cipher();
        let first = cipher.encrypt(b"mismo texto").unwrap();
        let second = cipher.encrypt(b"mismo texto").unwrap();
        assert_ne!(first, second);
    }

    #[test]
    fn clave_distinta_no_descifra() {
        let blob = cipher().encrypt(b"dato").unwrap();
        let other = Cipher::from_key_bytes(&[9_u8; KEY_SIZE]).unwrap();
        assert!(matches!(other.decrypt(&blob), Err(NotifyError::Cipher(_))));
    }

    #[test]
    fn blob_manipulado_falla() {
        let cipher = cipher();
        let mut blob = cipher.encrypt(b"dato").unwrap();
        let last = blob.len() - 1;
        blob[last] ^= 0xFF;
        assert!(cipher.decrypt(&blob).is_err());
    }

    #[test]
    fn clave_invalida() {
        assert!(Cipher::from_key_bytes(&[1_u8; 10]).is_err());
        assert!(Cipher::from_base64("no-es-base64").is_err());
    }

    #[test]
    fn archivo_se_crea_y_reutiliza() {
        let dir = std::env::temp_dir().join(format!("monitex-cipher-{}", std::process::id()));
        let path = dir.join("secrets.key");
        let _ = std::fs::remove_dir_all(&dir);

        let first = Cipher::load_or_create(&path).expect("crear");
        let blob = first.encrypt(b"secreto").unwrap();
        let second = Cipher::load_or_create(&path).expect("cargar");
        assert_eq!(second.decrypt(&blob).unwrap(), b"secreto");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
