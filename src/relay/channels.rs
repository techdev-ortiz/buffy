//! Canales de control del relay: registro de dispositivos, listado y conexión (submódulo de `relay`).

use super::*;

use russh::server::Msg;
use russh::Channel;
use tokio::io::AsyncReadExt;

use crate::protocol::{self, Ack, ConnectReply, DeviceInfo, ListReply, OpenRequest, Registration};

pub(super) async fn register_device(state: Arc<RelayState>, channel: Channel<Msg>, expected_name: String, handle: server::Handle) {
    let mut stream = channel.into_stream();
    let reg: Registration = match protocol::read_line(&mut stream).await {
        Ok(r) => r,
        Err(e) => {
            let _ = protocol::write_line(&mut stream, &Ack::err(format!("registro inválido: {e}"))).await;
            return;
        }
    };
    if reg.device != expected_name {
        let _ = protocol::write_line(&mut stream, &Ack::err("el nombre del registro no coincide con el usuario")).await;
        return;
    }
    if reg.allowed_controllers.is_empty() {
        let _ = protocol::write_line(&mut stream, &Ack::err("el dispositivo no envió claves de Buffy autorizadas")).await;
        return;
    }
    let conn_id = state.next_conn.fetch_add(1, Ordering::Relaxed);
    let entry = DeviceEntry {
        conn_id,
        handle,
        platform: truncate(reg.platform, 32),
        version: truncate(reg.version, 32),
        allowed_controllers: reg.allowed_controllers.into_iter().collect(),
        connected_at: Instant::now(),
    };
    {
        let mut devices = state.devices.lock().await;
        if let Some(old) = devices.insert(expected_name.clone(), entry) {
            tracing::info!("dispositivo '{}': nueva sesión reemplaza a la anterior (id {})", expected_name, old.conn_id);
        }
    }
    if let Err(e) = protocol::write_line(&mut stream, &Ack::ok()).await {
        tracing::warn!("dispositivo '{}': no se pudo confirmar el registro: {e}", expected_name);
    } else {
        tracing::info!("dispositivo '{}' conectado", expected_name);
    }
    // El canal de control permanece abierto hasta que el dispositivo se va.
    let mut buf = [0u8; 1024];
    loop {
        match stream.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
    }
    let mut devices = state.devices.lock().await;
    if devices.get(&expected_name).is_some_and(|d| d.conn_id == conn_id) {
        devices.remove(&expected_name);
        tracing::info!("dispositivo '{}' desconectado", expected_name);
    }
}

pub(super) async fn list_devices(state: Arc<RelayState>, channel: Channel<Msg>) {
    let mut stream = channel.into_stream();
    let mut infos: Vec<DeviceInfo> = {
        let devices = state.devices.lock().await;
        devices
            .iter()
            .map(|(name, d)| DeviceInfo {
                name: name.clone(),
                platform: d.platform.clone(),
                version: d.version.clone(),
                connected_for_secs: d.connected_at.elapsed().as_secs(),
            })
            .collect()
    };
    infos.sort_by(|a, b| a.name.cmp(&b.name));
    let _ = protocol::write_line(&mut stream, &ListReply::ok(infos)).await;
}

pub(super) async fn connect_controller(state: Arc<RelayState>, channel: Channel<Msg>, controller_fp: String) {
    let mut ctrl = channel.into_stream();
    let req: OpenRequest = match protocol::read_line(&mut ctrl).await {
        Ok(r) => r,
        Err(e) => {
            let _ = protocol::write_line(&mut ctrl, &ConnectReply::err(format!("petición inválida: {e}"))).await;
            return;
        }
    };

    let found = {
        let devices = state.devices.lock().await;
        devices.get(&req.device).map(|d| (d.handle.clone(), d.allowed_controllers.contains(&controller_fp)))
    };
    let Some((device_handle, allowed)) = found else {
        let _ = protocol::write_line(&mut ctrl, &ConnectReply::err(format!("dispositivo '{}' no conectado", req.device))).await;
        return;
    };
    if !allowed {
        let _ = protocol::write_line(&mut ctrl, &ConnectReply::err("el dispositivo no autoriza la clave de este controlador")).await;
        return;
    }

    // Canal nuevo hacia el agente del dispositivo.
    let mut dev = match device_handle.channel_open_session().await {
        Ok(c) => c.into_stream(),
        Err(e) => {
            let _ = protocol::write_line(&mut ctrl, &ConnectReply::err(format!("no se pudo abrir el canal con el dispositivo: {e}"))).await;
            return;
        }
    };

    if let Err(e) = protocol::write_line(&mut dev, &req.open).await {
        let _ = protocol::write_line(&mut ctrl, &ConnectReply::err(format!("no se pudo enviar la apertura al dispositivo: {e}"))).await;
        return;
    }
    if let Err(e) = protocol::write_line(&mut ctrl, &ConnectReply::ok()).await {
        tracing::debug!("controlador cerró antes de recibir confirmación: {e}");
        return;
    }

    match tokio::io::copy_bidirectional(&mut ctrl, &mut dev).await {
        Ok((a, b)) => tracing::debug!("sesión '{}' terminada ({a} bytes ↓, {b} bytes ↑)", req.device),
        Err(e) => tracing::debug!("sesión '{}' terminada con error: {e}", req.device),
    }
}
