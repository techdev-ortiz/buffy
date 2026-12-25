//! Pruebas del túnel: exec (stdout/stderr/stdin/código), SFTP y Telegram.

mod common;

use buffy::config;
use buffy::controller::{self, Controller};
use buffy::protocol::{self, DeviceOpen, Frame};
use common::{run_exec, TestEnv};

#[tokio::test]
async fn devices_exec_and_stdin_through_tunnel() {
    let env = TestEnv::start().await;
    let (_dir, agent_task) = env.spawn_agent(&env.device_name, &env.device_key, std::slice::from_ref(&env.controller_key_line));
    env.wait_for_device("phone").await;

    let ctrl = Controller::connect(&env.controller_opts()).await.unwrap();
    let devices = ctrl.list_devices().await.unwrap();
    let phone = devices.iter().find(|d| d.name == "phone").expect("phone en la lista");
    assert_eq!(phone.platform, config::platform_name());
    assert_eq!(phone.version, env!("CARGO_PKG_VERSION"));

    // stdout, stderr y código de salida.
    let (out, err, code) = run_exec(&ctrl, "phone", "printf hola; printf oops >&2; exit 3", None, None).await;
    assert_eq!(out, "hola");
    assert_eq!(err, "oops");
    assert_eq!(code, 3);

    // stdin a través de tramas.
    let (out, _err, code) = run_exec(&ctrl, "phone", "cat", None, Some(b"desde buffy\n")).await;
    assert_eq!(out, "desde buffy\n");
    assert_eq!(code, 0);

    // cwd.
    let workdir = env.dir.path().join("cwd-test");
    std::fs::create_dir_all(&workdir).unwrap();
    let (out, _err, code) = run_exec(&ctrl, "phone", "pwd", Some(workdir.to_string_lossy().to_string()), None).await;
    assert_eq!(out.trim(), workdir.to_string_lossy());
    assert_eq!(code, 0);

    // Dispositivo inexistente: error claro, sin pánico.
    let err = match ctrl.open_device("no-existe", DeviceOpen::simple("exec")).await {
        Ok(_) => panic!("no debería abrir un dispositivo inexistente"),
        Err(e) => e.to_string(),
    };
    assert!(err.contains("no conectado"), "error inesperado: {err}");

    agent_task.abort();
}

#[tokio::test]
async fn sftp_file_operations_through_tunnel() {
    let env = TestEnv::start().await;
    let (_dir, agent_task) = env.spawn_agent(&env.device_name, &env.device_key, std::slice::from_ref(&env.controller_key_line));
    env.wait_for_device("phone").await;

    let ctrl = Controller::connect(&env.controller_opts()).await.unwrap();
    let root = env.dir.path().join("sftp-root");
    std::fs::create_dir_all(&root).unwrap();
    let remote_root = format!("phone:{}", root.to_string_lossy());

    // Subir un archivo grande (varias escrituras SFTP) y comprobar el contenido en disco.
    let payload: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    let local_src = env.dir.path().join("origen.bin");
    std::fs::write(&local_src, &payload).unwrap();
    let remote_file = format!("{remote_root}/origen.bin");
    let uploaded = controller::sftp_put(&ctrl, &local_src, &remote_file).await.unwrap();
    assert_eq!(uploaded as usize, payload.len());
    assert_eq!(std::fs::read(root.join("origen.bin")).unwrap(), payload);

    // Listar.
    let entries = controller::sftp_ls(&ctrl, &remote_root).await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "origen.bin");
    assert_eq!(entries[0].size as usize, payload.len());
    assert!(entries[0].file_type.is_file());

    // Descargar y comparar.
    let local_dst = env.dir.path().join("descargado.bin");
    let downloaded = controller::sftp_get(&ctrl, &remote_file, &local_dst).await.unwrap();
    assert_eq!(downloaded as usize, payload.len());
    assert_eq!(std::fs::read(&local_dst).unwrap(), payload);

    // mkdir, rename, stat, rm, rmdir.
    controller::sftp_mkdir(&ctrl, &format!("{remote_root}/sub")).await.unwrap();
    assert!(root.join("sub").is_dir());
    controller::sftp_rename(&ctrl, &remote_file, &format!("{remote_root}/sub/renombrado.bin")).await.unwrap();
    assert!(root.join("sub/renombrado.bin").is_file());
    let stat = controller::sftp_stat(&ctrl, &format!("{remote_root}/sub/renombrado.bin")).await.unwrap();
    assert!(stat.contains("archivo"), "stat inesperado: {stat}");
    controller::sftp_remove(&ctrl, &format!("{remote_root}/sub/renombrado.bin")).await.unwrap();
    controller::sftp_rmdir(&ctrl, &format!("{remote_root}/sub")).await.unwrap();
    assert!(!root.join("sub").exists());

    agent_task.abort();
}

#[tokio::test]
async fn telegram_service_through_tunnel_without_login_is_clean() {
    let env = TestEnv::start().await;
    let (_dir, agent_task) = env.spawn_agent(&env.device_name, &env.device_key, std::slice::from_ref(&env.controller_key_line));
    env.wait_for_device("phone").await;

    let ctrl = Controller::connect(&env.controller_opts()).await.unwrap();
    let cfg = env.dir.path().join("no-telegram.toml");
    let open = DeviceOpen {
        service: "telegram".into(),
        command: None,
        cwd: None,
        env: Default::default(),
        args: vec!["status".into(), "--config".into(), cfg.to_string_lossy().to_string()],
    };
    let stream = ctrl.open_device("phone", open).await.unwrap();
    let (mut rd, _wr) = tokio::io::split(stream);
    let mut out = Vec::new();
    let mut code = None;
    while let Some(frame) = protocol::read_frame(&mut rd).await.unwrap() {
        match frame {
            Frame::Stdout(d) => out.extend_from_slice(&d),
            Frame::Stderr(d) => out.extend_from_slice(&d),
            Frame::Exit(c) => {
                code = Some(c);
                break;
            }
            _ => {}
        }
    }
    let text = String::from_utf8_lossy(&out);
    assert_eq!(code, Some(1));
    assert!(text.contains("my.telegram.org") || text.contains("api_id"), "salida inesperada: {text}");

    agent_task.abort();
}
