use super::*;

use grammers_session::Session;
use std::sync::{Arc, Mutex};
use tokio::io::AsyncWrite;

use super::ops::human_size;

#[test]
fn filenames_are_safe() {
    assert_eq!(sanitize_filename("carpeta/sub/serie.mp4"), "serie.mp4");
    assert_eq!(sanitize_filename("C:\\Users\\Ale\\serie.mp4"), "serie.mp4");
    assert_eq!(sanitize_filename("cap 01: \"intro\".mkv"), "cap 01_ _intro_.mkv");
    assert_eq!(sanitize_filename("..."), "archivo");
    assert_eq!(sanitize_filename("CON.txt"), "_CON.txt");
    assert_eq!(sanitize_filename("  nombre normal.mp4  "), "nombre normal.mp4");
    assert!(sanitize_filename(&"x".repeat(500)).chars().count() <= 140);
}

#[test]
fn human_sizes() {
    assert_eq!(human_size(Some(512)), "512 B");
    assert_eq!(human_size(Some(2048)), "2.0 KB");
    assert_eq!(human_size(Some(3 * 1024 * 1024)), "3.0 MB");
    assert_eq!(human_size(None), "tamaño desconocido");
}

#[tokio::test]
async fn file_session_persists_updates() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("telegram.session");
    {
        let s = FileSession::open(&path).unwrap();
        s.set_home_dc_id(2).await.unwrap();
    }
    let s2 = FileSession::open(&path).unwrap();
    assert_eq!(s2.home_dc_id().unwrap(), 2);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "el archivo de sesión no debe ser legible por otros");
    }
}

#[derive(Clone)]
struct SharedBuf(Arc<Mutex<Vec<u8>>>);

impl AsyncWrite for SharedBuf {
    fn poll_write(self: std::pin::Pin<&mut Self>, _cx: &mut std::task::Context<'_>, buf: &[u8]) -> std::task::Poll<io::Result<usize>> {
        self.0.lock().unwrap().extend_from_slice(buf);
        std::task::Poll::Ready(Ok(buf.len()))
    }
    fn poll_flush(self: std::pin::Pin<&mut Self>, _cx: &mut std::task::Context<'_>) -> std::task::Poll<io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
    fn poll_shutdown(self: std::pin::Pin<&mut Self>, _cx: &mut std::task::Context<'_>) -> std::task::Poll<io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
}

#[tokio::test]
async fn telegram_cli_help_and_missing_config_are_clean() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("telegram.toml");
    let out = Arc::new(Mutex::new(Vec::new()));
    let code = run_cli(
        vec!["--help".into()],
        std::io::Cursor::new(Vec::new()),
        SharedBuf(out.clone()),
    )
    .await;
    assert_eq!(code, 0);
    let help = String::from_utf8_lossy(&out.lock().unwrap()).to_string();
    assert!(help.contains("login"), "ayuda inesperada: {help}");

    // Sin api_id debe explicar qué hacer, sin pánico.
    let out2 = Arc::new(Mutex::new(Vec::new()));
    let code2 = run_cli(
        vec!["status".into(), "--config".into(), cfg.to_string_lossy().to_string()],
        std::io::Cursor::new(Vec::new()),
        SharedBuf(out2.clone()),
    )
    .await;
    assert_eq!(code2, 1);
    let text = String::from_utf8_lossy(&out2.lock().unwrap()).to_string();
    assert!(text.contains("my.telegram.org") || text.contains("api_id"), "salida inesperada: {text}");
}
