//! page root 的渲染与宿主运行期限额：store 快照的体积上限由宿主配置决定，
//! 构造期的 LivewireLimits 拿不到它。

use crate::{Html, HtmlDiv, LiveComponent, RenderContext, RenderOperation, ToHtml, Viewer};
use std::collections::BTreeSet;

/// 宿主在 start 期注入的限额覆盖。默认值来自构造期的 LivewireLimits，
/// 宿主未注入时行为与注入前逐字节相同。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct HostLimits {
    pub(super) max_store_bytes: usize,
    pub(super) max_pending_uploads: usize,
}

impl HostLimits {
    pub(super) fn from_config(config: &super::LivewireLimits) -> Self {
        Self {
            max_store_bytes: config.max_store_bytes,
            max_pending_uploads: config.max_pending_uploads,
        }
    }
}

/// store 快照的渲染策略。`known_sensitive` 跨渲染累积：Wizard 的非活动 step 与
/// visible(false) 分支这次根本不渲染，只用本次收集到的标记会把上一步的明文放回快照。
pub(super) struct Snapshot<'a> {
    pub(super) restore: bool,
    pub(super) max_store_bytes: usize,
    pub(super) known_sensitive: &'a mut BTreeSet<String>,
}

pub(super) fn render_page(
    component: &dyn LiveComponent,
    context: RenderContext<'_>,
    viewer: &Viewer,
    operation: RenderOperation,
    field_store: &serde_json::Value,
    snapshot: Snapshot<'_>,
) -> Html {
    let Snapshot {
        restore,
        max_store_bytes,
        known_sensitive,
    } = snapshot;
    let page = context.component_id();
    let schema_state = crate::schema::store::merge_schema(component.schema_state(), field_store);
    let (body, sensitive) = crate::schema::sensitive::collect(|| {
        component.render(
            context
                .with_schema(&schema_state, viewer, operation)
                .restore_enabled(restore),
        )
    });
    known_sensitive.extend(sensitive);
    let mut root = HtmlDiv::new()
        .id(format!("lw-{page}"))
        .data("livewire-id", page)
        .child(body);
    if restore && field_store.as_object().is_some_and(|map| !map.is_empty()) {
        // 快照是客户端自己写进 field_store 的值的回显，不是组件状态导出；
        // 挂在 page root 尾部供浏览器在重挂时整块抓取。敏感字段在渲染期登记，
        // 序列化前整条剔除。
        let paths: Vec<String> = known_sensitive.iter().cloned().collect();
        let redacted = crate::schema::sensitive::redact(field_store, &paths);
        let store = redacted.as_ref().unwrap_or(field_store);
        root = match crate::markup::json_script(store, max_store_bytes) {
            Some(script) => root.child(script),
            None => root.data("livewire-store-truncated", "1"),
        };
    }
    root.to_html()
}
