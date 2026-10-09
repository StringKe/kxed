//! 示例自己的 `livecell_cluster` 配置段，与框架配置同样来自 `config/`、`.env` 与 `KXED__LIVECELL_CLUSTER__*`。
//! 默认都为空：共享目录若默认取相对路径，多进程会各写各的 CWD；上传 token 密钥各进程不同会互相验不过；
//! broadcast token 为空时不注册门禁路由。

use kxed::config::SecretString;
use kxed::plugins::livecell::UploadTokenKey;
use kxed::prelude::*;

#[derive(Deserialize, ConfigSection)]
pub struct LivecellClusterConfig {
    #[cfg_attr(feature = "object-store", allow(dead_code))]
    #[config(default = "")]
    pub shared_dir: String,
    #[cfg_attr(feature = "object-store", allow(dead_code))]
    pub upload_token_secret: Option<SecretString>,
    pub broadcast_token: Option<SecretString>,
}

impl LivecellClusterConfig {
    pub fn broadcast_token(&self) -> Option<&str> {
        self.broadcast_token
            .as_ref()
            .map(|token| token.expose_secret())
            .filter(|token| !token.is_empty())
    }

    /// 共享目录模式签发上传 token 的密钥，至少 32 字节；全集群与重启前后必须相同。
    #[cfg_attr(feature = "object-store", allow(dead_code))]
    pub fn upload_token_key(&self) -> Option<UploadTokenKey> {
        let secret = self.upload_token_secret.as_ref()?;
        UploadTokenKey::from_secret(secret.expose_secret().as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::LivecellClusterConfig;
    use kxed::prelude::*;

    fn read(overrides: &[(&str, &str)]) -> std::sync::Arc<LivecellClusterConfig> {
        let mut loader = ConfigLoader::testing();
        for (path, value) in overrides {
            loader = loader.with_override(path, value).unwrap();
        }
        loader
            .load()
            .unwrap()
            .config::<LivecellClusterConfig>()
            .unwrap()
    }

    /// 没有配置时共享目录为空、没有上传密钥、门禁路由不注册；空 token 与未设置同义，部署模板漏删空值也不会打开路由。
    #[test]
    fn unset_or_empty_values_leave_the_upload_dir_unset_and_the_route_off() {
        let unset = read(&[]);
        assert!(unset.shared_dir.is_empty());
        assert!(unset.upload_token_key().is_none());
        assert_eq!(unset.broadcast_token(), None);
        assert_eq!(
            read(&[("livecell_cluster.broadcast_token", "")]).broadcast_token(),
            None
        );

        let set = read(&[
            ("livecell_cluster.shared_dir", "/srv/shared"),
            ("livecell_cluster.broadcast_token", "smoke-token"),
            (
                "livecell_cluster.upload_token_secret",
                "0123456789abcdef0123456789abcdef",
            ),
        ]);
        assert_eq!(set.shared_dir, "/srv/shared");
        assert_eq!(set.broadcast_token(), Some("smoke-token"));
        assert!(set.upload_token_key().is_some());
    }

    /// 短于 32 字节的密钥可被穷举，按未配置处理，启动时报错而不是签出弱 token。
    #[test]
    fn short_upload_secrets_are_refused() {
        let short = read(&[("livecell_cluster.upload_token_secret", "too-short")]);
        assert!(short.upload_token_key().is_none());
    }
}
