//! `Signer`: signs the artifact's digest, at most once per run.

use crate::builder::hex;
use crate::tape::Tape;
use ed25519_dalek::{Signer as _, SigningKey};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use velocity::{binding, component};

const PORT: &str = "crypto.signer";
pub const TRANSITION: &str = "release.sign.v1";

/// A signature and the key that checks it, both in hexadecimal.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Signature {
    pub public_key: String,
    pub signature: String,
}

/// Signs the bytes of a digest such as `sha256:…`.
pub trait DigestSigner {
    fn sign(&self, digest: &str) -> Result<Signature, String>;
}

#[binding(port = PORT, mode = "replay")]
#[derive(Debug)]
pub struct ReplaySigner {
    pub tape: Tape<String, Signature>,
}

#[binding]
impl DigestSigner for ReplaySigner {
    fn sign(&self, digest: &str) -> Result<Signature, String> {
        self.tape.play(&digest.to_owned())
    }
}

/// Signs with the Ed25519 key in a file: its 32-byte seed as 64 hexadecimal digits. The key is
/// read only when a signature is made and never appears in an error.
#[binding(
    port = PORT,
    mode = "production",
    crate_name = "ed25519-dalek",
    crate_version = "2"
)]
#[derive(Debug)]
pub struct KeyFileSigner {
    pub key: PathBuf,
}

#[binding]
impl DigestSigner for KeyFileSigner {
    fn sign(&self, digest: &str) -> Result<Signature, String> {
        let text = std::fs::read_to_string(&self.key)
            .map_err(|error| format!("could not read the signing key: {error}"))?;
        let seed = seed(text.trim())
            .ok_or("the signing key file must hold 64 hexadecimal digits and nothing else")?;
        let key = SigningKey::from_bytes(&seed);
        Ok(Signature {
            public_key: hex(key.verifying_key().as_bytes()),
            signature: hex(&key.sign(digest.as_bytes()).to_bytes()),
        })
    }
}

fn seed(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut seed = [0; 32];
    for (index, byte) in seed.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(seed)
}

#[component(id = "Signer")]
pub struct Signer<P> {
    #[port(PORT)]
    pub port: P,
}

#[component]
impl<P: DigestSigner> Signer<P> {
    #[transition(
        id = TRANSITION,
        port = PORT,
        policy = "release.sign",
        capability = "crypto.sign"
    )]
    pub fn release_sign(&self, digest: String) -> Result<Signature, String> {
        self.port.sign(&digest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composition::replay_monitor;
    use crate::shell::Scratch;
    use crate::tape::Call;
    use ed25519_dalek::Verifier;
    use velocity::{Denial, Session, TransitionError};

    #[test]
    fn a_digest_is_signed_at_most_once_per_run() {
        let mut monitor = replay_monitor();
        let mut session = Session::new("sign-budget", "test");
        let signed = Call {
            input: "sha256:00".to_owned(),
            result: Ok(Signature {
                public_key: "key".into(),
                signature: "signature".into(),
            }),
        };
        let signer = Signer {
            port: ReplaySigner {
                tape: Tape::new(vec![signed; 2]),
            },
        };
        let invocation = session.invocation(&monitor, "sign");
        assert!(
            signer
                .release_sign(&mut monitor, &invocation, "sha256:00".into())
                .is_ok()
        );
        let invocation = session.invocation(&monitor, "sign");
        assert!(matches!(
            signer.release_sign(&mut monitor, &invocation, "sha256:00".into()),
            Err(TransitionError::Denied {
                reason: Denial::Budget,
                ..
            })
        ));
        assert_eq!(signer.port.tape.played(), 1);
    }

    #[test]
    fn the_production_binding_makes_signatures_that_verify() {
        // A test of the binding itself, with no monitor in front of it.
        velocity::outside_monitor("crypto.signer", || {
            let scratch = Scratch::new("signer");
            scratch.write("key", &format!("{}\n", "07".repeat(32)));
            let signer = KeyFileSigner {
                key: scratch.0.join("key"),
            };
            let made = signer.sign("sha256:00").expect("a valid key signs");
            let key = SigningKey::from_bytes(&[7; 32]);
            assert_eq!(made.public_key, hex(key.verifying_key().as_bytes()));
            let bytes: Vec<u8> = (0..64)
                .map(|at| u8::from_str_radix(&made.signature[at * 2..at * 2 + 2], 16).expect("hex"))
                .collect();
            let signature = ed25519_dalek::Signature::from_slice(&bytes).expect("64 bytes");
            assert!(key.verifying_key().verify(b"sha256:00", &signature).is_ok());
            assert!(
                key.verifying_key()
                    .verify(b"sha256:01", &signature)
                    .is_err()
            );

            scratch.write("key", "not-a-key");
            let error = signer.sign("sha256:00").expect_err("a bad key");
            assert!(!error.contains("not-a-key"), "{error}");
        });
    }
}
