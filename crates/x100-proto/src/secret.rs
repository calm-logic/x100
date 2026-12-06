use std::fmt;

#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

pub mod wire {
    use serde::{Deserialize, Deserializer, Serializer};

    use super::Secret;

    pub fn serialize<S: Serializer>(secret: &Secret, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(secret.expose())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Secret, D::Error> {
        String::deserialize(d).map(Secret)
    }
}

/// ```compile_fail
/// #[derive(serde::Serialize)]
/// struct Leaks {
///     value: x100_proto::Secret,
/// }
/// ```
///
/// ```compile_fail
/// #[derive(serde::Deserialize)]
/// struct Leaks {
///     value: x100_proto::Secret,
/// }
/// ```
///
/// ```
/// #[derive(serde::Serialize, serde::Deserialize)]
/// struct Request {
///     #[serde(with = "x100_proto::secret::wire")]
///     value: x100_proto::Secret,
/// }
/// ```
#[cfg(doctest)]
struct Doctests;
