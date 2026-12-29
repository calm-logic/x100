use std::path::Path;
use std::sync::Arc;

use rcgen::{CertificateParams, DnType, KeyPair};
use rustls::ServerConfig;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use sha2::{Digest, Sha256};

pub(crate) struct Identity {
    pub(crate) certificate: [u8; 32],
    pub(crate) tls: Arc<ServerConfig>,
    pub(crate) key: KeyPair,
}

const FILE: &str = "identity.pem";

pub(crate) fn load_or_create(dir: &Path) -> Result<Identity, String> {
    let path = dir.join(FILE);
    let pem = match std::fs::read_to_string(&path) {
        Ok(pem) => pem,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => create(dir, &path)?,
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    parse(&pem).map_err(|e| {
        format!(
            "{}: {e}; remove it to make a new certificate, which every paired phone must pair with again",
            path.display()
        )
    })
}

fn create(dir: &Path, path: &Path) -> Result<String, String> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    let key = KeyPair::generate().map_err(|e| e.to_string())?;
    let mut params = CertificateParams::default();
    params
        .distinguished_name
        .push(DnType::CommonName, "x100 gateway");
    let cert = params.self_signed(&key).map_err(|e| e.to_string())?;
    let pem = format!("{}{}", cert.pem(), key.serialize_pem());
    x100_vault::write_atomic(path, pem.as_bytes(), 0o600).map_err(|e| e.to_string())?;
    Ok(pem)
}

fn parse(pem: &str) -> Result<Identity, String> {
    let cert = CertificateDer::from_pem_slice(pem.as_bytes())
        .map_err(|e| format!("no certificate: {e}"))?;
    let key = PrivateKeyDer::from_pem_slice(pem.as_bytes())
        .map_err(|e| format!("no private key: {e}"))?;
    let pair = KeyPair::try_from(&key).map_err(|e| format!("no private key: {e}"))?;
    let certificate = Sha256::digest(&cert).into();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .map_err(|e| e.to_string())?;
    Ok(Identity {
        certificate,
        tls: Arc::new(tls),
        key: pair,
    })
}

pub(crate) fn fingerprint(certificate: &[u8; 32]) -> String {
    certificate
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn a_fingerprint_is_the_colon_separated_upper_hex_of_the_sha256() {
        assert_eq!(
            fingerprint(&Sha256::digest(b"abc").into()),
            "BA:78:16:BF:8F:01:CF:EA:41:41:40:DE:5D:AE:22:23:B0:03:61:A3:96:17:7A:9C:B4:10:FF:61:F2:00:15:AD"
        );
    }

    #[test]
    fn an_identity_is_made_once_and_kept_private() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("gateway");
        let first = load_or_create(&folder).unwrap().certificate;
        assert_eq!(load_or_create(&folder).unwrap().certificate, first);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&folder), 0o700);
        assert_eq!(mode(&folder.join(FILE)), 0o600);
    }

    #[test]
    fn a_corrupt_identity_is_reported_and_left_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["", "not a certificate"] {
            std::fs::write(dir.path().join(FILE), bad).unwrap();
            let Err(why) = load_or_create(dir.path()) else {
                panic!("a corrupt identity loaded");
            };
            assert!(why.contains(FILE), "{why}");
            assert_eq!(std::fs::read_to_string(dir.path().join(FILE)).unwrap(), bad);
        }
    }
}
