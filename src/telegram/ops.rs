//! Búsqueda de archivos y utilidades compartidas de Telegram (submódulo de `telegram`).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use grammers_client::Client;
use grammers_client::media::Media;
use grammers_session::types::PeerId;

use super::download::sanitize_filename;
use super::tg::Tg;
use super::{CommonArgs, NOT_LOGGED_IN, SearchArgs, Ui};
use crate::config::{self, TelegramConfig};

pub(super) fn telegram_paths(config_override: Option<&Path>) -> (PathBuf, PathBuf) {
    match config_override {
        Some(p) => {
            let dir = p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
            (p.to_path_buf(), dir.join("telegram.session"))
        }
        None => {
            let dir = config::config_dir();
            (dir.join("telegram.toml"), dir.join("telegram.session"))
        }
    }
}

pub(super) fn resolve_settings(common: &CommonArgs, cfg_path: &Path) -> Result<TelegramConfig> {
    let mut cfg = config::load_telegram_config(cfg_path)?;
    if let Some(id) = common.api_id {
        cfg.api_id = Some(id);
    }
    if let Some(h) = common.api_hash.as_deref().filter(|h| !h.trim().is_empty()) {
        cfg.api_hash = Some(h.trim().to_string());
    }
    Ok(cfg)
}

pub(super) fn require_api(cfg: &TelegramConfig) -> Result<(i32, String)> {
    let api_id = cfg.api_id.context(
        "faltan api_id y api_hash. Obténlos en https://my.telegram.org (API development tools) y ejecuta `buffy telegram login --api-id <ID> --api-hash <HASH> --phone +34...`",
    )?;
    let api_hash = cfg
        .api_hash
        .clone()
        .filter(|h| !h.trim().is_empty())
        .context("falta api_hash. Obténlo en https://my.telegram.org y ejecuta `buffy telegram login --api-hash <HASH> ...`")?;
    Ok((api_id, api_hash))
}

pub(super) struct MediaFile {
    pub(super) name: String,
    pub(super) size: Option<usize>,
}

pub(super) struct FoundFile {
    pub(super) msg_id: i32,
    pub(super) chat: String,
    pub(super) file: MediaFile,
    pub(super) media: Media,
    pub(super) text: String,
}

fn media_file(media: &Media, msg_id: i32, all_media: bool) -> Option<MediaFile> {
    match media {
        Media::Document(doc) => {
            let name = match doc.name().map(|n| n.trim()).filter(|n| !n.is_empty()) {
                Some(n) => sanitize_filename(n),
                None => format!("archivo_{msg_id}.{}", extension_from_mime(doc.mime_type())),
            };
            Some(MediaFile { name, size: doc.size() })
        }
        Media::Photo(photo) if all_media => {
            Some(MediaFile { name: format!("foto_{msg_id}.jpg"), size: photo.size() })
        }
        _ => None,
    }
}

fn extension_from_mime(mime: Option<&str>) -> String {
    mime.and_then(mime_guess::get_mime_extensions_str)
        .and_then(|list| list.first())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "bin".to_string())
}

async fn resolve_chat(client: &Client, chat: &str) -> Result<grammers_session::types::PeerRef> {
    let chat = chat.trim();
    if chat.eq_ignore_ascii_case("saved") || chat.eq_ignore_ascii_case("guardados") {
        return Ok(PeerId::self_user().to_ambient_ref());
    }
    let username = chat.strip_prefix('@').unwrap_or(chat);
    let peer = client
        .resolve_username(username)
        .await
        .with_context(|| format!("buscando el chat @{username}"))?
        .with_context(|| format!("no existe el usuario @{username}"))?;
    peer.to_ref()
        .await
        .map_err(|e| anyhow!("{e}"))?
        .context("no se pudo usar ese chat (¿es privado o sin acceso?)")
}

pub(super) async fn collect_files(
    client: &Client,
    query: &str,
    chat: &str,
    scan_limit: usize,
    want: usize,
    all_media: bool,
) -> Result<Vec<FoundFile>> {
    let mut out = Vec::new();
    let mut scanned = 0usize;
    let handle_msg = |msg: &grammers_client::message::Message, out: &mut Vec<FoundFile>, default_chat: &str| {
        if out.len() >= want {
            return;
        }
        let Some(media) = msg.media() else { return };
        let Some(file) = media_file(&media, msg.id(), all_media) else { return };
        let chat_name = msg.peer().and_then(|p| p.name()).unwrap_or(default_chat).to_string();
        let text: String = msg.text().chars().take(80).collect::<String>().replace('\n', " ");
        out.push(FoundFile { msg_id: msg.id(), chat: chat_name, file, media, text });
    };

    if chat.eq_ignore_ascii_case("all") || chat.eq_ignore_ascii_case("todos") {
        let mut iter = client.search_all_messages().query(query);
        if !all_media {
            iter = iter.filter(grammers_client::tl::enums::MessagesFilter::InputMessagesFilterDocument);
        }
        while scanned < scan_limit && out.len() < want {
            let Some(msg) = iter.next().await.context("buscando en Telegram")? else { break };
            scanned += 1;
            handle_msg(&msg, &mut out, "(chat)");
        }
    } else {
        let peer = resolve_chat(client, chat).await?;
        let mut iter = client.search_messages(peer).query(query);
        if !all_media {
            iter = iter.filter(grammers_client::tl::enums::MessagesFilter::InputMessagesFilterDocument);
        }
        while scanned < scan_limit && out.len() < want {
            let Some(msg) = iter.next().await.context("buscando en el chat")? else { break };
            scanned += 1;
            handle_msg(&msg, &mut out, chat);
        }
    }
    Ok(out)
}

pub(super) async fn search(args: SearchArgs, ui: &mut Ui) -> Result<i32> {
    let (cfg_path, session_path) = telegram_paths(args.common.config.as_deref());
    let cfg = resolve_settings(&args.common, &cfg_path)?;
    let (api_id, _) = require_api(&cfg)?;
    let tg = Tg::connect(api_id, &session_path).await?;
    if !tg.authorized().await? {
        bail!(NOT_LOGGED_IN);
    }
    let files = collect_files(&tg.client, &args.query, &args.chat, args.limit.saturating_mul(20).max(50), args.limit, args.all_media).await?;
    if files.is_empty() {
        ui.println(&format!("No se encontraron archivos para {:?} en {:?}.", args.query, args.chat)).await?;
        return Ok(0);
    }
    for f in &files {
        let text = if f.text.is_empty() { String::new() } else { format!(" — {}", f.text) };
        ui.println(&format!(
            "#{}  [{}]  {} ({}){}",
            f.msg_id,
            f.chat,
            f.file.name,
            human_size(f.file.size),
            text
        ))
        .await?;
    }
    Ok(0)
}

pub(super) fn human_size(size: Option<usize>) -> String {
    match size {
        Some(bytes) if bytes >= 1024 * 1024 => format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0)),
        Some(bytes) if bytes >= 1024 => format!("{:.1} KB", bytes as f64 / 1024.0),
        Some(bytes) => format!("{bytes} B"),
        None => "tamaño desconocido".to_string(),
    }
}
