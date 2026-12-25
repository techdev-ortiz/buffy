//! Pruebas de gestión del relay, configuración y CLI del binario.

mod common;

use buffy::config::RelayConfig;
use buffy::keys;
use buffy::relay;
use common::TestEnv;

#[tokio::test]
async fn relay_management_is_idempotent() {
    let env = TestEnv::start().await;
    let cfg_path = env.relay_config.clone();
    let host_fp_before = relay::host_key_fingerprint(&cfg_path).unwrap();
    // Volver a inicializar no cambia la clave del host ni el archivo de Buffy.
    relay::init_relay(&cfg_path, None).unwrap();
    assert_eq!(relay::host_key_fingerprint(&cfg_path).unwrap(), host_fp_before);
    let keys_after = keys::read_keys_file(&env.dir.path().join("relay/keys/buffy.pub")).unwrap();
    // El archivo de Buffy existía; init no debe pisarlo (sigue la clave de prueba, no la incrustada).
    assert!(keys_after.iter().any(|k| keys::fingerprint(k) == keys::fingerprint(env.controller_key.public_key())));

    // Autorizar dos veces la misma clave no duplica líneas.
    let line = keys::public_key_line(env.device_key.public_key(), "phone").unwrap();
    let fp = relay::authorize_device(&cfg_path, "phone", &line).unwrap();
    relay::authorize_device(&cfg_path, "phone", &line).unwrap();
    let entries = keys::read_keys_file(&env.dir.path().join("relay/devices/phone.pub")).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(keys::fingerprint(&entries[0]), fp);

    let summary = relay::keys_summary(&cfg_path).unwrap();
    assert!(summary.contains("phone"));
    assert!(summary.contains(&fp));

    assert!(relay::revoke_device(&cfg_path, "phone").unwrap());
    assert!(!relay::revoke_device(&cfg_path, "phone").unwrap());
}

#[test]
fn relay_config_roundtrip() {
    let cfg = RelayConfig::default();
    let text = toml::to_string_pretty(&cfg).unwrap();
    let back: RelayConfig = toml::from_str(&text).unwrap();
    assert_eq!(cfg, back);
}

#[test]
fn binary_cli_help_and_key_subcommand_work() {
    let bin = env!("CARGO_BIN_EXE_buffy");
    let out = std::process::Command::new(bin).arg("--help").output().unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let help = String::from_utf8_lossy(&out.stdout);
    assert!(help.contains("devices") && help.contains("telegram") && help.contains("relay"), "ayuda inesperada: {help}");

    let out = std::process::Command::new(bin).args(["telegram", "--help"]).output().unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let help = String::from_utf8_lossy(&out.stdout);
    assert!(help.contains("download") && help.contains("login"), "ayuda inesperada: {help}");

    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("config.toml");
    let out = std::process::Command::new(bin)
        .args(["key", "--config", cfg.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("ssh-ed25519 "), "salida inesperada: {text}");
    assert!(cfg.exists(), "la configuración debe crearse");
}
