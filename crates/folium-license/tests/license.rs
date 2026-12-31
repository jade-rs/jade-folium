#![cfg(target_os = "macos")]
use anyhow::Result;
use base64::{Engine, engine::general_purpose::STANDARD};
use folium_license::{Status, Store};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt};

fn issuer() -> Ed25519KeyPair {
    let key = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    Ed25519KeyPair::from_pkcs8(key.as_ref()).unwrap()
}

fn claims(end: u64) -> Value {
    json!({"product":"folium", "organization":"試験法人", "not_before":100, "expires_at":end})
}

fn sign(key: &Ed25519KeyPair, claims: Value) -> Vec<u8> {
    let payload = serde_json::to_vec(&claims).unwrap();
    serde_json::to_vec(&json!({
        "payload": STANDARD.encode(&payload),
        "signature": STANDARD.encode(key.sign(&payload).as_ref())
    }))
    .unwrap()
}

#[test]
fn signed_license_lifecycle() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let key = issuer();
    let public = dir.path().join("issuer.pub");
    fs::write(&public, key.public_key().as_ref())?;
    let incoming = dir.path().join("input.json");
    let store = || Store::new(dir.path(), &public);
    let mut expected = Vec::new();
    let mut actual = Vec::new();
    for step in tenkei::read_trace(include_str!("../../../specs/license.itf.json")).unwrap() {
        let now = step.command["now"].as_u64().unwrap();
        let result = match step.command["kind"].as_str().unwrap() {
            "status" => store().status_at(now),
            "remove" => store().remove(),
            command => {
                let signed = match command {
                    "activate" => sign(&key, claims(200)),
                    "renew" => sign(&key, claims(300)),
                    "invalidSignature" => sign(&issuer(), claims(300)),
                    _ => panic!("Unexpected operation"),
                };
                fs::write(&incoming, signed)?;
                store().activate_at(&incoming, now)
            }
        };
        let observed = store().status_at(now)?;
        if let Ok(status) = &result {
            assert_eq!(status, &observed);
        }
        actual.push(
            json!({"accepted":result.is_ok(), "status":serde_json::to_value(observed)?["status"]}),
        );
        expected.push(step.expected);
    }
    tenkei::compare("license.lifecycle", &expected, &actual).unwrap();
    Ok(())
}

#[test]
fn invalid_replacement_preserves_active_license_and_reads_reverify() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let public = dir.path().join("issuer.pub");
    let incoming = dir.path().join("input.json");
    let installed = dir.path().join("license.json");
    let key = issuer();
    let store = Store::new(dir.path(), &public);
    let valid = sign(&key, claims(u64::MAX));
    fs::write(&incoming, &valid)?;
    assert!(store.activate(&incoming).is_err());
    assert_eq!(store.status()?, Status::Missing);
    fs::write(&public, key.public_key().as_ref())?;
    store.activate(&incoming)?;
    assert_eq!(fs::metadata(&installed)?.permissions().mode() & 0o077, 0);
    let mut wrong_product = claims(200);
    wrong_product["product"] = json!("other");
    for data in [
        vec![0; 16385],
        b"{".to_vec(),
        sign(&key, claims(100)),
        sign(&key, wrong_product),
    ] {
        fs::write(&incoming, data)?;
        assert!(store.activate_at(&incoming, 150).is_err());
        assert_eq!(fs::read(&installed)?, valid);
    }
    assert!(matches!(store.status()?, Status::Active(_)));
    fs::write(&public, issuer().public_key().as_ref())?;
    assert!(store.status().is_err());
    assert_eq!(store.remove()?, Status::Missing);
    assert!(incoming.exists());
    Ok(())
}
