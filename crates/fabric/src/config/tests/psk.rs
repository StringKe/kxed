use super::*;
use kxed_core::ExposeSecret;

const PRIMARY: &str = "rotation-primary-secret-0123456789ab";
const ACCEPT: &str = "rotation-accept-secret-0123456789abc";

fn with(psk: Option<&str>, accept: Option<&str>) -> Result<FabricConfig, ConfigError> {
    let (psk, accept) = (psk.map(str::to_string), accept.map(str::to_string));
    FabricConfig::from_vars(move |key| match key {
        "PSK" => psk.clone(),
        "PSK_ACCEPT" => accept.clone(),
        _ => None,
    })
}

#[test]
fn an_accept_key_is_kept_next_to_the_primary_key() {
    let psk = with(Some(PRIMARY), Some(ACCEPT)).unwrap().psk.unwrap();
    assert_eq!(psk.primary.expose_secret(), PRIMARY);
    assert_eq!(psk.accept.unwrap().expose_secret(), ACCEPT);
    let psk = FabricConfig::from_vars(|key| match key {
        "FABRIC_PSK" => Some(PRIMARY.to_string()),
        "FABRIC_PSK_ACCEPT" => Some(ACCEPT.to_string()),
        _ => None,
    })
    .unwrap()
    .psk
    .unwrap();
    assert_eq!(psk.accept.unwrap().expose_secret(), ACCEPT);
}

/// accept 钥没有 primary、过短、为空或与 primary 是同一把钥都 fail-closed，错误不回显密钥。
#[test]
fn an_invalid_accept_key_fails_closed_without_echoing_it() {
    let short = "s".repeat(MIN_PSK_BYTES - 1);
    let cases = [
        (None, ACCEPT, "fabric.psk_accept requires fabric.psk"),
        (
            Some(PRIMARY),
            short.as_str(),
            "fabric.psk_accept must be at least 32 bytes",
        ),
        (Some(PRIMARY), "  ", "fabric.psk_accept cannot be empty"),
        (
            Some(PRIMARY),
            PRIMARY,
            "fabric.psk_accept must differ from fabric.psk",
        ),
    ];
    for (psk, accept, expected) in cases {
        let error = with(psk, Some(accept)).unwrap_err().to_string();
        assert_eq!(error, expected);
        assert!(
            !error.contains(PRIMARY) && !error.contains(ACCEPT),
            "{error}"
        );
    }
}

/// direct assembly 绕过 config source 时，boot 复核同样的关系。
#[test]
fn boot_validation_repeats_the_accept_key_rules() {
    let mut config = with(Some(PRIMARY), None).unwrap();
    let psk = config.psk.as_mut().unwrap();
    psk.accept = Some(kxed_core::SecretString::from(PRIMARY));
    assert!(config.validate_for_boot().is_err());
    config.psk.as_mut().unwrap().accept = Some(kxed_core::SecretString::from(ACCEPT));
    config.validate_for_boot().unwrap();
}

/// 文件、`.env` 与显式覆盖三层：`KXED__FABRIC__PSK_ACCEPT` 覆盖文件值，显式覆盖再优先。
#[test]
fn repository_accept_key_follows_source_precedence() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/fabric.toml"),
        format!("psk = \"{PRIMARY}\"\npsk_accept = \"{ACCEPT}-from-file\"\n"),
    )
    .unwrap();
    let load = |dotenv: bool, overriding: Option<&str>| {
        let mut loader = kxed_core::ConfigLoader::testing()
            .root(root.path())
            .read_files(true)
            .read_dotenv(dotenv);
        if let Some(value) = overriding {
            loader = loader.with_override("fabric.psk_accept", value).unwrap();
        }
        let repository = loader.load().unwrap();
        let psk = FabricConfig::from_repository(&repository)
            .unwrap()
            .psk
            .unwrap();
        psk.accept.unwrap().expose_secret().to_string()
    };
    assert_eq!(load(false, None), format!("{ACCEPT}-from-file"));
    std::fs::write(
        root.path().join(".env"),
        format!("KXED__FABRIC__PSK_ACCEPT={ACCEPT}-from-env\n"),
    )
    .unwrap();
    assert_eq!(load(true, None), format!("{ACCEPT}-from-env"));
    assert_eq!(load(true, Some(ACCEPT)), ACCEPT);
}
