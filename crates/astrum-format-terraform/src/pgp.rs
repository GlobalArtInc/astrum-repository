use std::io::Cursor;

use pgp::composed::{
    ArmorOptions, Deserializable, DetachedSignature, SignedPublicKey, SignedSecretKey,
};
use pgp::crypto::hash::HashAlgorithm;
use pgp::ser::Serialize;
use pgp::types::{KeyDetails, Password};
use rand::rand_core::UnwrapErr;
use rand::rngs::SysRng;

#[derive(Clone, Debug)]
pub struct PublicKey {
    pub key_id: String,
    pub armored: String,
}

pub struct SigningKey {
    secret: SignedSecretKey,
    password: Password,
    pub public: PublicKey,
}

fn key_id(id: impl AsRef<[u8]>) -> String {
    hex::encode_upper(id.as_ref())
}

fn armor(key: &SignedPublicKey) -> Result<String, String> {
    key.to_armored_string(ArmorOptions::default())
        .map_err(|error| format!("the key cannot be written: {error}"))
}

fn read_public(data: &[u8]) -> Result<SignedPublicKey, String> {
    let text = String::from_utf8_lossy(data);
    if text.trim_start().starts_with("-----BEGIN PGP") {
        let (key, _) = SignedPublicKey::from_string(text.trim())
            .map_err(|error| format!("not an OpenPGP public key: {error}"))?;
        return Ok(key);
    }
    SignedPublicKey::from_bytes(Cursor::new(data))
        .map_err(|error| format!("not an OpenPGP public key: {error}"))
}

pub fn read_public_key(data: &[u8]) -> Result<PublicKey, String> {
    let key = read_public(data)?;
    Ok(PublicKey {
        key_id: key_id(key.primary_key.legacy_key_id()),
        armored: armor(&key)?,
    })
}

pub fn read_signing_key(text: &str, passphrase: Option<&str>) -> Result<SigningKey, String> {
    let (secret, _) = SignedSecretKey::from_string(text.trim())
        .map_err(|error| format!("not an OpenPGP secret key: {error}"))?;
    let password = Password::from(passphrase.unwrap_or_default());
    let signing = SigningKey {
        public: PublicKey {
            key_id: key_id(secret.primary_key.legacy_key_id()),
            armored: armor(&secret.to_public_key())?,
        },
        secret,
        password,
    };
    signing
        .sign(b"probe")
        .map_err(|error| format!("the signing key cannot sign: {error}"))?;
    Ok(signing)
}

impl SigningKey {
    pub fn sign(&self, document: &[u8]) -> Result<Vec<u8>, String> {
        let mut rng = UnwrapErr(SysRng);
        let subkey = self.secret.secret_subkeys.iter().find(|subkey| {
            subkey
                .signatures
                .iter()
                .any(|signature| signature.key_flags().sign())
        });
        let signature = match subkey {
            Some(subkey) => DetachedSignature::sign_binary_data(
                &mut rng,
                &subkey.key,
                &self.password,
                HashAlgorithm::Sha256,
                document,
            ),
            None => DetachedSignature::sign_binary_data(
                &mut rng,
                &self.secret.primary_key,
                &self.password,
                HashAlgorithm::Sha256,
                document,
            ),
        }
        .map_err(|error| error.to_string())?;
        signature.to_bytes().map_err(|error| error.to_string())
    }
}

fn read_signature(data: &[u8]) -> Result<DetachedSignature, String> {
    let text = String::from_utf8_lossy(data);
    if text.trim_start().starts_with("-----BEGIN PGP SIGNATURE") {
        return DetachedSignature::from_string(text.trim())
            .map(|(signature, _)| signature)
            .map_err(|error| format!("not an OpenPGP signature: {error}"));
    }
    DetachedSignature::from_bytes(Cursor::new(data))
        .map_err(|error| format!("not an OpenPGP signature: {error}"))
}

pub fn binary_signature(data: &[u8]) -> Result<Vec<u8>, String> {
    read_signature(data)?
        .to_bytes()
        .map_err(|error| error.to_string())
}

pub fn verify(document: &[u8], signature: &[u8], armored: &str) -> bool {
    let (Ok(signature), Ok(key)) = (read_signature(signature), read_public(armored.as_bytes()))
    else {
        return false;
    };
    signature.verify(&key.primary_key, document).is_ok()
        || key
            .public_subkeys
            .iter()
            .any(|subkey| signature.verify(&subkey.key, document).is_ok())
}

#[cfg(test)]
pub mod testing {
    pub const SECRET: &str = include_str!("../tests/data/secret.asc");
    pub const OTHER_PUBLIC: &str = include_str!("../tests/data/other.asc");
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    #[test]
    fn signatures_verify_with_the_signing_key_only() {
        let key = read_signing_key(SECRET, Some("probe-passphrase")).unwrap();
        assert_eq!(key.public.key_id.len(), 16);
        let signature = key.sign(b"sums\n").unwrap();
        assert!(verify(b"sums\n", &signature, &key.public.armored));
        assert!(!verify(b"other\n", &signature, &key.public.armored));
        assert!(!verify(b"sums\n", &signature, OTHER_PUBLIC));
        assert_eq!(binary_signature(&signature).unwrap(), signature);
        let parsed = read_public_key(key.public.armored.as_bytes()).unwrap();
        assert_eq!(parsed.key_id, key.public.key_id);
        assert!(read_signing_key(SECRET, Some("wrong")).is_err());
        assert!(read_public_key(b"garbage").is_err());
    }

    use pgp::crypto::public_key::PublicKeyAlgorithm;

    const PUBLIC: &str = include_str!("../tests/data/public.asc");
    const PASSPHRASE: &str = "fixture-passphrase";
    const SUMS: &[u8] = b"sums\n";
    const STORED: [(&str, Option<&str>, &str, &str, PublicKeyAlgorithm); 3] = [
        (
            include_str!("../tests/data/rpgp.asc"),
            None,
            "51AEAB38D4A0EEEC",
            "6a05ed062d44459ad38a33094abf140b2cb3839e37eed6055de008e4657488ee",
            PublicKeyAlgorithm::EdDSALegacy,
        ),
        (
            include_str!("../tests/data/rpgp-protected.asc"),
            Some(PASSPHRASE),
            "642E7B9F15037480",
            "d8040bba95843260d098085cef8858703f7f0b917cf472d7ba4c39dec3ca3ff8",
            PublicKeyAlgorithm::EdDSALegacy,
        ),
        (
            SECRET,
            Some("probe-passphrase"),
            "4DDEF3A77A2B322C",
            "87a5917bac42875bded4ba1d311439989db5608cb72e13b705c0ea3a1de1054a",
            PublicKeyAlgorithm::RSA,
        ),
    ];

    fn gpgv(public: &str, signature: &[u8], data: &[u8]) -> Option<bool> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        std::fs::write(path.join("key.asc"), public).unwrap();
        std::fs::write(path.join("signature"), signature).unwrap();
        std::fs::write(path.join("data"), data).unwrap();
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
        let verify = std::process::Command::new("gpgv")
            .arg("--homedir")
            .arg(path)
            .arg("--keyring")
            .arg(path.join("keyring"))
            .arg(path.join("signature"))
            .arg(path.join("data"))
            .output()
            .ok()?;
        Some(verify.status.success())
    }

    #[test]
    fn keys_stored_by_earlier_releases_or_made_by_gpg_still_sign() {
        use sha2::{Digest, Sha256};
        for (armored, passphrase, key_id, public_digest, algorithm) in STORED {
            if passphrase.is_some() {
                assert!(read_signing_key(armored, None).is_err());
                assert!(read_signing_key(armored, Some("wrong")).is_err());
            }
            let key = read_signing_key(armored, passphrase).unwrap();
            assert_eq!(key.public.key_id, key_id);
            assert_eq!(
                hex::encode(Sha256::digest(&key.public.armored)),
                public_digest
            );
            let signature = key.sign(SUMS).unwrap();
            assert!(verify(SUMS, &signature, &key.public.armored));
            let signature = &read_signature(&signature).unwrap().signature;
            assert_eq!(signature.version(), pgp::packet::SignatureVersion::V4);
            assert_eq!(signature.typ(), Some(pgp::packet::SignatureType::Binary));
            assert_eq!(signature.hash_alg(), Some(HashAlgorithm::Sha256));
            assert_eq!(
                signature.config().map(|config| config.pub_alg),
                Some(algorithm)
            );
        }
    }

    #[test]
    fn signatures_made_by_gpg_still_verify() {
        let signature = include_bytes!("../tests/data/gpg.sig");
        assert!(verify(SUMS, signature, PUBLIC));
        assert!(!verify(b"sums!\n", signature, PUBLIC));
        assert!(!verify(SUMS, signature, OTHER_PUBLIC));
    }

    #[test]
    fn gpg_accepts_the_public_key_and_the_signatures() {
        for (armored, passphrase, ..) in STORED {
            let key = read_signing_key(armored, passphrase).unwrap();
            let signature = key.sign(SUMS).unwrap();
            let Some(accepted) = gpgv(&key.public.armored, &signature, SUMS) else {
                eprintln!("gpg is not installed; the interoperability check is skipped");
                return;
            };
            assert!(accepted);
            assert_eq!(
                gpgv(&key.public.armored, &signature, b"sums!\n"),
                Some(false)
            );
        }
    }
}
