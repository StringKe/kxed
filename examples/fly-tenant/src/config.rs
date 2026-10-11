//! 应用自己的两项配置，都没有默认值：各进程不一致的 TOTP 密钥让一个进程写入的密钥在另一个进程解不开，
//! 源码里的种子密码就是真实凭据。`totp_key` 每个进程都要，`seed_password` 只有 `seed` 命令用，服务进程与其他命令不必给。

use kxed::config::SecretString;
use kxed::plugins::livecell::fly::seaorm::account::{TotpKey, MIN_PASSWORD_CHARS};
use kxed::prelude::*;

#[derive(Deserialize, ConfigSection)]
#[config(check = check_tenant)]
pub struct FlyTenantConfig {
    /// 64 个十六进制字符，所有进程取同一个值。
    pub totp_key: SecretString,
    /// 演示账户的密码，只在运行 `seed` 的那个进程里设。
    pub seed_password: Option<SecretString>,
}

fn check_tenant(config: &FlyTenantConfig) -> Result<(), String> {
    if TotpKey::from_hex(config.totp_key.expose_secret()).is_err() {
        return Err("totp_key must be 64 hexadecimal characters shared by every process".into());
    }
    let short =
        |password: &SecretString| password.expose_secret().chars().count() < MIN_PASSWORD_CHARS;
    if config.seed_password.as_ref().is_some_and(short) {
        return Err(format!(
            "seed_password must be at least {MIN_PASSWORD_CHARS} characters"
        ));
    }
    Ok(())
}

impl FlyTenantConfig {
    pub fn totp_key(&self) -> TotpKey {
        TotpKey::from_hex(self.totp_key.expose_secret())
            .expect("validated when the section was read")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    fn read(
        root: &std::path::Path,
        dotenv: bool,
    ) -> Result<std::sync::Arc<FlyTenantConfig>, String> {
        ConfigLoader::testing()
            .root(root)
            .read_files(true)
            .read_dotenv(dotenv)
            .load()
            .and_then(|repository| repository.config::<FlyTenantConfig>())
            .map_err(|error| error.to_string())
    }

    /// `KXED__FLY_TENANT__TOTP_KEY` 覆盖文件：双下划线分层，namespace 里的单下划线保留。
    #[test]
    fn environment_values_override_the_config_file() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("config")).unwrap();
        let file_key = "ff".repeat(32);
        std::fs::write(
            root.path().join("config/fly_tenant.toml"),
            format!("totp_key = \"{file_key}\"\nseed_password = \"file-password-1234\"\n"),
        )
        .unwrap();
        std::fs::write(
            root.path().join(".env"),
            format!("KXED__FLY_TENANT__TOTP_KEY={KEY}\n"),
        )
        .unwrap();

        let file = read(root.path(), false).unwrap();
        assert_eq!(file.totp_key.expose_secret(), file_key);
        let env = read(root.path(), true).unwrap();
        assert_eq!(env.totp_key.expose_secret(), KEY);
        let password = env.seed_password.as_ref().expect("read from the file");
        assert_eq!(password.expose_secret(), "file-password-1234");
    }

    /// `totp_key` 缺失或任一项格式不对时 section 读取失败，进程不启动；报错不回显配置值。
    /// `seed_password` 可以不给：服务进程与 `seed` 之外的命令用不到它。
    #[test]
    fn missing_or_malformed_values_fail_closed_without_echoing_them() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("config")).unwrap();
        assert!(read(root.path(), false).err().unwrap().contains("totp_key"));
        std::fs::write(
            root.path().join("config/fly_tenant.toml"),
            format!("totp_key = \"{KEY}\"\n"),
        )
        .unwrap();
        assert!(read(root.path(), false).unwrap().seed_password.is_none());

        for (key, password, field) in [
            ("not-hex-secret-value", "long-enough-password", "totp_key"),
            (KEY, "shortsecret", "seed_password"),
        ] {
            std::fs::write(
                root.path().join("config/fly_tenant.toml"),
                format!("totp_key = \"{key}\"\nseed_password = \"{password}\"\n"),
            )
            .unwrap();
            let error = read(root.path(), false).err().unwrap();
            assert!(error.contains(field), "{error}");
            assert!(
                !error.contains("not-hex-secret-value") && !error.contains("shortsecret"),
                "{error}"
            );
        }
    }
}
