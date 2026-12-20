//! Offline verification of signed Folium organization licenses.
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Claims {
    pub product: String,
    pub organization: String,
    pub not_before: u64,
    pub expires_at: u64,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Status {
    Missing,
    NotYetValid(Claims),
    Active(Claims),
    Expired(Claims),
}

fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

fn read_license(file: File) -> Result<Vec<u8>> {
    const LIMIT: u64 = 16 * 1024;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT, "ライセンスが大きすぎます");
    Ok(bytes)
}

pub struct Store {
    directory: PathBuf,
    issuer: PathBuf,
}

impl Store {
    pub fn local() -> Result<Self> {
        let home = std::env::home_dir().context("ホームディレクトリがありません")?;
        Ok(Self::new(
            home.join("Library/Application Support/Folium"),
            "/Library/Application Support/Folium/issuer.pub",
        ))
    }

    /// Supply the issuer key path through trusted configuration, never from a license.
    pub fn new(directory: impl Into<PathBuf>, issuer: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
            issuer: issuer.into(),
        }
    }

    fn path(&self) -> PathBuf {
        self.directory.join("license.json")
    }

    fn verify(&self, data: &[u8], timestamp: u64) -> Result<Status> {
        let envelope: Envelope = serde_json::from_slice(data)?;
        let payload = STANDARD.decode(envelope.payload)?;
        let signature = STANDARD.decode(envelope.signature)?;
        let key = fs::read(&self.issuer).context("発行者の公開鍵を読み込めません")?;
        UnparsedPublicKey::new(&ED25519, key)
            .verify(&payload, &signature)
            .map_err(|_| anyhow::anyhow!("ライセンスの署名を確認できません"))?;
        let claims: Claims = serde_json::from_slice(&payload)?;
        ensure!(
            claims.product == "folium"
                && !claims.organization.trim().is_empty()
                && !claims.organization.chars().any(char::is_control)
                && claims.not_before < claims.expires_at,
            "ライセンスの内容が不正です"
        );
        Ok(if timestamp < claims.not_before {
            Status::NotYetValid(claims)
        } else if timestamp >= claims.expires_at {
            Status::Expired(claims)
        } else {
            Status::Active(claims)
        })
    }

    pub fn status(&self) -> Result<Status> {
        self.status_at(now()?)
    }

    /// Verify the installed signature again, evaluating UTC seconds since the Unix epoch.
    pub fn status_at(&self, timestamp: u64) -> Result<Status> {
        match File::open(self.path()) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Status::Missing),
            file => self.verify(&read_license(file?)?, timestamp),
        }
    }

    pub fn activate(&self, input: &Path) -> Result<Status> {
        self.activate_at(input, now()?)
    }

    /// Replace an existing license only after the new one is verified and active.
    pub fn activate_at(&self, input: &Path, timestamp: u64) -> Result<Status> {
        let data = read_license(File::open(input)?)?;
        let status = self.verify(&data, timestamp)?;
        ensure!(
            matches!(status, Status::Active(_)),
            "ライセンスが有効期間外です"
        );
        fs::create_dir_all(&self.directory)?;
        let mut file = tempfile::NamedTempFile::new_in(&self.directory)?;
        file.write_all(&data)?;
        file.as_file().sync_all()?;
        file.persist(self.path())?;
        Ok(status)
    }

    pub fn remove(&self) -> Result<Status> {
        match fs::remove_file(self.path()) {
            Err(e) if e.kind() == ErrorKind::NotFound => (),
            result => result?,
        }
        Ok(Status::Missing)
    }
}
