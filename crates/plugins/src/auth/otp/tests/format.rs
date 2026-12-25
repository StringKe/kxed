use crate::auth::otp::format::{hash_code, storage_key, verify_code_hash};
use crate::auth::otp::{
    ALPHANUMERIC_UPPER_ALPHABET, MAX_CODE_LEN, MAX_TOKEN_BYTES, MIN_CODE_LEN, MIN_TOKEN_BYTES,
    OtpError, OtpFormat,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

#[test]
fn numeric_format_generates_digits_with_requested_length() {
    let default_fmt = OtpFormat::default();
    assert_eq!(default_fmt, OtpFormat::numeric(6));

    for len in [MIN_CODE_LEN, 6, 8, MAX_CODE_LEN] {
        let code = OtpFormat::numeric(len).generate().unwrap();
        assert_eq!(code.len(), len);
        assert!(code.bytes().all(|byte| byte.is_ascii_digit()));
    }
}

#[test]
fn alphanumeric_upper_excludes_ambiguous_characters() {
    let forbidden = ['0', 'O', '1', 'I', 'L'];
    assert_eq!(ALPHANUMERIC_UPPER_ALPHABET.len(), 31);
    for _ in 0..64 {
        let code = OtpFormat::alphanumeric_upper(24).generate().unwrap();
        assert_eq!(code.len(), 24);
        assert!(
            code.chars()
                .all(|ch| ALPHANUMERIC_UPPER_ALPHABET.contains(ch))
        );
        for bad in forbidden {
            assert!(!code.contains(bad), "ambiguous char {bad} appeared");
        }
    }
}

#[test]
fn alphanumeric_format_generates_ascii_letters_and_digits() {
    let code = OtpFormat::alphanumeric(64).generate().unwrap();
    assert_eq!(code.len(), 64);
    assert!(code.bytes().all(|byte| byte.is_ascii_alphanumeric()));
}

#[test]
fn custom_format_validates_alphabet_and_length_bounds() {
    let code = OtpFormat::custom("XYZ789", 12).generate().unwrap();
    assert_eq!(code.len(), 12);
    assert!(code.chars().all(|ch| "XYZ789".contains(ch)));

    let invalid_cases = [
        OtpFormat::numeric(MIN_CODE_LEN - 1),
        OtpFormat::numeric(MAX_CODE_LEN + 1),
        OtpFormat::alphanumeric_upper(3),
        OtpFormat::alphanumeric(129),
        OtpFormat::custom("A", 6),
        OtpFormat::custom("AAB", 6),
        OtpFormat::custom("AB C", 6),
        OtpFormat::custom("AB\nC", 6),
        OtpFormat::custom("甲乙丙", 6),
        OtpFormat::url_token(MIN_TOKEN_BYTES - 1),
        OtpFormat::url_token(MAX_TOKEN_BYTES + 1),
    ];
    for format in invalid_cases {
        assert!(
            matches!(format.validate(), Err(OtpError::InvalidFormat { .. })),
            "expected InvalidFormat for {format:?}"
        );
    }
}

#[test]
fn url_token_format_encodes_unpadded_base64url_and_disallows_case_folding() {
    let format = OtpFormat::url_token(32);
    assert!(!format.allows_case_insensitive());

    let token = format.generate().unwrap();
    assert!(!token.contains('='));
    let decoded = URL_SAFE_NO_PAD.decode(&token).unwrap();
    assert_eq!(decoded.len(), 32);

    let min_token = OtpFormat::url_token(MIN_TOKEN_BYTES).generate().unwrap();
    assert_eq!(
        URL_SAFE_NO_PAD.decode(&min_token).unwrap().len(),
        MIN_TOKEN_BYTES
    );

    let max_token = OtpFormat::url_token(MAX_TOKEN_BYTES).generate().unwrap();
    assert_eq!(
        URL_SAFE_NO_PAD.decode(&max_token).unwrap().len(),
        MAX_TOKEN_BYTES
    );
}

#[test]
fn rejection_sampling_eliminates_modulo_bias_on_94_char_alphabet() {
    // 94 个可见 ASCII 字符下，若存在 `u8 % 94` 模偏差，前 68 个字符出现频率将是后 26 个字符的 1.5 倍（差 50%）。
    let alphabet: String = (0x21_u8..=0x7e_u8).map(char::from).collect();
    assert_eq!(alphabet.len(), 94);
    let format = OtpFormat::custom(alphabet.clone(), 100);
    let mut counts = [0_usize; 94];

    for _ in 0..940 {
        let sample = format.generate().unwrap();
        for byte in sample.bytes() {
            counts[usize::from(byte - 0x21)] += 1;
        }
    }

    let first_bucket_avg = counts[..68].iter().sum::<usize>() as f64 / 68.0;
    let tail_bucket_avg = counts[68..].iter().sum::<usize>() as f64 / 26.0;
    let ratio = first_bucket_avg / tail_bucket_avg;
    assert!(
        (0.92..=1.08).contains(&ratio),
        "unexpected bucket ratio {ratio:.4} (first={first_bucket_avg:.1}, tail={tail_bucket_avg:.1})"
    );
}

#[test]
fn hash_code_binds_purpose_target_salt_and_case_sensitivity() {
    let salt = "0123456789abcdef0123456789abcdef";
    let sensitive_hash = hash_code("login", "alice@example.com", salt, "Ab3K9P", false);
    assert!(verify_code_hash(
        &sensitive_hash,
        "login",
        "alice@example.com",
        salt,
        "Ab3K9P",
        false
    ));
    assert!(!verify_code_hash(
        &sensitive_hash,
        "login",
        "alice@example.com",
        salt,
        "ab3k9p",
        false
    ));
    assert!(!verify_code_hash(
        &sensitive_hash,
        "withdraw",
        "alice@example.com",
        salt,
        "Ab3K9P",
        false
    ));
    assert!(!verify_code_hash(
        &sensitive_hash,
        "login",
        "bob@example.com",
        salt,
        "Ab3K9P",
        false
    ));

    let insensitive_hash = hash_code("login", "alice@example.com", salt, "AB3K9P", true);
    assert!(verify_code_hash(
        &insensitive_hash,
        "login",
        "alice@example.com",
        salt,
        "ab3k9p",
        true
    ));
    assert_ne!(
        storage_key("login", "alice@example.com"),
        storage_key("withdraw", "alice@example.com")
    );
}
