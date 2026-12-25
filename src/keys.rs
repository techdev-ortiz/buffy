//! Claves SSH: la clave pública de Buffy viene incrustada por defecto.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use russh::keys::ssh_key::public::KeyData;
use russh::keys::ssh_key::LineEnding;
use russh::keys::{Algorithm, HashAlg, PrivateKey, PublicKey};

/// Clave pública de Buffy autorizada por defecto en cada dispositivo.
/// Se puede sobrescribir con `buffy_keys` en la configuración del dispositivo.
pub const BUFFY_PUBLIC_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHhSHoGQ5nV5QsRo8Y+t1G/RDQxTnNnpXi8LkHfb6gFv buffy-devices-control";

pub const BUFFY_KEY_COMMENT: &str = "buffy-devices-control";

/// Huella SHA256 (`SHA256:...`) de una clave pública.
pub fn fingerprint(pk: &PublicKey) -> String {
    pk.fingerprint(HashAlg::Sha256).to_string()
}

/// Parsea una línea de `authorized_keys` (tolera opciones delante de la clave).
pub fn parse_authorized_line(line: &str) -> Option<PublicKey> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let pos = tokens.iter().position(|t| {
        t.starts_with("ssh-ed25519")
            || t.starts_with("ssh-rsa")
            || t.starts_with("ssh-dss")
            || t.starts_with("ecdsa-sha2-")
            || t.starts_with("sk-ssh-")
            || t.starts_with("sk-ecdsa-")
    })?;
    let candidate = tokens[pos..].join(" ");
    PublicKey::from_openssh(&candidate).ok()
}

/// Parsea un texto con varias claves (una por línea, como `authorized_keys`).
pub fn parse_authorized_keys(text: &str) -> Vec<PublicKey> {
    text.lines().filter_map(parse_authorized_line).collect()
}

/// Lee un archivo de claves públicas. Un archivo inexistente devuelve vacío.
pub fn read_keys_file(path: &Path) -> Result<Vec<PublicKey>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(parse_authorized_keys(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e).with_context(|| format!("leyendo claves públicas {}", path.display())),
    }
}

/// Lee una clave pública desde texto de una sola línea (con o sin comentario).
pub fn parse_public_key(text: &str) -> Result<PublicKey> {
    parse_authorized_line(text)
        .or_else(|| PublicKey::from_openssh(text.trim()).ok())
        .with_context(|| format!("clave pública SSH inválida: {text:?}"))
}

/// Serializa una clave pública como línea OpenSSH con comentario.
pub fn public_key_line(pk: &PublicKey, comment: &str) -> Result<String> {
    let body = pk.to_openssh().context("serializando clave pública")?;
    if comment.is_empty() {
        Ok(body)
    } else {
        Ok(format!("{body} {comment}"))
    }
}

/// Genera una identidad Ed25519 nueva.
pub fn generate_identity() -> Result<PrivateKey> {
    PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).context("generando clave Ed25519")
}

/// Guarda una clave privada en formato OpenSSH con permisos 0600.
pub fn save_private_key(path: &Path, key: &PrivateKey) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creando {}", parent.display()))?;
    }
    let pem = key.to_openssh(LineEnding::LF).context("serializando clave privada")?;
    fs::write(path, pem.as_bytes()).with_context(|| format!("escribiendo {}", path.display()))?;
    set_private_permissions(path)?;
    Ok(())
}

/// Carga una clave privada OpenSSH sin contraseña.
pub fn load_private_key(path: &Path) -> Result<PrivateKey> {
    let text = fs::read_to_string(path).with_context(|| format!("leyendo clave privada {}", path.display()))?;
    PrivateKey::from_openssh(text.trim())
        .with_context(|| format!("clave privada inválida o protegida con contraseña: {}", path.display()))
}

/// Carga la identidad del dispositivo o la crea si no existe.
/// Devuelve `(clave, creada_ahora)`.
pub fn ensure_identity(path: &Path) -> Result<(PrivateKey, bool)> {
    if path.exists() {
        Ok((load_private_key(path)?, false))
    } else {
        let key = generate_identity()?;
        save_private_key(path, &key)?;
        Ok((key, true))
    }
}

/// Restringe permisos a solo el propietario (Unix). En Windows se ignora.
pub fn set_private_permissions(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .with_context(|| format!("cambiando permisos de {}", path.display()))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Obtiene la clave pública a partir de un archivo de clave privada OpenSSH.
pub fn public_key_from_private_file(path: &Path) -> Result<PublicKey> {
    Ok(load_private_key(path)?.public_key().clone())
}

/// Verifica que la clave pública incrustada de Buffy sea válida y devuelve su huella.
pub fn buffy_default_fingerprint() -> Result<String> {
    let pk = parse_public_key(BUFFY_PUBLIC_KEY)?;
    if pk.algorithm() != Algorithm::Ed25519 {
        bail!("la clave incrustada de Buffy no es Ed25519");
    }
    Ok(fingerprint(&pk))
}

/// Confianza en la clave del host del relay: pin explícito o TOFU
/// (se guarda la primera clave vista en un archivo).
#[derive(Debug, Clone)]
pub struct HostKeyTrust {
    pinned: Option<PublicKey>,
    tofu_path: Option<std::path::PathBuf>,
    label: String,
}

impl HostKeyTrust {
    /// Confía solo en esta clave pública.
    pub fn pinned(pk: PublicKey, label: impl Into<String>) -> Self {
        Self { pinned: Some(pk), tofu_path: None, label: label.into() }
    }

    /// Confía en la clave guardada en `path`; si el archivo no existe, guarda
    /// la primera clave que presente el servidor (TOFU).
    pub fn tofu(path: std::path::PathBuf, label: impl Into<String>) -> Self {
        Self { pinned: None, tofu_path: Some(path), label: label.into() }
    }

    /// Verifica los datos de una clave presentada por el servidor (sirve para
    /// claves públicas y certificados).
    pub fn verify_key_data(&self, key_data: &KeyData) -> Result<bool> {
        let key = PublicKey::new(key_data.clone(), "");
        self.verify(&key)
    }

    /// Verifica la clave presentada por el servidor.
    pub fn verify(&self, key: &PublicKey) -> Result<bool> {
        let fp = fingerprint(key);
        if let Some(pinned) = &self.pinned {
            let ok = pinned.key_data() == key.key_data();
            if !ok {
                tracing::error!(
                    "clave de host inesperada para {}: presentada {}, esperada {}",
                    self.label,
                    fp,
                    fingerprint(pinned)
                );
            }
            return Ok(ok);
        }
        if let Some(path) = &self.tofu_path {
            if path.exists() {
                let expected = read_keys_file(path)?
                    .into_iter()
                    .next()
                    .with_context(|| format!("archivo de clave de host vacío o inválido: {}", path.display()))?;
                let ok = expected.key_data() == key.key_data();
                if !ok {
                    tracing::error!(
                        "clave de host de {} no coincide con {}: presentada {}, guardada {}",
                        self.label,
                        path.display(),
                        fp,
                        fingerprint(&expected)
                    );
                }
                return Ok(ok);
            }
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).with_context(|| format!("creando {}", parent.display()))?;
            }
            let line = public_key_line(key, &self.label)?;
            fs::write(path, format!("{line}\n")).with_context(|| format!("guardando clave de host en {}", path.display()))?;
            tracing::info!("clave de host de {} guardada por primera vez ({}): {}", self.label, fp, path.display());
            return Ok(true);
        }
        Ok(false)
    }
}

/// Huellas de todas las claves de Buffy que acepta este dispositivo.
pub fn allowed_controller_fingerprints(lines: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for line in lines {
        let pk = parse_authorized_line(line)
            .with_context(|| format!("clave de Buffy inválida en la configuración: {line:?}"))?;
        let fp = fingerprint(&pk);
        if !out.contains(&fp) {
            out.push(fp);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
