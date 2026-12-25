//! Despacho de subcomandos del controlador y del relay (submódulo de `cli`).

use super::*;

use anyhow::Result;
use clap::{Args, Subcommand};

use crate::agent;
use crate::config::{self, default_device_config_path};
use crate::controller::{self, Controller, ControllerOpts};
use crate::relay;

#[derive(Debug, Args)]
pub(super) struct RelayArgs {
    #[command(subcommand)]
    cmd: RelayCmd,
}

#[derive(Debug, Subcommand)]
pub(super) enum RelayCmd {
    /// Ejecuta el relay (lo arranca systemd)
    Run {
        #[arg(long, default_value = DEFAULT_RELAY_CONFIG)]
        config: PathBuf,
    },
    /// Crea configuración, clave de host y clave de Buffy si faltan (idempotente)
    Init {
        #[arg(long, default_value = DEFAULT_RELAY_CONFIG)]
        config: PathBuf,
        /// Dirección de escucha, por ejemplo 0.0.0.0:2222
        #[arg(long)]
        listen: Option<String>,
    },
    /// Autoriza la clave pública de un dispositivo
    Authorize {
        #[arg(long, default_value = DEFAULT_RELAY_CONFIG)]
        config: PathBuf,
        #[arg(long)]
        name: String,
        /// Línea de clave pública, por ejemplo "ssh-ed25519 AAAA... comentario"
        #[arg(long)]
        key: String,
    },
    /// Revoca todas las claves de un dispositivo
    Revoke {
        #[arg(long, default_value = DEFAULT_RELAY_CONFIG)]
        config: PathBuf,
        #[arg(long)]
        name: String,
    },
    /// Muestra la clave del host, las claves de Buffy y los dispositivos autorizados
    Keys {
        #[arg(long, default_value = DEFAULT_RELAY_CONFIG)]
        config: PathBuf,
    },
}

fn os_to_strings(args: &[OsString]) -> Vec<String> {
    args.iter().map(|s| s.to_string_lossy().to_string()).collect()
}

/// `buffy telegram ...` puede ser local o remoto (`buffy telegram <dispositivo> ...`).
pub(super) async fn handle_telegram(rest: &[OsString]) -> i32 {
    let mut relay_arg: Option<String> = None;
    let mut key_arg: Option<PathBuf> = None;
    let mut host_key_arg: Option<String> = None;
    let mut i = 0usize;
    while i < rest.len() {
        let Some(flag) = rest[i].to_str() else { break };
        match flag {
            "--relay" | "--key" | "--relay-host-key" if i + 1 < rest.len() => {
                let value = rest[i + 1].to_string_lossy().to_string();
                match flag {
                    "--relay" => relay_arg = Some(value),
                    "--key" => key_arg = Some(PathBuf::from(value)),
                    _ => host_key_arg = Some(value),
                }
                i += 2;
            }
            _ => break,
        }
    }
    if i >= rest.len() {
        return telegram::run_local(Vec::new()).await;
    }
    let first = rest[i].to_string_lossy().to_string();
    if is_telegram_local_word(&first) {
        return telegram::run_local(os_to_strings(&rest[i..])).await;
    }
    // Remoto: el primer token que no es opción es el dispositivo.
    let device = first;
    let tg_args = os_to_strings(&rest[i + 1..]);
    let opts = ControllerOpts::resolve(relay_arg, key_arg, host_key_arg, None);
    match Controller::connect(&opts).await {
        Ok(ctrl) => match ctrl.telegram_remote(&device, tg_args).await {
            Ok(code) => code,
            Err(e) => {
                eprintln!("buffy: {e:#}");
                1
            }
        },
        Err(e) => {
            eprintln!("buffy: {e:#}");
            1
        }
    }
}

pub(super) async fn run_connect(args: ConnectArgs) -> i32 {
    let path = args.config.unwrap_or_else(default_device_config_path);
    match agent::run_connect(path, args.name, args.relay).await {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("buffy: {e:#}");
            1
        }
    }
}

pub(super) async fn dispatch(cmd: Command) -> Result<i32> {
    match cmd {
        Command::Connect(a) => Ok(run_connect(a).await),
        Command::Key(a) => {
            let path = a.config.unwrap_or_else(default_device_config_path);
            print!("{}", agent::show_key(&path, a.name.as_deref(), a.relay.as_deref())?);
            Ok(0)
        }
        Command::Devices(a) => {
            let ctrl = Controller::connect(&a.ctrl.opts()).await?;
            let devices = ctrl.list_devices().await?;
            if devices.is_empty() {
                println!("No hay dispositivos conectados al relay.");
            } else {
                println!("{:<24} {:<10} {:<10} {:>12}", "DISPOSITIVO", "PLATAFORMA", "VERSIÓN", "CONECTADO");
                for d in devices {
                    println!(
                        "{:<24} {:<10} {:<10} {:>9} s",
                        d.name, d.platform, d.version, d.connected_for_secs
                    );
                }
            }
            Ok(0)
        }
        Command::Exec(a) => {
            let ctrl = Controller::connect(&a.ctrl.opts()).await?;
            let command = a.command.join(" ");
            ctrl.exec(&a.device, &command, a.cwd).await
        }
        Command::Shell(a) => {
            let ctrl = Controller::connect(&a.ctrl.opts()).await?;
            ctrl.shell(&a.device, a.cwd).await
        }
        Command::Ls(a) => {
            let ctrl = Controller::connect(&a.ctrl.opts()).await?;
            let entries = controller::sftp_ls(&ctrl, &a.remote).await?;
            if entries.is_empty() {
                println!("(directorio vacío)");
            }
            for e in entries {
                let kind = if e.file_type.is_dir() { "d" } else if e.file_type.is_file() { "-" } else { "l" };
                let size = if e.file_type.is_dir() { String::new() } else { e.size.to_string() };
                println!("{kind} {:>12}  {}{}", size, e.name, if e.file_type.is_dir() { "/" } else { "" });
            }
            Ok(0)
        }
        Command::Stat(a) => {
            let ctrl = Controller::connect(&a.ctrl.opts()).await?;
            println!("{}", controller::sftp_stat(&ctrl, &a.remote).await?);
            Ok(0)
        }
        Command::Get(a) => {
            let ctrl = Controller::connect(&a.ctrl.opts()).await?;
            let bytes = controller::sftp_get(&ctrl, &a.remote, &a.local).await?;
            println!("Descargado {} ({} bytes)", a.local.display(), bytes);
            Ok(0)
        }
        Command::Put(a) => {
            let ctrl = Controller::connect(&a.ctrl.opts()).await?;
            let bytes = controller::sftp_put(&ctrl, &a.local, &a.remote).await?;
            println!("Subido {} ({} bytes)", a.remote, bytes);
            Ok(0)
        }
        Command::Mkdir(a) => {
            let ctrl = Controller::connect(&a.ctrl.opts()).await?;
            controller::sftp_mkdir(&ctrl, &a.remote).await?;
            println!("Directorio creado: {}", a.remote);
            Ok(0)
        }
        Command::Rm(a) => {
            let ctrl = Controller::connect(&a.ctrl.opts()).await?;
            controller::sftp_remove(&ctrl, &a.remote).await?;
            println!("Archivo borrado: {}", a.remote);
            Ok(0)
        }
        Command::Rmdir(a) => {
            let ctrl = Controller::connect(&a.ctrl.opts()).await?;
            controller::sftp_rmdir(&ctrl, &a.remote).await?;
            println!("Directorio borrado: {}", a.remote);
            Ok(0)
        }
        Command::Mv(a) => {
            let ctrl = Controller::connect(&a.ctrl.opts()).await?;
            controller::sftp_rename(&ctrl, &a.from, &a.to).await?;
            println!("Movido: {} → {}", a.from, a.to);
            Ok(0)
        }
        Command::Relay(a) => run_relay_cmd(a.cmd).await,
        Command::Telegram => Ok(telegram::run_local(vec!["--help".to_string()]).await),
    }
}

async fn run_relay_cmd(cmd: RelayCmd) -> Result<i32> {
    match cmd {
        RelayCmd::Init { config: path, listen } => {
            let resolved = relay::init_relay(&path, listen.as_deref())?;
            let fp = relay::host_key_fingerprint(&path)?;
            println!("Relay inicializado.");
            println!("  Configuración: {}", path.display());
            println!("  Escucha: {}", resolved.listen);
            println!("  Clave del host: {} ({fp})", resolved.host_key.display());
            println!("  Claves de Buffy: {}", resolved.buffy_keys.display());
            println!("  Dispositivos: {}", resolved.devices_dir.display());
            println!();
            println!("Siguientes pasos:");
            println!("  1. Guarda la huella del host: los dispositivos la aprenderán en la primera conexión (TOFU).");
            println!("  2. Autoriza cada dispositivo: buffy relay authorize --config {} --name <nombre> --key \"<clave pública>\"", path.display());
            println!("  3. Arranca el servicio: systemctl enable --now buffy-relay");
            Ok(0)
        }
        RelayCmd::Run { config: path } => {
            let cfg = config::load_relay_config(&path).map_err(|e| {
                anyhow::anyhow!("{e:#}. Ejecuta antes `buffy relay init --config {}` o `deploy/install-relay.sh`.", path.display())
            })?;
            let resolved = cfg.resolve(&path);
            relay::Relay::new(resolved).run().await?;
            Ok(0)
        }
        RelayCmd::Authorize { config: path, name, key } => {
            let fp = relay::authorize_device(&path, &name, &key)?;
            println!("Dispositivo '{name}' autorizado ({fp}).");
            println!("Clave guardada en el relay; el dispositivo puede conectarse ya.");
            Ok(0)
        }
        RelayCmd::Revoke { config: path, name } => {
            if relay::revoke_device(&path, &name)? {
                println!("Dispositivo '{name}' revocado.");
            } else {
                println!("El dispositivo '{name}' no estaba autorizado.");
            }
            Ok(0)
        }
        RelayCmd::Keys { config: path } => {
            print!("{}", relay::keys_summary(&path)?);
            Ok(0)
        }
    }
}
