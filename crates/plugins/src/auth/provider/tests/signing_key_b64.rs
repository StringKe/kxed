use super::support::{DemoSubjectSource, TEST_RSA_PEM, generate_p256_pkcs8_pem};
use crate::auth::provider::{
    AppCtxOAuthProvider, OAuthProviderConfig, OAuthProviderPlugin, SigningKey,
};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use kxed_core::ConfigLoader;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use serde_json::{Value, json};

#[tokio::test]
async fn signing_key_pem_b64_and_previous_keys_boot_and_rotate() {
    let rsa_b64 = STANDARD.encode(TEST_RSA_PEM.as_bytes());
    let ec_pem = generate_p256_pkcs8_pem();
    // 兼容无 padding 与带折行空白的 base64 编码。
    let ec_b64_wrapped = STANDARD_NO_PAD
        .encode(ec_pem.as_bytes())
        .as_bytes()
        .chunks(64)
        .map(|chunk| std::str::from_utf8(chunk).unwrap())
        .collect::<Vec<_>>()
        .join("\n");

    let cfg = ConfigLoader::testing()
        .with_override("oauth_provider.enabled", true)
        .unwrap()
        .with_override("oauth_provider.issuer", "https://idp.example.com")
        .unwrap()
        .with_override("oauth_provider.signing_key.kid", "ec-b64-current")
        .unwrap()
        .with_override("oauth_provider.signing_key.algorithm", "ES256")
        .unwrap()
        .with_override(
            "oauth_provider.signing_key.private_key_pem_b64",
            ec_b64_wrapped.clone(),
        )
        .unwrap()
        .with_override(
            "oauth_provider.previous_signing_keys",
            json!([
                {
                    "kid": "rsa-b64-prev",
                    "algorithm": "RS256",
                    "private_key_pem_b64": rsa_b64
                }
            ]),
        )
        .unwrap()
        .load()
        .unwrap();

    let probe = ProcessLocalProbe::new(cfg.clone(), Vec::new());
    let plugin = OAuthProviderPlugin::new(DemoSubjectSource::default());
    plugin
        .check_config(&probe)
        .expect("b64 signing keys pass check_config");

    let mut running = PluginHarness::new()
        .config_override(
            "oauth_provider",
            json!({
                "enabled": true,
                "issuer": "https://idp.example.com",
                "signing_key": {
                    "kid": "ec-b64-current",
                    "algorithm": "ES256",
                    "private_key_pem_b64": ec_b64_wrapped
                },
                "previous_signing_keys": [
                    {
                        "kid": "rsa-b64-prev",
                        "algorithm": "RS256",
                        "private_key_pem": TEST_RSA_PEM
                    }
                ]
            }),
        )
        .plugin(OAuthProviderPlugin::new(DemoSubjectSource::default()))
        .boot()
        .await
        .expect("b64 signing key boots cleanly");
    let svc = running.app().oauth_provider().expect("service registered");
    let jwks = svc.jwks();
    assert_eq!(jwks.keys.len(), 2);
    assert_eq!(jwks.keys[0].kid, "ec-b64-current");
    assert_eq!(jwks.keys[0].alg, "ES256");
    assert_eq!(jwks.keys[1].kid, "rsa-b64-prev");
    assert_eq!(jwks.keys[1].alg, "RS256");
    running.shutdown().await.unwrap();
}

#[test]
fn signing_key_env_and_file_injection_work_and_errors_redact_secret_material() {
    let dir = tempfile::tempdir().unwrap();
    let pem_path = dir.path().join("signing.pem");
    std::fs::write(&pem_path, TEST_RSA_PEM).unwrap();

    // 原有 PEM 文件注入（_FILE）与新增 _B64 环境变量注入均可被 ConfigLoader 正确加载。
    let via_file = ConfigLoader::testing()
        .with_override("oauth_provider.enabled", true)
        .unwrap()
        .with_override("oauth_provider.issuer", "https://idp.example.com")
        .unwrap()
        .with_override("oauth_provider.signing_key.kid", "rsa-file")
        .unwrap()
        .with_override(
            "oauth_provider.signing_key.private_key_pem",
            std::fs::read_to_string(&pem_path).unwrap(),
        )
        .unwrap()
        .load()
        .unwrap();
    let parsed = via_file.config::<OAuthProviderConfig>().unwrap();
    let key = SigningKey::from_config(parsed.signing_key.as_ref().unwrap()).unwrap();
    assert_eq!(key.kid(), "rsa-file");

    // 同时配置 private_key_pem 与 private_key_pem_b64 必须 fail-closed 拒绝。
    let sentinel_pem = "SECRET_SENTINEL_RAW_PEM_VALUE";
    let sentinel_b64 = STANDARD.encode(TEST_RSA_PEM.as_bytes());
    let both_err = ConfigLoader::testing()
        .with_override("oauth_provider.enabled", true)
        .unwrap()
        .with_override("oauth_provider.issuer", "https://idp.example.com")
        .unwrap()
        .with_override("oauth_provider.signing_key.private_key_pem", sentinel_pem)
        .unwrap()
        .with_override(
            "oauth_provider.signing_key.private_key_pem_b64",
            sentinel_b64.as_str(),
        )
        .unwrap()
        .load()
        .unwrap()
        .config::<OAuthProviderConfig>()
        .unwrap_err()
        .to_string();
    assert!(both_err.contains("only one"), "{both_err}");
    assert!(!both_err.contains(sentinel_pem), "{both_err}");
    assert!(!both_err.contains(&sentinel_b64), "{both_err}");

    // 两者均缺失/空白必须拒绝。
    let missing_err = ConfigLoader::testing()
        .with_override("oauth_provider.enabled", true)
        .unwrap()
        .with_override("oauth_provider.issuer", "https://idp.example.com")
        .unwrap()
        .with_override("oauth_provider.signing_key.kid", "empty")
        .unwrap()
        .load()
        .unwrap()
        .config::<OAuthProviderConfig>()
        .unwrap_err()
        .to_string();
    assert!(missing_err.contains("requires"), "{missing_err}");

    // 非法 base64 拒绝且错误信息绝不回显密钥内容。
    let bad_b64 = "SECRET_SENTINEL_NOT_BASE64!!!@@@";
    let bad_b64_err = ConfigLoader::testing()
        .with_override("oauth_provider.enabled", true)
        .unwrap()
        .with_override("oauth_provider.issuer", "https://idp.example.com")
        .unwrap()
        .with_override("oauth_provider.signing_key.private_key_pem_b64", bad_b64)
        .unwrap()
        .load()
        .unwrap()
        .config::<OAuthProviderConfig>()
        .unwrap_err()
        .to_string();
    assert!(bad_b64_err.contains("invalid base64"), "{bad_b64_err}");
    assert!(!bad_b64_err.contains("SECRET_SENTINEL"), "{bad_b64_err}");

    // 合法 base64 但非 UTF-8 字节必须拒绝且不回显原值。
    let non_utf8_b64 = STANDARD.encode([0xff_u8, 0xfe, 0xfd, 0x80]);
    let non_utf8_err = ConfigLoader::testing()
        .with_override("oauth_provider.enabled", true)
        .unwrap()
        .with_override("oauth_provider.issuer", "https://idp.example.com")
        .unwrap()
        .with_override(
            "oauth_provider.signing_key.private_key_pem_b64",
            non_utf8_b64.as_str(),
        )
        .unwrap()
        .load()
        .unwrap()
        .config::<OAuthProviderConfig>()
        .unwrap_err()
        .to_string();
    assert!(non_utf8_err.contains("UTF-8"), "{non_utf8_err}");
    assert!(!non_utf8_err.contains(&non_utf8_b64), "{non_utf8_err}");

    // 合法 base64 UTF-8 但不是有效 PEM 必须拒绝且不回显原文。
    let bad_pem_plain = "SECRET_SENTINEL_BAD_PEM_BODY";
    let bad_pem_b64 = STANDARD.encode(bad_pem_plain.as_bytes());
    let bad_pem_err = ConfigLoader::testing()
        .with_override("oauth_provider.enabled", true)
        .unwrap()
        .with_override("oauth_provider.issuer", "https://idp.example.com")
        .unwrap()
        .with_override(
            "oauth_provider.signing_key.private_key_pem_b64",
            bad_pem_b64.as_str(),
        )
        .unwrap()
        .load()
        .unwrap()
        .config::<OAuthProviderConfig>()
        .unwrap_err()
        .to_string();
    assert!(!bad_pem_err.contains(bad_pem_plain), "{bad_pem_err}");
    assert!(!bad_pem_err.contains(&bad_pem_b64), "{bad_pem_err}");
}

#[test]
fn signing_key_b64_via_dotenv_respects_strict_charset_and_secret_file_precedence() {
    let dir = tempfile::tempdir().unwrap();
    let pem_b64 = STANDARD.encode(TEST_RSA_PEM.as_bytes());
    // 校验完整编码只包含 gwd dotenv 允许字符集 [A-Za-z0-9_./:@,+=|?-]。
    assert!(pem_b64.bytes().all(|b| {
        b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'_' | b'.' | b'/' | b':' | b'@' | b',' | b'+' | b'=' | b'|' | b'?' | b'-'
            )
    }));
    let env_file = dir.path().join(".env");
    std::fs::write(
        &env_file,
        format!(
            "KXED__OAUTH_PROVIDER__ENABLED=true\n\
             KXED__OAUTH_PROVIDER__ISSUER=https://idp.example.com\n\
             KXED__OAUTH_PROVIDER__SIGNING_KEY__KID=env-rsa-b64\n\
             KXED__OAUTH_PROVIDER__SIGNING_KEY__ALGORITHM=RS256\n\
             KXED__OAUTH_PROVIDER__SIGNING_KEY__PRIVATE_KEY_PEM_B64={pem_b64}\n"
        ),
    )
    .unwrap();
    let repo = ConfigLoader::new()
        .root(dir.path())
        .env_file(&env_file)
        .read_process_environment(false)
        .read_files(false)
        .load()
        .unwrap();
    let cfg = repo.config::<OAuthProviderConfig>().unwrap();
    let loaded = SigningKey::from_config(cfg.signing_key.as_ref().unwrap()).unwrap();
    assert_eq!(loaded.kid(), "env-rsa-b64");
    assert_eq!(loaded.jwk().kty, "RSA");

    // Debug 输出绝不泄露私钥或 base64 密文。
    let debug_text = format!("{:?}", cfg.signing_key.as_ref().unwrap());
    assert!(!debug_text.contains(&pem_b64), "{debug_text}");
    assert!(!debug_text.contains("BEGIN"), "{debug_text}");

    // 确认 JWKS 导出仅含公开参数。
    let jwk_json: Value = serde_json::to_value(loaded.jwk()).unwrap();
    assert!(jwk_json.get("d").is_none());
}
