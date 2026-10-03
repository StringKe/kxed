use ::jsonwebtoken::crypto::{JwtSigner, JwtVerifier};
use ::jsonwebtoken::signature::{Error, Signer, Verifier};
use ::jsonwebtoken::Algorithm;
use ring::hmac;

fn key(algorithm: Algorithm, secret: &[u8]) -> hmac::Key {
    let digest = match algorithm {
        Algorithm::HS384 => hmac::HMAC_SHA384,
        Algorithm::HS512 => hmac::HMAC_SHA512,
        _ => hmac::HMAC_SHA256,
    };
    hmac::Key::new(digest, secret)
}

pub(super) struct HmacSigner(Algorithm, hmac::Key);

impl HmacSigner {
    pub(super) fn new(algorithm: Algorithm, secret: &[u8]) -> Self {
        Self(algorithm, key(algorithm, secret))
    }
}

impl Signer<Vec<u8>> for HmacSigner {
    fn try_sign(&self, message: &[u8]) -> Result<Vec<u8>, Error> {
        Ok(hmac::sign(&self.1, message).as_ref().to_vec())
    }
}

impl JwtSigner for HmacSigner {
    fn algorithm(&self) -> Algorithm {
        self.0
    }
}

pub(super) struct HmacVerifier(Algorithm, hmac::Key);

impl HmacVerifier {
    pub(super) fn new(algorithm: Algorithm, secret: &[u8]) -> Self {
        Self(algorithm, key(algorithm, secret))
    }
}

impl Verifier<Vec<u8>> for HmacVerifier {
    fn verify(&self, message: &[u8], signature: &Vec<u8>) -> Result<(), Error> {
        hmac::verify(&self.1, message, signature).map_err(|_| Error::new())
    }
}

impl JwtVerifier for HmacVerifier {
    fn algorithm(&self) -> Algorithm {
        self.0
    }
}
