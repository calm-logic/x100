use zeroize::Zeroizing;

pub struct SecretValue(Zeroizing<Box<[u8]>>);

pub(crate) const MIN_LEN: usize = 8;

impl SecretValue {
    pub fn new(bytes: Vec<u8>) -> Self {
        let bytes = Zeroizing::new(bytes);
        let mut boxed = vec![0u8; bytes.len()].into_boxed_slice();
        boxed.copy_from_slice(&bytes);
        Self(Zeroizing::new(boxed))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn expose(&self) -> &[u8] {
        &self.0
    }
}

impl From<String> for SecretValue {
    fn from(value: String) -> Self {
        Self::new(value.into_bytes())
    }
}

impl From<&str> for SecretValue {
    fn from(value: &str) -> Self {
        Self::new(value.as_bytes().to_vec())
    }
}
