use super::super::secret_files::{MAX_SECRET_FILE_BYTES, load_process_env};
use super::{ConfigError, ConfigLoader, ConfigSection};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use proptest::prelude::*;
use serde::Deserialize;
use std::ffi::OsString;
use std::fs;

#[derive(Debug, Deserialize)]
struct SecretTargetSection {
    token: String,
    #[serde(default)]
    label: String,
}

impl ConfigSection for SecretTargetSection {
    const NAMESPACE: &'static str = "secret_target";
}

#[test]
fn credentials_directory_overrides_dotenv_and_marks_keys_as_credentials() {
    let root = tempfile::tempdir().unwrap();
    let creds = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join(".env"),
        "KXED__SECRET_TARGET__TOKEN=from-dotenv\nKXED__SECRET_TARGET__LABEL=dotenv-label\n",
    )
    .unwrap();
    fs::write(
        creds.path().join("KXED__SECRET_TARGET__TOKEN"),
        "from-cred-dir\n",
    )
    .unwrap();
    fs::write(creds.path().join("OTHER_UNIT_SECRET"), "ignored-by-kxed").unwrap();

    let repo = ConfigLoader::new()
        .root(root.path())
        .read_files(false)
        .read_process_environment(false)
        .credentials_dir(creds.path())
        .load()
        .unwrap();

    let section = repo.config::<SecretTargetSection>().unwrap();
    assert_eq!(section.token, "from-cred-dir");
    assert_eq!(section.label, "dotenv-label");
    assert!(repo.sources().is_credential("secret_target.token"));
    assert!(!repo.sources().is_credential("secret_target.label"));
    assert_eq!(repo.sources().secret_files.len(), 1);
}

#[test]
fn credentials_directory_can_supply_encrypted_credentials_master_key() {
    let root = tempfile::tempdir().unwrap();
    let creds = tempfile::tempdir().unwrap();
    let raw_key: [u8; 64] = std::array::from_fn(|i| (i as u8).wrapping_mul(17).wrapping_add(3));
    let encoded = STANDARD.encode(raw_key);
    fs::write(
        creds.path().join("KXED_CREDENTIALS_KEY"),
        format!("{encoded}\n"),
    )
    .unwrap();

    let enc = ConfigLoader::new()
        .root(root.path())
        .read_dotenv(false)
        .read_process_environment(false)
        .environment("production")
        .unwrap()
        .credentials_key(encoded)
        .credentials_file()
        .unwrap();
    enc.write("[secret_target]\ntoken = \"from-encrypted-toml\"\nlabel = \"ok\"\n")
        .unwrap();

    let repo = ConfigLoader::new()
        .root(root.path())
        .read_dotenv(false)
        .read_process_environment(false)
        .environment("production")
        .unwrap()
        .credentials_dir(creds.path())
        .load()
        .unwrap();
    let section = repo.config::<SecretTargetSection>().unwrap();
    assert_eq!(section.token, "from-encrypted-toml");
    assert!(repo.sources().is_credential("secret_target.token"));
}

#[test]
fn env_file_loads_secret_strips_single_trailing_newline_and_rejects_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("token");
    fs::write(&file, "line1\nline2\r\n").unwrap();

    let vars = vec![(
        OsString::from("KXED__SECRET_TARGET__TOKEN_FILE"),
        file.as_os_str().to_os_string(),
    )];
    let loaded = load_process_env(vars).unwrap();
    assert_eq!(
        loaded
            .env_map
            .get("KXED__SECRET_TARGET__TOKEN")
            .map(String::as_str),
        Some("line1\nline2")
    );
    assert!(
        !loaded
            .env_map
            .contains_key("KXED__SECRET_TARGET__TOKEN_FILE")
    );
    assert_eq!(loaded.keys, vec!["secret_target.token"]);

    let conflict_vars = vec![
        (
            OsString::from("KXED__SECRET_TARGET__TOKEN"),
            OsString::from("direct"),
        ),
        (
            OsString::from("KXED__SECRET_TARGET__TOKEN_FILE"),
            file.as_os_str().to_os_string(),
        ),
    ];
    let err = load_process_env(conflict_vars)
        .err()
        .expect("must reject conflict");
    assert!(matches!(err, ConfigError::EnvFileConflict { .. }), "{err}");
}

#[test]
fn secret_file_rejects_missing_oversize_and_non_utf8_without_echoing_contents() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing");
    let err = load_process_env(vec![(
        OsString::from("KXED__SECRET_TARGET__TOKEN_FILE"),
        missing.as_os_str().to_os_string(),
    )])
    .err()
    .expect("missing file must fail");
    assert!(matches!(err, ConfigError::Read { .. }), "{err}");

    let big = dir.path().join("big");
    let sentinel = "SUPER_SECRET_SENTINEL_999";
    let mut oversized = sentinel.as_bytes().to_vec();
    oversized.resize((MAX_SECRET_FILE_BYTES as usize) + 8, b'a');
    fs::write(&big, oversized).unwrap();
    let err = load_process_env(vec![(
        OsString::from("KXED__SECRET_TARGET__TOKEN_FILE"),
        big.as_os_str().to_os_string(),
    )])
    .err()
    .expect("oversize must fail");
    assert!(matches!(err, ConfigError::SecretFile { .. }), "{err}");
    assert!(!err.to_string().contains(sentinel));

    let bad_utf8 = dir.path().join("bad_utf8");
    fs::write(&bad_utf8, [0xff, 0xfe, 0xfd]).unwrap();
    let err = load_process_env(vec![(
        OsString::from("KXED__SECRET_TARGET__TOKEN_FILE"),
        bad_utf8.as_os_str().to_os_string(),
    )])
    .err()
    .expect("non-utf8 must fail");
    assert!(matches!(err, ConfigError::SecretFile { .. }), "{err}");
}

#[test]
fn literal_file_path_variables_are_not_treated_as_secret_files() {
    let result = load_process_env(vec![(
        OsString::from("KXED__SERVER__ADDR_FILE"),
        OsString::from("/nonexistent/path/addr.json"),
    )])
    .expect("KXED__SERVER__ADDR_FILE must remain a literal path, not a secret file");
    assert_eq!(
        result
            .env_map
            .get("KXED__SERVER__ADDR_FILE")
            .map(String::as_str),
        Some("/nonexistent/path/addr.json")
    );
    assert!(result.files.is_empty());
    assert!(result.keys.is_empty());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn secret_file_round_trips_arbitrary_utf8_with_optional_single_trailing_newline(
        body in "[^\r\n]{1,64}(\n[^\r\n]{1,32}){0,3}",
        trailer in prop_oneof![Just(""), Just("\n"), Just("\r\n")],
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("KXED__SECRET_TARGET__TOKEN");
        fs::write(&path, format!("{body}{trailer}")).unwrap();

        let repo = ConfigLoader::testing()
            .credentials_dir(dir.path())
            .load()
            .unwrap();
        let section = repo.config::<SecretTargetSection>().unwrap();
        prop_assert_eq!(&section.token, &body);
        prop_assert!(repo.sources().is_credential("secret_target.token"));
    }

    #[test]
    fn literal_file_path_vars_whitelist_never_reads_disk_for_arbitrary_values(
        value in ".{0,64}",
    ) {
        let loaded = load_process_env(vec![(
            OsString::from("KXED__SERVER__ADDR_FILE"),
            OsString::from(&value),
        )])
        .unwrap();
        prop_assert_eq!(
            loaded.env_map.get("KXED__SERVER__ADDR_FILE").map(String::as_str),
            Some(value.as_str())
        );
        prop_assert!(loaded.files.is_empty());
        prop_assert!(loaded.keys.is_empty());
    }

    #[test]
    fn env_file_suffix_boundaries_and_conflicts_behave_consistently(
        section in "[A-Z][A-Z0-9]{1,8}",
        key in "[A-Z][A-Z0-9]{1,8}",
        secret in "[a-zA-Z0-9_-]{1,32}",
        direct in "[a-zA-Z0-9_-]{1,16}",
    ) {
        prop_assume!(!(section == "SERVER" && key == "ADDR"));
        let target_var = format!("KXED__{section}__{key}");
        let file_var = format!("{target_var}_FILE");

        // 空路径必须 fail-closed。
        let empty_err = load_process_env(vec![(OsString::from(&file_var), OsString::from(""))])
            .err()
            .expect("empty _FILE path must fail");
        let is_secret_file_err = matches!(empty_err, ConfigError::SecretFile { .. });
        prop_assert!(is_secret_file_err, "unexpected error: {empty_err}");

        // 非法边界键（target 为空或以 `__` 结尾）不按机密文件处理。
        let boundary_key = format!("KXED__{section}___FILE");
        let boundary = load_process_env(vec![(
            OsString::from(&boundary_key),
            OsString::from("/nonexistent/literal"),
        )])
        .unwrap();
        prop_assert_eq!(
            boundary.env_map.get(&boundary_key).map(String::as_str),
            Some("/nonexistent/literal")
        );
        prop_assert!(boundary.files.is_empty());

        // 正常 _FILE 读取、脱敏键路径映射与直接变量冲突拦截。
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("secret.txt");
        fs::write(&file, format!("{secret}\n")).unwrap();

        let ok = load_process_env(vec![(
            OsString::from(&file_var),
            file.as_os_str().to_os_string(),
        )])
        .unwrap();
        prop_assert_eq!(ok.env_map.get(&target_var).map(String::as_str), Some(secret.as_str()));
        prop_assert!(!ok.env_map.contains_key(&file_var));
        prop_assert_eq!(
            ok.keys,
            vec![format!("{}.{}", section.to_ascii_lowercase(), key.to_ascii_lowercase())]
        );

        let conflict = load_process_env(vec![
            (OsString::from(&target_var), OsString::from(&direct)),
            (OsString::from(&file_var), file.as_os_str().to_os_string()),
        ])
        .err()
        .expect("direct + _FILE conflict must fail");
        let is_conflict = matches!(conflict, ConfigError::EnvFileConflict { .. });
        prop_assert!(is_conflict, "unexpected error: {conflict}");
    }
}
