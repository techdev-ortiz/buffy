use super::*;

#[test]
fn relay_normalization() {
    assert_eq!(normalize_relay(" 185.93.69.221:2222 ").unwrap(), "185.93.69.221:2222");
    assert_eq!(normalize_relay("[::1]:2222").unwrap(), "::1:2222");
    assert!(normalize_relay("sin-puerto").is_err());
    assert!(normalize_relay("host:0").is_err());
    assert!(normalize_relay("host:abc").is_err());
}

#[test]
fn device_config_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let (cfg, created) = ensure_device_config(&path, Some("Mi PC!"), Some("127.0.0.1:2222")).unwrap();
    assert!(created);
    assert_eq!(cfg.device_name, "Mi-PC");
    assert_eq!(cfg.relay, "127.0.0.1:2222");
    assert_eq!(cfg.effective_buffy_keys(), vec![BUFFY_PUBLIC_KEY.to_string()]);
    let (cfg2, created2) = ensure_device_config(&path, None, None).unwrap();
    assert!(!created2);
    assert_eq!(cfg, cfg2);
}

#[test]
fn device_name_sanitization() {
    assert_eq!(sanitize_device_name("  pepe's phone  "), "pepe-s-phone");
    assert_eq!(sanitize_device_name("***"), "device");
}

#[test]
fn relay_paths_resolve_relative() {
    let cfg = RelayConfig { listen: "0.0.0.0:2222".into(), host_key: "host_key".into(), buffy_keys: "keys/buffy.pub".into(), devices_dir: "devices".into() };
    let r = cfg.resolve(Path::new("/etc/buffy/relay.toml"));
    assert_eq!(r.host_key, PathBuf::from("/etc/buffy/host_key"));
    assert_eq!(r.buffy_keys, PathBuf::from("/etc/buffy/keys/buffy.pub"));
    assert_eq!(r.devices_dir, PathBuf::from("/etc/buffy/devices"));
}
