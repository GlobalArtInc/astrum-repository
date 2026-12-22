use std::io::ErrorKind;
use std::process::{Command, Output};

pub const PASSPHRASE: &str = "fixture-passphrase";
pub const RPGP_KEY: &str = include_str!("../data/openpgp/rpgp.asc");
pub const RPGP_PROTECTED_KEY: &str = include_str!("../data/openpgp/rpgp-protected.asc");
pub const GPG_KEY: &str = include_str!("../data/openpgp/gpg.asc");
pub const GPG_RSA_KEY: &str = include_str!("../data/openpgp/gpg-rsa.asc");

pub fn gpgv(public: impl AsRef<[u8]>, signature: &[u8], data: Option<&[u8]>) -> Option<bool> {
    let dir = tempfile::tempdir().expect("a temporary directory for gpg can be created");
    let path = dir.path();
    std::fs::write(path.join("key.asc"), public).expect("the public key can be written");
    std::fs::write(path.join("signature"), signature).expect("the signature can be written");
    let mut dearmor = Command::new("gpg");
    dearmor
        .arg("--homedir")
        .arg(path)
        .args(["--batch", "--dearmor", "--output"])
        .arg(path.join("keyring"))
        .arg(path.join("key.asc"));
    let dearmor = run(dearmor)?;
    assert!(
        dearmor.status.success(),
        "{}",
        String::from_utf8_lossy(&dearmor.stderr)
    );
    let mut verify = Command::new("gpgv");
    verify
        .arg("--homedir")
        .arg(path)
        .arg("--keyring")
        .arg(path.join("keyring"))
        .arg(path.join("signature"));
    if let Some(data) = data {
        std::fs::write(path.join("data"), data).expect("the signed data can be written");
        verify.arg(path.join("data"));
    }
    Some(run(verify)?.status.success())
}

fn run(mut command: Command) -> Option<Output> {
    let program = command.get_program().to_string_lossy().into_owned();
    match command.output() {
        Ok(output) => Some(output),
        Err(error) if error.kind() == ErrorKind::NotFound && std::env::var_os("CI").is_none() => {
            eprintln!("{program} is not installed; the interoperability check is skipped");
            None
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {
            panic!("{program} must be installed when CI is set: {error}")
        }
        Err(error) => panic!("{program} cannot be started: {error}"),
    }
}
