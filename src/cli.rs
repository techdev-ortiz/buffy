use std::ffi::OsString;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use tracing_subscriber::EnvFilter;

use crate::config::DEFAULT_RELAY_CONFIG;
use crate::telegram;

mod args;
mod dispatch;

use args::CtrlArgs;
use dispatch::RelayArgs;

#[derive(Debug, Parser)]
#[command(
    name = "buffy",
    version,
    about = "Túnel SSH inverso para que Buffy controle tus dispositivos (Android/Termux, Windows, Linux)",
    long_about = None
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Conecta este dispositivo al relay y mantiene el túnel (agente)
    Connect(ConnectArgs),
    /// Muestra la clave pública de este dispositivo y cómo autorizarlo
    Key(KeyArgs),
    /// Lista los dispositivos conectados al relay
    Devices(DevicesArgs),
    /// Ejecuta un comando en un dispositivo
    Exec(ExecArgs),
    /// Abre una shell interactiva (sin PTY) en un dispositivo
    Shell(ShellArgs),
    /// Lista un directorio remoto (SFTP)
    Ls(LsArgs),
    /// Muestra información de una ruta remota (SFTP)
    Stat(RemoteArg),
    /// Descarga un archivo remoto (SFTP)
    Get(GetArgs),
    /// Sube un archivo local (SFTP)
    Put(PutArgs),
    /// Crea un directorio remoto (SFTP)
    Mkdir(RemoteArg),
    /// Borra un archivo remoto (SFTP)
    Rm(RemoteArg),
    /// Borra un directorio remoto vacío (SFTP)
    Rmdir(RemoteArg),
    /// Renombra o mueve una ruta remota (SFTP)
    Mv(MvArgs),
    /// Relay en el VPS (run, init, authorize, revoke, keys)
    Relay(RelayArgs),
    /// Telegram: usa `buffy telegram --help` o `buffy telegram <dispositivo> <orden>`
    Telegram,
}

#[derive(Debug, Parser)]
struct ConnectCli {
    #[command(flatten)]
    args: ConnectArgs,
}

#[derive(Debug, Args)]
struct ConnectArgs {
    /// Nombre del dispositivo (por defecto, el del equipo)
    #[arg(long)]
    name: Option<String>,
    /// Relay host:puerto (por defecto 185.93.69.221:2222)
    #[arg(long)]
    relay: Option<String>,
    /// Archivo de configuración (por defecto, el del dispositivo)
    #[arg(long)]
    config: Option<PathBuf>,
}

#[derive(Debug, Args)]
struct KeyArgs {
    /// Archivo de configuración (por defecto, el del dispositivo)
    #[arg(long)]
    config: Option<PathBuf>,
    /// Nombre del dispositivo (solo al crear la configuración; después usa config.toml)
    #[arg(long)]
    name: Option<String>,
    /// Relay host:puerto (solo al crear la configuración)
    #[arg(long)]
    relay: Option<String>,
}

#[derive(Debug, Args)]
struct DevicesArgs {
    #[command(flatten)]
    ctrl: CtrlArgs,
}

#[derive(Debug, Args)]
struct ExecArgs {
    #[command(flatten)]
    ctrl: CtrlArgs,
    /// Nombre del dispositivo (ver `buffy devices`)
    device: String,
    /// Directorio de trabajo en el dispositivo
    #[arg(long)]
    cwd: Option<String>,
    /// Comando a ejecutar; usa `--` antes si empieza por guion
    #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
    command: Vec<String>,
}

#[derive(Debug, Args)]
struct ShellArgs {
    #[command(flatten)]
    ctrl: CtrlArgs,
    device: String,
    #[arg(long)]
    cwd: Option<String>,
}

#[derive(Debug, Args)]
struct LsArgs {
    #[command(flatten)]
    ctrl: CtrlArgs,
    /// Ruta remota: <dispositivo>:<ruta>
    remote: String,
}

#[derive(Debug, Args)]
struct RemoteArg {
    #[command(flatten)]
    ctrl: CtrlArgs,
    /// Ruta remota: <dispositivo>:<ruta>
    remote: String,
}

#[derive(Debug, Args)]
struct GetArgs {
    #[command(flatten)]
    ctrl: CtrlArgs,
    /// Ruta remota: <dispositivo>:<ruta>
    remote: String,
    /// Archivo local de destino
    local: PathBuf,
}

#[derive(Debug, Args)]
struct PutArgs {
    #[command(flatten)]
    ctrl: CtrlArgs,
    /// Archivo local de origen
    local: PathBuf,
    /// Ruta remota: <dispositivo>:<ruta>
    remote: String,
}

#[derive(Debug, Args)]
struct MvArgs {
    #[command(flatten)]
    ctrl: CtrlArgs,
    /// Origen: <dispositivo>:<ruta>
    from: String,
    /// Destino: <ruta> en el mismo dispositivo o <dispositivo>:<ruta>
    to: String,
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).try_init();
}

/// Punto de entrada del binario. Devuelve el código de salida.
pub async fn main_entry(args: Vec<OsString>) -> i32 {
    init_tracing();
    let mut iter = args.into_iter();
    let _program = iter.next();
    let rest: Vec<OsString> = iter.collect();

    if rest.first().and_then(|s| s.to_str()) == Some("telegram") {
        return dispatch::handle_telegram(&rest[1..]).await;
    }

    let default_connect = rest.is_empty()
        || matches!(
            rest[0].to_str(),
            Some(s) if s.starts_with('-') && !matches!(s, "-h" | "--help" | "-V" | "--version")
        );
    if default_connect {
        let parsed = match ConnectCli::try_parse_from(std::iter::once(OsString::from("buffy")).chain(rest)) {
            Ok(a) => a.args,
            Err(e) => {
                let _ = e.print();
                return e.exit_code();
            }
        };
        return dispatch::run_connect(parsed).await;
    }

    let cli = match Cli::try_parse_from(std::iter::once(OsString::from("buffy")).chain(rest)) {
        Ok(c) => c,
        Err(e) => {
            let _ = e.print();
            return e.exit_code();
        }
    };

    match cli.command {
        Some(Command::Telegram) => telegram::run_local(vec!["--help".to_string()]).await,
        Some(cmd) => match dispatch::dispatch(cmd).await {
            Ok(code) => code,
            Err(e) => {
                eprintln!("buffy: {e:#}");
                1
            }
        },
        None => 0,
    }
}

fn is_telegram_local_word(word: &str) -> bool {
    word.starts_with('-') || matches!(word, "login" | "status" | "chats" | "search" | "download" | "help")
}

#[cfg(test)]
mod tests;
