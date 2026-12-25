//! Utilidades compartidas por las pruebas de integración: relay + agente +
//! controlador reales en `127.0.0.1`, sin VPS ni Telegram reales.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use buffy::config::{self, DeviceConfig};
use buffy::controller::{Controller, ControllerOpts};
use buffy::keys;
use buffy::protocol::{self, DeviceOpen, Frame};
use buffy::relay;
use russh::keys::{PrivateKey, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate};
use tempfile::TempDir;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

pub struct TestEnv {
    pub dir: TempDir,
    pub relay_addr: String,
    pub relay_config: PathBuf,
    pub host_key_line: String,
    pub controller_key: PrivateKey,
    pub controller_key_path: PathBuf,
    pub controller_key_line: String,
    pub device_key: PrivateKey,
    pub device_name: String,
    pub _relay_task: JoinHandle<()>,
}

impl TestEnv {
    /// Arranca un relay en un puerto libre con una clave de controlador de
    /// prueba y un dispositivo autorizado llamado `phone`.
    pub async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let relay_config = dir.path().join("relay/relay.toml");
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        relay::init_relay(&relay_config, Some("127.0.0.1:0")).unwrap();

        // Controlador de prueba (simula la clave de Buffy).
        let controller_key = keys::generate_identity().unwrap();
        let controller_key_path = dir.path().join("controller_key");
        keys::save_private_key(&controller_key_path, &controller_key).unwrap();
        let controller_key_line = keys::public_key_line(controller_key.public_key(), "test-buffy").unwrap();
        std::fs::write(dir.path().join("relay/keys/buffy.pub"), format!("{controller_key_line}\n")).unwrap();

        // Dispositivo de prueba autorizado en el relay.
        let device_name = "phone".to_string();
        let device_key = keys::generate_identity().unwrap();
        relay::authorize_device(
            &relay_config,
            &device_name,
            &keys::public_key_line(device_key.public_key(), "phone").unwrap(),
        )
        .unwrap();

        let host_key_line = relay::host_public_key_line(&relay_config).unwrap();
        let cfg = config::load_relay_config(&relay_config).unwrap();
        let relay = relay::Relay::new(cfg.resolve(&relay_config));
        let relay_task = tokio::spawn(async move {
            let _ = relay.serve_on_listener(listener).await;
        });

        Self {
            dir,
            relay_addr: addr,
            relay_config,
            host_key_line,
            controller_key,
            controller_key_path,
            controller_key_line,
            device_key,
            device_name,
            _relay_task: relay_task,
        }
    }

    pub fn controller_opts_with(&self, key_path: &Path) -> ControllerOpts {
        ControllerOpts {
            relay: self.relay_addr.clone(),
            key_path: key_path.to_path_buf(),
            relay_host_key: Some(self.host_key_line.clone()),
            state_dir: self.dir.path().join("controller_state"),
        }
    }

    pub fn controller_opts(&self) -> ControllerOpts {
        self.controller_opts_with(&self.controller_key_path)
    }

    /// Crea config + identidad para un dispositivo y arranca su agente.
    pub fn spawn_agent(&self, name: &str, key: &PrivateKey, allowed_controllers: &[String]) -> (PathBuf, JoinHandle<()>) {
        let device_dir = self.dir.path().join(format!("device-{name}"));
        std::fs::create_dir_all(&device_dir).unwrap();
        let config_path = device_dir.join("config.toml");
        let cfg = DeviceConfig {
            relay: self.relay_addr.clone(),
            device_name: name.to_string(),
            buffy_keys: allowed_controllers.to_vec(),
            relay_host_key: Some(self.host_key_line.clone()),
        };
        config::save_device_config(&config_path, &cfg).unwrap();
        keys::save_private_key(&device_dir.join("identity"), key).unwrap();
        let task = tokio::spawn(async move {
            let _ = buffy::agent::run_connect(config_path, None, None).await;
        });
        (device_dir, task)
    }

    /// Espera hasta 20 s a que el dispositivo aparezca en `buffy devices`.
    pub async fn wait_for_device(&self, name: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        loop {
            if let Ok(ctrl) = Controller::connect(&self.controller_opts()).await
                && let Ok(devices) = ctrl.list_devices().await
                && devices.iter().any(|d| d.name == name)
            {
                return;
            }
            if tokio::time::Instant::now() >= deadline {
                panic!("el dispositivo {name} no apareció en el relay a tiempo");
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }
}

/// Ejecuta un comando con `exec` y devuelve (stdout, stderr, código).
pub async fn run_exec(
    ctrl: &Controller,
    device: &str,
    command: &str,
    cwd: Option<String>,
    stdin: Option<&[u8]>,
) -> (String, String, i32) {
    let open = DeviceOpen {
        service: "exec".into(),
        command: Some(command.to_string()),
        cwd,
        env: Default::default(),
        args: Vec::new(),
    };
    let stream = ctrl.open_device(device, open).await.expect("open_device exec");
    let (mut rd, mut wr) = tokio::io::split(stream);
    if let Some(data) = stdin {
        protocol::write_frame(&mut wr, &Frame::Stdin(data.to_vec())).await.unwrap();
    }
    let _ = protocol::write_frame(&mut wr, &Frame::Eof).await;

    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut code = None;
    while let Some(frame) = protocol::read_frame(&mut rd).await.expect("read frame") {
        match frame {
            Frame::Stdout(d) => stdout.extend_from_slice(&d),
            Frame::Stderr(d) => stderr.extend_from_slice(&d),
            Frame::Exit(c) => {
                code = Some(c);
                break;
            }
            Frame::Error(msg) => panic!("error del dispositivo: {msg}"),
            _ => {}
        }
    }
    (
        String::from_utf8_lossy(&stdout).to_string(),
        String::from_utf8_lossy(&stderr).to_string(),
        code.expect("sin código de salida"),
    )
}

/// Cliente SSH mínimo para probar la autenticación contra el relay.
struct TestClient {
    trust_host_key: Option<PublicKey>,
}

impl russh::client::Handler for TestClient {
    type Error = anyhow::Error;

    async fn check_server_key(&mut self, server_public_key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        match server_public_key {
            PublicKeyOrCertificate::PublicKey { key, .. } => {
                if let Some(expected) = &self.trust_host_key {
                    return Ok(expected.key_data() == key.key_data());
                }
                Ok(true)
            }
            PublicKeyOrCertificate::Certificate(_) => Ok(false),
        }
    }
}

/// Intenta autenticarse en el relay como `user` con `key`.
pub async fn try_auth(addr: &str, host_key: Option<&str>, user: &str, key: PrivateKey) -> bool {
    let handler = TestClient { trust_host_key: host_key.map(|h| keys::parse_public_key(h).unwrap()) };
    let stream = TcpStream::connect(addr).await.unwrap();
    let mut cfg = russh::client::Config::default();
    cfg.inactivity_timeout = Some(Duration::from_secs(5));
    let mut handle = russh::client::connect_stream(std::sync::Arc::new(cfg), stream, handler).await.unwrap();
    let result = handle
        .authenticate_publickey(user, PrivateKeyWithHashAlg::new(std::sync::Arc::new(key), None))
        .await
        .unwrap();
    result.success()
}
