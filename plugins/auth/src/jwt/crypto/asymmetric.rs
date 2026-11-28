use ::jsonwebtoken::crypto::{JwtSigner, JwtVerifier};
use ::jsonwebtoken::errors::{ErrorKind, Result};
use ::jsonwebtoken::signature::{Error, Signer, Verifier};
use ::jsonwebtoken::{Algorithm, DecodingKey, DecodingKeyKind};
use ring::rand::SystemRandom;
use ring::signature::{self as sig, EcdsaKeyPair, Ed25519KeyPair, RsaKeyPair};

fn signed(
    result: std::result::Result<impl AsRef<[u8]>, ring::error::Unspecified>,
) -> std::result::Result<Vec<u8>, Error> {
    result
        .map(|value| value.as_ref().to_vec())
        .map_err(|_| Error::new())
}

pub(super) struct EcSigner(Algorithm, EcdsaKeyPair);

impl EcSigner {
    pub(super) fn new(algorithm: Algorithm, pkcs8: &[u8]) -> Result<Self> {
        let signing = match algorithm {
            Algorithm::ES384 => &sig::ECDSA_P384_SHA384_FIXED_SIGNING,
            _ => &sig::ECDSA_P256_SHA256_FIXED_SIGNING,
        };
        let pair = EcdsaKeyPair::from_pkcs8(signing, pkcs8, &SystemRandom::new())
            .map_err(|_| ErrorKind::InvalidEcdsaKey)?;
        Ok(Self(algorithm, pair))
    }
}

impl Signer<Vec<u8>> for EcSigner {
    fn try_sign(&self, message: &[u8]) -> std::result::Result<Vec<u8>, Error> {
        signed(self.1.sign(&SystemRandom::new(), message))
    }
}

impl JwtSigner for EcSigner {
    fn algorithm(&self) -> Algorithm {
        self.0
    }
}

pub(super) struct EdSigner(Ed25519KeyPair);

impl EdSigner {
    /// openssl 生成的 PKCS#8 v1 不带公钥，ring 的严格解析只接受 v2。
    pub(super) fn new(pkcs8: &[u8]) -> Result<Self> {
        let pair = Ed25519KeyPair::from_pkcs8_maybe_unchecked(pkcs8)
            .map_err(|_| ErrorKind::InvalidEddsaKey)?;
        Ok(Self(pair))
    }
}

impl Signer<Vec<u8>> for EdSigner {
    fn try_sign(&self, message: &[u8]) -> std::result::Result<Vec<u8>, Error> {
        Ok(self.0.sign(message).as_ref().to_vec())
    }
}

impl JwtSigner for EdSigner {
    fn algorithm(&self) -> Algorithm {
        Algorithm::EdDSA
    }
}

pub(super) struct RsaSigner(Algorithm, RsaKeyPair);

impl RsaSigner {
    pub(super) fn new(algorithm: Algorithm, der: &[u8]) -> Result<Self> {
        let pair = RsaKeyPair::from_der(der)
            .map_err(|error| ErrorKind::InvalidRsaKey(error.to_string()))?;
        Ok(Self(algorithm, pair))
    }
}

impl Signer<Vec<u8>> for RsaSigner {
    fn try_sign(&self, message: &[u8]) -> std::result::Result<Vec<u8>, Error> {
        let padding: &'static dyn sig::RsaEncoding = match self.0 {
            Algorithm::RS384 => &sig::RSA_PKCS1_SHA384,
            Algorithm::RS512 => &sig::RSA_PKCS1_SHA512,
            Algorithm::PS256 => &sig::RSA_PSS_SHA256,
            Algorithm::PS384 => &sig::RSA_PSS_SHA384,
            Algorithm::PS512 => &sig::RSA_PSS_SHA512,
            _ => &sig::RSA_PKCS1_SHA256,
        };
        let mut signature = vec![0; self.1.public().modulus_len()];
        self.1
            .sign(padding, &SystemRandom::new(), message, &mut signature)
            .map_err(|_| Error::new())?;
        Ok(signature)
    }
}

impl JwtSigner for RsaSigner {
    fn algorithm(&self) -> Algorithm {
        self.0
    }
}

pub(super) struct EcVerifier(Algorithm, DecodingKey);

impl EcVerifier {
    pub(super) fn new(algorithm: Algorithm, key: DecodingKey) -> Self {
        Self(algorithm, key)
    }
}

impl Verifier<Vec<u8>> for EcVerifier {
    fn verify(&self, message: &[u8], signature: &Vec<u8>) -> std::result::Result<(), Error> {
        let algorithm = match self.0 {
            Algorithm::ES384 => &sig::ECDSA_P384_SHA384_FIXED,
            _ => &sig::ECDSA_P256_SHA256_FIXED,
        };
        let point = self.1.try_get_as_bytes().map_err(|_| Error::new())?;
        sig::UnparsedPublicKey::new(algorithm, point)
            .verify(message, signature)
            .map_err(|_| Error::new())
    }
}

impl JwtVerifier for EcVerifier {
    fn algorithm(&self) -> Algorithm {
        self.0
    }
}

pub(super) struct EdVerifier(DecodingKey);

impl EdVerifier {
    pub(super) fn new(key: DecodingKey) -> Self {
        Self(key)
    }
}

impl Verifier<Vec<u8>> for EdVerifier {
    fn verify(&self, message: &[u8], signature: &Vec<u8>) -> std::result::Result<(), Error> {
        let point = self.0.try_get_as_bytes().map_err(|_| Error::new())?;
        sig::UnparsedPublicKey::new(&sig::ED25519, point)
            .verify(message, signature)
            .map_err(|_| Error::new())
    }
}

impl JwtVerifier for EdVerifier {
    fn algorithm(&self) -> Algorithm {
        Algorithm::EdDSA
    }
}

pub(super) struct RsaVerifier(Algorithm, DecodingKey);

impl RsaVerifier {
    pub(super) fn new(algorithm: Algorithm, key: DecodingKey) -> Self {
        Self(algorithm, key)
    }
}

impl Verifier<Vec<u8>> for RsaVerifier {
    fn verify(&self, message: &[u8], signature: &Vec<u8>) -> std::result::Result<(), Error> {
        let parameters: &'static sig::RsaParameters = match self.0 {
            Algorithm::RS384 => &sig::RSA_PKCS1_2048_8192_SHA384,
            Algorithm::RS512 => &sig::RSA_PKCS1_2048_8192_SHA512,
            Algorithm::PS256 => &sig::RSA_PSS_2048_8192_SHA256,
            Algorithm::PS384 => &sig::RSA_PSS_2048_8192_SHA384,
            Algorithm::PS512 => &sig::RSA_PSS_2048_8192_SHA512,
            _ => &sig::RSA_PKCS1_2048_8192_SHA256,
        };
        let verified = match self.1.kind() {
            DecodingKeyKind::SecretOrDer(der) => {
                sig::UnparsedPublicKey::new(parameters, der).verify(message, signature)
            }
            DecodingKeyKind::RsaModulusExponent { n, e } => {
                sig::RsaPublicKeyComponents { n, e }.verify(parameters, message, signature)
            }
        };
        verified.map_err(|_| Error::new())
    }
}

impl JwtVerifier for RsaVerifier {
    fn algorithm(&self) -> Algorithm {
        self.0
    }
}
