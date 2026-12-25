use crate::session::cookie_keys::CookieSessionKeys;
use crate::session::store::cookie::cipher::{CookiePayload, CookieSessionCipher};
use kxed_core::crypto::AppKey;
use std::collections::HashMap;
use tower_sessions_core::session::Id;

/// INV-27 有界验证：`CookieSessionCipher` 域隔离、过期边界（`exp <= now_unix` 拒绝）与密钥轮换重签标志。
#[test]
fn inv27_bmc_cookie_cipher_domain_separation_and_expiry_boundary() {
    let old_bytes: [u8; 64] = core::array::from_fn(|i| (i as u8).wrapping_mul(7).wrapping_add(3));
    let new_bytes: [u8; 64] = core::array::from_fn(|i| (i as u8).wrapping_mul(13).wrapping_add(9));
    let old_key = AppKey::from_bytes(&old_bytes).unwrap();
    let new_key = AppKey::from_bytes(&new_bytes).unwrap();

    let old_cipher = CookieSessionCipher::new(CookieSessionKeys {
        current: old_key.clone(),
        previous: Vec::new(),
    });
    let rotated_cipher = CookieSessionCipher::new(CookieSessionKeys {
        current: new_key,
        previous: vec![old_key],
    });

    let payload = CookiePayload::new(Id::default(), 1_000, 900, HashMap::new());
    let old_token = old_cipher.seal("sid_a", &payload, 2_048).unwrap();
    let new_token = rotated_cipher.seal("sid_a", &payload, 2_048).unwrap();

    // 跨 Cookie 名称解封必须失败（AAD 绑定 cookie_name）。
    assert!(rotated_cipher.unseal("sid_b", &new_token, 950).is_none());
    assert!(rotated_cipher.unseal("sid_b", &old_token, 950).is_none());

    // 过期边界：exp == now_unix 与 exp < now_unix 一律拒绝，exp == now_unix + 1 放行。
    assert!(rotated_cipher.unseal("sid_a", &new_token, 1_000).is_none());
    assert!(rotated_cipher.unseal("sid_a", &new_token, 1_001).is_none());

    let fresh = rotated_cipher.unseal("sid_a", &new_token, 999).unwrap();
    assert!(!fresh.reissue);

    let rotated = rotated_cipher.unseal("sid_a", &old_token, 999).unwrap();
    assert!(rotated.reissue);
    assert_eq!(rotated.payload.exp, 1_000);
}
