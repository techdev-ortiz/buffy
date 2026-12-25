//! Login, estado y lista de chats de Telegram (submódulo de `telegram`).

use anyhow::{Context, Result, bail};
use grammers_client::SignInError;

use super::ops::{require_api, resolve_settings, telegram_paths};
use super::tg::{Tg, display_name};
use super::{ChatsArgs, CommonArgs, LoginArgs, NOT_LOGGED_IN, Ui};
use crate::config;

pub(super) async fn login(args: LoginArgs, ui: &mut Ui) -> Result<i32> {
    let (cfg_path, session_path) = telegram_paths(args.common.config.as_deref());
    let mut cfg = resolve_settings(&args.common, &cfg_path)?;
    if let Some(phone) = args.phone.as_deref().map(|p| p.trim()).filter(|p| !p.is_empty()) {
        cfg.phone = Some(phone.to_string());
    }
    let (api_id, api_hash) = require_api(&cfg)?;
    config::save_telegram_config(&cfg_path, &cfg)?;

    let tg = Tg::connect(api_id, &session_path).await?;
    if tg.authorized().await? {
        let me = tg.client.get_me().await.context("consultando la cuenta")?;
        ui.println(&format!("Ya hay una sesión iniciada como {}.", display_name(&me))).await?;
        return Ok(0);
    }

    let phone = match cfg.phone.clone().filter(|p| !p.trim().is_empty()) {
        Some(p) => p,
        None => {
            let p = ui.prompt("Teléfono en formato internacional (ej. +34600111222): ").await?;
            if p.is_empty() {
                bail!("no se indicó teléfono");
            }
            cfg.phone = Some(p.clone());
            config::save_telegram_config(&cfg_path, &cfg)?;
            p
        }
    };

    let token = tg
        .client
        .request_login_code(&phone, &api_hash)
        .await
        .context("solicitando el código de inicio de sesión a Telegram (revisa que el teléfono tenga el prefijo internacional)")?;
    ui.println("Telegram envió un código a tu app o por SMS. Escríbelo aquí; no lo compartas con nadie.").await?;
    let code = ui.prompt("Código: ").await?;
    if code.is_empty() {
        bail!("no se escribió ningún código");
    }

    match tg.client.sign_in(&token, &code).await {
        Ok(_) => {}
        Err(SignInError::PasswordRequired(password_token)) => {
            let hint = password_token.hint().unwrap_or("sin pista");
            let password = ui
                .prompt(&format!("Contraseña de verificación en dos pasos (pista: {hint}): "))
                .await?;
            tg.client
                .check_password(password_token, &password)
                .await
                .context("verificando la contraseña de dos pasos")?;
        }
        Err(e) => bail!("no se pudo iniciar sesión: {e}"),
    }

    let me = tg.client.get_me().await.context("consultando la cuenta")?;
    ui.println(&format!(
        "Sesión iniciada como {}. La sesión quedó guardada en {} (solo en este dispositivo).",
        display_name(&me),
        session_path.display()
    ))
    .await?;
    ui.println("Ya puedes cerrar esta sesión; `buffy telegram download ...` reutiliza la sesión.").await?;
    Ok(0)
}

pub(super) async fn status(args: &CommonArgs, ui: &mut Ui) -> Result<i32> {
    let (cfg_path, session_path) = telegram_paths(args.config.as_deref());
    let cfg = resolve_settings(args, &cfg_path)?;
    let (api_id, _) = require_api(&cfg)?;
    let tg = Tg::connect(api_id, &session_path).await?;
    if !tg.authorized().await? {
        ui.println(NOT_LOGGED_IN).await?;
        return Ok(1);
    }
    let me = tg.client.get_me().await.context("consultando la cuenta")?;
    ui.println(&format!("Sesión iniciada como {}.", display_name(&me))).await?;
    Ok(0)
}

pub(super) async fn chats(args: ChatsArgs, ui: &mut Ui) -> Result<i32> {
    let (cfg_path, session_path) = telegram_paths(args.common.config.as_deref());
    let cfg = resolve_settings(&args.common, &cfg_path)?;
    let (api_id, _) = require_api(&cfg)?;
    let tg = Tg::connect(api_id, &session_path).await?;
    if !tg.authorized().await? {
        bail!(NOT_LOGGED_IN);
    }
    let mut dialogs = tg.client.iter_dialogs();
    let mut shown = 0usize;
    while shown < args.limit {
        let Some(dialog) = dialogs.next().await.context("listando chats")? else { break };
        let peer = dialog.peer();
        let name = peer.name().unwrap_or("(sin nombre)");
        let username = peer.username().map(|u| format!("@{u}")).unwrap_or_default();
        let id = dialog.peer_id().bare_id().unwrap_or_default();
        ui.println(&format!("{id:>14}  {:<7} {:<30} {}", format!("{:?}", dialog.peer_id().kind()), name, username))
            .await?;
        shown += 1;
    }
    Ok(0)
}
