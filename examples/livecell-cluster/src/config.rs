//! 示例自己的 `livecell_cluster` 配置段，与框架配置同样来自 `config/`、`.env` 与 `KXED__LIVECELL_CLUSTER__*`。
//! 两项都没有默认值：共享目录若默认取相对路径，多进程会各写各的 CWD；broadcast token 为空时不注册门禁路由。

use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::SecretString;

#[derive(Deserialize)]
#[serde(crate = "kxed::serde")]
pub struct LivecellClusterConfig {
    #[cfg_attr(feature = "object-store", allow(dead_code))]
    pub shared_dir: String,
    pub broadcast_token: SecretString,
}

kxed::config_section!(LivecellClusterConfig);

impl ConfigSection for LivecellClusterConfig {
    const NAMESPACE: &'static str = "livecell_cluster";

    fn defaults() -> Value {
        json!({ "shared_dir": "", "broadcast_token": "" })
    }
}

impl LivecellClusterConfig {
    pub fn broadcast_token(&self) -> Option<&str> {
        Some(self.broadcast_token.expose_secret()).filter(|token| !token.is_empty())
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
            .section::<LivecellClusterConfig>()
            .unwrap()
    }

    /// 没有配置时共享目录为空、门禁路由不注册；空 token 与未设置同义，部署模板漏删空值也不会打开路由。
    #[test]
    fn unset_or_empty_values_leave_the_upload_dir_unset_and_the_route_off() {
        let unset = read(&[]);
        assert!(unset.shared_dir.is_empty());
        assert_eq!(unset.broadcast_token(), None);
        assert_eq!(
            read(&[("livecell_cluster.broadcast_token", "")]).broadcast_token(),
            None
        );

        let set = read(&[
            ("livecell_cluster.shared_dir", "/srv/shared"),
            ("livecell_cluster.broadcast_token", "smoke-token"),
        ]);
        assert_eq!(set.shared_dir, "/srv/shared");
        assert_eq!(set.broadcast_token(), Some("smoke-token"));
    }
}
