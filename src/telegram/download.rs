//! Descarga organizada de archivos de Telegram (submódulo de `telegram`).

use std::path::PathBuf;

use anyhow::{Result, bail};

use super::ops::{collect_files, human_size, require_api, resolve_settings, telegram_paths};
use super::tg::Tg;
use super::{DownloadArgs, NOT_LOGGED_IN, Ui};
use crate::config;

pub(super) async fn download(args: DownloadArgs, ui: &mut Ui) -> Result<i32> {
    let (cfg_path, session_path) = telegram_paths(args.common.config.as_deref());
    let cfg = resolve_settings(&args.common, &cfg_path)?;
    let (api_id, _) = require_api(&cfg)?;
    let base = args
        .to
        .clone()
        .or_else(|| cfg.download_dir.as_ref().map(PathBuf::from))
        .unwrap_or_else(config::default_telegram_download_dir);
    let series = sanitize_filename(args.name.as_deref().unwrap_or(&args.query));
    let dir = base.join(&series);

    let tg = Tg::connect(api_id, &session_path).await?;
    if !tg.authorized().await? {
        bail!(NOT_LOGGED_IN);
    }
    let files = collect_files(&tg.client, &args.query, &args.chat, args.scan, args.limit, args.all_media).await?;
    if files.is_empty() {
        ui.println(&format!("No se encontraron archivos para {:?} en {:?}.", args.query, args.chat)).await?;
        return Ok(0);
    }
    ui.println(&format!("Encontrados {} archivos. Carpeta destino: {}", files.len(), dir.display())).await?;

    if args.dry_run {
        for f in &files {
            ui.println(&format!("  #{}  [{}]  {} ({})", f.msg_id, f.chat, f.file.name, human_size(f.file.size))).await?;
        }
        return Ok(0);
    }

    if let Err(e) = tokio::fs::create_dir_all(&dir).await {
        bail!(
            "no se pudo crear la carpeta {}: {e}. En Android ejecuta `termux-setup-storage` y concede el permiso de almacenamiento.",
            dir.display()
        );
    }

    let mut ok = 0usize;
    let mut failed = 0usize;
    for (i, f) in files.iter().enumerate() {
        let dest = dir.join(&f.file.name);
        let already = tokio::fs::metadata(&dest).await.map(|m| m.len() > 0).unwrap_or(false);
        if already && !args.force {
            ui.println(&format!("[{}/{}] ya existe, se omite: {}", i + 1, files.len(), dest.display())).await?;
            ok += 1;
            continue;
        }
        let tmp = dir.join(format!(".{}.part", f.file.name));
        ui.println(&format!(
            "[{}/{}] descargando {} ({}) → {}",
            i + 1,
            files.len(),
            f.file.name,
            human_size(f.file.size),
            dest.display()
        ))
        .await?;
        match tg.client.download_media(&f.media, tmp.as_path()).await {
            Ok(()) => match tokio::fs::rename(&tmp, &dest).await {
                Ok(()) => {
                    ok += 1;
                    ui.println(&format!("    guardado: {}", dest.display())).await?;
                }
                Err(e) => {
                    failed += 1;
                    let _ = tokio::fs::remove_file(&tmp).await;
                    ui.println(&format!("    error al renombrar: {e}")).await?;
                }
            },
            Err(e) => {
                failed += 1;
                let _ = tokio::fs::remove_file(&tmp).await;
                ui.println(&format!("    error de descarga: {e}")).await?;
            }
        }
    }
    ui.println(&format!("Listo: {} archivos en {} ({} con error).", ok, dir.display(), failed)).await?;
    Ok(if failed == 0 { 0 } else { 1 })
}

/// Convierte un nombre sugerido por Telegram en un nombre de archivo seguro
/// (sin rutas ni caracteres problemáticos en Android, Windows o Linux).
pub fn sanitize_filename(name: &str) -> String {
    // Quedarse solo con el último componente (evita path traversal).
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let mut out = String::new();
    for ch in base.chars() {
        let bad = ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '/' | '\\');
        out.push(if bad { '_' } else { ch });
    }
    // Espacios y puntos al final son problemáticos en Windows.
    let trimmed = out.trim().trim_end_matches(['.', ' ']).trim_start_matches(['.', ' ']).to_string();
    let mut result: String = trimmed.chars().take(140).collect();
    if result.is_empty() {
        result = "archivo".to_string();
    }
    let upper = result.to_ascii_uppercase();
    let stem = upper.split('.').next().unwrap_or("");
    let reserved = matches!(stem, "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        result = format!("_{result}");
    }
    result
}
