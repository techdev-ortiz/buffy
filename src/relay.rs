use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result};
use russh::server::{self, Server as _};
use tokio::net::TcpListener;
use tokio::sync::Mutex;

use crate::config::ResolvedRelayConfig;
use crate::keys;

mod admin;
mod channels;
mod session;

pub use admin::*;
pub use session::RelaySession;

#[derive(Debug, Clone)]
enum Role {
    Device(String),
    Controller,
}

struct DeviceEntry {
    conn_id: u64,
    handle: server::Handle,
    platform: String,
    version: String,
    allowed_controllers: HashSet<String>,
    connected_at: Instant,
}

struct RelayState {
    devices: Mutex<HashMap<String, DeviceEntry>>,
    next_conn: AtomicU64,
}

/// Servidor relay listo para correr.
#[derive(Clone)]
pub struct Relay {
    pub config: Arc<ResolvedRelayConfig>,
    state: Arc<RelayState>,
}

impl Relay {
    pub fn new(config: ResolvedRelayConfig) -> Self {
        Self {
            config: Arc::new(config),
            state: Arc::new(RelayState {
                devices: Mutex::new(HashMap::new()),
                next_conn: AtomicU64::new(1),
            }),
        }
    }

    /// Ejecuta el relay escuchando en `config.listen`.
    pub async fn run(self) -> Result<()> {
        let listener = TcpListener::bind(&self.config.listen)
            .await
            .with_context(|| format!("no se pudo abrir {}", self.config.listen))?;
        tracing::info!("relay Buffy escuchando en {}", self.config.listen);
        self.serve_on_listener(listener).await
    }

    /// Ejecuta el relay sobre un listener ya abierto (útil en pruebas).
    pub async fn serve_on_listener(mut self, listener: TcpListener) -> Result<()> {
        let cfg = self.russh_config()?;
        self.run_on_socket(cfg, &listener).await.context("el relay se detuvo")?;
        Ok(())
    }

    fn russh_config(&self) -> Result<Arc<server::Config>> {
        let host_key = keys::load_private_key(&self.config.host_key)
            .with_context(|| format!("no se pudo cargar la clave del host del relay ({}). Ejecuta `buffy relay init`.", self.config.host_key.display()))?;
        let mut cfg = server::Config::default();
        cfg.auth_rejection_time = std::time::Duration::from_secs(1);
        cfg.auth_rejection_time_initial = Some(std::time::Duration::from_secs(0));
        cfg.keepalive_interval = Some(std::time::Duration::from_secs(15));
        cfg.keepalive_max = 4;
        cfg.inactivity_timeout = None;
        cfg.nodelay = true;
        cfg.keys = vec![host_key];
        Ok(Arc::new(cfg))
    }
}

impl server::Server for Relay {
    type Handler = RelaySession;

    fn new_client(&mut self, _peer: Option<SocketAddr>) -> Self::Handler {
        RelaySession::new(self.clone())
    }

    fn handle_session_error(&mut self, error: <Self::Handler as server::Handler>::Error) {
        tracing::debug!("sesión SSH del relay terminada con error: {error:#}");
    }
}

fn valid_device_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && !name.contains("..")
}

fn truncate(s: String, max: usize) -> String {
    s.chars().take(max).collect()
}
