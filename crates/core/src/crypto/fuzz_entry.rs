//! fuzz target `app_signed_token` 的入口，首字节选被测的解码面：`1` 是 `path?query`，`2` 是 `decrypt` 的密文，
//! `3` 与 `4` 是 `name`、`0` 字节与 private、signed cookie 的值，其余是 `purpose`、`0` 字节与 token。
//! `webhook_signature` 的入口是 [`webhook`]：时间戳头、`0` 字节、签名头、`0` 字节、原始 body。

use super::cookies::{opened_value, sealed_value, signed_value, verified_value};
use super::key::Keyring;
use super::{AppKey, Crypto, Signer, Webhook, WEBHOOK_TOLERANCE};
use axum::http::{HeaderMap, HeaderValue};
use std::time::Duration;

const FUZZ_KEY: [u8; 64] = [7; 64];
const URL: u8 = 1;
const CIPHERTEXT: u8 = 2;
const PRIVATE_COOKIE: u8 = 3;
const SIGNED_COOKIE: u8 = 4;

fn key() -> AppKey {
    AppKey::from_bytes(&FUZZ_KEY).expect("fixed fuzz key")
}

/// 验过或解开的输入用同一把 key 再签、再加密一次必须得回同一个内容；其余输入只要求不 panic。
pub fn signed_token(data: &[u8]) -> bool {
    match data.split_first() {
        Some((&URL, rest)) => text(rest).is_some_and(url),
        Some((&CIPHERTEXT, rest)) => text(rest).is_some_and(ciphertext),
        Some((&PRIVATE_COOKIE, rest)) => named(rest).is_some_and(private_cookie),
        Some((&SIGNED_COOKIE, rest)) => named(rest).is_some_and(signed_cookie),
        _ => named(data).is_some_and(token),
    }
}

fn text(data: &[u8]) -> Option<&str> {
    std::str::from_utf8(data).ok()
}

/// `name`、`0` 字节、`value`。
fn named(data: &[u8]) -> Option<(&str, &str)> {
    let mut parts = data.splitn(2, |byte| *byte == 0);
    Some((text(parts.next()?)?, text(parts.next()?)?))
}

fn url(url: &str) -> bool {
    let (path, query) = match url.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (url, None),
    };
    Signer::new(key()).verify_url(path, query).is_ok()
}

fn token((purpose, token): (&str, &str)) -> bool {
    let signer = Signer::new(key());
    let Ok(payload) = signer.verify_token::<serde_json::Value>(purpose, token) else {
        return false;
    };
    let reissued = signer
        .sign_token(purpose, &payload, Duration::from_secs(3_600))
        .expect("a verified payload signs again");
    let reopened = signer.verify_token::<serde_json::Value>(purpose, &reissued);
    assert_eq!(reopened.ok(), Some(payload));
    true
}

fn ciphertext(token: &str) -> bool {
    let crypto = Crypto::new(key());
    let _ = crypto.decrypt_string(token);
    let _ = crypto.decrypt_json::<serde_json::Value>(token);
    let Ok(plaintext) = crypto.decrypt(token) else {
        return false;
    };
    let again = crypto
        .encrypt(&plaintext)
        .expect("a decrypted payload encrypts again");
    assert_eq!(crypto.decrypt(&again).ok(), Some(plaintext));
    true
}

/// 固定的判定时刻，种子里的到期时刻在它之后，输入是否过期不随运行日期变化。
const FUZZ_NOW: u64 = 1_800_000_000;

fn private_cookie((name, raw): (&str, &str)) -> bool {
    let keys = Keyring::new(key(), None);
    let Some(value) = opened_value(&keys, name, raw, FUZZ_NOW) else {
        return false;
    };
    let again = sealed_value(&keys, name, &value, 0).expect("an opened cookie seals again");
    assert_eq!(opened_value(&keys, name, &again, FUZZ_NOW), Some(value));
    true
}

fn signed_cookie((name, raw): (&str, &str)) -> bool {
    let keys = Keyring::new(key(), None);
    let Some(value) = verified_value(&keys, name, raw, FUZZ_NOW) else {
        return false;
    };
    let again = signed_value(&keys, name, &value, 0);
    assert_eq!(verified_value(&keys, name, &again, FUZZ_NOW), Some(value));
    true
}

fn prefixed(prefix: u8, parts: &[&str]) -> Vec<u8> {
    let mut seed = vec![prefix];
    seed.extend_from_slice(parts.join("\0").as_bytes());
    seed
}

/// 合法种子：每个解码面各一个能通过校验的输入。
pub fn seeds() -> Vec<Vec<u8>> {
    let signer = Signer::new(key());
    let keys = Keyring::new(key(), None);
    let century = Duration::from_secs(100 * 365 * 24 * 3_600);
    let token = signer
        .sign_token(
            "invite",
            &serde_json::json!({"team": 7, "role": "member"}),
            century,
        )
        .expect("seed token");
    let url = signer
        .sign_url("/unsubscribe?u=7&list=news", None)
        .expect("seed url");
    let encrypted = Crypto::new(key())
        .encrypt_json(&serde_json::json!({"card": "4242"}))
        .expect("seed ciphertext");
    let private =
        sealed_value(&keys, "cart", "sku-7", FUZZ_NOW + 3_600).expect("seed private cookie");
    let signed = signed_value(&keys, "seen", "yes", 0);
    vec![
        format!("invite\0{token}").into_bytes(),
        prefixed(URL, &[&url]),
        prefixed(CIPHERTEXT, &[&encrypted]),
        prefixed(PRIVATE_COOKIE, &["cart", &private]),
        prefixed(SIGNED_COOKIE, &["seen", &signed]),
    ]
}

const WEBHOOK_SECRET: &str = "fuzz webhook secret";

/// 验过的输入时间戳必须在窗口内，用同一时间戳重签后得到的头必须再验过；其余输入只要求不 panic。
pub fn webhook(data: &[u8]) -> bool {
    let mut parts = data.splitn(3, |byte| *byte == 0);
    let (Some(timestamp), Some(signature), Some(body)) = (parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let (Ok(timestamp), Ok(signature)) = (
        HeaderValue::from_bytes(timestamp),
        HeaderValue::from_bytes(signature),
    ) else {
        return false;
    };
    let mut headers = HeaderMap::new();
    headers.insert("webhook-timestamp", timestamp);
    headers.insert("webhook-signature", signature);
    let webhook = Webhook::new(WEBHOOK_SECRET);
    if webhook.verify_at(&headers, body, FUZZ_NOW).is_err() {
        return false;
    }
    let issued: u64 = headers["webhook-timestamp"]
        .to_str()
        .ok()
        .and_then(|text| text.parse().ok())
        .expect("a verified timestamp is decimal");
    assert!(issued.abs_diff(FUZZ_NOW) <= WEBHOOK_TOLERANCE.as_secs());
    let again = webhook.sign_at(body, issued);
    assert_eq!(webhook.verify_at(&again, body, FUZZ_NOW), Ok(()));
    true
}

/// 合法种子：JSON body 与空 body 各一个。
pub fn webhook_seeds() -> Vec<Vec<u8>> {
    let webhook = Webhook::new(WEBHOOK_SECRET);
    [&br#"{"id":"evt_1","type":"invoice.paid"}"#[..], b""]
        .into_iter()
        .map(|body| {
            let headers = webhook.sign_at(body, FUZZ_NOW);
            let mut seed = headers["webhook-timestamp"].as_bytes().to_vec();
            seed.push(0);
            seed.extend_from_slice(headers["webhook-signature"].as_bytes());
            seed.push(0);
            seed.extend_from_slice(body);
            seed
        })
        .collect()
}

#[cfg(test)]
mod tests {
    /// 每个种子都走到各自解码面的成功分支，变异从合法输入出发。
    #[test]
    fn every_seed_is_accepted_by_its_decoder() {
        let seeds = super::seeds();
        assert_eq!(seeds.len(), 5);
        for seed in seeds {
            assert!(super::signed_token(&seed), "{seed:?}");
        }
        assert!(!super::signed_token(b"\x02not a ciphertext"));
        assert!(!super::signed_token(b"\x03cart\0tampered"));
    }

    #[test]
    fn every_webhook_seed_verifies_and_a_changed_body_does_not() {
        let seeds = super::webhook_seeds();
        assert_eq!(seeds.len(), 2);
        for seed in &seeds {
            assert!(super::webhook(seed), "{seed:?}");
        }
        let mut tampered = seeds[0].clone();
        tampered.push(b' ');
        assert!(!super::webhook(&tampered));
        assert!(!super::webhook(b"no separators"));
    }
}
