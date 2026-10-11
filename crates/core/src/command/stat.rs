use super::is_path_segment;
use crate::plugin::{PluginError, PluginResult};
use parking_lot::Mutex;
use serde_json::{Map, Value};
use std::sync::Arc;

/// 一段 plugin 统计的取值函数，每次 `/stat` 请求调用一次，必须只读进程内数据、不阻塞。
pub type StatFn = Arc<dyn Fn() -> Value + Send + Sync>;

/// plugin 向 management `/stat` 贡献统计段的入口，以 framework state 提供；段落出现在响应的 `plugins.<name>` 下。
/// 进程内数据（例如 Livecell 的 page 数）只能从持有它的进程取，命令进程里的同名 state 只反映命令进程自己。
/// `/stat` 不带认证，框架不过滤段落：只放计数与状态，不放配置值、凭据、连接串与用户数据。
#[derive(Clone, Default)]
pub struct StatSections {
    sections: Arc<Mutex<Vec<(&'static str, StatFn)>>>,
}

impl StatSections {
    /// `name` 写小写 kebab-case，同名段重复登记返回错误。`section` 的返回值原样进入无认证的 `/stat` 响应，
    /// 不得含配置值、凭据与用户数据。
    pub fn register<F>(&self, name: &'static str, section: F) -> PluginResult
    where
        F: Fn() -> Value + Send + Sync + 'static,
    {
        if !is_path_segment(name) {
            return Err(PluginError::message(format!(
                "stat section name {name:?} must be lowercase kebab-case"
            )));
        }
        let mut sections = self.sections.lock();
        if sections.iter().any(|(registered, _)| *registered == name) {
            return Err(PluginError::message(format!(
                "duplicate stat section {name}"
            )));
        }
        sections.push((name, Arc::new(section)));
        Ok(())
    }

    /// 取值函数在锁外调用，避免某段取值时再登记而死锁。
    pub fn snapshot(&self) -> Map<String, Value> {
        let sections = self.sections.lock().clone();
        sections
            .into_iter()
            .map(|(name, section)| (name.to_owned(), section()))
            .collect()
    }
}
