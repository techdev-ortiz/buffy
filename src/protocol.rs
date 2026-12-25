//! Protocolo entre relay, agente y controlador.
//!
//! - El controlador abre un canal de sesión en el relay y pide el subsistema
//!   [`SUBSYSTEM_CONNECT`]. El relay lee una línea JSON (`OpenRequest`), abre un
//!   canal de sesión hacia el agente del dispositivo, le escribe una línea JSON
//!   (`DeviceOpen`) y responde al controlador con `ConnectReply`.
//! - A partir de ahí el relay solo copia bytes entre los dos canales.
//! - Servicios `exec`, `shell` y `telegram` hablan tramas [`Frame`]
//!   (longitud u32 big-endian + MessagePack).
//! - El servicio `sftp` habla SFTP v3 directamente sobre el flujo.

use std::collections::BTreeMap;
use std::io;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Nombres de subsistema SSH que entiende el relay.
pub const SUBSYSTEM_DEVICE: &str = "buffy-device@buffy";
pub const SUBSYSTEM_CONNECT: &str = "buffy-connect@buffy";
pub const SUBSYSTEM_LIST: &str = "buffy-list@buffy";

/// Límite de una línea JSON (registro, petición, respuesta).
pub const MAX_LINE: usize = 256 * 1024;
/// Límite de una trama de datos.
pub const MAX_FRAME: usize = 4 * 1024 * 1024;

/// Registro que envía el agente al relay al conectarse.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Registration {
    /// Nombre del dispositivo; debe coincidir con el usuario `device:<nombre>`.
    pub device: String,
    /// Sistema operativo ("android", "windows", "linux", ...).
    pub platform: String,
    /// Versión del binario.
    pub version: String,
    /// Huellas SHA256 de las claves de Buffy autorizadas en este dispositivo.
    /// El relay solo deja pasar controladores que estén en esta lista Y en la
    /// suya propia.
    pub allowed_controllers: Vec<String>,
}

/// Respuesta del relay al registro de un dispositivo.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Ack {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Ack {
    pub fn ok() -> Self {
        Self { ok: true, error: None }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self { ok: false, error: Some(msg.into()) }
    }
}

/// Petición del controlador al relay para abrir un servicio en un dispositivo.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OpenRequest {
    pub device: String,
    #[serde(flatten)]
    pub open: DeviceOpen,
}

/// Apertura de servicio que el relay reenvía al agente.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceOpen {
    /// `exec`, `shell`, `sftp` o `telegram`.
    pub service: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
}

impl DeviceOpen {
    pub fn simple(service: &str) -> Self {
        Self {
            service: service.to_string(),
            command: None,
            cwd: None,
            env: BTreeMap::new(),
            args: Vec::new(),
        }
    }
}

/// Respuesta del relay a una petición de conexión.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConnectReply {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl ConnectReply {
    pub fn ok() -> Self {
        Self { ok: true, error: None }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self { ok: false, error: Some(msg.into()) }
    }
}

/// Datos de un dispositivo conectado al relay.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceInfo {
    pub name: String,
    pub platform: String,
    pub version: String,
    /// Segundos que lleva conectado en esta sesión.
    pub connected_for_secs: u64,
}

/// Respuesta a `buffy devices`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ListReply {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub devices: Vec<DeviceInfo>,
}

impl ListReply {
    pub fn ok(devices: Vec<DeviceInfo>) -> Self {
        Self { ok: true, error: None, devices }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self { ok: false, error: Some(msg.into()), devices: Vec::new() }
    }
}

/// Tramas de los servicios `exec`, `shell` y `telegram`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum Frame {
    /// Controlador -> dispositivo: bytes para stdin.
    Stdin(Vec<u8>),
    /// Controlador -> dispositivo: ya no hay más stdin.
    Eof,
    /// Dispositivo -> controlador: stdout.
    Stdout(Vec<u8>),
    /// Dispositivo -> controlador: stderr.
    Stderr(Vec<u8>),
    /// Dispositivo -> controlador: código de salida. Es la última trama.
    Exit(i32),
    /// Dispositivo -> controlador: error antes de arrancar el servicio.
    Error(String),
}

fn invalid_data(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// Lee una línea JSON byte a byte. No lee de más: los bytes posteriores al
/// salto de línea quedan intactos en el flujo (importante para SFTP).
pub async fn read_json_line<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(128);
    let mut byte = [0u8; 1];
    loop {
        let n = r.read(&mut byte).await?;
        if n == 0 {
            if buf.is_empty() {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "fin de flujo inesperado"));
            }
            break;
        }
        if byte[0] == b'\n' {
            break;
        }
        if buf.len() >= MAX_LINE {
            return Err(invalid_data("línea JSON demasiado larga"));
        }
        buf.push(byte[0]);
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    Ok(buf)
}

/// Lee y deserializa una línea JSON.
pub async fn read_line<R: AsyncRead + Unpin, T: DeserializeOwned>(r: &mut R) -> io::Result<T> {
    let raw = read_json_line(r).await?;
    serde_json::from_slice(&raw).map_err(|e| invalid_data(format!("JSON inválido: {e}")))
}

/// Serializa un valor como una línea JSON (agrega `\n`).
pub async fn write_line<W: AsyncWrite + Unpin, T: Serialize>(w: &mut W, value: &T) -> io::Result<()> {
    let mut raw = serde_json::to_vec(value).map_err(|e| invalid_data(format!("JSON inválido: {e}")))?;
    raw.push(b'\n');
    w.write_all(&raw).await?;
    w.flush().await
}

/// Escribe una trama: longitud u32 big-endian + MessagePack.
pub async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, frame: &Frame) -> io::Result<()> {
    let payload = rmp_serde::to_vec(frame).map_err(|e| invalid_data(format!("MessagePack: {e}")))?;
    if payload.len() > MAX_FRAME {
        return Err(invalid_data("trama demasiado grande"));
    }
    w.write_all(&(payload.len() as u32).to_be_bytes()).await?;
    w.write_all(&payload).await?;
    w.flush().await
}

/// Lee una trama. Devuelve `Ok(None)` si el flujo termina limpiamente.
pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Option<Frame>> {
    let mut len_buf = [0u8; 4];
    match r.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > MAX_FRAME {
        return Err(invalid_data("trama demasiado grande"));
    }
    let mut payload = vec![0u8; len];
    r.read_exact(&mut payload).await?;
    let frame: Frame = rmp_serde::from_slice(&payload).map_err(|e| invalid_data(format!("MessagePack: {e}")))?;
    Ok(Some(frame))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn json_line_leaves_rest_of_stream() {
        let data = b"{\"ok\":true}\nresto";
        let mut cursor = std::io::Cursor::new(&data[..]);
        let ack: Ack = read_line(&mut cursor).await.unwrap();
        assert!(ack.ok);
        let mut rest = Vec::new();
        cursor.read_to_end(&mut rest).await.unwrap();
        assert_eq!(rest, b"resto");
    }

    #[tokio::test]
    async fn frames_roundtrip() {
        let mut buf = Vec::new();
        let frames = vec![
            Frame::Stdin(b"hola".to_vec()),
            Frame::Stdout(vec![0, 1, 2, 255]),
            Frame::Stderr(b"error".to_vec()),
            Frame::Exit(7),
        ];
        for f in &frames {
            write_frame(&mut buf, f).await.unwrap();
        }
        let mut cursor = std::io::Cursor::new(buf);
        for f in &frames {
            assert_eq!(read_frame(&mut cursor).await.unwrap().as_ref(), Some(f));
        }
        assert_eq!(read_frame(&mut cursor).await.unwrap(), None);
    }

    #[test]
    fn open_request_flattens() {
        let req = OpenRequest {
            device: "phone".into(),
            open: DeviceOpen {
                service: "exec".into(),
                command: Some("uname -a".into()),
                cwd: None,
                env: BTreeMap::new(),
                args: Vec::new(),
            },
        };
        let raw = serde_json::to_string(&req).unwrap();
        assert!(raw.contains("\"device\":\"phone\""));
        assert!(raw.contains("\"service\":\"exec\""));
        assert!(raw.contains("\"command\":\"uname -a\""));
        let back: OpenRequest = serde_json::from_str(&raw).unwrap();
        assert_eq!(back, req);
    }
}
