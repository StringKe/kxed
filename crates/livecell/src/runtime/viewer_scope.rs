//! 页面根节点上的身份标识：浏览器按它分开存草稿与标签栏记录，同一台设备换人登录后读不到上一个人的。
//! subject 与 tenant 是明文业务 id，只输出带密钥哈希的截断值。不放登录会话 id：草稿在会话过期、重新登录之后才恢复，放了它本人也对不上。

use super::{LivecellRuntime, MountError, RuntimeInner};
use crate::Viewer;

type Key = [u8; blake3::KEY_LEN];

/// 128 位足以区分同一台设备上的账号，又不必把整段 MAC 写进 HTML 与存储 key。
const SCOPE_HEX_LEN: usize = 32;

impl LivecellRuntime {
    /// 宿主在接收页面之前装入各节点一致的派生密钥。不装时进程随机生成一把：换节点或重启后标识变了，旧草稿按别人的处理并丢弃。
    #[doc(hidden)]
    pub fn set_viewer_scope_key(&self, key: Key) -> Result<(), &'static str> {
        self.inner
            .viewer_scope_key
            .set(key)
            .map_err(|_| "Livecell viewer scope key already initialized")
    }
}

impl RuntimeInner {
    /// 匿名访问者没有标识；模拟登录与被模拟的本人是两个标识，guard 不同的同名 subject 也是。
    pub(super) fn viewer_scope(&self, viewer: &Viewer) -> Result<Option<String>, MountError> {
        if viewer.subject().is_none() && viewer.tenant().is_none() {
            return Ok(None);
        }
        let mut hasher = blake3::Hasher::new_keyed(self.viewer_scope_key()?);
        for part in [
            viewer.guard(),
            viewer.tenant(),
            viewer.subject(),
            viewer.impersonator(),
        ] {
            // 各段带存在标记与长度前缀，拼接不同的两组身份得不到同一输入。
            match part {
                Some(text) => {
                    hasher.update(&[1]);
                    hasher.update(&(text.len() as u64).to_le_bytes());
                    hasher.update(text.as_bytes());
                }
                None => {
                    hasher.update(&[0]);
                }
            }
        }
        let mut scope = hasher.finalize().to_hex().to_string();
        scope.truncate(SCOPE_HEX_LEN);
        Ok(Some(scope))
    }

    fn viewer_scope_key(&self) -> Result<&Key, MountError> {
        if let Some(key) = self.viewer_scope_key.get() {
            return Ok(key);
        }
        let mut key = [0; blake3::KEY_LEN];
        getrandom::fill(&mut key).map_err(|_| MountError::Entropy)?;
        Ok(self.viewer_scope_key.get_or_init(|| key))
    }
}
