//! Conexión a Telegram con grammers (submódulo de `telegram`).

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use grammers_client::Client;
use grammers_mtsender::SenderPool;

use super::session::FileSession;

pub(super) struct Tg {
    pub(super) client: Client,
    runner: tokio::task::JoinHandle<()>,
}

impl Drop for Tg {
    fn drop(&mut self) {
        self.runner.abort();
    }
}

impl Tg {
    pub(super) async fn connect(api_id: i32, session_path: &Path) -> Result<Self> {
        let session = Arc::new(FileSession::open(session_path)?);
        let SenderPool { runner, handle, .. } = SenderPool::new(Arc::clone(&session), api_id);
        let runner = tokio::spawn(runner.run());
        let client = Client::new(handle);
        Ok(Self { client, runner })
    }

    pub(super) async fn authorized(&self) -> Result<bool> {
        self.client.is_authorized().await.context("conectando con Telegram")
    }
}

pub(super) fn display_name(user: &grammers_client::peer::User) -> String {
    let mut name = String::new();
    if let Some(first) = user.first_name() {
        name.push_str(first);
    }
    if let Some(last) = user.last_name() {
        if !name.is_empty() {
            name.push(' ');
        }
        name.push_str(last);
    }
    if name.is_empty() {
        name.push_str("(sin nombre)");
    }
    if let Some(username) = user.username() {
        name.push_str(&format!(" (@{username})"));
    }
    let id = user.id().bare_id().unwrap_or_default();
    format!("{name} [id {id}]")
}
