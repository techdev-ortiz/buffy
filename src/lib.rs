//! Buffy: túnel SSH inverso para controlar dispositivos de Alejandro.
//!
//! El mismo binario contiene:
//! - el agente del dispositivo (`buffy` / `buffy connect`),
//! - el relay que corre en el VPS (`buffy relay run`),
//! - el controlador que usa Buffy (`buffy devices`, `buffy exec`, ...),
//! - el cliente de Telegram (`buffy telegram ...`).

pub mod agent;
pub mod backoff;
pub mod cli;
pub mod config;
pub mod controller;
pub mod keys;
pub mod protocol;
pub mod relay;
pub mod service;
pub mod sftp_fs;
pub mod telegram;
