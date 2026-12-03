use super::super::*;
use super::ServerConfig;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use std::fs;
use std::path::{Path, PathBuf};

const SECRET_LABEL: &str = "credentials-label-7f3a";

fn key(seed: u8) -> String {
    let bytes: [u8; 64] =
        std::array::from_fn(|i| seed.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8));
    STANDARD.encode(bytes)
}

fn loader(root: &Path, environment: &str) -> ConfigLoader {
    ConfigLoader::testing()
        .root(root)
        .read_files(true)
        .environment(environment)
        .unwrap()
}

fn file(root: &Path, environment: &str, key: &str) -> CredentialsFile {
    loader(root, environment)
        .credentials_key(key.to_owned())
        .credentials_file()
        .unwrap()
}

fn sealed(environment: &str, key: &str) -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("config")).unwrap();
    let file = file(root.path(), environment, key);
    file.write(&format!(
        "[server]\nport = 3500\nlabel = \"{SECRET_LABEL}\"\n"
    ))
    .unwrap();
    let path = file.path().to_path_buf();
    (root, path)
}

fn load_error(loader: ConfigLoader) -> String {
    let error = loader.load().expect_err("credentials must fail closed");
    assert!(
        matches!(error, ConfigError::Credentials { .. }),
        "{error:?}"
    );
    error.to_string()
}

fn assert_redacted(message: &str, key: &str) {
    assert!(!message.contains(SECRET_LABEL), "{message}");
    assert!(!message.contains(key), "{message}");
}

/// 加密文件盖过环境目录里的 TOML，`.env` 盖过加密文件；读入的文件与它写出的键记进 `sources()`。
#[test]
fn credentials_sit_between_toml_files_and_environment_variables() {
    let secret = key(1);
    let (root, path) = sealed("production", &secret);
    fs::create_dir_all(root.path().join("config/environments/production")).unwrap();
    fs::write(
        root.path().join("config/server.toml"),
        "port = 2000\nlabel = \"file\"\n",
    )
    .unwrap();
    fs::write(
        root.path()
            .join("config/environments/production/server.toml"),
        "port = 3000\nlabel = \"environment-file\"\n",
    )
    .unwrap();
    let repository = loader(root.path(), "production")
        .credentials_key(secret.clone())
        .load()
        .unwrap();
    let server = repository.config::<ServerConfig>().unwrap();
    assert_eq!((server.port, server.label.as_str()), (3500, SECRET_LABEL));

    fs::write(root.path().join(".env"), "KXED__SERVER__PORT=4000\n").unwrap();
    let repository = loader(root.path(), "production")
        .read_dotenv(true)
        .credentials_key(secret)
        .load()
        .unwrap();
    let server = repository.config::<ServerConfig>().unwrap();
    assert_eq!((server.port, server.label.as_str()), (4000, SECRET_LABEL));
    let sources = repository.sources();
    assert_eq!(sources.credentials.as_deref(), Some(path.as_path()));
    assert!(sources.is_credential("server.label"));
    assert!(sources.is_credential("server.port"));
    assert!(!sources.is_credential("server"));
    assert!(!sources.is_credential("server.labels"));
}

/// 进程环境变量 `KXED__*` 盖过加密文件，密钥也从进程环境变量 `KXED_CREDENTIALS_KEY` 读到；在子进程里设变量，不改测试进程的环境。
#[test]
fn process_environment_overrides_credentials_and_supplies_the_key() {
    const CHILD_ROOT: &str = "KXED_TEST_CORE_CHILD_CREDENTIALS_ROOT";
    if let Some(root) = std::env::var_os(CHILD_ROOT) {
        let repository = ConfigLoader::new().root(&root).load().unwrap();
        let server = repository.config::<ServerConfig>().unwrap();
        assert_eq!((server.port, server.label.as_str()), (3500, "process"));
        return;
    }
    let secret = key(2);
    let (root, _) = sealed("production", &secret);
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("process_environment_overrides_credentials_and_supplies_the_key")
        .arg("--nocapture")
        .env(CHILD_ROOT, root.path())
        .env("KXED_ENV", "production")
        .env("KXED_CREDENTIALS_KEY", &secret)
        .env("KXED__SERVER__LABEL", "process")
        .status()
        .unwrap();
    assert!(status.success());
}

/// 改一个密文字符、换一把密钥、把别的环境的文件改名拿来用，都得到同一句不带明文与密钥的错误。
#[test]
fn tampering_a_wrong_key_and_another_environment_fail_alike() {
    let secret = key(3);
    let (root, path) = sealed("production", &secret);
    let wrong = key(4);
    let wrong_key = load_error(loader(root.path(), "production").credentials_key(wrong.clone()));
    assert!(wrong_key.contains("cannot be decrypted"), "{wrong_key}");
    assert_redacted(&wrong_key, &wrong);

    let original = fs::read_to_string(&path).unwrap();
    let middle = original.len() / 2;
    let flipped = if &original[middle..=middle] == "A" {
        "B"
    } else {
        "A"
    };
    let tampered = format!(
        "{}{flipped}{}",
        &original[..middle],
        &original[middle + 1..]
    );
    fs::write(&path, tampered).unwrap();
    let modified = load_error(loader(root.path(), "production").credentials_key(secret.clone()));
    assert_eq!(modified, wrong_key);
    assert_redacted(&modified, &secret);

    fs::write(&path, &original).unwrap();
    fs::write(path.with_file_name("staging.toml.enc"), &original).unwrap();
    let moved = load_error(loader(root.path(), "staging").credentials_key(secret.clone()));
    assert!(moved.contains("cannot be decrypted"), "{moved}");
    assert_redacted(&moved, &secret);
}

/// 文件在而密钥没设、密钥不是合法 base64 时都拒绝加载，不当作没有加密文件继续启动。
#[test]
fn a_missing_or_malformed_key_fails_closed() {
    let (root, _) = sealed("production", &key(5));
    let missing = load_error(loader(root.path(), "production"));
    assert!(
        missing.contains("KXED_CREDENTIALS_KEY is not set"),
        "{missing}"
    );

    let malformed = "not-base64-key-material";
    let error = load_error(loader(root.path(), "production").credentials_key(malformed));
    assert!(error.contains("must be standard base64"), "{error}");
    assert_redacted(&error, malformed);
}

/// 不是 TOML 的明文不写盘：报错只给行列不回显那一行，已有的密文文件保持原样。
#[test]
fn invalid_toml_is_refused_without_echo_and_keeps_the_file() {
    let secret = key(6);
    let (root, path) = sealed("production", &secret);
    let before = fs::read(&path).unwrap();
    let error = file(root.path(), "production", &secret)
        .write(&format!("[server]\nlabel = \"{SECRET_LABEL}\nport = 1\n"))
        .unwrap_err();
    let message = error.to_string();
    assert!(message.contains("not valid TOML"), "{message}");
    assert_redacted(&message, &secret);
    assert_eq!(fs::read(&path).unwrap(), before);

    let too_long = "a = 1\n".repeat(MAX_CREDENTIALS_BYTES / 6 + 1);
    let error = file(root.path(), "production", &secret)
        .write(&too_long)
        .unwrap_err();
    assert!(error.to_string().contains("longer than"), "{error}");
    assert_eq!(fs::read(&path).unwrap(), before);
}

/// 写入后磁盘上只有密文，读回得到原样的明文（注释也在）；目录里不留临时文件。
#[test]
fn a_written_file_reads_back_and_holds_only_ciphertext() {
    let secret = key(7);
    let root = tempfile::tempdir().unwrap();
    let file = file(root.path(), "production", &secret);
    assert!(file.read().unwrap().is_none());
    let plaintext = format!("# payment keys\n[server]\nlabel = \"{SECRET_LABEL}\"\n");
    file.write(&plaintext).unwrap();
    let stored = fs::read_to_string(file.path()).unwrap();
    assert!(!stored.contains(SECRET_LABEL), "{stored}");
    let read = file.read().unwrap().expect("written file");
    assert_eq!(read.expose_secret(), plaintext);
    let entries: Vec<_> = fs::read_dir(file.path().parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(entries, ["production.toml.enc"]);
}

/// 显式选中的环境只有加密文件、没有 `environments/<env>` 目录与 `.env.<env>` 时照常加载。
#[test]
fn a_credentials_file_alone_is_an_environment_overlay() {
    let secret = key(8);
    let (root, _) = sealed("production", &secret);
    fs::write(root.path().join("config/server.toml"), "port = 2000\n").unwrap();
    let repository = loader(root.path(), "production")
        .credentials_key(secret)
        .load()
        .unwrap();
    assert!(repository.sources().environment_overlay);

    let missing = loader(root.path(), "staging").load().unwrap_err();
    assert!(
        matches!(missing, ConfigError::MissingEnvironment { .. }),
        "{missing:?}"
    );
}
