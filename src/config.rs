//! Configuración y rutas de Buffy (dispositivo, relay, controlador, Telegram).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::keys::BUFFY_PUBLIC_KEY;

/// Relay por defecto: el VPS de Alejandro.
pub const DEFAULT_RELAY: &str = "185.93.69.221:2222";
/// Ruta por defecto de la configuración del relay en el VPS.
pub const DEFAULT_RELAY_CONFIG: &str = "/etc/buffy/relay.toml";
/// Nombre de usuario SSH de los dispositivos.
pub const DEVICE_USER_PREFIX: &str = "device:";
/// Nombre de usuario SSH de Buffy en el relay.
pub const CONTROLLER_USER: &str = "buffy";

// ---------------------------------------------------------------------------
// Rutas base
// ---------------------------------------------------------------------------

pub fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        env::var_os("USERPROFILE").map(PathBuf::from).or_else(|| {
            let drive = env::var_os("HOMEDRIVE")?;
            let path = env::var_os("HOMEPATH")?;
            Some(PathBuf::from(drive).join(path))
        })
    }
    #[cfg(not(windows))]
    {
        env::var_os("HOME").map(PathBuf::from)
    }
}

/// Directorio de configuración del dispositivo.
pub fn config_dir() -> PathBuf {
    if let Some(dir) = env::var_os("BUFFY_CONFIG_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    #[cfg(windows)]
    {
        if let Some(appdata) = env::var_os("APPDATA").filter(|v| !v.is_empty()) {
            return PathBuf::from(appdata).join("buffy");
        }
    }
    if let Some(xdg) = env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg).join("buffy");
    }
    if let Some(home) = home_dir() {
        return home.join(".config").join("buffy");
    }
    PathBuf::from(".buffy")
}

/// Ruta por defecto de `config.toml` del dispositivo.
pub fn default_device_config_path() -> PathBuf {
    config_dir().join("config.toml")
}

/// Ruta por defecto de la clave privada que Buffy usa como controladora.
pub fn default_controller_key_path() -> PathBuf {
    if let Some(p) = env::var_os("BUFFY_SSH_KEY").filter(|v| !v.is_empty()) {
        return PathBuf::from(p);
    }
    home_dir().unwrap_or_else(|| PathBuf::from(".")).join(".ssh").join("id_ed25519")
}

/// Directorio de estado del controlador (p. ej. la clave pública del relay).
pub fn default_controller_state_dir() -> PathBuf {
    config_dir().join("controller")
}

/// Sanitiza un nombre para usarlo como nombre de dispositivo SSH.
pub fn sanitize_device_name(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '-' })
        .collect();
    let cleaned = cleaned.trim_matches(|c| c == '-' || c == '.').to_string();
    if cleaned.is_empty() { "device".to_string() } else { cleaned.chars().take(64).collect() }
}

/// Nombre de dispositivo por defecto: nombre de host o el sistema operativo.
pub fn default_device_name() -> String {
    if let Ok(name) = env::var("BUFFY_DEVICE_NAME")
        && !name.trim().is_empty()
    {
        return sanitize_device_name(&name);
    }
    let host = env::var("HOSTNAME").or_else(|_| env::var("COMPUTERNAME")).unwrap_or_default();
    let host = sanitize_device_name(&host);
    if host != "device" && host != "localhost" {
        return host;
    }
    if cfg!(target_os = "android") {
        "android".to_string()
    } else if cfg!(windows) {
        "windows".to_string()
    } else {
        "linux".to_string()
    }
}

/// Plataforma corta para el registro.
pub fn platform_name() -> &'static str {
    if cfg!(target_os = "android") {
        "android"
    } else if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

/// Rutas de archivos del dispositivo, derivadas del `config.toml` elegido.
#[derive(Debug, Clone)]
pub struct DevicePaths {
    pub dir: PathBuf,
    pub config: PathBuf,
    pub identity: PathBuf,
    pub relay_host_key: PathBuf,
    pub telegram_config: PathBuf,
    pub telegram_session: PathBuf,
}

impl DevicePaths {
    pub fn new(config_path: &Path) -> Self {
        let dir = match config_path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        };
        Self {
            config: config_path.to_path_buf(),
            identity: dir.join("identity"),
            relay_host_key: dir.join("relay_host_key.pub"),
            telegram_config: dir.join("telegram.toml"),
            telegram_session: dir.join("telegram.session"),
            dir,
        }
    }
}

// ---------------------------------------------------------------------------
// Configuración del dispositivo
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct DeviceConfig {
    /// `host:puerto` del relay.
    pub relay: String,
    /// Nombre del dispositivo (usuario SSH `device:<nombre>` y archivo de clave en el relay).
    pub device_name: String,
    /// Claves públicas de Buffy aceptadas por este dispositivo. Vacío = usar la incrustada.
    pub buffy_keys: Vec<String>,
    /// Clave pública del relay (pin). Si falta, se confía en la primera conexión (TOFU).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_host_key: Option<String>,
}

impl Default for DeviceConfig {
    fn default() -> Self {
        Self {
            relay: DEFAULT_RELAY.to_string(),
            device_name: default_device_name(),
            buffy_keys: vec![BUFFY_PUBLIC_KEY.to_string()],
            relay_host_key: None,
        }
    }
}

impl DeviceConfig {
    /// Claves de Buffy efectivas (si `buffy_keys` está vacío, la incrustada).
    pub fn effective_buffy_keys(&self) -> Vec<String> {
        if self.buffy_keys.iter().any(|k| !k.trim().is_empty()) {
            self.buffy_keys.clone()
        } else {
            vec![BUFFY_PUBLIC_KEY.to_string()]
        }
    }
}

pub fn load_device_config(path: &Path) -> Result<Option<DeviceConfig>> {
    if !path.exists() {
        return Ok(None);
    }
    let text = fs::read_to_string(path).with_context(|| format!("leyendo {}", path.display()))?;
    let cfg: DeviceConfig = toml::from_str(&text).with_context(|| format!("configuración inválida en {}", path.display()))?;
    Ok(Some(cfg))
}

pub fn save_device_config(path: &Path, cfg: &DeviceConfig) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creando {}", parent.display()))?;
    }
    let text = toml::to_string_pretty(cfg).context("serializando configuración")?;
    fs::write(path, text).with_context(|| format!("escribiendo {}", path.display()))?;
    Ok(())
}

/// Crea la configuración si no existe; aplica sobrescrituras de la línea de comandos.
pub fn ensure_device_config(path: &Path, name: Option<&str>, relay: Option<&str>) -> Result<(DeviceConfig, bool)> {
    let existing = load_device_config(path)?;
    let mut created = false;
    let mut cfg = match existing {
        Some(c) => c,
        None => {
            created = true;
            DeviceConfig::default()
        }
    };
    if created {
        if let Some(n) = name {
            cfg.device_name = sanitize_device_name(n);
        }
        if let Some(r) = relay {
            cfg.relay = normalize_relay(r)?;
        }
        save_device_config(path, &cfg)?;
    } else {
        if let Some(n) = name {
            cfg.device_name = sanitize_device_name(n);
        }
        if let Some(r) = relay {
            cfg.relay = normalize_relay(r)?;
        }
    }
    if cfg.buffy_keys.is_empty() {
        cfg.buffy_keys = vec![BUFFY_PUBLIC_KEY.to_string()];
    }
    Ok((cfg, created))
}

/// Valida `host:puerto` (admite `[ipv6]:puerto`).
pub fn normalize_relay(raw: &str) -> Result<String> {
    let raw = raw.trim();
    let (host, port) = raw
        .rsplit_once(':')
        .ok_or_else(|| anyhow::anyhow!("el relay debe tener el formato host:puerto (recibido {raw:?})"))?;
    if host.is_empty() {
        bail!("falta el host del relay en {raw:?}");
    }
    let port: u16 = port.parse().with_context(|| format!("puerto de relay inválido en {raw:?}"))?;
    if port == 0 {
        bail!("el puerto del relay no puede ser 0");
    }
    Ok(format!("{}:{}", host.trim_matches(|c| c == '[' || c == ']'), port))
}

mod extra;
pub use extra::*;

#[cfg(test)]
mod tests;
