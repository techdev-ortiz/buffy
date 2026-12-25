//! Servicios que el agente ofrece a Buffy a través del túnel.

use std::io;
use std::process::Stdio;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::process::{ChildStdin, Command};
use tokio::sync::mpsc;

use crate::protocol::{self, DeviceOpen, Frame};
use crate::sftp_fs::LocalSftpSession;
use crate::telegram;

/// Atiende un canal abierto por el relay. Lo primero que llega es una línea
/// JSON con el servicio solicitado (`DeviceOpen`).
pub async fn handle_device_stream<S>(mut stream: S)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let open: DeviceOpen = match protocol::read_line(&mut stream).await {
        Ok(o) => o,
        Err(e) => {
            tracing::warn!("no se pudo leer la apertura del servicio: {e}");
            let _ = protocol::write_frame(&mut stream, &Frame::Error(format!("apertura inválida: {e}"))).await;
            return;
        }
    };

    let result = match open.service.as_str() {
        "sftp" => {
            let cfg = russh_sftp::server::Config { max_client_packet_len: 256 * 1024 };
            russh_sftp::server::run_with_config(stream, LocalSftpSession::new(), cfg).await;
            Ok(())
        }
        "exec" => run_command(stream, open, true).await,
        "shell" => run_command(stream, open, false).await,
        "telegram" => run_telegram(stream, open.args).await,
        other => {
            let _ = protocol::write_frame(&mut stream, &Frame::Error(format!("servicio desconocido: {other}"))).await;
            Ok(())
        }
    };

    if let Err(e) = result {
        tracing::debug!("servicio terminado con error: {e}");
    }
}

/// Intérprete de comandos a usar.
pub fn default_shell() -> String {
    #[cfg(windows)]
    {
        std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".to_string())
    }
    #[cfg(not(windows))]
    {
        if let Ok(shell) = std::env::var("SHELL")
            && !shell.trim().is_empty()
        {
            return shell;
        }
        if let Ok(prefix) = std::env::var("PREFIX") {
            let candidate = format!("{prefix}/bin/sh");
            if std::path::Path::new(&candidate).exists() {
                return candidate;
            }
        }
        "/bin/sh".to_string()
    }
}

struct CommandSpec {
    program: String,
    args: Vec<String>,
}

fn build_command(open: &DeviceOpen, exec: bool) -> Result<CommandSpec, String> {
    if exec {
        let command = open
            .command
            .clone()
            .filter(|c| !c.trim().is_empty())
            .ok_or_else(|| "falta el comando".to_string())?;
        #[cfg(windows)]
        {
            Ok(CommandSpec { program: default_shell(), args: vec!["/C".to_string(), command] })
        }
        #[cfg(not(windows))]
        {
            Ok(CommandSpec { program: default_shell(), args: vec!["-c".to_string(), command] })
        }
    } else {
        Ok(CommandSpec { program: default_shell(), args: Vec::new() })
    }
}

/// Asegura que PATH incluya el bin de Termux aunque el agente se haya iniciado
/// desde Termux:Boot (que no carga el perfil de la shell).
fn apply_base_env(cmd: &mut Command) {
    #[cfg(not(target_os = "android"))]
    let _ = cmd;
    #[cfg(target_os = "android")]
    {
        if let Ok(prefix) = std::env::var("PREFIX") {
            let bin = format!("{prefix}/bin");
            let path = std::env::var("PATH").unwrap_or_default();
            if !path.split(':').any(|p| p == bin) {
                let new_path = if path.is_empty() { bin } else { format!("{bin}:{path}") };
                cmd.env("PATH", new_path);
            }
        }
    }
}

async fn frame_writer<W>(mut wr: W, mut rx: mpsc::UnboundedReceiver<Frame>) -> io::Result<()>
where
    W: AsyncWrite + Unpin,
{
    while let Some(frame) = rx.recv().await {
        let is_exit = matches!(frame, Frame::Exit(_) | Frame::Error(_));
        protocol::write_frame(&mut wr, &frame).await?;
        if is_exit {
            break;
        }
    }
    let _ = wr.shutdown().await;
    Ok(())
}

async fn stdin_pump<R>(mut rd: R, mut stdin: Option<ChildStdin>)
where
    R: AsyncRead + Unpin,
{
    loop {
        match protocol::read_frame(&mut rd).await {
            Ok(Some(Frame::Stdin(data))) => {
                let Some(pipe) = stdin.as_mut() else { break };
                if pipe.write_all(&data).await.is_err() {
                    break;
                }
            }
            Ok(Some(Frame::Eof)) | Ok(None) | Err(_) => break,
            Ok(Some(_)) => {}
        }
    }
    // Al soltar stdin el proceso recibe EOF.
    drop(stdin.take());
}

async fn pipe_to_frames<R>(mut pipe: Option<R>, tx: mpsc::UnboundedSender<Frame>, stderr: bool)
where
    R: AsyncRead + Unpin,
{
    let Some(mut pipe) = pipe.take() else { return };
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        match pipe.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let data = buf[..n].to_vec();
                let frame = if stderr { Frame::Stderr(data) } else { Frame::Stdout(data) };
                if tx.send(frame).is_err() {
                    break;
                }
            }
        }
    }
}

async fn run_command<S>(stream: S, open: DeviceOpen, exec: bool) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (rd, wr) = tokio::io::split(stream);
    let (tx, rx) = mpsc::unbounded_channel::<Frame>();

    let spec = match build_command(&open, exec) {
        Ok(s) => s,
        Err(msg) => {
            let mut wr = wr;
            protocol::write_frame(&mut wr, &Frame::Error(msg)).await?;
            protocol::write_frame(&mut wr, &Frame::Exit(2)).await?;
            let _ = wr.shutdown().await;
            return Ok(());
        }
    };

    let mut command = Command::new(&spec.program);
    command.args(&spec.args);
    if let Some(cwd) = open.cwd.as_deref().filter(|c| !c.trim().is_empty()) {
        command.current_dir(cwd);
    }
    for (k, v) in &open.env {
        command.env(k, v);
    }
    apply_base_env(&mut command);
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);

    let writer = tokio::spawn(frame_writer(wr, rx));

    let spawned = command.spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(Frame::Error(format!("no se pudo iniciar '{}': {e}", spec.program)));
            let _ = tx.send(Frame::Exit(127));
            drop(tx);
            let _ = writer.await;
            return Ok(());
        }
    };

    let child_stdin = child.stdin.take();
    let child_stdout = child.stdout.take();
    let child_stderr = child.stderr.take();

    let stdin_task = tokio::spawn(stdin_pump(rd, child_stdin));
    let out_task = tokio::spawn(pipe_to_frames(child_stdout, tx.clone(), false));
    let err_task = tokio::spawn(pipe_to_frames(child_stderr, tx.clone(), true));

    let status = child.wait().await;
    let _ = out_task.await;
    let _ = err_task.await;
    let code = match status {
        Ok(s) => s.code().unwrap_or(1),
        Err(_) => 1,
    };
    let _ = tx.send(Frame::Exit(code));
    drop(tx);
    let _ = writer.await;
    stdin_task.abort();
    Ok(())
}

async fn run_telegram<S>(stream: S, args: Vec<String>) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut rd, wr) = tokio::io::split(stream);
    let (tx, rx) = mpsc::unbounded_channel::<Frame>();
    let writer = tokio::spawn(frame_writer(wr, rx));

    // Puente entre las tramas del túnel y un flujo local stdin/stdout para Telegram.
    let (app, bridge) = tokio::io::duplex(256 * 1024);
    let (app_rd, app_wr) = tokio::io::split(app);
    let (mut bridge_rd, mut bridge_wr) = tokio::io::split(bridge);

    let stdin_task = tokio::spawn(async move {
        loop {
            match protocol::read_frame(&mut rd).await {
                Ok(Some(Frame::Stdin(data))) => {
                    if bridge_wr.write_all(&data).await.is_err() {
                        break;
                    }
                }
                Ok(Some(Frame::Eof)) | Ok(None) | Err(_) => break,
                Ok(Some(_)) => {}
            }
        }
        let _ = bridge_wr.shutdown().await;
    });

    let tx_out = tx.clone();
    let output_task = tokio::spawn(async move {
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            match bridge_rd.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx_out.send(Frame::Stdout(buf[..n].to_vec())).is_err() {
                        break;
                    }
                }
            }
        }
    });

    let code = telegram::run_cli(args, tokio::io::BufReader::new(app_rd), app_wr).await;

    let _ = output_task.await;
    let _ = tx.send(Frame::Exit(code));
    drop(tx);
    let _ = writer.await;
    stdin_task.abort();
    Ok(())
}
