//! 加密配置文件 `<config-dir>/credentials/<environment>.toml.enc`：明文是一份完整的配置 TOML，顶层表就是 namespace，用 `KXED_CREDENTIALS_KEY` 经 `Crypto`（AES-256-GCM）加密，用途串带环境名，换到别的环境的文件名下解不开。

use super::error::sanitized;
use super::source::present;
use super::ConfigError;
use crate::crypto::{AppKey, Crypto, CryptoError};
use crate::{ExposeSecret, SecretString};
use config::{Config, File, FileFormat};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub(super) const KEY_VARIABLE: &str = "KXED_CREDENTIALS_KEY";
const DIRECTORY: &str = "credentials";
const EXTENSION: &str = "toml.enc";
const PURPOSE: &str = "config credentials ";
/// `Crypto` 的密文上限 65536 字节 base64url，扣掉版本、密钥编号、nonce 与认证标签后能装下的明文。
pub const MAX_CREDENTIALS_BYTES: usize = 49_119;
/// 密文一行加可能的 CRLF；更长的文件不读进内存。
const MAX_FILE_BYTES: u64 = 65_538;

/// 一个环境的加密配置文件与解开它的密钥；`ConfigLoader::credentials_file` 按与 `load` 相同的规则解析出它。
#[doc(hidden)]
#[derive(Clone)]
pub struct CredentialsFile {
    path: PathBuf,
    environment: String,
    key: Option<SecretString>,
}

/// 解密后的配置层，`keys` 是它写出的全部叶子键，`config show` 据此把这些键按 secret 隐藏。
pub(super) struct CredentialsLayer {
    pub(super) layer: Config,
    pub(super) keys: Vec<String>,
}

impl CredentialsFile {
    pub(super) fn new(config_dir: &Path, environment: String, key: Option<SecretString>) -> Self {
        let path = config_dir
            .join(DIRECTORY)
            .join(format!("{environment}.{EXTENSION}"));
        Self {
            path,
            environment,
            key,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn environment(&self) -> &str {
        &self.environment
    }

    /// 文件不存在时是 `None`；存在就必须解得开，密钥缺失、密钥不对与内容被改都 fail-closed，报错不带明文与密钥。
    pub fn read(&self) -> Result<Option<SecretString>, ConfigError> {
        if !present(&self.path)? {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        fs::File::open(&self.path)
            .and_then(|file| file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes))
            .map_err(|source| self.read_error(source))?;
        match std::str::from_utf8(&bytes) {
            Ok(token) if bytes.len() as u64 <= MAX_FILE_BYTES => self.open(token.trim()).map(Some),
            _ => Err(self.error("is not an encrypted credentials file")),
        }
    }

    /// 明文先按 TOML 解析，通不过就不写；密文先写同目录的隐藏临时文件再 rename，磁盘上始终只有密文。
    pub fn write(&self, plaintext: &str) -> Result<(), ConfigError> {
        if plaintext.len() > MAX_CREDENTIALS_BYTES {
            return Err(self.error(format!(
                "plaintext is longer than {MAX_CREDENTIALS_BYTES} bytes, the most an encrypted credentials file holds"
            )));
        }
        self.layer(plaintext)?;
        let token = self.seal(plaintext)?;
        let directory = self
            .path
            .parent()
            .expect("credentials file has a directory");
        fs::create_dir_all(directory).map_err(|error| self.write_error(&error))?;
        let staged = self.staged_path()?;
        let written = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)
            .and_then(|mut file| {
                file.write_all(token.as_bytes())?;
                file.write_all(b"\n")?;
                file.sync_all()
            })
            .and_then(|()| fs::rename(&staged, &self.path));
        written.map_err(|error| {
            let _ = fs::remove_file(&staged);
            self.write_error(&error)
        })
    }

    pub(super) fn load(&self) -> Result<Option<CredentialsLayer>, ConfigError> {
        let Some(plaintext) = self.read()? else {
            return Ok(None);
        };
        self.layer(plaintext.expose_secret()).map(Some)
    }

    fn seal(&self, plaintext: &str) -> Result<String, ConfigError> {
        self.crypto()?
            .encrypt_string(&purpose(&self.environment), plaintext)
            .map_err(|error| self.crypto_error(&error))
    }

    fn open(&self, token: &str) -> Result<SecretString, ConfigError> {
        let plaintext = self
            .crypto()?
            .decrypt(&purpose(&self.environment), token)
            .map_err(|error| self.crypto_error(&error))?;
        String::from_utf8(plaintext)
            .map(SecretString::from)
            .map_err(|_| self.error("decrypted content is not UTF-8"))
    }

    fn crypto(&self) -> Result<Crypto, ConfigError> {
        let key = self.key.as_ref().ok_or_else(|| {
            self.error(format!(
                "{KEY_VARIABLE} is not set; set it in the process environment (it is not read from .env) to the key the file is encrypted with"
            ))
        })?;
        AppKey::from_base64(key.expose_secret())
            .map(Crypto::new)
            .map_err(|_| {
                self.error(format!(
                    "{KEY_VARIABLE} must be standard base64 of at least 64 bytes"
                ))
            })
    }

    /// 解析错误只给行列：toml 的原文诊断会回显出错的那一行，而这一行可能就是密钥。
    fn layer(&self, plaintext: &str) -> Result<CredentialsLayer, ConfigError> {
        let table = toml::from_str::<toml::Table>(plaintext).map_err(|error| {
            let at = error
                .span()
                .and_then(|span| position(plaintext, span.start))
                .map(|(line, column)| format!(" at line {line}, column {column}"))
                .unwrap_or_default();
            self.error(format!("decrypted content is not valid TOML{at}"))
        })?;
        let layer = Config::builder()
            .add_source(File::from_str(plaintext, FileFormat::Toml))
            .build()
            .map_err(|error| self.error(sanitized(&error)))?;
        let mut keys = Vec::new();
        leaf_keys(String::new(), &table, &mut keys);
        Ok(CredentialsLayer { layer, keys })
    }

    fn staged_path(&self) -> Result<PathBuf, ConfigError> {
        let mut nonce = [0; 8];
        kxed_utils::crypto::fill_random_bytes(&mut nonce)
            .map_err(|_| self.crypto_error(&CryptoError::Random))?;
        let suffix: String = nonce.iter().map(|byte| format!("{byte:02x}")).collect();
        let name = format!(".{}.{EXTENSION}.{suffix}", self.environment);
        Ok(self.path.with_file_name(name))
    }

    /// 密钥不对、内容被改与拿别的环境的文件来解得到同一句话，与 `CryptoError` 不区分这几种情形的合同一致。
    fn crypto_error(&self, error: &CryptoError) -> ConfigError {
        match error {
            CryptoError::Malformed => self.error("is not an encrypted credentials file"),
            CryptoError::Random => self.error("system random number generator is unavailable"),
            CryptoError::Encode(_) => self.error("plaintext cannot be encrypted"),
            _ => self.error(format!(
                "cannot be decrypted: it was modified, encrypted for another environment, or encrypted with a different {KEY_VARIABLE}"
            )),
        }
    }

    fn read_error(&self, source: std::io::Error) -> ConfigError {
        ConfigError::Read {
            path: self.path.clone(),
            source,
        }
    }

    fn write_error(&self, error: &std::io::Error) -> ConfigError {
        self.error(format!("cannot be written: {error}"))
    }

    fn error(&self, message: impl Into<String>) -> ConfigError {
        ConfigError::Credentials {
            path: self.path.clone(),
            message: message.into(),
        }
    }
}

impl std::fmt::Debug for CredentialsFile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CredentialsFile")
            .field("path", &self.path)
            .field("environment", &self.environment)
            .field("key", &self.key.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

/// 空值按没设处理：compose 的 `${KXED_CREDENTIALS_KEY:-}` 在变量缺席时给出空串。
pub(super) fn process_key(enabled: bool) -> Result<Option<SecretString>, ConfigError> {
    if !enabled {
        return Ok(None);
    }
    let Some(value) = std::env::var_os(KEY_VARIABLE) else {
        return Ok(None);
    };
    let value = super::selector::os_string(KEY_VARIABLE, value)?;
    Ok((!value.is_empty()).then(|| SecretString::from(value)))
}

fn purpose(environment: &str) -> String {
    format!("{PURPOSE}{environment}")
}

/// 非空表往下展开，其余（标量、数组、空表）是叶子；数组整体算一个键，`config show` 里它的下标都在这个键下面。
fn leaf_keys(prefix: String, table: &toml::Table, keys: &mut Vec<String>) {
    for (name, value) in table {
        let path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}.{name}")
        };
        match value {
            toml::Value::Table(child) if !child.is_empty() => leaf_keys(path, child, keys),
            _ => keys.push(path),
        }
    }
}

fn position(text: &str, offset: usize) -> Option<(usize, usize)> {
    let before = text.get(..offset)?;
    let line_start = before.rfind('\n').map_or(0, |newline| newline + 1);
    Some((
        before.matches('\n').count() + 1,
        before[line_start..].chars().count() + 1,
    ))
}

/// fuzz target `config_credentials`：任意字节当作密文文件内容解密并解析；解得开的明文用同一把密钥再加密一次必须解回同一内容。
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry {
    use super::*;
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;

    fn file() -> CredentialsFile {
        let raw: [u8; 64] =
            std::array::from_fn(|i| 11u8.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8));
        let key = SecretString::from(STANDARD.encode(raw));
        CredentialsFile::new(Path::new("config"), "production".to_owned(), Some(key))
    }

    pub fn credentials(data: &[u8]) -> bool {
        let file = file();
        let Ok(token) = std::str::from_utf8(data) else {
            return false;
        };
        let Ok(plaintext) = file.open(token.trim()) else {
            return false;
        };
        let Ok(layer) = file.layer(plaintext.expose_secret()) else {
            return false;
        };
        assert!(layer.keys.iter().all(|key| !key.is_empty()));
        let again = file
            .seal(plaintext.expose_secret())
            .expect("a decrypted file encrypts again");
        let reopened = file.open(&again).expect("a re-encrypted file opens");
        assert_eq!(reopened.expose_secret(), plaintext.expose_secret());
        true
    }

    pub fn seeds() -> Vec<Vec<u8>> {
        let file = file();
        let plaintext = "[app]\nkey = \"seed\"\n\n[database]\nurl = \"postgres://app:pw@db/app\"\n";
        let token = file.seal(plaintext).expect("seed token");
        vec![format!("{token}\n").into_bytes()]
    }
}
