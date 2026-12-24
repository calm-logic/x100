use ring::signature::{ECDSA_P256_SHA256_ASN1, UnparsedPublicKey};

pub(crate) const CHALLENGE_LEN: usize = 32;

const SPKI_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

const SPKI_LEN: usize = 91;

const UNCOMPRESSED: u8 = 0x04;

pub(crate) fn point(key: &[u8]) -> Option<&[u8]> {
    let point = key.strip_prefix(&SPKI_PREFIX)?;
    (key.len() == SPKI_LEN && point.first() == Some(&UNCOMPRESSED)).then_some(point)
}

pub(crate) fn challenge() -> Result<[u8; CHALLENGE_LEN], getrandom::Error> {
    let mut bytes = [0; CHALLENGE_LEN];
    getrandom::fill(&mut bytes)?;
    Ok(bytes)
}

pub(crate) fn verify(key: &[u8], challenge: &[u8], signature: &[u8]) -> bool {
    point(key).is_some_and(|point| {
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, point)
            .verify(challenge, signature)
            .is_ok()
    })
}

#[cfg(test)]
mod tests {
    use rcgen::{KeyPair, PublicKeyData, SigningKey};

    use super::*;

    #[test]
    fn a_der_signature_of_the_challenge_verifies_and_nothing_else_does() {
        let pair = KeyPair::generate().unwrap();
        let key = pair.subject_public_key_info();
        let challenge = challenge().unwrap();
        let signature = pair.sign(&challenge).unwrap();
        assert!(verify(&key, &challenge, &signature));
        assert!(!verify(&key, &[0; CHALLENGE_LEN], &signature));
        let other = KeyPair::generate().unwrap().subject_public_key_info();
        assert!(!verify(&other, &challenge, &signature));
        let mut broken = signature.clone();
        *broken.last_mut().unwrap() ^= 1;
        assert!(!verify(&key, &challenge, &broken));
    }

    #[test]
    fn only_an_uncompressed_p256_key_is_a_key() {
        let key = KeyPair::generate().unwrap().subject_public_key_info();
        assert_eq!(point(&key).unwrap().len(), 65);
        let mut compressed = key.clone();
        compressed[26] = 0x02;
        assert_eq!(point(&compressed), None);
        let p384 = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384)
            .unwrap()
            .subject_public_key_info();
        assert_eq!(point(&p384), None);
        let mut long = key.clone();
        long.push(0);
        assert_eq!(point(&long), None);
        assert_eq!(point(&key[..90]), None);
    }
}
