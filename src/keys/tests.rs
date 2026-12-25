use super::*;

#[test]
fn embedded_buffy_key_is_valid() {
    let pk = parse_public_key(BUFFY_PUBLIC_KEY).unwrap();
    assert_eq!(pk.algorithm(), Algorithm::Ed25519);
    let fp = fingerprint(&pk);
    assert!(fp.starts_with("SHA256:"), "huella inesperada: {fp}");
    let body: Vec<&str> = BUFFY_PUBLIC_KEY.split_whitespace().take(2).collect();
    assert!(pk.to_openssh().unwrap().starts_with(&body.join(" ")));
}

#[test]
fn parse_authorized_line_with_options_and_comments() {
    let text = format!("# comentario\nrestrict,command=\"echo ssh-x\" {BUFFY_PUBLIC_KEY}\n\n");
    let keys = parse_authorized_keys(&text);
    assert_eq!(keys.len(), 1);
    assert_eq!(fingerprint(&keys[0]), buffy_default_fingerprint().unwrap());
}

#[test]
fn identity_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("identity");
    let (key, created) = ensure_identity(&path).unwrap();
    assert!(created);
    let (again, created2) = ensure_identity(&path).unwrap();
    assert!(!created2);
    assert_eq!(key.public_key().to_openssh().unwrap(), again.public_key().to_openssh().unwrap());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn allowed_fingerprints_reject_garbage() {
    let ok = allowed_controller_fingerprints(&[BUFFY_PUBLIC_KEY.to_string()]).unwrap();
    assert_eq!(ok, vec![buffy_default_fingerprint().unwrap()]);
    assert!(allowed_controller_fingerprints(&["no es una clave".to_string()]).is_err());
}
