//! Agente del dispositivo: se conecta al relay por SSH y mantiene el túnel
//! reverso con reconexión automática perpetua.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use russh::Channel;
use russh::client::{ChannelOpenHandle, Msg};
use russh::keys::{PrivateKey, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use tokio::io::AsyncReadExt;

use crate::backoff::Backoff;
use crate::config::{
    DEVICE_USER_PREFIX, DeviceConfig, DevicePaths, ensure_device_config, platform_name,
};
use crate::keys::{self, HostKeyTrust};
use crate::protocol::{self, Ack, Registration, SUBSYSTEM_DEVICE};

/// Corre el agente del dispositivo de forma perpetua.
pub async fn run_connect(config_path: PathBuf, name: Option<String>, relay: Option<String>) -> Result<()> {
    let (cfg, created_cfg) = ensure_device_config(&config_path, name.as_deref(), relay.as_deref())?;
    let paths = DevicePaths::new(&config_path);
    std::fs::create_dir_all(&paths.dir).with_context(|| format!("creando {}", paths.dir.display()))?;

    let (identity, created_identity) = keys::ensure_identity(&paths.identity)?;
    let public_line = keys::public_key_line(identity.public_key(), &cfg.device_name)?;

    if created_cfg || created_identity {
        print_first_run_help(&cfg, &paths, &public_line);
    }

    let allowed = keys::allowed_controller_fingerprints(&cfg.effective_buffy_keys())?;
    let identity = Arc::new(identity);
    let mut backoff = Backoff::default();

    tracing::info!("agente Buffy '{}' → relay {}", cfg.device_name, cfg.relay);
    loop {
        let started = Instant::now();
        match run_once(&cfg, &paths, identity.clone(), allowed.clone()).await {
            Ok(()) => tracing::warn!("el relay cerró la conexión; reconectando"),
            Err(e) => tracing::warn!("sin conexión con el relay ({}): {e:#}", cfg.relay),
        }
        if started.elapsed() >= Duration::from_secs(60) {
            backoff.reset();
        }
        let delay = backoff.next_delay();
        tracing::info!("reintentando en {:.1} s", delay.as_secs_f64());
        tokio::time::sleep(delay).await;
    }
}

fn print_first_run_help(cfg: &DeviceConfig, paths: &DevicePaths, public_line: &str) {
    println!("Buffy: identidad del dispositivo '{}'", cfg.device_name);
    println!("  Clave pública: {public_line}");
    println!("  Clave privada: {} (no se comparte)", paths.identity.display());
    println!("  Configuración: {}", paths.config.display());
    println!("  Relay: {}", cfg.relay);
    println!();
    println!("Para autorizar este dispositivo, Alejandro (o Buffy) debe ejecutar en el VPS:");
    println!("  buffy relay authorize --config /etc/buffy/relay.toml --name {} --key \"{}\"", cfg.device_name, public_line);
    println!();
}

/// Confianza en la clave del host según la configuración (pin o TOFU).
fn trust_for(cfg: &DeviceConfig, paths: &DevicePaths) -> Result<HostKeyTrust> {
    if let Some(line) = cfg.relay_host_key.as_deref().filter(|s| !s.trim().is_empty()) {
        let pk = keys::parse_public_key(line)?;
        Ok(HostKeyTrust::pinned(pk, "relay"))
    } else {
        Ok(HostKeyTrust::tofu(paths.relay_host_key.clone(), "relay"))
    }
}

/// Un intento de conexión: autentica, registra el dispositivo y espera hasta
/// que el relay cierre la sesión.
async fn run_once(cfg: &DeviceConfig, paths: &DevicePaths, identity: Arc<PrivateKey>, allowed: Vec<String>) -> Result<()> {
    let mut client_cfg = russh::client::Config::default();
    client_cfg.keepalive_interval = Some(Duration::from_secs(15));
    client_cfg.keepalive_max = 4;
    client_cfg.inactivity_timeout = None;
    client_cfg.nodelay = true;
    let handler = AgentHandler { trust: trust_for(cfg, paths)? };
    let mut handle = russh::client::connect(Arc::new(client_cfg), cfg.relay.as_str(), handler)
        .await
        .with_context(|| format!("conectando a {}", cfg.relay))?;

    let user = format!("{DEVICE_USER_PREFIX}{}", cfg.device_name);
    let auth = handle
        .authenticate_publickey(user, PrivateKeyWithHashAlg::new(identity, None))
        .await
        .context("autenticación SSH del dispositivo")?;
    if !auth.success() {
        bail!(
            "el relay rechazó la clave del dispositivo. Autoriza la clave pública con `buffy relay authorize --name {} --key \"<clave>\"` en el VPS (consulta `buffy key`)",
            cfg.device_name
        );
    }

    let channel = handle.channel_open_session().await.context("abriendo canal de control")?;
    channel
        .request_subsystem(true, SUBSYSTEM_DEVICE)
        .await
        .context("solicitando el subsistema del dispositivo")?;
    let mut stream = channel.into_stream();

    let registration = Registration {
        device: cfg.device_name.clone(),
        platform: platform_name().to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        allowed_controllers: allowed,
    };
    protocol::write_line(&mut stream, &registration).await.context("enviando registro")?;
    let ack: Ack = protocol::read_line(&mut stream).await.context("leyendo confirmación del registro")?;
    if !ack.ok {
        bail!("el relay rechazó el registro: {}", ack.error.unwrap_or_else(|| "sin detalle".into()));
    }

    tracing::info!("conectado al relay {} como '{}'", cfg.relay, cfg.device_name);

    // El relay no envía datos por el canal de control; cuando se cierra,
    // esta lectura termina y volvemos a conectar.
    let mut buf = [0u8; 1024];
    loop {
        match stream.read(&mut buf).await {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) => return Err(e).context("leyendo del canal de control"),
        }
    }
    Ok(())
}

#[derive(Clone)]
struct AgentHandler {
    trust: HostKeyTrust,
}

impl russh::client::Handler for AgentHandler {
    type Error = anyhow::Error;

    async fn check_server_key(&mut self, server_public_key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let key_data = match server_public_key {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.key_data(),
            PublicKeyOrCertificate::Certificate(cert) => cert.public_key(),
        };
        self.trust.verify_key_data(key_data)
    }

    async fn server_channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut russh::client::Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        let stream = channel.into_stream();
        tokio::spawn(async move {
            crate::service::handle_device_stream(stream).await;
        });
        Ok(())
    }
}

/// Muestra la clave pública del dispositivo sin conectarse.
/// Crea la configuración si no existe, aplicando `name`/`relay` opcionales.
pub fn show_key(config_path: &Path, name: Option<&str>, relay: Option<&str>) -> Result<String> {
    let (cfg, _) = ensure_device_config(config_path, name, relay)?;
    let paths = DevicePaths::new(config_path);
    std::fs::create_dir_all(&paths.dir).with_context(|| format!("creando {}", paths.dir.display()))?;
    let (identity, _) = keys::ensure_identity(&paths.identity)?;
    let line = keys::public_key_line(identity.public_key(), &cfg.device_name)?;
    let mut out = String::new();
    out.push_str(&format!("Dispositivo: {}\n", cfg.device_name));
    out.push_str(&format!("Relay: {}\n", cfg.relay));
    out.push_str(&format!("Clave pública: {line}\n"));
    out.push_str(&format!("Clave privada: {}\n", paths.identity.display()));
    out.push_str(&format!("Configuración: {}\n", paths.config.display()));
    out.push_str(&format!("Autorizar en el VPS: buffy relay authorize --config /etc/buffy/relay.toml --name {} --key \"{line}\"\n", cfg.device_name));
    Ok(out)
}
