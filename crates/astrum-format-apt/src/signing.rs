use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use astrum_content::{ContentError, Ctx};
use pgp::composed::{
    ArmorOptions, CleartextSignedMessage, Deserializable, DetachedSignature, SignedSecretKey,
};
use pgp::crypto::hash::HashAlgorithm;
use pgp::types::{KeyDetails, Password};

pub const UNSIGNED: &str = "unsigned";

pub struct SigningKey {
    key: SignedSecretKey,
    password: Password,
    pub fingerprint: String,
}

impl std::fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SigningKey")
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

impl SigningKey {
    pub fn read(armored: &str, passphrase: Option<&str>) -> Result<SigningKey, String> {
        let (key, _) = SignedSecretKey::from_string(armored.trim()).map_err(|error| {
            format!("the signing key is not an armored PGP private key: {error}")
        })?;
        let password = Password::from(passphrase.unwrap_or_default());
        let fingerprint = hex::encode(key.primary_key.fingerprint().as_bytes());
        let signing = SigningKey {
            key,
            password,
            fingerprint,
        };
        signing
            .sign(b"probe")
            .map_err(|_| "the signing key cannot be read with the given passphrase".to_owned())?;
        Ok(signing)
    }

    pub fn sign(&self, data: &[u8]) -> Result<Vec<u8>, String> {
        let signature = DetachedSignature::sign_binary_data(
            &mut rand::rng(),
            &self.key.primary_key,
            &self.password,
            HashAlgorithm::Sha256,
            data,
        )
        .map_err(|error| error.to_string())?;
        signature
            .to_armored_bytes(ArmorOptions::default())
            .map_err(|error| error.to_string())
    }
}

impl SigningKey {
    pub fn clearsign(&self, text: &str) -> Result<String, String> {
        let message = CleartextSignedMessage::sign(
            &mut rand::rng(),
            text,
            &self.key.primary_key,
            &self.password,
        )
        .map_err(|error| error.to_string())?;
        message
            .to_armored_string(ArmorOptions::default())
            .map_err(|error| error.to_string())
    }
}

#[derive(Default)]
pub struct Keys {
    known: Mutex<HashMap<String, Arc<SigningKey>>>,
}

impl Keys {
    pub fn get(&self, ctx: &Ctx) -> Result<Option<Arc<SigningKey>>, ContentError> {
        let Some(signing) = ctx.repository.attributes.apt_signing.as_ref() else {
            return Ok(None);
        };
        let Some(sealed) = signing
            .keypair
            .as_deref()
            .filter(|key| !key.trim().is_empty())
        else {
            return Ok(None);
        };
        let cache_key = format!(
            "{}\n{sealed}\n{}",
            ctx.name(),
            signing.passphrase.as_deref().unwrap_or_default()
        );
        if let Some(found) = self
            .known
            .lock()
            .expect("the signing key cache lock is never poisoned")
            .get(&cache_key)
        {
            return Ok(Some(found.clone()));
        }
        let secrets = ctx.content.secrets();
        let keypair = secrets.open(sealed).map_err(ContentError::internal)?;
        let passphrase = match signing.passphrase.as_deref() {
            Some(sealed) if !sealed.is_empty() => {
                Some(secrets.open(sealed).map_err(ContentError::internal)?)
            }
            _ => None,
        };
        let key = Arc::new(
            SigningKey::read(&keypair, passphrase.as_deref())
                .map_err(|error| ContentError::internal(std::io::Error::other(error)))?,
        );
        let mut known = self
            .known
            .lock()
            .expect("the signing key cache lock is never poisoned");
        known.retain(|other, _| !other.starts_with(&format!("{}\n", ctx.name())));
        known.insert(cache_key, key.clone());
        Ok(Some(key))
    }
}

pub fn signer(key: Option<&SigningKey>) -> &str {
    key.map(|key| key.fingerprint.as_str()).unwrap_or(UNSIGNED)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_clearsign_release_files() {
        let key = SigningKey::read(&crate::testing::signing_key(), None).unwrap();
        let signed = key.clearsign("Suite: bookworm\n").unwrap();
        assert!(
            signed.starts_with(
                "-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA256\n\nSuite: bookworm\n"
            )
        );
        let (message, _) = CleartextSignedMessage::from_string(&signed).unwrap();
        let public = key.key.to_public_key();
        message.verify(&public).unwrap();
        let detached = String::from_utf8(key.sign(b"Suite: bookworm\n").unwrap()).unwrap();
        assert!(detached.starts_with("-----BEGIN PGP SIGNATURE-----"));
    }

    const PASSPHRASE: &str = "fixture-passphrase";
    const STORED: [(&str, Option<&str>, &str); 3] = [
        (
            include_str!("../tests/data/rpgp.asc"),
            None,
            "92ab379ea9ee704affa1a4df51aeab38d4a0eeec",
        ),
        (
            include_str!("../tests/data/rpgp-protected.asc"),
            Some(PASSPHRASE),
            "d98201cc84c906fee2a8bfe4642e7b9f15037480",
        ),
        (
            include_str!("../tests/data/gpg.asc"),
            Some(PASSPHRASE),
            "ba684df6ff73f51c1b4d6917b3abb179fbb37400",
        ),
    ];
    const RELEASE: &str = "Suite: bookworm\n";

    fn assert_format(signature: &pgp::packet::Signature, typ: pgp::packet::SignatureType) {
        assert_eq!(signature.version(), pgp::packet::SignatureVersion::V4);
        assert_eq!(signature.typ(), Some(typ));
        assert_eq!(signature.hash_alg(), Some(HashAlgorithm::Sha256));
        assert_eq!(
            signature.config().map(|config| config.pub_alg),
            Some(pgp::crypto::public_key::PublicKeyAlgorithm::EdDSALegacy)
        );
    }

    fn gpgv(public: &str, signature: &[u8], data: Option<&[u8]>) -> Option<bool> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        std::fs::write(path.join("key.asc"), public).unwrap();
        std::fs::write(path.join("signature"), signature).unwrap();
        let dearmor = std::process::Command::new("gpg")
            .arg("--homedir")
            .arg(path)
            .args(["--batch", "--dearmor", "--output"])
            .arg(path.join("keyring"))
            .arg(path.join("key.asc"))
            .output()
            .ok()?;
        assert!(
            dearmor.status.success(),
            "{}",
            String::from_utf8_lossy(&dearmor.stderr)
        );
        let mut verify = std::process::Command::new("gpgv");
        verify
            .arg("--homedir")
            .arg(path)
            .arg("--keyring")
            .arg(path.join("keyring"))
            .arg(path.join("signature"));
        if let Some(data) = data {
            std::fs::write(path.join("data"), data).unwrap();
            verify.arg(path.join("data"));
        }
        Some(verify.output().ok()?.status.success())
    }

    #[test]
    fn keys_stored_with_leading_whitespace_still_load() {
        let (armored, passphrase, fingerprint) = STORED[0];
        let key = SigningKey::read(&format!(" \t{armored}"), passphrase).unwrap();
        assert_eq!(key.fingerprint, fingerprint);
    }

    #[test]
    fn keys_stored_by_earlier_releases_or_made_by_gpg_still_sign() {
        for (armored, passphrase, fingerprint) in STORED {
            if passphrase.is_some() {
                assert!(SigningKey::read(armored, None).is_err());
                assert!(SigningKey::read(armored, Some("wrong")).is_err());
            }
            let key = SigningKey::read(armored, passphrase).unwrap();
            assert_eq!(key.fingerprint, fingerprint);
            let public = key.key.to_public_key();
            let (message, _) =
                CleartextSignedMessage::from_string(&key.clearsign(RELEASE).unwrap()).unwrap();
            message.verify(&public).unwrap();
            assert_format(&message.signatures()[0], pgp::packet::SignatureType::Text);
            let detached = String::from_utf8(key.sign(RELEASE.as_bytes()).unwrap()).unwrap();
            let (detached, _) = DetachedSignature::from_string(&detached).unwrap();
            detached.verify(&public, RELEASE.as_bytes()).unwrap();
            assert_format(&detached.signature, pgp::packet::SignatureType::Binary);
        }
    }

    #[test]
    fn gpg_accepts_the_release_signatures() {
        for (armored, passphrase, _) in STORED {
            let key = SigningKey::read(armored, passphrase).unwrap();
            let public = key
                .key
                .to_public_key()
                .to_armored_string(ArmorOptions::default())
                .unwrap();
            let clearsigned = key.clearsign(RELEASE).unwrap();
            let Some(accepted) = gpgv(&public, clearsigned.as_bytes(), None) else {
                eprintln!("gpg is not installed; the interoperability check is skipped");
                return;
            };
            assert!(accepted);
            let tampered = clearsigned.replace("bookworm", "trixie");
            assert_eq!(gpgv(&public, tampered.as_bytes(), None), Some(false));
            let detached = key.sign(RELEASE.as_bytes()).unwrap();
            assert_eq!(
                gpgv(&public, &detached, Some(RELEASE.as_bytes())),
                Some(true)
            );
            assert_eq!(
                gpgv(&public, &detached, Some(b"Suite: trixie\n")),
                Some(false)
            );
        }
    }
}
