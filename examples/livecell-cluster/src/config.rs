//! 示例自己的 `livecell_cluster` 配置段，与框架配置同样来自 `config/`、`.env` 与 `KXED__LIVECELL_CLUSTER__*`。
//! 默认都为空：共享目录若默认取相对路径，多进程会各写各的 CWD；上传 token 密钥各进程不同会互相验不过；
//! broadcast token 为空时门禁路由回 404。

use kxed::config::SecretString;
use kxed::plugins::livecell::UploadTokenKey;
use kxed::prelude::*;

#[derive(Deserialize, ConfigSection)]
#[config(check = check_cluster)]
pub struct LivecellClusterConfig {
    #[config(default = "")]
    pub shared_dir: String,
    pub upload_token_secret: Option<SecretString>,
    pub broadcast_token: Option<SecretString>,
}

/// 对象存储模式不读共享目录与这把密钥，两项只在共享目录模式下必填。
fn check_cluster(config: &LivecellClusterConfig) -> Result<(), &'static str> {
    if cfg!(feature = "object-store") {
        return Ok(());
    }
    if config.shared_dir.is_empty() {
        return Err(
            "set livecell_cluster.shared_dir (KXED__LIVECELL_CLUSTER__SHARED_DIR) to a cluster-shared directory",
        );
    }
    if config.upload_token_key().is_none() {
        return Err(
            "set livecell_cluster.upload_token_secret (KXED__LIVECELL_CLUSTER__UPLOAD_TOKEN_SECRET) to one secret of at least 32 bytes shared by every process",
        );
    }
    Ok(())
}

impl LivecellClusterConfig {
    pub fn broadcast_token(&self) -> Option<&str> {
        self.broadcast_token
            .as_ref()
            .map(|token| token.expose_secret())
            .filter(|token| !token.is_empty())
    }

    /// 共享目录模式签发上传 token 的密钥，至少 32 字节；全集群与重启前后必须相同。
    pub fn upload_token_key(&self) -> Option<UploadTokenKey> {
        let secret = self.upload_token_secret.as_ref()?;
        UploadTokenKey::from_secret(secret.expose_secret().as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::LivecellClusterConfig;
    use kxed::config::ConfigError;
    use kxed::prelude::*;

    const SHARED: [(&str, &str); 2] = [
        ("livecell_cluster.shared_dir", "/srv/shared"),
        (
            "livecell_cluster.upload_token_secret",
            "0123456789abcdef0123456789abcdef",
        ),
    ];

    fn read(
        overrides: &[(&str, &str)],
    ) -> Result<std::sync::Arc<LivecellClusterConfig>, ConfigError> {
        let mut loader = ConfigLoader::testing();
        for (path, value) in overrides {
            loader = loader.with_override(path, value).unwrap();
        }
        loader.load().unwrap().config::<LivecellClusterConfig>()
    }

    /// 空 token 与未设置同义，部署模板漏删空值也不会打开门禁路由。
    #[test]
    fn unset_or_empty_broadcast_tokens_keep_the_route_closed() {
        assert_eq!(read(&SHARED).unwrap().broadcast_token(), None);
        let empty = [
            SHARED[0],
            SHARED[1],
            ("livecell_cluster.broadcast_token", ""),
        ];
        assert_eq!(read(&empty).unwrap().broadcast_token(), None);

        let set = [
            SHARED[0],
            SHARED[1],
            ("livecell_cluster.broadcast_token", "smoke-token"),
        ];
        let set = read(&set).unwrap();
        assert_eq!(set.shared_dir, "/srv/shared");
        assert_eq!(set.broadcast_token(), Some("smoke-token"));
        assert!(set.upload_token_key().is_some());
    }

    /// 共享目录模式下两项都没有安全默认值：缺目录或密钥短于 32 字节时读 section 即失败，预检与 start 同一结论。
    #[cfg(not(feature = "object-store"))]
    #[test]
    fn the_shared_dir_mode_refuses_a_missing_dir_or_a_short_secret() {
        let missing_dir = read(&[SHARED[1]]).err().unwrap().to_string();
        assert!(
            missing_dir.contains("livecell_cluster.shared_dir"),
            "{missing_dir}"
        );

        let short = [
            SHARED[0],
            ("livecell_cluster.upload_token_secret", "too-short"),
        ];
        let short = read(&short).err().unwrap().to_string();
        assert!(
            short.contains("livecell_cluster.upload_token_secret"),
            "{short}"
        );
        assert!(!short.contains("too-short"), "{short}");
    }

    /// 对象存储模式不读共享目录与那把密钥，两项都缺也能读出 section。
    #[cfg(feature = "object-store")]
    #[test]
    fn object_store_mode_does_not_require_the_shared_dir() {
        let unset = read(&[]).unwrap();
        assert!(unset.shared_dir.is_empty());
        assert!(unset.upload_token_key().is_none());
    }
}
