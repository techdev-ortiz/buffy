//! Sesión SSH atendida por el relay (submódulo de `relay`).

use super::*;

use russh::server::{Auth, ChannelOpenHandle, Msg, Session, VerifiedPublicKey};
use russh::{Channel, ChannelId, ChannelOpenFailure};

use super::channels::{connect_controller, list_devices, register_device};
use crate::config::{CONTROLLER_USER, DEVICE_USER_PREFIX};
use crate::protocol::{SUBSYSTEM_CONNECT, SUBSYSTEM_DEVICE, SUBSYSTEM_LIST};

/// Sesión SSH del relay: autentica y deriva a los canales de control.
pub struct RelaySession {
    relay: Relay,
    role: Option<Role>,
    controller_fp: Option<String>,
    device_name: Option<String>,
    channels: HashMap<ChannelId, Channel<Msg>>,
}

impl RelaySession {
    pub(super) fn new(relay: Relay) -> Self {
        Self { relay, role: None, controller_fp: None, device_name: None, channels: HashMap::new() }
    }

    fn authorized_device_key(&self, name: &str, fp: &str) -> bool {
        if !valid_device_name(name) {
            return false;
        }
        let path = self.relay.config.devices_dir.join(format!("{name}.pub"));
        match keys::read_keys_file(&path) {
            Ok(list) => list.iter().any(|k| keys::fingerprint(k) == fp),
            Err(e) => {
                tracing::warn!("no se pudo leer {}: {e:#}", path.display());
                false
            }
        }
    }

    fn authorized_controller_key(&self, fp: &str) -> bool {
        match keys::read_keys_file(&self.relay.config.buffy_keys) {
            Ok(list) => list.iter().any(|k| keys::fingerprint(k) == fp),
            Err(e) => {
                tracing::warn!("no se pudo leer {}: {e:#}", self.relay.config.buffy_keys.display());
                false
            }
        }
    }
}

impl server::Handler for RelaySession {
    type Error = anyhow::Error;

    async fn auth_publickey(&mut self, user: &str, key: VerifiedPublicKey<'_>) -> Result<Auth, Self::Error> {
        let fp = keys::fingerprint(key.public_key);
        if let Some(name) = user.strip_prefix(DEVICE_USER_PREFIX) {
            if self.authorized_device_key(name, &fp) {
                tracing::info!("relay: dispositivo '{}' autenticado ({fp})", name);
                self.role = Some(Role::Device(name.to_string()));
                self.device_name = Some(name.to_string());
                return Ok(Auth::Accept);
            }
            tracing::warn!("relay: clave de dispositivo no autorizada para '{name}' ({fp})");
            return Ok(Auth::reject());
        }
        if user == CONTROLLER_USER {
            if self.authorized_controller_key(&fp) {
                tracing::info!("relay: Buffy autenticada ({fp})");
                self.role = Some(Role::Controller);
                self.controller_fp = Some(fp);
                return Ok(Auth::Accept);
            }
            tracing::warn!("relay: clave de controlador no autorizada ({fp})");
            return Ok(Auth::reject());
        }
        tracing::warn!("relay: usuario SSH no permitido: {user:?}");
        Ok(Auth::reject())
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.role.is_none() {
            reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
            return Ok(());
        }
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn subsystem_request(&mut self, channel_id: ChannelId, name: &str, session: &mut Session) -> Result<(), Self::Error> {
        let Some(channel) = self.channels.remove(&channel_id) else {
            session.channel_failure(channel_id)?;
            return Ok(());
        };
        let role = self.role.clone();
        match (role, name) {
            (Some(Role::Device(dname)), SUBSYSTEM_DEVICE) => {
                session.channel_success(channel_id)?;
                let state = self.relay.state.clone();
                let handle = session.handle();
                tokio::spawn(async move {
                    register_device(state, channel, dname, handle).await;
                });
            }
            (Some(Role::Controller), SUBSYSTEM_CONNECT) => {
                let Some(fp) = self.controller_fp.clone() else {
                    session.channel_failure(channel_id)?;
                    return Ok(());
                };
                session.channel_success(channel_id)?;
                let state = self.relay.state.clone();
                tokio::spawn(async move {
                    connect_controller(state, channel, fp).await;
                });
            }
            (Some(Role::Controller), SUBSYSTEM_LIST) => {
                session.channel_success(channel_id)?;
                let state = self.relay.state.clone();
                tokio::spawn(async move {
                    list_devices(state, channel).await;
                });
            }
            _ => {
                tracing::warn!("relay: subsistema no permitido: {name:?}");
                session.channel_failure(channel_id)?;
            }
        }
        Ok(())
    }

    // El relay no atiende datos "sueltos": cada canal se consume como flujo en
    // los subsistemas. Aun así, si llega algo antes, lo ignoramos.
    async fn data(&mut self, _channel: ChannelId, _data: &[u8], _session: &mut Session) -> Result<(), Self::Error> {
        Ok(())
    }
}
