//! Controlador: lo que ejecuta Buffy para listar dispositivos y abrir
//! servicios (shell/exec, SFTP, Telegram) a través del relay.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use russh::keys::{PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::OpenFlags;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::config::{CONTROLLER_USER, DEFAULT_RELAY, default_controller_key_path, default_controller_state_dir};
use crate::keys::{self, HostKeyTrust};
use crate::protocol::{
    self, ConnectReply, DeviceInfo, DeviceOpen, Frame, ListReply, OpenRequest, SUBSYSTEM_CONNECT, SUBSYSTEM_LIST,
};

/// Opciones del controlador (Buffy).
#[derive(Debug, Clone)]
pub struct ControllerOpts {
    pub relay: String,
    pub key_path: PathBuf,
    pub relay_host_key: Option<String>,
    pub state_dir: PathBuf,
}

impl ControllerOpts {
    pub fn resolve(
        relay: Option<String>,
        key: Option<PathBuf>,
        relay_host_key: Option<String>,
        state_dir: Option<PathBuf>,
    ) -> Self {
        let relay = relay
            .or_else(|| std::env::var("BUFFY_RELAY").ok().filter(|s| !s.trim().is_empty()))
            .unwrap_or_else(|| DEFAULT_RELAY.to_string());
        let key_path = key.unwrap_or_else(default_controller_key_path);
        let relay_host_key =
            relay_host_key.or_else(|| std::env::var("BUFFY_RELAY_HOST_KEY").ok().filter(|s| !s.trim().is_empty()));
        let state_dir = state_dir.unwrap_or_else(default_controller_state_dir);
        Self { relay, key_path, relay_host_key, state_dir }
    }
}

type ConnHandle = russh::client::Handle<ControllerHandler>;
pub(crate) type ChannelStream = russh::ChannelStream<russh::client::Msg>;

/// Conexión autenticada al relay como Buffy.
pub struct Controller {
    handle: ConnHandle,
}

#[derive(Clone)]
struct ControllerHandler {
    trust: HostKeyTrust,
}

impl russh::client::Handler for ControllerHandler {
    type Error = anyhow::Error;

    async fn check_server_key(&mut self, server_public_key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let key_data = match server_public_key {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.key_data(),
            PublicKeyOrCertificate::Certificate(cert) => cert.public_key(),
        };
        self.trust.verify_key_data(key_data)
    }
}

impl Controller {
    /// Conecta y autentica en el relay con la clave privada de Buffy.
    pub async fn connect(opts: &ControllerOpts) -> Result<Self> {
        let key = keys::load_private_key(&opts.key_path).with_context(|| {
            format!(
                "no se pudo cargar la clave privada de Buffy en {}. Usa --key o la variable BUFFY_SSH_KEY.",
                opts.key_path.display()
            )
        })?;
        let trust = match &opts.relay_host_key {
            Some(line) => HostKeyTrust::pinned(keys::parse_public_key(line)?, "relay"),
            None => HostKeyTrust::tofu(opts.state_dir.join("relay_host_key.pub"), "relay"),
        };
        let mut cfg = russh::client::Config::default();
        cfg.keepalive_interval = Some(Duration::from_secs(15));
        cfg.keepalive_max = 4;
        cfg.inactivity_timeout = None;
        cfg.nodelay = true;
        let mut handle = russh::client::connect(Arc::new(cfg), opts.relay.as_str(), ControllerHandler { trust })
            .await
            .with_context(|| format!("no se pudo conectar al relay {}", opts.relay))?;
        let auth = handle
            .authenticate_publickey(CONTROLLER_USER, PrivateKeyWithHashAlg::new(Arc::new(key), None))
            .await
            .context("autenticación SSH en el relay")?;
        if !auth.success() {
            bail!(
                "el relay rechazó la clave de Buffy ({}). La clave pública debe estar en el archivo de claves de Buffy del relay.",
                opts.key_path.display()
            );
        }
        Ok(Self { handle })
    }

    async fn open_subsystem(&self, subsystem: &str) -> Result<ChannelStream> {
        let channel = self.handle.channel_open_session().await.context("abriendo canal en el relay")?;
        channel
            .request_subsystem(true, subsystem)
            .await
            .with_context(|| format!("el relay rechazó el subsistema {subsystem}"))?;
        Ok(channel.into_stream())
    }

    /// Lista los dispositivos conectados al relay.
    pub async fn list_devices(&self) -> Result<Vec<DeviceInfo>> {
        let mut stream = self.open_subsystem(SUBSYSTEM_LIST).await?;
        let reply: ListReply = protocol::read_line(&mut stream).await.context("leyendo la lista de dispositivos")?;
        if !reply.ok {
            bail!("el relay respondió con error: {}", reply.error.unwrap_or_else(|| "sin detalle".into()));
        }
        Ok(reply.devices)
    }

    /// Abre un servicio en un dispositivo. Devuelve el flujo ya conectado.
    pub async fn open_device(&self, device: &str, open: DeviceOpen) -> Result<ChannelStream> {
        let mut stream = self.open_subsystem(SUBSYSTEM_CONNECT).await?;
        let req = OpenRequest { device: device.to_string(), open };
        protocol::write_line(&mut stream, &req).await.context("enviando la petición al relay")?;
        let reply: ConnectReply = protocol::read_line(&mut stream).await.context("leyendo la respuesta del relay")?;
        if !reply.ok {
            bail!("{}", reply.error.unwrap_or_else(|| "el relay rechazó la conexión".into()));
        }
        Ok(stream)
    }

    /// Ejecuta un comando no interactivo y puentea stdin/stdout/stderr locales.
    pub async fn exec(&self, device: &str, command: &str, cwd: Option<String>) -> Result<i32> {
        let open = DeviceOpen {
            service: "exec".into(),
            command: Some(command.to_string()),
            cwd,
            env: BTreeMap::new(),
            args: Vec::new(),
        };
        let stream = self.open_device(device, open).await?;
        bridge_framed_stdio(stream).await
    }

    /// Abre una shell interactiva (sin PTY) en el dispositivo.
    pub async fn shell(&self, device: &str, cwd: Option<String>) -> Result<i32> {
        let open = DeviceOpen { service: "shell".into(), command: None, cwd, env: BTreeMap::new(), args: Vec::new() };
        let stream = self.open_device(device, open).await?;
        bridge_framed_stdio(stream).await
    }

    /// Ejecuta `buffy telegram ...` dentro del agente del dispositivo.
    pub async fn telegram_remote(&self, device: &str, args: Vec<String>) -> Result<i32> {
        let open = DeviceOpen { service: "telegram".into(), command: None, cwd: None, env: BTreeMap::new(), args };
        let stream = self.open_device(device, open).await?;
        bridge_framed_stdio(stream).await
    }

    async fn sftp(&self, device: &str) -> Result<SftpSession> {
        let stream = self.open_device(device, DeviceOpen::simple("sftp")).await?;
        SftpSession::new(stream).await.context("iniciando sesión SFTP")
    }
}

/// Puentea stdin/stdout/stderr locales con las tramas del servicio remoto.
pub async fn bridge_framed_stdio(stream: ChannelStream) -> Result<i32> {
    let (mut rd, mut wr) = tokio::io::split(stream);
    let stdin_task = tokio::spawn(async move {
        let mut stdin = tokio::io::stdin();
        let mut buf = [0u8; 8192];
        loop {
            match stdin.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if protocol::write_frame(&mut wr, &Frame::Stdin(buf[..n].to_vec())).await.is_err() {
                        break;
                    }
                }
            }
        }
        let _ = protocol::write_frame(&mut wr, &Frame::Eof).await;
    });

    let mut code: Option<i32> = None;
    let mut out = tokio::io::stdout();
    let mut err = tokio::io::stderr();
    loop {
        match protocol::read_frame(&mut rd).await {
            Ok(Some(Frame::Stdout(data))) => {
                out.write_all(&data).await?;
                out.flush().await?;
            }
            Ok(Some(Frame::Stderr(data))) => {
                err.write_all(&data).await?;
                err.flush().await?;
            }
            Ok(Some(Frame::Exit(c))) => {
                code = Some(c);
                break;
            }
            Ok(Some(Frame::Error(msg))) => {
                eprintln!("buffy: {msg}");
                code = Some(2);
                break;
            }
            Ok(Some(_)) => {}
            Ok(None) => break,
            Err(e) => {
                eprintln!("buffy: error leyendo la respuesta: {e}");
                code = Some(1);
                break;
            }
        }
    }
    stdin_task.abort();
    Ok(code.unwrap_or(1))
}

mod sftp;
pub use sftp::*;
