//! Cliente de Telegram (MTProto con grammers) para descargar archivos de la
//! cuenta de Alejandro a una carpeta organizada del dispositivo.
//!
//! Todo ocurre en el dispositivo (o dentro del agente, si se invoca por el
//! túnel). Los secretos (`api_id`, `api_hash`, teléfono y sesión) se guardan
//! solo en el dispositivo, con permisos 0600.

use std::io;
use std::path::PathBuf;

use anyhow::Result;
use clap::error::ErrorKind;
use clap::{Args, Parser, Subcommand};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

mod download;
mod login;
mod ops;
mod session;
mod tg;

pub use download::sanitize_filename;
pub use session::FileSession;

pub const NOT_LOGGED_IN: &str = "No hay sesión de Telegram en este dispositivo. Ejecuta una vez en el dispositivo:\n  buffy telegram login --api-id <ID> --api-hash <HASH> --phone +34...\nLos datos salen de https://my.telegram.org y no se comparten por el chat.";

// ---------------------------------------------------------------------------
// CLI de Telegram (se parsea igual en local y a través del túnel)
// ---------------------------------------------------------------------------

#[derive(Debug, Parser)]
#[command(name = "buffy telegram", about = "Telegram de Alejandro: login, chats, búsqueda y descargas organizadas", disable_version_flag = true)]
struct TelegramCli {
    #[command(subcommand)]
    cmd: TelegramCmd,
}

#[derive(Debug, Subcommand)]
enum TelegramCmd {
    /// Inicia sesión una sola vez (pide api_id, api_hash y teléfono; el código llega a tu Telegram)
    Login(LoginArgs),
    /// Muestra si hay sesión iniciada y con qué cuenta
    Status(CommonArgs),
    /// Lista los chats (para ver nombres y usuarios)
    Chats(ChatsArgs),
    /// Busca archivos en los chats por texto
    Search(SearchArgs),
    /// Busca y descarga archivos a <destino>/<serie>/
    Download(DownloadArgs),
}

#[derive(Debug, Args, Clone)]
struct CommonArgs {
    /// Archivo de configuración de Telegram (por defecto, junto a config.toml)
    #[arg(long)]
    config: Option<PathBuf>,
    /// api_id de https://my.telegram.org (se guarda en el dispositivo)
    #[arg(long)]
    api_id: Option<i32>,
    /// api_hash de https://my.telegram.org (se guarda en el dispositivo)
    #[arg(long)]
    api_hash: Option<String>,
}

#[derive(Debug, Args)]
struct LoginArgs {
    #[command(flatten)]
    common: CommonArgs,
    /// Teléfono en formato internacional, por ejemplo +34600111222
    #[arg(long)]
    phone: Option<String>,
}

#[derive(Debug, Args)]
struct ChatsArgs {
    #[command(flatten)]
    common: CommonArgs,
    #[arg(long, default_value_t = 30)]
    limit: usize,
}

#[derive(Debug, Args)]
struct SearchArgs {
    #[command(flatten)]
    common: CommonArgs,
    /// Texto a buscar (nombre de la serie, por ejemplo)
    query: String,
    /// `all` (todos los chats), `saved` (Mensajes guardados) o un @usuario
    #[arg(long, default_value = "all")]
    chat: String,
    #[arg(long, default_value_t = 10)]
    limit: usize,
    /// Incluir también fotos (por defecto solo documentos/videos)
    #[arg(long)]
    all_media: bool,
}

#[derive(Debug, Args)]
struct DownloadArgs {
    #[command(flatten)]
    common: CommonArgs,
    /// Texto a buscar (nombre de la serie, por ejemplo)
    query: String,
    /// `all`, `saved` o un @usuario
    #[arg(long, default_value = "all")]
    chat: String,
    /// Carpeta base de destino (por defecto /sdcard/Telegram/Buffy en Android)
    #[arg(long)]
    to: Option<PathBuf>,
    /// Nombre de la subcarpeta de la serie (por defecto, el texto buscado)
    #[arg(long)]
    name: Option<String>,
    /// Máximo de archivos a descargar
    #[arg(long, default_value_t = 20)]
    limit: usize,
    /// Máximo de mensajes a revisar en la búsqueda
    #[arg(long, default_value_t = 200)]
    scan: usize,
    /// Incluir fotos
    #[arg(long)]
    all_media: bool,
    /// Solo listar lo que se descargaría, sin descargar
    #[arg(long)]
    dry_run: bool,
    /// Volver a descargar aunque el archivo ya exista
    #[arg(long)]
    force: bool,
}

// ---------------------------------------------------------------------------
// Entrada: local o a través del túnel
// ---------------------------------------------------------------------------

/// Ejecuta `buffy telegram ...` en este dispositivo usando stdin/stdout reales.
pub async fn run_local(args: Vec<String>) -> i32 {
    run_cli(args, tokio::io::stdin(), tokio::io::stdout()).await
}

/// Ejecuta `buffy telegram ...` con un lector/escritor cualquiera (el túnel usa
/// este mismo punto de entrada).
pub async fn run_cli(
    args: Vec<String>,
    reader: impl AsyncRead + Unpin + Send + 'static,
    writer: impl AsyncWrite + Unpin + Send + 'static,
) -> i32 {
    let mut ui = Ui { inp: Box::new(reader), out: Box::new(writer) };
    let parsed = match TelegramCli::try_parse_from(std::iter::once("buffy telegram".to_string()).chain(args)) {
        Ok(p) => p,
        Err(e) => {
            let code = if matches!(e.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion) { 0 } else { 2 };
            let _ = ui.println(e.to_string().trim_end()).await;
            return code;
        }
    };
    match run(parsed.cmd, &mut ui).await {
        Ok(code) => code,
        Err(e) => {
            let _ = ui.println(&format!("buffy telegram: {e:#}")).await;
            1
        }
    }
}

struct Ui {
    inp: Box<dyn AsyncRead + Unpin + Send>,
    out: Box<dyn AsyncWrite + Unpin + Send>,
}

impl Ui {
    async fn print(&mut self, text: &str) -> io::Result<()> {
        self.out.write_all(text.as_bytes()).await?;
        self.out.flush().await
    }

    async fn println(&mut self, text: &str) -> io::Result<()> {
        self.print(&format!("{text}\n")).await
    }

    /// Pide una línea al usuario. Lee byte a byte para no consumir de más.
    async fn prompt(&mut self, text: &str) -> io::Result<String> {
        self.print(text).await?;
        let mut buf = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            match self.inp.read(&mut byte).await {
                Ok(0) => break,
                Ok(_) => {
                    if byte[0] == b'\n' {
                        break;
                    }
                    if byte[0] != b'\r' {
                        buf.push(byte[0]);
                    }
                    if buf.len() > 4096 {
                        break;
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Ok(String::from_utf8_lossy(&buf).trim().to_string())
    }
}

async fn run(cmd: TelegramCmd, ui: &mut Ui) -> Result<i32> {
    match cmd {
        TelegramCmd::Login(a) => login::login(a, ui).await,
        TelegramCmd::Status(a) => login::status(&a, ui).await,
        TelegramCmd::Chats(a) => login::chats(a, ui).await,
        TelegramCmd::Search(a) => ops::search(a, ui).await,
        TelegramCmd::Download(a) => download::download(a, ui).await,
    }
}

#[cfg(test)]
mod tests;
