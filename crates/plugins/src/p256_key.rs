use aws_lc_rs::agreement::{ECDH_P256, PrivateKey};
use zeroize::Zeroizing;

/// RFC 5958 v1 + RFC 5915 P-256 PKCS#8 DER 前缀（紧接 32 字节原始私钥）。
const P256_PKCS8_PREFIX: [u8; 36] = [
    0x30, 0x81, 0x87, 0x02, 0x01, 0x00, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02,
    0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x04, 0x6d, 0x30, 0x6b, 0x02,
    0x01, 0x01, 0x04, 0x20,
];
/// 32 字节私钥之后的 `[1] BIT STRING publicKey` 头（紧接 65 字节未压缩公钥）。
const P256_PKCS8_PUBLIC_TAG: [u8; 5] = [0xa1, 0x44, 0x03, 0x42, 0x00];

pub(crate) fn derive_public_key(private_key: &[u8; 32]) -> Option<[u8; 65]> {
    PrivateKey::from_private_key(&ECDH_P256, private_key)
        .ok()?
        .compute_public_key()
        .ok()?
        .as_ref()
        .try_into()
        .ok()
}

pub(crate) fn pkcs8(private_key: &[u8; 32]) -> Option<Zeroizing<[u8; 138]>> {
    let public_key = derive_public_key(private_key)?;
    let mut doc = Zeroizing::new([0u8; 138]);
    doc[..36].copy_from_slice(&P256_PKCS8_PREFIX);
    doc[36..68].copy_from_slice(private_key);
    doc[68..73].copy_from_slice(&P256_PKCS8_PUBLIC_TAG);
    doc[73..138].copy_from_slice(&public_key);
    Some(doc)
}
