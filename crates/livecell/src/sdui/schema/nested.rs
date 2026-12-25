//! 容器字段的子字段展开。Repeater 与 Builder 的子字段按条目限定成 `lines.0.qty` 这类名字，`Schema` 不暴露子节点，因此服务端用一次收集渲染取回它们，校验与提交面据此逐条执行子字段声明。

use super::{Closure, ClosureCtx, Field};
use crate::sdui::store::rendered::RenderedCollection;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

/// 在给定上下文里渲染容器自身，结果 HTML 丢弃，只为让子字段经过 `PreparedField::new`。
pub(crate) type NestedRender = Arc<dyn Fn(&ClosureCtx<'_>) + Send + Sync>;

pub(crate) type Collector = Mutex<Vec<NestedField>>;

/// 一次收集渲染里出现的子字段：限定后的名字、求值作用域、字段声明本身与字段声明的初始值。
pub(crate) struct NestedField {
    pub name: String,
    pub scope: String,
    pub field: Field,
    pub default: Option<serde_json::Value>,
}

/// 正常渲染时按条目记下页面可见渲染过的字段名。
pub(crate) type PathSink = Mutex<Vec<String>>;

pub(crate) fn record(ctx: &ClosureCtx<'_>, name: &str, field: &Field) {
    if let Some(paths) = ctx.paths() {
        if field
            .visible
            .get(&ctx.for_field(name, field.state.as_deref()))
        {
            paths
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(name.to_string());
        }
    }
    if let Some(collector) = ctx.collector() {
        collector
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(NestedField {
                name: name.to_string(),
                scope: ctx.scope().to_string(),
                field: field.clone(),
                default: None,
            });
    }
}

/// 收集渲染时记下字段声明的初始值，供校验与提交面在 store 缺席该键时补齐展示值。
pub(crate) fn record_default(ctx: &ClosureCtx<'_>, name: &str, value: serde_json::Value) {
    let Some(collector) = ctx.collector() else {
        return;
    };
    let mut entries = collector.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(entry) = entries.iter_mut().rev().find(|entry| entry.name == name) {
        entry.default = Some(value);
    }
}

/// 按渲染顺序返回容器下的全部子字段，外层容器排在自己的子字段之前，同名只保留第一次。
pub(crate) fn expand(field: &Field, ctx: &ClosureCtx<'_>) -> Vec<NestedField> {
    let Some(render) = &field.nested else {
        return Vec::new();
    };
    let collector = Collector::default();
    render(&ctx.collecting_into(&collector));
    let mut seen = BTreeSet::from([field.prepare(ctx).name]);
    collector
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .into_iter()
        .filter(|nested| seen.insert(nested.name.clone()))
        .collect()
}

/// 收集渲染时一律出表单：预览只改变展示，store 里的块值仍按子字段声明校验与排除。
pub(crate) fn collecting(ctx: &ClosureCtx<'_>) -> bool {
    ctx.collector().is_some()
}

/// 收集渲染与骨架形状推导都会丢弃 HTML，因此一并抑制对 thread-local 渲染登记表的副作用。
pub(crate) fn suppress_side_effects(ctx: &ClosureCtx<'_>) -> bool {
    collecting(ctx) || ctx.is_shaping()
}

/// 静态全量收集时，条件隐藏的布局容器也要向下遍历子 schema（仅收集字段，不输出 DOM 也不影响校验与提交面）。
pub(crate) fn collecting_hidden(ctx: &ClosureCtx<'_>) -> bool {
    ctx.includes_hidden_containers()
}

/// 向 runtime 登记集合的渲染方式。收集渲染的 HTML 会被丢弃，其中的集合（例如预览块里的）并没有出现在页面上，登记了就等于为未渲染的 state 开放客户端引用。
pub(crate) fn register_rendered(ctx: &ClosureCtx<'_>, name: &str, collection: RenderedCollection) {
    if !suppress_side_effects(ctx) {
        crate::sdui::store::rendered::register(name, collection);
    }
}

/// 上传目标 `target` 渲染成可用的直传选择框，host 只为它签发直传授权。收集渲染不登记，理由同上。
pub(crate) fn register_direct_upload(ctx: &ClosureCtx<'_>, target: &str) {
    if !suppress_side_effects(ctx) {
        crate::sdui::store::rendered::direct_upload(target);
    }
}

/// 上传目标 `target` 开启了外部图片转存，host 只为它授权转存。收集渲染不登记，理由同上。
pub(crate) fn register_import_upload(ctx: &ClosureCtx<'_>, target: &str) {
    if !suppress_side_effects(ctx) {
        crate::sdui::store::rendered::import_upload(target);
    }
}

/// 上传目标 `target` 附带服务端可信元数据，空键跳过，一条都没有时不登记。收集渲染不登记，理由同上。
pub(crate) fn register_upload_context(
    ctx: &ClosureCtx<'_>,
    target: &str,
    entries: &[(Closure<String>, Closure<String>)],
) {
    if suppress_side_effects(ctx) {
        return;
    }
    let metadata: BTreeMap<String, String> = entries
        .iter()
        .map(|(key, value)| (key.get(ctx), value.get(ctx)))
        .filter(|(key, _)| !key.is_empty())
        .collect();
    if !metadata.is_empty() {
        crate::sdui::store::rendered::upload_context(target, metadata);
    }
}

/// 字段 `name` 按禁用或只读渲染：runtime 丢弃浏览器发来的、落在这条路径上或其下的写入。收集渲染不登记，理由同上。
pub(crate) fn register_locked(ctx: &ClosureCtx<'_>, name: &str) {
    if !suppress_side_effects(ctx) {
        crate::sdui::store::rendered::locked(name);
    }
}

/// 字段 `name` 按整组选项渲染，`values` 是渲染出的全部选项取值。收集渲染不登记，理由同上。
pub(crate) fn register_options(ctx: &ClosureCtx<'_>, name: &str, values: Vec<serde_json::Value>) {
    if !suppress_side_effects(ctx) {
        crate::sdui::store::rendered::options(name, values);
    }
}

/// 字段 `name` 的取值可以分片送达，长度不超过 `max_bytes`。收集渲染不登记，理由同上。
pub(crate) fn register_long_value(ctx: &ClosureCtx<'_>, name: &str, max_bytes: usize) {
    if !suppress_side_effects(ctx) {
        crate::sdui::store::rendered::long_value(name, max_bytes);
    }
}

/// 条目 `key` 可以经 `$field.duplicate` 复制，只复制 `fields` 这些相对路径。收集渲染不登记，理由同上。
pub(crate) fn register_copies(ctx: &ClosureCtx<'_>, name: &str, key: &str, fields: Vec<String>) {
    if !suppress_side_effects(ctx) {
        crate::sdui::store::rendered::copyable(name, key, fields);
    }
}

/// 一个条目在本次正常渲染里页面可见的子字段相对路径。`$field.duplicate` 只复制这些路径，装载记录里未渲染的键（包括预览块里没有出现的表单字段）因此不会经复制进入 store 与快照。
#[derive(Default)]
pub(crate) struct RenderedPaths(Vec<String>);

impl RenderedPaths {
    /// 渲染条目 `scope`，`enabled` 时顺带记下其中的字段路径；外层条目同样需要这些路径，因此转交给外层。
    pub(crate) fn record<T>(
        ctx: &ClosureCtx<'_>,
        scope: &str,
        enabled: bool,
        render: impl FnOnce(&ClosureCtx<'_>) -> T,
    ) -> (T, Self) {
        if !enabled {
            return (render(ctx), Self::default());
        }
        let sink = PathSink::default();
        let output = render(&ctx.recording_into(&sink));
        let names = sink.into_inner().unwrap_or_else(PoisonError::into_inner);
        let fields = names
            .iter()
            .filter_map(|name| match name.strip_prefix(scope)? {
                "" => Some(String::new()),
                rest => rest.strip_prefix('.').map(str::to_string),
            })
            .collect();
        if let Some(outer) = ctx.paths() {
            outer
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend(names);
        }
        (output, Self(fields))
    }

    pub(crate) fn fields(self) -> Vec<String> {
        self.0
    }
}
