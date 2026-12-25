use super::super::config::{CHECK, SHOW as CONFIG_SHOW};
use super::super::credentials::{SHOW, update};
use super::show::the_row;
use super::{call, json_of};
use crate::App;
use crate::app::cli::exit::{CONFIG as EX_CONFIG, CONFIG_CODE};
use crate::app::config_check_tests::runtime_with;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use kxed_core::command::{Output, ParsedArgs};
use kxed_core::{ConfigLoader, SecretString};
use std::path::Path;

const PLAINTEXT: &str = "# limits\n[server.http]\nmax_body_bytes = 1048576\n";

fn key(seed: u8) -> String {
    let bytes: [u8; 64] =
        std::array::from_fn(|i| seed.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8));
    STANDARD.encode(bytes)
}

fn loader(root: &Path, key: &str) -> ConfigLoader {
    runtime_with(&[])
        .root(root)
        .read_files(true)
        .credentials_key(key.to_owned())
}

fn app(root: &Path, key: &str) -> App {
    App::new().config(loader(root, key))
}

fn written(root: &Path, key: &str) -> std::path::PathBuf {
    update(&app(root, key), &SecretString::from(PLAINTEXT), false).expect("update writes the file");
    root.join("config/credentials/test.toml.enc")
}

async fn shown(root: &Path, key: &str) -> String {
    let mut json = ParsedArgs::new();
    json.set_flag("json");
    let Output::Text(text) = call(&SHOW, app(root, key), json).await.output else {
        panic!("credentials show --json returns the plaintext as one string");
    };
    text
}

/// `credentials update` 写下的文件由 `credentials show` 逐字节读回：CRLF、字符串里的 C1 与双向控制符都不被改写，磁盘上只有密文。
#[tokio::test]
async fn update_then_show_round_trips_the_plaintext() {
    let root = tempfile::tempdir().expect("tempdir");
    let secret = key(1);
    let path = written(root.path(), &secret);
    let stored = std::fs::read_to_string(&path).expect("encrypted file");
    assert!(!stored.contains("max_body_bytes"), "{stored}");
    assert_eq!(shown(root.path(), &secret).await, PLAINTEXT);

    let unusual = "# \u{202e}note\r\n[server.http]\r\nmax_body_bytes = 1048576\r\n[extra]\r\nlabel = \"a\u{85}b\u{2066}c\"\r\n";
    update(
        &app(root.path(), &secret),
        &SecretString::from(unusual),
        false,
    )
    .expect("update");
    assert_eq!(shown(root.path(), &secret).await, unusual);
}

/// 已有文件用当前密钥解不开时 `update` 不写入，原文件不变，报错指出 `--rekey`；带 `--rekey` 才换成新密钥加密的文件。
#[tokio::test]
async fn update_keeps_a_file_it_cannot_decrypt_unless_rekeyed() {
    let root = tempfile::tempdir().expect("tempdir");
    let (old, new) = (key(6), key(7));
    let path = written(root.path(), &old);
    let before = std::fs::read(&path).expect("encrypted file");
    let appended = SecretString::from("[stripe]\nsecret_key = \"sk_partial\"\n");
    let refused = update(&app(root.path(), &new), &appended, false).expect_err("wrong key");
    assert_eq!(refused.code(), Some(CONFIG_CODE));
    assert!(refused.to_string().contains("--rekey"), "{refused}");
    assert_eq!(std::fs::read(&path).expect("unchanged"), before);
    assert_eq!(shown(root.path(), &old).await, PLAINTEXT);

    update(
        &app(root.path(), &new),
        &SecretString::from(PLAINTEXT),
        true,
    )
    .expect("rekey");
    assert_eq!(shown(root.path(), &new).await, PLAINTEXT);
}

/// 不是 TOML 的输入、不存在的文件与解不开的文件都按配置错误退出 78，报错不带明文。
#[tokio::test]
async fn show_and_update_fail_with_the_config_code() {
    let root = tempfile::tempdir().expect("tempdir");
    let secret = key(2);
    let missing = (SHOW.run)(app(root.path(), &secret), ParsedArgs::new())
        .await
        .err()
        .expect("no file to show");
    assert_eq!(missing.code(), Some(CONFIG_CODE));

    let invalid = SecretString::from("[server.http]\nmax_body_bytes = \"sentinel-value\n");
    let refused = update(&app(root.path(), &secret), &invalid, false).expect_err("invalid TOML");
    assert_eq!(refused.code(), Some(CONFIG_CODE));
    assert!(!refused.to_string().contains("sentinel-value"), "{refused}");
    assert!(
        !root
            .path()
            .join("config/credentials/test.toml.enc")
            .exists()
    );

    written(root.path(), &secret);
    let wrong = (SHOW.run)(app(root.path(), &key(3)), ParsedArgs::new())
        .await
        .err()
        .expect("a wrong key does not decrypt");
    assert_eq!(wrong.code(), Some(CONFIG_CODE));
    assert!(!wrong.to_string().contains("max_body_bytes"), "{wrong}");
}

/// 加密文件写出的键在 `config show` 里不论键名都显示为 `<redacted>`，同一 section 的其他键照常显示。
#[tokio::test]
async fn config_show_redacts_values_from_the_credentials_file() {
    let root = tempfile::tempdir().expect("tempdir");
    let secret = key(4);
    written(root.path(), &secret);
    let mut args = ParsedArgs::new();
    args.push("namespace", "server.http");
    let rows = json_of(&CONFIG_SHOW, app(root.path(), &secret), args).await;
    assert_eq!(
        the_row(&rows, "server.http.max_body_bytes")["value"],
        "<redacted>"
    );
    assert_eq!(the_row(&rows, "server.http.bind")["value"], "127.0.0.1:0");
}

/// 被改过的加密文件让 `config check` 以 78 失败，`start` 以同一条错误拒绝启动。
#[tokio::test]
async fn config_check_and_start_reject_a_tampered_file_alike() {
    let root = tempfile::tempdir().expect("tempdir");
    let secret = key(5);
    let path = written(root.path(), &secret);
    let original = std::fs::read_to_string(&path).expect("encrypted file");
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
    std::fs::write(&path, tampered).expect("tamper");

    let checked = call(&CHECK, app(root.path(), &secret), ParsedArgs::new()).await;
    assert_eq!(checked.code, EX_CONFIG);
    let Output::Text(report) = checked.output else {
        panic!("config check prints a text report");
    };
    let expected = "cannot be decrypted";
    assert!(report.contains(expected), "{report}");
    let started = app(root.path(), &secret).start().await;
    let message = started.err().expect("start fails").to_string();
    assert!(message.contains(expected), "{message}");
}
