//! Operaciones SFTP de alto nivel del controlador (submódulo de `controller`).

use super::*;
use russh_sftp::protocol::FileType;

/// Información de una entrada de directorio para el controlador.
#[derive(Debug, Clone)]
pub struct EntryInfo {
    pub name: String,
    pub file_type: FileType,
    pub size: u64,
}

fn entry_info(entry: &russh_sftp::client::fs::DirEntry) -> EntryInfo {
    let md = entry.metadata();
    EntryInfo { name: entry.file_name(), file_type: entry.file_type(), size: md.len() }
}

fn split_remote(spec: &str) -> Result<(String, String)> {
    match spec.split_once(':') {
        Some((dev, path)) if !dev.is_empty() => {
            let path = if path.is_empty() { "." } else { path };
            Ok((dev.to_string(), path.to_string()))
        }
        _ => bail!("formato remoto inválido: {spec:?}. Usa <dispositivo>:<ruta>, por ejemplo phone:/sdcard"),
    }
}

pub async fn sftp_ls(ctrl: &Controller, remote: &str) -> Result<Vec<EntryInfo>> {
    let (device, path) = split_remote(remote)?;
    let sftp = ctrl.sftp(&device).await?;
    let iter = sftp.read_dir(path.clone()).await.with_context(|| format!("listando {remote}"))?;
    let mut entries: Vec<EntryInfo> = iter.map(|e| entry_info(&e)).collect();
    entries.sort_by_key(|a| a.name.to_lowercase());
    Ok(entries)
}

pub async fn sftp_stat(ctrl: &Controller, remote: &str) -> Result<String> {
    let (device, path) = split_remote(remote)?;
    let sftp = ctrl.sftp(&device).await?;
    let md = sftp.metadata(path.clone()).await.with_context(|| format!("consultando {remote}"))?;
    let kind = md.file_type();
    let tipo = if kind.is_dir() { "directorio" } else if kind.is_file() { "archivo" } else { "otro" };
    Ok(format!("{remote}: {tipo}, {} bytes", md.len()))
}

pub async fn sftp_get(ctrl: &Controller, remote: &str, local: &Path) -> Result<u64> {
    let (device, path) = split_remote(remote)?;
    let sftp = ctrl.sftp(&device).await?;
    let mut file = sftp.open(path.clone()).await.with_context(|| format!("abriendo {remote}"))?;
    if let Some(parent) = local.parent().filter(|p| !p.as_os_str().is_empty()) {
        tokio::fs::create_dir_all(parent).await.with_context(|| format!("creando {}", parent.display()))?;
    }
    let mut out = tokio::fs::File::create(local).await.with_context(|| format!("creando {}", local.display()))?;
    let bytes = tokio::io::copy(&mut file, &mut out).await.with_context(|| format!("descargando {remote}"))?;
    out.flush().await?;
    Ok(bytes)
}

pub async fn sftp_put(ctrl: &Controller, local: &Path, remote: &str) -> Result<u64> {
    let (device, path) = split_remote(remote)?;
    let sftp = ctrl.sftp(&device).await?;
    let mut input = tokio::fs::File::open(local).await.with_context(|| format!("abriendo {}", local.display()))?;
    let flags = OpenFlags::CREATE | OpenFlags::WRITE | OpenFlags::TRUNCATE;
    let mut file = sftp
        .open_with_flags(path.clone(), flags)
        .await
        .with_context(|| format!("creando {remote} (¿existe la carpeta padre? usa `buffy mkdir`)"))?;
    let bytes = tokio::io::copy(&mut input, &mut file).await.with_context(|| format!("subiendo a {remote}"))?;
    file.flush().await?;
    Ok(bytes)
}

pub async fn sftp_mkdir(ctrl: &Controller, remote: &str) -> Result<()> {
    let (device, path) = split_remote(remote)?;
    let sftp = ctrl.sftp(&device).await?;
    sftp.create_dir(path).await.with_context(|| format!("creando directorio {remote}"))?;
    Ok(())
}

pub async fn sftp_remove(ctrl: &Controller, remote: &str) -> Result<()> {
    let (device, path) = split_remote(remote)?;
    let sftp = ctrl.sftp(&device).await?;
    sftp.remove_file(path).await.with_context(|| format!("borrando archivo {remote}"))?;
    Ok(())
}

pub async fn sftp_rmdir(ctrl: &Controller, remote: &str) -> Result<()> {
    let (device, path) = split_remote(remote)?;
    let sftp = ctrl.sftp(&device).await?;
    sftp.remove_dir(path).await.with_context(|| format!("borrando directorio {remote}"))?;
    Ok(())
}

pub async fn sftp_rename(ctrl: &Controller, from: &str, to: &str) -> Result<()> {
    let (device, oldpath) = split_remote(from)?;
    let newpath = if to.contains(':') {
        let (dev2, p2) = split_remote(to)?;
        if dev2 != device {
            bail!("mover entre dispositivos distintos no está soportado ({device} → {dev2})");
        }
        p2
    } else {
        to.to_string()
    };
    let sftp = ctrl.sftp(&device).await?;
    sftp.rename(oldpath, newpath).await.with_context(|| format!("renombrando {from} → {to}"))?;
    Ok(())
}
