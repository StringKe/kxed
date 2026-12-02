//! page region（`lc-{page}`）的渲染与宿主运行期限额：store 快照的体积上限由宿主配置决定，不在构造期的 LivecellLimits 里。

use crate::store::rendered::RenderedCollections;
use crate::{ComponentBox, Html, HtmlDiv, RenderCtx, RenderOperation, ToHtml, Viewer};
use std::collections::BTreeSet;

/// 只由 `LivecellRuntime::set_host_limits` 设置的两个限额，不进 LivecellLimits：同一项有两个来源时宿主注入会静默覆盖构造值。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct HostLimits {
    pub(super) max_store_bytes: usize,
    pub(super) max_pending_uploads: usize,
}

impl Default for HostLimits {
    fn default() -> Self {
        Self {
            max_store_bytes: 256 * 1024,
            max_pending_uploads: 256,
        }
    }
}

/// store 快照的渲染策略。`known_sensitive` 跨渲染累积：Wizard 的非活动 step 与 visible(false) 分支这次根本不渲染，只用本次收集到的标记会把上一步的明文放回快照。
pub(super) struct Snapshot<'a> {
    pub(super) restore: bool,
    pub(super) max_store_bytes: usize,
    pub(super) known_sensitive: &'a mut BTreeSet<String>,
    /// 只保留本次渲染的登记：没渲染出来的集合没有可点的按钮，也不能被引用。
    pub(super) collections: &'a mut RenderedCollections,
    pub(super) language: &'a crate::Language,
}

pub(super) fn render_page<'a>(
    component: &ComponentBox,
    ctx: RenderCtx<'a>,
    viewer: &Viewer,
    operation: RenderOperation,
    field_store: &serde_json::Value,
    snapshot: Snapshot<'a>,
) -> Html {
    let Snapshot {
        restore,
        max_store_bytes,
        known_sensitive,
        collections,
        language,
    } = snapshot;
    let page = ctx.component_id();
    let schema_state = crate::store::merge_schema(component.schema_state(), field_store);
    let recovery_proof = std::sync::OnceLock::new();
    let ((body, sensitive), rendered) = crate::store::rendered::collect(|| {
        crate::store::sensitive::collect(|| {
            component.render(
                ctx.with_locale(language.locale(), language.catalog())
                    .with_schema(&schema_state, viewer, operation)
                    .with_restore(restore)
                    .with_recovery_proof(&recovery_proof),
            )
        })
    });
    #[cfg(debug_assertions)]
    crate::lint::report_page(page, body.__rendered());
    known_sensitive.extend(sensitive);
    *collections = rendered;
    let mut root = HtmlDiv::new()
        .id(format!("lc-{page}"))
        .data("livecell-id", page)
        .child(body);
    if let Some(proof) = recovery_proof.into_inner() {
        root = root.data("livecell-recovery-proof", proof);
    }
    if restore && field_store.as_object().is_some_and(|map| !map.is_empty()) {
        // 快照是客户端写进 field_store 的值的回显，组件 state 的条目只以身份或指纹引用出现，挂在 page region 尾部供浏览器重挂时整块抓取。敏感字段在渲染期登记，序列化前整条剔除。
        let paths: Vec<String> = known_sensitive.iter().cloned().collect();
        let redacted = crate::store::sensitive::redact(field_store, &paths);
        let store = redacted.as_ref().unwrap_or(field_store);
        let unpinned = crate::store::snapshot(store);
        let store = unpinned.as_ref().unwrap_or(store);
        root = match crate::markup::json_script(store, max_store_bytes) {
            Some(script) => root.child(script),
            None => root.data("livecell-store-truncated", "1"),
        };
    }
    root.to_html()
}
