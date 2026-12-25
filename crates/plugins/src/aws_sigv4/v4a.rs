//! SigV4A：多区域签名，ECDSA P-256 私钥由访问密钥按 NIST SP 800-108 计数器模式派生，区域集放在 `x-amz-region-set`。

use super::sign::{Canonical, canonicalize};
use super::{AwsCredentials, AwsSigV4Error, AwsSigV4Headers, AwsSigV4Options, AwsSigV4Request};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair};
use kxed_utils::crypto::{hmac_sha256, sha256_hex};
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

const ALGORITHM: &str = "AWS4-ECDSA-P256-SHA256";
/// P-256 阶 N 减 2，大端。
const N_MINUS_2: [u8; 32] = [
    0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xbc, 0xe6, 0xfa, 0xad, 0xa7, 0x17, 0x9e, 0x84, 0xf3, 0xb9, 0xca, 0xc2, 0xfc, 0x63, 0x25, 0x4f,
];

/// 固定凭据、服务与区域集的 SigV4A 签名器；私钥在构造时派生一次。
pub struct AwsSigV4aSigner {
    credentials: AwsCredentials,
    service: String,
    region_set: String,
    options: AwsSigV4Options,
    key: EcdsaKeyPair,
}

impl AwsSigV4aSigner {
    /// `region_set` 如 `*`（全部区域）或 `us-east-1,us-west-2`。
    pub fn new(
        credentials: AwsCredentials,
        service: impl Into<String>,
        region_set: impl Into<String>,
    ) -> Result<Self, AwsSigV4Error> {
        let scalar =
            derive_private_key(credentials.access_key_id(), credentials.secret_access_key());
        let pkcs8 = crate::p256_key::pkcs8(&scalar)
            .ok_or_else(|| AwsSigV4Error::Credentials("SigV4A key derivation failed".into()))?;
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref())
            .map_err(|_| AwsSigV4Error::Credentials("SigV4A key derivation failed".into()))?;
        Ok(Self {
            credentials,
            service: service.into(),
            region_set: region_set.into(),
            options: AwsSigV4Options::default(),
            key,
        })
    }

    pub fn with_options(mut self, options: AwsSigV4Options) -> Self {
        self.options = options;
        self
    }

    /// 在指定时刻签名。
    pub fn sign_at(
        &self,
        request: &AwsSigV4Request<'_>,
        unix_secs: i64,
    ) -> Result<AwsSigV4Headers, AwsSigV4Error> {
        let Canonical {
            canonical_request,
            signed_headers,
            date_stamp,
            amz_date,
            content_sha256,
            security_token,
        } = canonicalize(
            request,
            &self.service,
            &self.credentials,
            unix_secs,
            self.options,
            &[("x-amz-region-set", &self.region_set)],
        )?;
        let credential_scope = format!("{date_stamp}/{}/aws4_request", self.service);
        let string_to_sign = format!(
            "{ALGORITHM}\n{amz_date}\n{credential_scope}\n{}",
            sha256_hex(canonical_request.as_bytes())
        );
        let signature = self
            .key
            .sign(&SystemRandom::new(), string_to_sign.as_bytes())
            .map_err(|_| AwsSigV4Error::Credentials("SigV4A signing failed".into()))?;
        let signature = const_hex::encode(signature.as_ref());
        let authorization = format!(
            "{ALGORITHM} Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
            self.credentials.access_key_id()
        );
        Ok(AwsSigV4Headers {
            authorization,
            amz_date,
            content_sha256,
            security_token,
            signed_headers,
            signature,
            region_set: Some(self.region_set.clone()),
            content_sha256_header: self.options.content_sha256_header,
        })
    }

    /// 构造已签名的 `reqwest` 请求，用法同 [`super::AwsSigner::request`]。
    pub fn request(
        &self,
        client: &reqwest::Client,
        method: reqwest::Method,
        url: &str,
        headers: &[(&str, &str)],
        body: Vec<u8>,
    ) -> Result<reqwest::RequestBuilder, AwsSigV4Error> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let signed = self.sign_at(
            &AwsSigV4Request {
                method: method.as_str(),
                url,
                headers,
                body: super::AwsSigV4Body::Bytes(&body),
            },
            now,
        )?;
        let mut builder = client.request(method, url);
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        for (name, value) in signed.header_pairs() {
            builder = builder.header(name, value);
        }
        if !body.is_empty() {
            builder = builder.body(body);
        }
        Ok(builder)
    }
}

impl std::fmt::Debug for AwsSigV4aSigner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AwsSigV4aSigner")
            .field("service", &self.service)
            .field("region_set", &self.region_set)
            .finish_non_exhaustive()
    }
}

/// 与 AWS SDK 相同的派生：输入密钥 `AWS4A` + secret，固定信息 `算法名 || 0x00 || access_key || counter || 256`，取首个不大于 N-2 的候选再加一。
fn derive_private_key(access_key: &str, secret: &str) -> Zeroizing<[u8; 32]> {
    let input_key = Zeroizing::new(format!("AWS4A{secret}").into_bytes());
    let mut counter: u8 = 1;
    loop {
        let mut message = Zeroizing::new(Vec::with_capacity(
            4 + ALGORITHM.len() + access_key.len() + 6,
        ));
        message.extend_from_slice(&1u32.to_be_bytes());
        message.extend_from_slice(ALGORITHM.as_bytes());
        message.push(0);
        message.extend_from_slice(access_key.as_bytes());
        message.push(counter);
        message.extend_from_slice(&256u32.to_be_bytes());
        let candidate = Zeroizing::new(hmac_sha256(&input_key, &message));
        let mut k0 = Zeroizing::new([0u8; 32]);
        k0.copy_from_slice(&candidate[..32]);
        if k0.as_slice() <= N_MINUS_2.as_slice() {
            add_one(&mut k0);
            return k0;
        }
        counter = counter
            .checked_add(1)
            .expect("SigV4A counter never reaches 255");
    }
}

fn add_one(value: &mut [u8; 32]) {
    for byte in value.iter_mut().rev() {
        let (next, carry) = byte.overflowing_add(1);
        *byte = next;
        if !carry {
            return;
        }
    }
}
