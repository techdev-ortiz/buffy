//! Configuración del relay y de Telegram (submódulo de `config`).

use super::*;
use crate::keys::{BUFFY_KEY_COMMENT, set_private_permissions};

// ---------------------------------------------------------------------------
// Configuración del relay
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RelayConfig {
    /// Dirección donde escucha el relay SSH.
    pub listen: String,
    /// Clave privada del host del relay (se genera con `buffy relay init`).
    pub host_key: PathBuf,
    /// Archivo con las claves públicas de Buffy autorizadas como controladoras.
    pub buffy_keys: PathBuf,
    /// Directorio con un archivo `<nombre>.pub` por cada dispositivo autorizado.
    pub devices_dir: PathBuf,
}

impl Default for RelayConfig {
    fn default() -> Self {
        Self {
            listen: "0.0.0.0:2222".to_string(),
            host_key: PathBuf::from("/etc/buffy/relay_host_key"),
            buffy_keys: PathBuf::from("/etc/buffy/keys/buffy.pub"),
            devices_dir: PathBuf::from("/etc/buffy/devices"),
        }
    }
}

/// Configuración del relay con rutas absolutas resueltas.
#[derive(Debug, Clone)]
pub struct ResolvedRelayConfig {
    pub listen: String,
    pub host_key: PathBuf,
    pub buffy_keys: PathBuf,
    pub devices_dir: PathBuf,
}

impl RelayConfig {
    /// Resuelve rutas relativas respecto al directorio del archivo de configuración.
    pub fn resolve(&self, config_path: &Path) -> ResolvedRelayConfig {
        let base = config_path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let absolute = |p: &Path| if p.is_absolute() { p.to_path_buf() } else { base.join(p) };
        ResolvedRelayConfig {
            listen: self.listen.clone(),
            host_key: absolute(&self.host_key),
            buffy_keys: absolute(&self.buffy_keys),
            devices_dir: absolute(&self.devices_dir),
        }
    }
}

pub fn load_relay_config(path: &Path) -> Result<RelayConfig> {
    let text = fs::read_to_string(path).with_context(|| format!("leyendo configuración del relay {}", path.display()))?;
    toml::from_str(&text).with_context(|| format!("configuración del relay inválida en {}", path.display()))
}

pub fn save_relay_config(path: &Path, cfg: &RelayConfig) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creando {}", parent.display()))?;
    }
    let text = toml::to_string_pretty(cfg).context("serializando configuración del relay")?;
    fs::write(path, text).with_context(|| format!("escribiendo {}", path.display()))?;
    Ok(())
}

/// Clave pública por defecto de Buffy como línea `authorized_keys`.
pub fn default_buffy_key_line() -> String {
    format!("{BUFFY_PUBLIC_KEY} {BUFFY_KEY_COMMENT}")
}

// ---------------------------------------------------------------------------
// Configuración de Telegram (se guarda solo en el dispositivo, modo 0600)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TelegramConfig {
    pub api_id: Option<i32>,
    pub api_hash: Option<String>,
    pub phone: Option<String>,
    /// Carpeta base de descargas. Por defecto `/sdcard/Telegram/Buffy` en Android.
    pub download_dir: Option<String>,
}

pub fn load_telegram_config(path: &Path) -> Result<TelegramConfig> {
    if !path.exists() {
        return Ok(TelegramConfig::default());
    }
    let text = fs::read_to_string(path).with_context(|| format!("leyendo {}", path.display()))?;
    toml::from_str(&text).with_context(|| format!("configuración de Telegram inválida en {}", path.display()))
}

pub fn save_telegram_config(path: &Path, cfg: &TelegramConfig) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creando {}", parent.display()))?;
    }
    let text = toml::to_string_pretty(cfg).context("serializando configuración de Telegram")?;
    fs::write(path, text).with_context(|| format!("escribiendo {}", path.display()))?;
    set_private_permissions(path)?;
    Ok(())
}

/// Carpeta base de descargas por defecto de Telegram.
pub fn default_telegram_download_dir() -> PathBuf {
    if cfg!(target_os = "android") {
        return PathBuf::from("/sdcard/Telegram/Buffy");
    }
    home_dir().unwrap_or_else(|| PathBuf::from(".")).join("Telegram").join("Buffy")
}
