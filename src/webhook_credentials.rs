use crate::Workspace;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{
    aead,
    rand::{SecureRandom, SystemRandom},
};
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};
use subtle::ConstantTimeEq;

type Error = Box<dyn std::error::Error + Send + Sync>;
type Result<T> = std::result::Result<T, Error>;

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| io::Error::other("system randomness unavailable"))?;
    Ok(bytes)
}

fn read_key(path: &Path, create: bool) -> Result<aead::LessSafeKey> {
    let bytes = match fs::read(path) {
        Err(e) if create && e.kind() == io::ErrorKind::NotFound => {
            let mut file =
                tempfile::NamedTempFile::new_in(path.parent().ok_or("invalid key directory")?)?;
            file.write_all(&random::<32>()?)?;
            file.as_file().sync_all()?;
            match file.persist_noclobber(path) {
                Ok(_) => (),
                Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.error.into()),
            }
            fs::read(path)?
        }
        other => other?,
    };
    Ok(aead::LessSafeKey::new(
        aead::UnboundKey::new(&aead::AES_256_GCM, &bytes)
            .map_err(|_| io::Error::other("invalid webhook sealing key"))?,
    ))
}

fn seal(key: &aead::LessSafeKey, endpoint: &str, secret: &str) -> Result<Vec<u8>> {
    let nonce = random::<12>()?;
    let mut ciphertext = secret.as_bytes().to_vec();
    key.seal_in_place_append_tag(
        aead::Nonce::assume_unique_for_key(nonce),
        aead::Aad::from(endpoint.as_bytes()),
        &mut ciphertext,
    )
    .map_err(|_| io::Error::other("could not seal webhook secret"))?;
    Ok([nonce.as_slice(), &ciphertext].concat())
}
fn open(key: &aead::LessSafeKey, endpoint: &str, sealed: &mut [u8]) -> Result<String> {
    let (nonce, ciphertext) = sealed
        .split_at_mut_checked(12)
        .ok_or("invalid sealed credential")?;
    let nonce =
        aead::Nonce::try_assume_unique_for_key(nonce).map_err(|_| "invalid sealed credential")?;
    let plain = key
        .open_in_place(nonce, aead::Aad::from(endpoint.as_bytes()), ciphertext)
        .map_err(|_| "cannot read sealed credential")?;
    Ok(String::from_utf8(plain.to_vec())?)
}
impl Workspace {
    pub(crate) fn seal_live_key(&self, target: &str, value: &str) -> Result<Vec<u8>> {
        let path = Path::new(self.0.path().ok_or("missing workspace database path")?)
            .with_extension("live-key");
        seal(&read_key(&path, true)?, target, value)
    }
    pub(crate) fn open_live_key(&self, target: &str, sealed: &mut [u8]) -> Result<String> {
        let path = Path::new(self.0.path().ok_or("missing workspace database path")?)
            .with_extension("live-key");
        open(&read_key(&path, false)?, target, sealed)
    }
    fn webhook_key(&self, create: bool) -> Result<aead::LessSafeKey> {
        let db = Path::new(self.0.path().ok_or("missing workspace database path")?);
        read_key(&db.with_extension("webhook-key"), create)
    }

    pub fn create_webhook_credential(&self, bot: i64) -> Result<(String, String)> {
        let endpoint = format!("wh_{}", URL_SAFE_NO_PAD.encode(random::<12>()?));
        let secret = self.write_webhook_secret(&endpoint, Some(bot))?;
        Ok((endpoint, secret))
    }

    pub fn rotate_webhook_credential(&self, endpoint: &str) -> Result<String> {
        self.write_webhook_secret(endpoint, None)
    }

    fn write_webhook_secret(&self, endpoint: &str, bot: Option<i64>) -> Result<String> {
        let key = self.webhook_key(true)?;
        let secret = format!("whsec_{}", URL_SAFE_NO_PAD.encode(random::<32>()?));
        let digest = Sha256::digest(secret.as_bytes());
        let sealed = seal(&key, endpoint, &secret)?;
        match bot {
            Some(id) => {
                self.0.execute(
                    "INSERT INTO webhook_credentials(endpoint,bot,digest,sealed) VALUES(?,?,?,?)",
                    params![endpoint, id, &digest[..], sealed],
                )?;
            }
            None => {
                if self.0.execute(
                    "UPDATE webhook_credentials SET digest=?,sealed=? WHERE endpoint=?",
                    params![&digest[..], sealed, endpoint],
                )? == 0
                {
                    return Err("unknown webhook endpoint".into());
                }
            }
        }
        Ok(secret)
    }

    pub fn authorize_webhook(&self, endpoint: &str, secret: &str) -> rusqlite::Result<bool> {
        let digest: Option<Vec<u8>> = self
            .0
            .query_row(
                "SELECT digest FROM webhook_credentials WHERE endpoint=?",
                [endpoint],
                |r| r.get(0),
            )
            .optional()?;
        Ok(digest.is_some_and(|v| bool::from(v.ct_eq(&Sha256::digest(secret.as_bytes())[..]))))
    }

    pub fn current_webhook_secret(&self, endpoint: &str) -> Result<String> {
        let mut sealed: Vec<u8> = self.0.query_row(
            "SELECT sealed FROM webhook_credentials WHERE endpoint=?",
            [endpoint],
            |r| r.get(0),
        )?;
        open(&self.webhook_key(false)?, endpoint, &mut sealed)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_preserves_endpoint_and_survives_reopen() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workspace.sqlite3");
        let db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let (endpoint, old) = db.create_webhook_credential(bot)?;
        assert!(db.authorize_webhook(&endpoint, &old)?);
        assert_eq!(db.current_webhook_secret(&endpoint)?, old);
        let new = db.rotate_webhook_credential(&endpoint)?;
        assert_ne!(old, new);
        drop(db);
        let db = Workspace::open(&path)?;
        assert!(!db.authorize_webhook(&endpoint, &old)?);
        assert!(db.authorize_webhook(&endpoint, &new)?);
        assert_eq!(db.current_webhook_secret(&endpoint)?, new);
        let (other, other_secret) = db.create_webhook_credential(bot)?;
        assert!(!db.authorize_webhook(&endpoint, &other_secret)?);
        db.0.execute(
            "UPDATE webhook_credentials SET sealed=(SELECT sealed FROM webhook_credentials WHERE endpoint=?) WHERE endpoint=?",
            params![other, endpoint],
        )?;
        assert!(db.current_webhook_secret(&endpoint).is_err());
        Ok(())
    }
}
