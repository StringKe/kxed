//! 应用自己的配置只有演示账户的密码：源码里的种子密码就是真实凭据，所以没有默认值。只有 `db seed` 用它，
//! 服务进程与其他命令不必给。TOTP 密钥归 Fly 账户入口，是 `fly.accounts.totp_key`。

use kxed::config::SecretString;
use kxed::plugins::livecell::fly::seaorm::account::MIN_PASSWORD_CHARS;
use kxed::prelude::*;

#[derive(Deserialize, ConfigSection)]
#[config(check = check_tenant)]
pub struct FlyTenantConfig {
    /// 演示账户的密码，只在运行 `db seed` 的那个进程里设。
    pub seed_password: Option<SecretString>,
}

fn check_tenant(config: &FlyTenantConfig) -> Result<(), String> {
    let short =
        |password: &SecretString| password.expose_secret().chars().count() < MIN_PASSWORD_CHARS;
    if config.seed_password.as_ref().is_some_and(short) {
        return Err(format!(
            "seed_password must be at least {MIN_PASSWORD_CHARS} characters"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// `KXED__FLY_TENANT__SEED_PASSWORD` 覆盖文件：双下划线分层，namespace 里的单下划线保留。
    #[test]
    fn environment_values_override_the_config_file() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("config")).unwrap();
        std::fs::write(
            root.path().join("config/fly_tenant.toml"),
            "seed_password = \"file-password-1234\"\n",
        )
        .unwrap();
        std::fs::write(
            root.path().join(".env"),
            "KXED__FLY_TENANT__SEED_PASSWORD=dotenv-password-5678\n",
        )
        .unwrap();

        let file = read(root.path(), false).unwrap();
        let password = file.seed_password.as_ref().expect("read from the file");
        assert_eq!(password.expose_secret(), "file-password-1234");
        let env = read(root.path(), true).unwrap();
        let password = env.seed_password.as_ref().expect("read from .env");
        assert_eq!(password.expose_secret(), "dotenv-password-5678");
    }

    /// 不给种子密码时照常读到：服务进程与 `db seed` 之外的命令用不到它；给了而太短时读取失败，报错不回显取值。
    #[test]
    fn a_short_seed_password_fails_closed_without_echoing_it() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("config")).unwrap();
        assert!(read(root.path(), false).unwrap().seed_password.is_none());

        std::fs::write(
            root.path().join("config/fly_tenant.toml"),
            "seed_password = \"shortsecret\"\n",
        )
        .unwrap();
        let error = read(root.path(), false).err().unwrap();
        assert!(error.contains("seed_password"), "{error}");
        assert!(!error.contains("shortsecret"), "{error}");
    }
}
