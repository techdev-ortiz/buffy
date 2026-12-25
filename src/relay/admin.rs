//! Gestión del relay: init, authorize, revoke y resumen de claves (submódulo de `relay`).

use super::*;

use std::path::Path;

use anyhow::bail;

use crate::config::{self, RelayConfig};
use crate::keys::{BUFFY_KEY_COMMENT, HostKeyTrust};

/// Crea la configuración del relay, la clave del host y la clave de Buffy si
/// faltan. Es idempotente: no pisa archivos existentes.
pub fn init_relay(config_path: &Path, listen: Option<&str>) -> Result<ResolvedRelayConfig> {
    let existed = config_path.exists();
    let mut cfg = if existed {
        config::load_relay_config(config_path)?
    } else {
        let dir = config_path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        RelayConfig {
            listen: listen.unwrap_or("0.0.0.0:2222").to_string(),
            host_key: dir.join("relay_host_key"),
            buffy_keys: dir.join("keys").join("buffy.pub"),
            devices_dir: dir.join("devices"),
        }
    };
    if let Some(l) = listen {
        cfg.listen = l.to_string();
    }
    let resolved = cfg.resolve(config_path);
    if !existed || listen.is_some() {
        config::save_relay_config(config_path, &cfg)?;
    }
    if let Some(parent) = resolved.host_key.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("creando {}", parent.display()))?;
    }
    std::fs::create_dir_all(&resolved.devices_dir)
        .with_context(|| format!("creando {}", resolved.devices_dir.display()))?;
    if let Some(parent) = resolved.buffy_keys.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("creando {}", parent.display()))?;
    }
    if !resolved.host_key.exists() {
        let key = keys::generate_identity()?;
        keys::save_private_key(&resolved.host_key, &key)?;
        tracing::info!("clave del host del relay creada en {}", resolved.host_key.display());
    }
    if !resolved.buffy_keys.exists() {
        let line = config::default_buffy_key_line();
        std::fs::write(&resolved.buffy_keys, format!("{line}\n"))
            .with_context(|| format!("escribiendo {}", resolved.buffy_keys.display()))?;
        tracing::info!("clave de Buffy autorizada escrita en {}", resolved.buffy_keys.display());
    }
    Ok(resolved)
}

/// Autoriza la clave de un dispositivo. Idempotente.
pub fn authorize_device(config_path: &Path, device: &str, key_line: &str) -> Result<String> {
    if !valid_device_name(device) {
        bail!("nombre de dispositivo inválido: {device:?} (usa letras, números, '.', '_' o '-')");
    }
    let pk = keys::parse_public_key(key_line)?;
    let fp = keys::fingerprint(&pk);
    let cfg = config::load_relay_config(config_path)?;
    let resolved = cfg.resolve(config_path);
    std::fs::create_dir_all(&resolved.devices_dir)
        .with_context(|| format!("creando {}", resolved.devices_dir.display()))?;
    let path = resolved.devices_dir.join(format!("{device}.pub"));
    let mut lines: Vec<String> = if path.exists() {
        std::fs::read_to_string(&path)?.lines().map(|l| l.to_string()).collect()
    } else {
        Vec::new()
    };
    let already = keys::parse_authorized_keys(&lines.join("\n")).iter().any(|k| keys::fingerprint(k) == fp);
    let public_line = keys::public_key_line(&pk, device)?;
    if !already {
        lines.push(public_line);
        let mut content = lines.join("\n");
        content.push('\n');
        std::fs::write(&path, content).with_context(|| format!("escribiendo {}", path.display()))?;
    }
    Ok(fp)
}

/// Revoca todas las claves de un dispositivo.
pub fn revoke_device(config_path: &Path, device: &str) -> Result<bool> {
    if !valid_device_name(device) {
        bail!("nombre de dispositivo inválido: {device:?}");
    }
    let cfg = config::load_relay_config(config_path)?;
    let resolved = cfg.resolve(config_path);
    let path = resolved.devices_dir.join(format!("{device}.pub"));
    if path.exists() {
        std::fs::remove_file(&path).with_context(|| format!("borrando {}", path.display()))?;
        Ok(true)
    } else {
        Ok(false)
    }
}

/// Resumen legible de claves y dispositivos autorizados.
pub fn keys_summary(config_path: &Path) -> Result<String> {
    let cfg = config::load_relay_config(config_path)?;
    let resolved = cfg.resolve(config_path);
    let mut out = String::new();
    out.push_str(&format!("Relay: escucha en {}\n", resolved.listen));
    if let Ok(hk) = keys::public_key_from_private_file(&resolved.host_key) {
        out.push_str(&format!("Clave del host: {} ({})\n", keys::fingerprint(&hk), resolved.host_key.display()));
    } else {
        out.push_str(&format!("Clave del host: no disponible en {}\n", resolved.host_key.display()));
    }
    out.push_str("\nClaves de Buffy (controladoras):\n");
    let buffy = keys::read_keys_file(&resolved.buffy_keys)?;
    if buffy.is_empty() {
        out.push_str("  (ninguna)\n");
    }
    for k in buffy {
        out.push_str(&format!("  {} {}\n", keys::fingerprint(&k), k.algorithm()));
    }
    out.push_str("\nDispositivos autorizados:\n");
    let mut names = Vec::new();
    if resolved.devices_dir.exists() {
        for entry in std::fs::read_dir(&resolved.devices_dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(dev) = name.strip_suffix(".pub") {
                names.push(dev.to_string());
            }
        }
    }
    names.sort();
    if names.is_empty() {
        out.push_str("  (ninguno)\n");
    }
    for name in names {
        let path = resolved.devices_dir.join(format!("{name}.pub"));
        let keys = keys::read_keys_file(&path)?;
        for k in keys {
            out.push_str(&format!("  {name}: {}\n", keys::fingerprint(&k)));
        }
    }
    Ok(out)
}

/// Huella de la clave pública del host del relay.
pub fn host_key_fingerprint(config_path: &Path) -> Result<String> {
    let cfg = config::load_relay_config(config_path)?;
    let resolved = cfg.resolve(config_path);
    let pk = keys::public_key_from_private_file(&resolved.host_key)
        .with_context(|| format!("no hay clave de host en {}", resolved.host_key.display()))?;
    Ok(keys::fingerprint(&pk))
}

/// Comentario de la clave de Buffy (referencia para scripts).
pub fn host_key_comment() -> &'static str {
    BUFFY_KEY_COMMENT
}

/// Confianza fijada (pin) en una clave pública del relay, para pruebas o integraciones.
pub fn pinned_trust(pk: &str) -> Result<HostKeyTrust> {
    Ok(HostKeyTrust::pinned(keys::parse_public_key(pk)?, "relay"))
}

/// Línea `authorized_keys` de la clave pública del host del relay.
pub fn host_public_key_line(config_path: &Path) -> Result<String> {
    let cfg = config::load_relay_config(config_path)?;
    let resolved = cfg.resolve(config_path);
    let pk = keys::public_key_from_private_file(&resolved.host_key)
        .with_context(|| format!("no hay clave de host en {}", resolved.host_key.display()))?;
    keys::public_key_line(&pk, "buffy-relay")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_name_validation() {
        assert!(valid_device_name("pixel-8"));
        assert!(valid_device_name("pc_casa"));
        assert!(!valid_device_name(""));
        assert!(!valid_device_name("../etc"));
        assert!(!valid_device_name("a/b"));
        assert!(!valid_device_name("con espacio"));
    }
}
