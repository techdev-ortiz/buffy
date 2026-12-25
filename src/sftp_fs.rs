//! Servidor SFTP v3 del agente, respaldado por el sistema de archivos local.
//!
//! Da acceso completo al sistema de archivos del dispositivo (es el objetivo:
//! Buffy debe poder organizar `/sdcard`, Windows, etc.).

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use russh_sftp::protocol::{
    Attrs, Data, File as SftpFile, FileAttributes, Handle, Name, OpenFlags, Status, StatusCode, Version,
};
use russh_sftp::server::{Handler, StatusReply};

type SftpResult<T> = Result<T, StatusReply>;

/// Sesión SFTP sobre el sistema de archivos local.
pub struct LocalSftpSession {
    cwd: PathBuf,
    handles: HashMap<String, HandleKind>,
    next_handle: u64,
}

enum HandleKind {
    File(File),
    Dir { entries: Vec<SftpFile>, index: usize },
}

fn io_err(e: io::Error) -> StatusReply {
    let code = match e.kind() {
        io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    };
    StatusReply::new(code).with_message(e.to_string())
}

fn ok_status(id: u32) -> Status {
    Status { id, status_code: StatusCode::Ok, error_message: "Ok".to_string(), language_tag: "en-US".to_string() }
}

fn ok_reply(id: u32) -> SftpResult<Status> {
    Ok(ok_status(id))
}

fn attrs_of(metadata: &fs::Metadata) -> FileAttributes {
    FileAttributes::from(metadata)
}

impl LocalSftpSession {
    pub fn new() -> Self {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self { cwd, handles: HashMap::new(), next_handle: 1 }
    }

    fn insert_handle(&mut self, kind: HandleKind) -> String {
        let h = format!("h{}", self.next_handle);
        self.next_handle += 1;
        self.handles.insert(h.clone(), kind);
        h
    }

    /// Convierte una ruta SFTP (con `/` como separador) en una ruta local.
    fn resolve(&self, path: &str) -> PathBuf {
        let raw = if cfg!(windows) {
            // Clientes SFTP pueden mandar "/C:/Users/..." en Windows.
            let replaced = path.replace('\\', "/");
            if replaced.len() >= 3 && replaced.starts_with('/') && replaced.as_bytes()[2] == b':' {
                replaced[1..].to_string()
            } else {
                replaced
            }
        } else {
            path.to_string()
        };
        let p = Path::new(&raw);
        let joined = if p.is_absolute() { p.to_path_buf() } else { self.cwd.join(p) };
        clean_path(&joined)
    }
}

impl Default for LocalSftpSession {
    fn default() -> Self {
        Self::new()
    }
}

/// Normaliza `.` y `..` sin tocar el disco (para rutas que aún no existen).
fn clean_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

mod handler;
