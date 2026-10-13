use super::signer::unix_now;
use super::*;
use crate::StatusCode;
use std::time::Duration;

const DAY: Duration = Duration::from_secs(86_400);

fn key(byte: u8) -> AppKey {
    AppKey::from_bytes(&[byte; MIN_APP_KEY_BYTES]).unwrap()
}

fn split(url: &str) -> (&str, Option<&str>) {
    match url.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (url, None),
    }
}

#[test]
fn signer_tokens_round_trip_and_reject_purpose_tampering_and_expiry() {
    let signer = Signer::new(key(1));
    let token = signer.sign_token("invite", &(7, "member"), DAY).unwrap();
    assert_eq!(
        signer
            .verify_token::<(u64, String)>("invite", &token)
            .unwrap(),
        (7, "member".to_owned())
    );
    assert_eq!(
        signer.verify_token::<(u64, String)>("reset", &token),
        Err(SignatureError::Invalid)
    );

    let (body, mac) = token.split_once('.').unwrap();
    let forged = format!("{body}A.{mac}");
    assert_eq!(
        signer.verify_token::<(u64, String)>("invite", &forged),
        Err(SignatureError::Invalid)
    );
    assert_eq!(
        signer.verify_token::<(u64, String)>("invite", body),
        Err(SignatureError::Invalid)
    );
    assert_eq!(
        Signer::new(key(2)).verify_token::<(u64, String)>("invite", &token),
        Err(SignatureError::Invalid)
    );

    let expires = unix_now() + DAY.as_secs();
    assert!(signer
        .verify_token_at::<(u64, String)>("invite", &token, expires - 10)
        .is_ok());
    assert_eq!(
        signer.verify_token_at::<(u64, String)>("invite", &token, expires + 10),
        Err(SignatureError::Expired)
    );
    assert!(matches!(
        signer.verify_token::<Vec<String>>("invite", &token),
        Err(SignatureError::Payload(_))
    ));
}

#[test]
fn signer_urls_cover_path_sorted_query_and_expiry() {
    let signer = Signer::new(key(1));
    let url = signer
        .sign_url("/unsubscribe?u=7&list=news", Some(DAY))
        .unwrap();
    assert!(
        url.starts_with("/unsubscribe?u=7&list=news&expires="),
        "{url}"
    );
    let (path, query) = split(&url);
    signer.verify_url(path, query).unwrap();

    let reordered = query
        .unwrap()
        .split('&')
        .rev()
        .collect::<Vec<_>>()
        .join("&");
    signer.verify_url(path, Some(&reordered)).unwrap();
    assert_eq!(
        signer.verify_url("/unsubscribe/", query),
        Err(SignatureError::Invalid)
    );
    let tampered = query.unwrap().replace("u=7", "u=8");
    assert_eq!(
        signer.verify_url(path, Some(&tampered)),
        Err(SignatureError::Invalid)
    );
    let added = format!("{}&admin=1", query.unwrap());
    assert_eq!(
        signer.verify_url(path, Some(&added)),
        Err(SignatureError::Invalid)
    );
    assert_eq!(
        signer.verify_url(path, Some("u=7&list=news")),
        Err(SignatureError::Invalid)
    );

    let expires = unix_now() + DAY.as_secs();
    assert!(signer.verify_url_at(path, query, expires - 10).is_ok());
    assert_eq!(
        signer.verify_url_at(path, query, expires + 10),
        Err(SignatureError::Expired)
    );
    let extended = query.unwrap().replace("expires=", "expires=9");
    assert_eq!(
        signer.verify_url(path, Some(&extended)),
        Err(SignatureError::Invalid)
    );
}

#[test]
fn signer_urls_without_ttl_never_expire_and_keep_percent_encoded_paths() {
    let signer = Signer::new(key(1));
    let url = signer.sign_url("/files/a%20b", None).unwrap();
    assert!(!url.contains("expires="));
    let (path, query) = split(&url);
    assert_eq!(path, "/files/a%20b");
    signer.verify_url_at(path, query, u64::MAX).unwrap();
    assert_eq!(
        signer.verify_url("/files/a b", query),
        Err(SignatureError::Invalid)
    );
}

#[test]
fn signer_refuses_reserved_parameters_and_non_path_input() {
    let signer = Signer::new(key(1));
    for input in [
        "/a?signature=x",
        "/a?expires=1",
        "https://evil.example/a",
        "//evil.example/a",
        "a/b",
        "/a#top",
    ] {
        assert!(
            matches!(
                signer.sign_url(input, None),
                Err(SignatureError::Unsignable(_))
            ),
            "{input}"
        );
    }
}

#[test]
fn signer_uses_the_configured_origin_and_ignores_it_when_verifying() {
    let signer = Signer::new(key(1)).with_base_url("https://app.example.com/");
    let url = signer.sign_url("/download?id=3", None).unwrap();
    let relative = url.strip_prefix("https://app.example.com").unwrap();
    let (path, query) = split(relative);
    assert_eq!(path, "/download");
    signer.verify_url(path, query).unwrap();
}

#[test]
fn signer_rotation_verifies_previous_keys_and_signs_with_the_current_key() {
    let old = Signer::new(key(1));
    let token = old.sign_token("invite", &1, DAY).unwrap();
    let url = old.sign_url("/a?b=c", None).unwrap();
    let rotated = Signer::new(key(2)).with_previous(key(1));
    assert_eq!(rotated.verify_token::<u8>("invite", &token).unwrap(), 1);
    let (path, query) = split(&url);
    rotated.verify_url(path, query).unwrap();
    let fresh = rotated.sign_token("invite", &2, DAY).unwrap();
    assert_eq!(
        old.verify_token::<u8>("invite", &fresh),
        Err(SignatureError::Invalid)
    );
    assert_eq!(
        Signer::new(key(3)).verify_token::<u8>("invite", &token),
        Err(SignatureError::Invalid)
    );
}

#[test]
fn signature_failures_are_forbidden_without_saying_why() {
    for error in [
        SignatureError::Invalid,
        SignatureError::Expired,
        SignatureError::Payload("x".into()),
    ] {
        let rejected = AppErr::from(error);
        assert_eq!(rejected.status(), StatusCode::FORBIDDEN);
        assert_eq!(rejected.code(), Some("invalid_signature"));
    }
    let internal = AppErr::from(SignatureError::Unsignable("x".into()));
    assert_eq!(internal.status(), StatusCode::INTERNAL_SERVER_ERROR);
}
