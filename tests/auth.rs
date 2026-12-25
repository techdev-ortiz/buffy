//! Pruebas de autorización: nadie sin la llave de Buffy puede usar un dispositivo.

mod common;

use buffy::controller::Controller;
use buffy::keys;
use buffy::protocol::DeviceOpen;
use common::{try_auth, TestEnv};

#[tokio::test]
async fn unauthorized_controller_is_rejected_by_relay() {
    let env = TestEnv::start().await;
    let (_dir, agent_task) = env.spawn_agent(&env.device_name, &env.device_key, std::slice::from_ref(&env.controller_key_line));
    env.wait_for_device("phone").await;

    let rogue = keys::generate_identity().unwrap();
    let rogue_path = env.dir.path().join("rogue_key");
    keys::save_private_key(&rogue_path, &rogue).unwrap();
    let err = match Controller::connect(&env.controller_opts_with(&rogue_path)).await {
        Ok(_) => panic!("un controlador no autorizado no debe conectar"),
        Err(e) => format!("{e:#}"),
    };
    assert!(err.contains("rechazó"), "error inesperado: {err}");

    agent_task.abort();
}

#[tokio::test]
async fn controller_must_also_be_allowed_by_device() {
    let env = TestEnv::start().await;
    let (_dir, agent_task) = env.spawn_agent(&env.device_name, &env.device_key, std::slice::from_ref(&env.controller_key_line));
    env.wait_for_device("phone").await;

    // Segundo controlador autorizado en el relay, pero NO en la config del dispositivo.
    let other = keys::generate_identity().unwrap();
    let other_path = env.dir.path().join("other_key");
    keys::save_private_key(&other_path, &other).unwrap();
    let other_line = keys::public_key_line(other.public_key(), "other").unwrap();
    let buffy_keys_path = env.dir.path().join("relay/keys/buffy.pub");
    let mut existing = std::fs::read_to_string(&buffy_keys_path).unwrap();
    existing.push_str(&other_line);
    existing.push('\n');
    std::fs::write(&buffy_keys_path, existing).unwrap();

    let ctrl = Controller::connect(&env.controller_opts_with(&other_path)).await.unwrap();
    // Puede listar (la clave está autorizada en el relay)...
    assert!(ctrl.list_devices().await.unwrap().iter().any(|d| d.name == "phone"));
    // ...pero el dispositivo no la acepta.
    let err = match ctrl.open_device("phone", DeviceOpen::simple("exec")).await {
        Ok(_) => panic!("el dispositivo no debería aceptar a este controlador"),
        Err(e) => e.to_string(),
    };
    assert!(err.contains("no autoriza"), "error inesperado: {err}");

    agent_task.abort();
}

#[tokio::test]
async fn device_auth_requires_exact_name_and_authorized_key() {
    let env = TestEnv::start().await;

    // Clave correcta, nombre correcto: aceptada.
    let accepted = try_auth(&env.relay_addr, Some(&env.host_key_line), "device:phone", env.device_key.clone()).await;
    assert!(accepted);
    // Clave correcta, nombre distinto: rechazada.
    let wrong_name = try_auth(&env.relay_addr, Some(&env.host_key_line), "device:otro", env.device_key.clone()).await;
    assert!(!wrong_name);
    // Clave no autorizada con el nombre correcto: rechazada.
    let rogue = keys::generate_identity().unwrap();
    let rogue_key = try_auth(&env.relay_addr, Some(&env.host_key_line), "device:phone", rogue).await;
    assert!(!rogue_key);
    // Usuarios arbitrarios: rechazados.
    let as_root = try_auth(&env.relay_addr, Some(&env.host_key_line), "root", env.controller_key.clone()).await;
    assert!(!as_root);
    let as_buffy_with_device_key = try_auth(&env.relay_addr, Some(&env.host_key_line), "buffy", env.device_key.clone()).await;
    assert!(!as_buffy_with_device_key);
}
