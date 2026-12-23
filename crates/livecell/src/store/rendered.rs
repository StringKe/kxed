//! 渲染期登记的集合。runtime 只为页面渲染过的集合在 store 里建立数组、接受客户端引用，页面没有渲染的组件 state 因此不会经 store 或快照流出。
//! 登记走 thread-local，理由与敏感字段标记相同：字段可能位于渲染树的任意深度。

use serde_json::Value;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

/// 一个集合或计数字段这次是怎样渲染的。
#[derive(Clone, Debug, PartialEq)]
pub enum RenderedCollection {
    /// 按合并视图里的数组渲染：条目来自组件 state 或 field store。
    View,
    /// 合并视图里没有数组，按声明值渲染；这组值同时是提交面上的取值。
    Declared(Vec<Value>),
    /// 计数字段展示的当前值（向导的当前步、月历的当前月序号）与它依据的合并视图取值 `read`。
    /// `$field.next` 与 `$field.prev` 在 `read` 未变时从 `shown` 起算。
    Cursor { shown: i64, read: Option<Value> },
    /// 集合里每个可复制条目（键取 `item_keys`）在页面上渲染过的相对字段路径，登记在 `{集合路径}:copy` 下；`$field.duplicate` 只复制这些路径，`""` 表示整条。
    Copies(BTreeMap<String, Vec<String>>),
    /// 整组选项控件这次渲染出的全部选项取值，登记在 `{字段路径}:options` 下；该字段的整值写入只替换这些取值。
    Options(Vec<Value>),
    /// 这次按禁用或只读渲染的全部字段路径（`item_path` 的身份形态），整组登记在 `:locked` 一个键下；
    /// 浏览器发来的写入落在其中一条路径上、其下，或整值写到它的祖先时都不落地。
    Locked(BTreeSet<String>),
    /// 这次渲染出可用直传选择框的全部上传目标（浏览器在 `X-Kxed-Upload-Field` 里回传的原文），整组登记在 `:direct_uploads` 一个键下；直传授权只签给其中的目标。
    DirectUploads(BTreeSet<String>),
    /// 这次渲染出开启了外部图片转存的可编辑字段（写法同 `DirectUploads`），整组登记在 `:import_uploads` 一个键下；转存授权只给其中的目标。
    ImportUploads(BTreeSet<String>),
    /// 当前页面声明的上传来源资源与记录 ID，登记在 `:upload_page` 下。
    UploadPage {
        resource: Option<String>,
        record_id: Option<String>,
    },
    /// 按上传目标键登记的控件级只读元数据，整组登记在 `:upload_contexts` 下供 `UploadHandler` 读取。
    UploadContexts(BTreeMap<String, BTreeMap<String, String>>),
    /// 这次渲染出的可分片送达的字段与各自的长度上限，键是条目下标记作 `*` 的路径，整组登记在 `:long_values` 下。
    LongValues(BTreeMap<String, usize>),
}

/// `Copies` 登记所在的路径后缀。
pub(crate) const COPIES_SUFFIX: &str = ":copy";
/// `Options` 登记所在的路径后缀。
pub(crate) const OPTIONS_SUFFIX: &str = ":options";
/// `Locked` 登记所在的键。
pub(crate) const LOCKED_KEY: &str = ":locked";
/// `DirectUploads` 登记所在的键。
pub(crate) const DIRECT_UPLOADS_KEY: &str = ":direct_uploads";
/// `ImportUploads` 登记所在的键。
pub(crate) const IMPORT_UPLOADS_KEY: &str = ":import_uploads";
/// `UploadPage` 登记所在的键。
pub(crate) const UPLOAD_PAGE_KEY: &str = ":upload_page";
/// `UploadContexts` 登记所在的键。
pub(crate) const UPLOAD_CONTEXTS_KEY: &str = ":upload_contexts";
/// `LongValues` 登记所在的键。
pub(crate) const LONG_VALUES_KEY: &str = ":long_values";

pub type RenderedCollections = BTreeMap<String, RenderedCollection>;

thread_local! {
    static RENDERED: RefCell<Option<RenderedCollections>> = const { RefCell::new(None) };
}

/// 嵌套调用保存并还原外层收集器，内层登记同时冒泡到外层。
pub(crate) fn collect<R>(render: impl FnOnce() -> R) -> (R, RenderedCollections) {
    let mut restore = Restore(Some(
        RENDERED.with(|cell| cell.borrow_mut().replace(BTreeMap::new())),
    ));
    let rendered = render();
    let previous = restore.0.take().flatten();
    let collected = RENDERED
        .with(|cell| std::mem::replace(&mut *cell.borrow_mut(), previous))
        .unwrap_or_default();
    for (path, collection) in &collected {
        register(path, collection.clone());
    }
    (rendered, collected)
}

/// 渲染 panic 时还原外层收集器，否则本线程后续渲染会一直往残留的收集器里登记。
struct Restore(Option<Option<RenderedCollections>>);

impl Drop for Restore {
    fn drop(&mut self) {
        if let Some(previous) = self.0.take() {
            RENDERED.with(|cell| *cell.borrow_mut() = previous);
        }
    }
}

/// 集合按合并视图里 `path` 上的数组渲染。
pub fn show(path: &str) {
    register(path, RenderedCollection::View);
}

/// 集合按声明值渲染。
pub fn declare(path: &str, items: Vec<Value>) {
    register(path, RenderedCollection::Declared(items));
}

/// 计数字段按 `shown` 展示，`read` 是渲染时从合并视图读到的取值。
pub fn cursor(path: &str, shown: i64, read: Option<Value>) {
    register(path, RenderedCollection::Cursor { shown, read });
}

/// 集合 `path` 里身份为 `key` 的条目可以复制，`fields` 是它这次渲染过的相对字段路径。
pub fn copyable(path: &str, key: &str, fields: Vec<String>) {
    RENDERED.with(|cell| {
        if let Some(rendered) = cell.borrow_mut().as_mut() {
            let entry = rendered
                .entry(format!("{path}{COPIES_SUFFIX}"))
                .or_insert_with(|| RenderedCollection::Copies(BTreeMap::new()));
            if let RenderedCollection::Copies(items) = entry {
                items.insert(key.to_string(), fields);
            }
        }
    });
}

/// 字段 `path` 按整组选项渲染，`values` 是页面上渲染出的全部选项取值。
pub fn options(path: &str, values: Vec<Value>) {
    register(
        &format!("{path}{OPTIONS_SUFFIX}"),
        RenderedCollection::Options(values),
    );
}

/// 字段 `path` 按禁用或只读渲染，页面上没有它的可编辑控件与集合按钮。条目里的字段传 `item_path` 换算后的名字。
pub fn locked(path: &str) {
    register(
        LOCKED_KEY,
        RenderedCollection::Locked(BTreeSet::from([path.to_string()])),
    );
}

/// 上传目标 `target` 渲染成可用的直传选择框，host 只为它签发直传授权。
pub fn direct_upload(target: &str) {
    register(
        DIRECT_UPLOADS_KEY,
        RenderedCollection::DirectUploads(BTreeSet::from([target.to_string()])),
    );
}

/// 最近一次渲染是否为 `target` 登记过直传。
pub(crate) fn allows_direct_upload(collections: &RenderedCollections, target: &str) -> bool {
    matches!(
        collections.get(DIRECT_UPLOADS_KEY),
        Some(RenderedCollection::DirectUploads(targets)) if targets.contains(target)
    )
}

/// 上传目标 `target` 开启了外部图片转存，host 只为登记过的目标授权转存。
pub fn import_upload(target: &str) {
    register(
        IMPORT_UPLOADS_KEY,
        RenderedCollection::ImportUploads(BTreeSet::from([target.to_string()])),
    );
}

/// 最近一次渲染是否为 `target` 登记过转存。
pub(crate) fn allows_import(collections: &RenderedCollections, target: &str) -> bool {
    matches!(
        collections.get(IMPORT_UPLOADS_KEY),
        Some(RenderedCollection::ImportUploads(targets)) if targets.contains(target)
    )
}

/// 登记当前渲染页面所属的资源名与记录 ID（Fly 新建/编辑页自动调用）。
pub fn upload_page(resource: Option<String>, record_id: Option<String>) {
    register(
        UPLOAD_PAGE_KEY,
        RenderedCollection::UploadPage {
            resource,
            record_id,
        },
    );
}

/// 为上传目标 `target` 登记服务端可信控件元数据。
pub fn upload_context(target: &str, metadata: BTreeMap<String, String>) {
    if metadata.is_empty() {
        return;
    }
    register(
        UPLOAD_CONTEXTS_KEY,
        RenderedCollection::UploadContexts(BTreeMap::from([(target.to_string(), metadata)])),
    );
}

/// 字段 `path` 的取值可以分片送达，长度不超过 `max_bytes`。
pub fn long_value(path: &str, max_bytes: usize) {
    register(
        LONG_VALUES_KEY,
        RenderedCollection::LongValues(BTreeMap::from([(shape(path), max_bytes)])),
    );
}

/// 从最近一次渲染登记中拼出指定上传目标的 [`crate::UploadCtx`]。
pub(crate) fn upload_context_of(
    collections: &RenderedCollections,
    path: &str,
    target: &str,
) -> crate::UploadCtx {
    let (resource, record_id) = match collections.get(UPLOAD_PAGE_KEY) {
        Some(RenderedCollection::UploadPage {
            resource,
            record_id,
        }) => (resource.clone(), record_id.clone()),
        _ => (None, None),
    };
    let metadata = match collections.get(UPLOAD_CONTEXTS_KEY) {
        Some(RenderedCollection::UploadContexts(entries)) => {
            entries.get(target).cloned().unwrap_or_default()
        }
        _ => BTreeMap::new(),
    };
    crate::UploadCtx {
        path: path.to_owned(),
        resource,
        record_id,
        metadata,
    }
}

/// 本次渲染里已按声明值登记在 `path` 的集合。
pub(super) fn declared(path: &str) -> Option<Vec<Value>> {
    RENDERED.with(|cell| match cell.borrow().as_ref()?.get(path)? {
        RenderedCollection::Declared(items) => Some(items.clone()),
        _ => None,
    })
}

/// 同一个键再次登记时覆盖，`Locked`、`DirectUploads` 与 `ImportUploads` 例外：整组共用一个键，后到的并进已有的集合。
pub fn register(path: &str, collection: RenderedCollection) {
    RENDERED.with(|cell| {
        let mut cell = cell.borrow_mut();
        let Some(rendered) = cell.as_mut() else {
            return;
        };
        match (rendered.get_mut(path), &collection) {
            (
                Some(RenderedCollection::LongValues(fields)),
                RenderedCollection::LongValues(more),
            ) => {
                fields.extend(more.iter().map(|(path, limit)| (path.clone(), *limit)));
                return;
            }
            (Some(RenderedCollection::Locked(paths)), RenderedCollection::Locked(more))
            | (
                Some(RenderedCollection::DirectUploads(paths)),
                RenderedCollection::DirectUploads(more),
            )
            | (
                Some(RenderedCollection::ImportUploads(paths)),
                RenderedCollection::ImportUploads(more),
            ) => {
                paths.extend(more.iter().cloned());
                return;
            }
            (
                Some(RenderedCollection::UploadContexts(existing)),
                RenderedCollection::UploadContexts(more),
            ) => {
                for (target, meta) in more {
                    existing
                        .entry(target.clone())
                        .or_default()
                        .extend(meta.iter().map(|(k, v)| (k.clone(), v.clone())));
                }
                return;
            }
            _ => {}
        }
        rendered.insert(path.to_string(), collection);
    });
}

/// 下标段换成 `*` 的路径形状。嵌套集合按形状比对：重挂回放的数组可能已经重排，条目下标与上一次渲染登记的不同。
pub(crate) fn shape(path: &str) -> String {
    path.split('.')
        .map(|segment| match super::budget::index(segment) {
            Some(_) => "*",
            None => segment,
        })
        .collect::<Vec<_>>()
        .join(".")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn registrations_bubble_up_and_are_dropped_outside_a_render() {
        let ((), outer) = collect(|| {
            declare("tags", vec![json!("a")]);
            let ((), inner) = collect(|| show("rows"));
            assert_eq!(inner.len(), 1);
        });
        assert_eq!(
            outer.get("tags"),
            Some(&RenderedCollection::Declared(vec![json!("a")]))
        );
        assert_eq!(outer.get("rows"), Some(&RenderedCollection::View));
        show("leaked");
        let ((), empty) = collect(|| ());
        assert!(empty.is_empty());
        assert_eq!(shape("members.12.phones"), "members.*.phones");
    }

    #[test]
    fn direct_upload_targets_accumulate_under_one_key() {
        let ((), rendered) = collect(|| {
            direct_upload("field:report");
            locked("notes");
            direct_upload("field:lines.0.scan");
        });
        assert!(allows_direct_upload(&rendered, "field:report"));
        assert!(allows_direct_upload(&rendered, "field:lines.0.scan"));
        assert!(!allows_direct_upload(&rendered, "field:notes"));
        assert!(!allows_direct_upload(&BTreeMap::new(), "field:report"));
    }

    #[test]
    fn a_panicking_render_restores_the_outer_collector() {
        let ((), outer) = collect(|| {
            let unwound = std::panic::catch_unwind(|| {
                collect(|| {
                    show("inner");
                    panic!("render failed");
                })
            });
            assert!(unwound.is_err());
            show("after");
        });
        assert_eq!(outer.keys().collect::<Vec<_>>(), ["after"]);
    }
}
