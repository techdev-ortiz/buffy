//! Sesión persistente de Telegram en JSON (submódulo de `telegram`).

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use grammers_session::types::{DcOption, PeerId, PeerInfo, UpdateState, UpdatesState};
use grammers_session::{BoxFuture, Session, SessionData};
use serde::{Deserialize, Serialize};

use crate::keys;

#[derive(Debug, Serialize, Deserialize)]
struct SessionFile {
    home_dc: i32,
    dc_options: HashMap<i32, DcOption>,
    peer_infos: HashMap<PeerId, PeerInfo>,
    updates_state: UpdatesState,
}

/// Implementación de `grammers_session::Session` guardada en un archivo JSON
/// con permisos 0600. Se escribe de forma atómica en cada cambio.
pub struct FileSession {
    path: PathBuf,
    state: Mutex<SessionFile>,
}

impl FileSession {
    pub fn open(path: &Path) -> io::Result<Self> {
        let state = if path.exists() {
            let raw = std::fs::read(path)?;
            serde_json::from_slice(&raw)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("sesión de Telegram inválida: {e}")))?
        } else {
            let data = SessionData::default();
            SessionFile {
                home_dc: data.home_dc,
                dc_options: data.dc_options,
                peer_infos: data.peer_infos,
                updates_state: data.updates_state,
            }
        };
        Ok(Self { path: path.to_path_buf(), state: Mutex::new(state) })
    }

    fn read<T>(&self, f: impl FnOnce(&SessionFile) -> T) -> io::Result<T> {
        let guard = self.state.lock().map_err(|_| io::Error::other("sesión de Telegram bloqueada"))?;
        Ok(f(&guard))
    }

    fn update<T>(&self, f: impl FnOnce(&mut SessionFile) -> T) -> io::Result<T> {
        let mut guard = self.state.lock().map_err(|_| io::Error::other("sesión de Telegram bloqueada"))?;
        let out = f(&mut guard);
        self.persist(&guard)?;
        Ok(out)
    }

    fn persist(&self, state: &SessionFile) -> io::Result<()> {
        if let Some(parent) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let raw = serde_json::to_vec(state).map_err(io::Error::other)?;
        let tmp = self.path.with_extension("session.tmp");
        std::fs::write(&tmp, &raw)?;
        let _ = keys::set_private_permissions(&tmp);
        std::fs::rename(&tmp, &self.path)?;
        let _ = keys::set_private_permissions(&self.path);
        Ok(())
    }
}

impl Session for FileSession {
    type Error = io::Error;

    fn home_dc_id(&self) -> io::Result<i32> {
        self.read(|s| s.home_dc)
    }

    fn set_home_dc_id(&self, dc_id: i32) -> BoxFuture<'_, io::Result<()>> {
        Box::pin(async move { self.update(|s| s.home_dc = dc_id) })
    }

    fn dc_option(&self, dc_id: i32) -> io::Result<Option<DcOption>> {
        self.read(|s| s.dc_options.get(&dc_id).cloned())
    }

    fn set_dc_option(&self, dc_option: &DcOption) -> BoxFuture<'_, io::Result<()>> {
        let option = dc_option.clone();
        Box::pin(async move {
            self.update(|s| {
                s.dc_options.insert(option.id, option);
            })
        })
    }

    fn peer(&self, peer: PeerId) -> BoxFuture<'_, io::Result<Option<PeerInfo>>> {
        Box::pin(async move { self.read(|s| s.peer_infos.get(&peer).cloned()) })
    }

    fn cache_peer(&self, peer: PeerInfo) -> BoxFuture<'_, io::Result<()>> {
        Box::pin(async move {
            self.update(|s| {
                s.peer_infos.entry(peer.id()).or_insert_with(|| peer.clone()).extend_info(&peer);
            })
        })
    }

    fn updates_state(&self) -> BoxFuture<'_, io::Result<UpdatesState>> {
        Box::pin(async move { self.read(|s| s.updates_state.clone()) })
    }

    fn set_update_state(&self, update: UpdateState) -> BoxFuture<'_, io::Result<()>> {
        Box::pin(async move {
            self.update(|s| match update {
                UpdateState::All(state) => s.updates_state = state,
                UpdateState::Primary { pts, date, seq } => {
                    s.updates_state.pts = pts;
                    s.updates_state.date = date;
                    s.updates_state.seq = seq;
                }
                UpdateState::Secondary { qts } => s.updates_state.qts = qts,
                UpdateState::Channel { id, pts } => {
                    s.updates_state.channels.retain(|c| c.id != id);
                    s.updates_state.channels.push(grammers_session::types::ChannelState { id, pts });
                }
            })
        })
    }
}
