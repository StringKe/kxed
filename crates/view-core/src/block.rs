//! 静态模板表、扁平 `BlockSnapshot` / `DynamicSlot`、`PatchFlags`、
//! 双缓冲 `BlockArena`、会话级 `DiffScratch` 与 Vue 3 五步法（头尾双指针 + LIS）Keyed Diff。

use crate::buffer::{AttrBag, AttrStr, HtmlBuffer};
use crate::render::EventScope;
use crate::wire::{KeyedPatchOp, PatchOp};
use bitflags::bitflags;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use smallvec::SmallVec;
use std::collections::HashMap;

pub const JS_MAX_SAFE_INTEGER: u64 = (1u64 << 53) - 1;

/// 会话局部模板 ID（`u32`，严格 <= JS `Number.MAX_SAFE_INTEGER`，永不发生 53 位精度截断）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WireTemplateId(pub u32);

impl WireTemplateId {
    #[inline]
    pub const fn as_u64(self) -> u64 {
        self.0 as u64
    }

    #[inline]
    pub const fn is_js_safe(self) -> bool {
        (self.0 as u64) <= JS_MAX_SAFE_INTEGER
    }
}

/// 编译期静态模板描述（零堆分配，全程序生命周期共享）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TemplateDef {
    pub id: WireTemplateId,
    pub statics: &'static [&'static str],
    pub slot_count: u32,
}

bitflags! {
    /// 编译期动态位掩码（借鉴 Vue 3 PatchFlags + 表单输入态保护标志）。
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub struct PatchFlags: u16 {
        const TEXT             = 1 << 0;
        const CLASS            = 1 << 1;
        const STYLE            = 1 << 2;
        const PROPS            = 1 << 3;
        const FULL_PROPS       = 1 << 4;
        const NEED_HYDRATION   = 1 << 5;
        const KEYED_FRAGMENT   = 1 << 6;
        const UNKEYED_FRAGMENT = 1 << 7;
        const DYNAMIC_SLOTS    = 1 << 8;
        const FORM_VALUE       = 1 << 9;
    }
}

/// 精确强类型列表键（避免字符串哈希碰撞）。
#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize)]
pub enum ListKey {
    UInt(u64),
    Int(i64),
    Str(String),
}

impl Serialize for ListKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let human = serializer.is_human_readable();
        match self {
            Self::UInt(v) => {
                if human && *v > JS_MAX_SAFE_INTEGER {
                    let s = v.to_string();
                    serializer.serialize_newtype_variant("ListKey", 2, "Str", &s)
                } else {
                    serializer.serialize_newtype_variant("ListKey", 0, "UInt", v)
                }
            }
            Self::Int(v) => {
                if human && v.unsigned_abs() > JS_MAX_SAFE_INTEGER {
                    let s = v.to_string();
                    serializer.serialize_newtype_variant("ListKey", 2, "Str", &s)
                } else {
                    serializer.serialize_newtype_variant("ListKey", 1, "Int", v)
                }
            }
            Self::Str(s) => serializer.serialize_newtype_variant("ListKey", 2, "Str", s),
        }
    }
}

impl ListKey {
    pub fn as_wire_string(&self) -> String {
        match self {
            Self::UInt(v) => v.to_string(),
            Self::Int(v) => v.to_string(),
            Self::Str(s) => s.clone(),
        }
    }

    #[inline]
    pub const fn is_js_safe(&self) -> bool {
        match self {
            Self::UInt(v) => *v <= JS_MAX_SAFE_INTEGER,
            Self::Int(v) => v.unsigned_abs() <= JS_MAX_SAFE_INTEGER,
            Self::Str(_) => true,
        }
    }
}

impl From<u64> for ListKey {
    fn from(v: u64) -> Self {
        Self::UInt(v)
    }
}
impl From<u32> for ListKey {
    fn from(v: u32) -> Self {
        Self::UInt(u64::from(v))
    }
}
impl From<usize> for ListKey {
    fn from(v: usize) -> Self {
        Self::UInt(v as u64)
    }
}
impl From<i64> for ListKey {
    fn from(v: i64) -> Self {
        Self::Int(v)
    }
}
impl From<i32> for ListKey {
    fn from(v: i32) -> Self {
        Self::Int(i64::from(v))
    }
}
impl From<String> for ListKey {
    fn from(s: String) -> Self {
        Self::Str(s)
    }
}
impl From<&str> for ListKey {
    fn from(s: &str) -> Self {
        Self::Str(s.to_owned())
    }
}

/// Keyed 列表单项快照（支持惰性 HTML 渲染：仅在新增或模板替换时按需物化 HTML）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyedItemSnapshot {
    pub key: ListKey,
    pub html: String,
    pub snapshot: BlockSnapshot,
}

impl KeyedItemSnapshot {
    /// 获取该项的完整 HTML：若已预渲染则直接返回，否则从 `snapshot` 按需物化。
    #[inline]
    pub fn resolve_html(&self) -> String {
        self.resolve_html_in_scope(EventScope::ROOT)
    }

    /// 在给定事件作用域下获取该项的完整 HTML。
    #[inline]
    pub fn resolve_html_in_scope(&self, event_scope: EventScope) -> String {
        if !self.html.is_empty() {
            self.html.clone()
        } else {
            self.snapshot.materialize_html_in_scope(event_scope)
        }
    }
}

/// 编译期静态快照重建指令（存入 `.rodata`，供惰性 HTML 物化零成本使用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotRenderOp {
    Static(usize),
    Slot { slot_id: u32, emit_anchors: bool },
    EnterRcdata,
    ExitRcdata,
    AttrAnchor(&'static str),
    EventAttr {
        event_name: &'static str,
        handler_id: u32,
    },
}

/// 扁平动态槽位枚举（仅记录动态点，静态子树零节点、零遍历）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DynamicSlot {
    /// 原始未转义纯文本（`PatchOp::SetText` 直接传输纯文本，`write_to_buf` 物化 HTML 时执行转义）。
    Text(String),
    /// 预转义 HTML 片段（用于 `PreEscaped<T>` 与通用 `RenderSsr` 回退）。
    RawHtml(String),
    UIntText(u64),
    IntText(i64),
    Attr {
        name: AttrStr,
        value: Option<String>,
    },
    AttrUInt {
        name: AttrStr,
        value: u64,
    },
    AttrInt {
        name: AttrStr,
        value: i64,
    },
    BoolAttr {
        name: AttrStr,
        enabled: bool,
    },
    Spread(AttrBag),
    Branch {
        branch_id: u32,
        html: String,
        inner: Option<Box<BlockSnapshot>>,
    },
    KeyedList(Vec<KeyedItemSnapshot>),
    Component {
        html: String,
        inner: Box<BlockSnapshot>,
    },
}

impl DynamicSlot {
    pub fn attr(name: &'static str, value: Option<String>) -> Self {
        Self::Attr {
            name: AttrStr::from_static(name),
            value,
        }
    }

    pub fn bool_attr(name: &'static str, enabled: bool) -> Self {
        Self::BoolAttr {
            name: AttrStr::from_static(name),
            enabled,
        }
    }

    fn write_to_buf(
        &self,
        slot_id: u32,
        emit_anchors: bool,
        rcdata_depth: &mut u16,
        event_scope: EventScope,
        buf: &mut HtmlBuffer,
    ) {
        let emit = emit_anchors && *rcdata_depth == 0;
        match self {
            Self::Text(s) => {
                if emit {
                    buf.push_static("<!--kx:t-->");
                }
                buf.push_escaped(s);
                if emit {
                    buf.push_static("<!--/kx:t-->");
                }
            }
            Self::RawHtml(s) => {
                if emit {
                    buf.push_static("<!--kx:t-->");
                }
                buf.push_raw(s);
                if emit {
                    buf.push_static("<!--/kx:t-->");
                }
            }
            Self::UIntText(n) => {
                if emit {
                    buf.push_static("<!--kx:t-->");
                }
                buf.push_u64(*n);
                if emit {
                    buf.push_static("<!--/kx:t-->");
                }
            }
            Self::IntText(n) => {
                if emit {
                    buf.push_static("<!--kx:t-->");
                }
                buf.push_i64(*n);
                if emit {
                    buf.push_static("<!--/kx:t-->");
                }
            }
            Self::Attr { name, value } => {
                if let Some(val) = value {
                    buf.push_static(" ");
                    buf.push_raw(name.as_str());
                    buf.push_static("=\"");
                    buf.push_attr_escaped(val);
                    buf.push_static("\"");
                }
            }
            Self::AttrUInt { name, value } => {
                buf.push_static(" ");
                buf.push_raw(name.as_str());
                buf.push_static("=\"");
                buf.push_u64(*value);
                buf.push_static("\"");
            }
            Self::AttrInt { name, value } => {
                buf.push_static(" ");
                buf.push_raw(name.as_str());
                buf.push_static("=\"");
                buf.push_i64(*value);
                buf.push_static("\"");
            }
            Self::BoolAttr { name, enabled } => {
                if *enabled {
                    buf.push_static(" ");
                    buf.push_raw(name.as_str());
                }
            }
            Self::Spread(bag) => {
                bag.write_to(buf);
            }
            Self::Branch { html, inner, .. } => {
                if emit {
                    buf.push_static("<!--kx:b:");
                    buf.push_u64(u64::from(slot_id));
                    buf.push_static("-->");
                }
                if !html.is_empty() {
                    buf.push_raw(html);
                } else if let Some(sub) = inner {
                    sub.write_materialized_with_ctx(buf, rcdata_depth, event_scope);
                }
                if emit {
                    buf.push_static("<!--/kx:b:");
                    buf.push_u64(u64::from(slot_id));
                    buf.push_static("-->");
                }
            }
            Self::KeyedList(items) => {
                if emit {
                    buf.push_static("<!--kx:b:");
                    buf.push_u64(u64::from(slot_id));
                    buf.push_static("-->");
                }
                for item in items {
                    if emit {
                        buf.push_static("<!--kx:k:");
                        match &item.key {
                            ListKey::UInt(v) => buf.push_u64(*v),
                            ListKey::Int(v) => buf.push_i64(*v),
                            ListKey::Str(s) => buf.push_escaped(s),
                        }
                        buf.push_static("-->");
                    }
                    if !item.html.is_empty() {
                        buf.push_raw(&item.html);
                    } else {
                        let item_scope = event_scope.enter_keyed_list_key(slot_id, &item.key);
                        item.snapshot
                            .write_materialized_with_ctx(buf, rcdata_depth, item_scope);
                    }
                    if emit {
                        buf.push_static("<!--/kx:k:");
                        match &item.key {
                            ListKey::UInt(v) => buf.push_u64(*v),
                            ListKey::Int(v) => buf.push_i64(*v),
                            ListKey::Str(s) => buf.push_escaped(s),
                        }
                        buf.push_static("-->");
                    }
                }
                if emit {
                    buf.push_static("<!--/kx:b:");
                    buf.push_u64(u64::from(slot_id));
                    buf.push_static("-->");
                }
            }
            Self::Component { html, inner } => {
                if emit {
                    buf.push_static("<!--kx:b:");
                    buf.push_u64(u64::from(slot_id));
                    buf.push_static("-->");
                }
                if !html.is_empty() {
                    buf.push_raw(html);
                } else {
                    let comp_scope = event_scope.enter_component(slot_id);
                    inner.write_materialized_with_ctx(buf, rcdata_depth, comp_scope);
                }
                if emit {
                    buf.push_static("<!--/kx:b:");
                    buf.push_u64(u64::from(slot_id));
                    buf.push_static("-->");
                }
            }
        }
    }
}

/// 单个模板实例的动态槽位快照（前 4 个槽位内联于栈上，零 `Vec` 堆分配）。
#[derive(Clone, Debug, Default)]
pub struct BlockSnapshot {
    pub template_id: WireTemplateId,
    pub flags: PatchFlags,
    pub slots: SmallVec<[DynamicSlot; 4]>,
    statics: &'static [&'static str],
    render_ops: &'static [SnapshotRenderOp],
}

impl PartialEq for BlockSnapshot {
    fn eq(&self, other: &Self) -> bool {
        self.template_id == other.template_id
            && self.flags == other.flags
            && self.slots == other.slots
    }
}

impl Eq for BlockSnapshot {}

impl Serialize for BlockSnapshot {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct WireBlockSnapshot<'a> {
            template_id: WireTemplateId,
            flags: PatchFlags,
            slots: &'a [DynamicSlot],
        }
        WireBlockSnapshot {
            template_id: self.template_id,
            flags: self.flags,
            slots: self.slots.as_slice(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for BlockSnapshot {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct WireBlockSnapshot {
            template_id: WireTemplateId,
            flags: PatchFlags,
            slots: Vec<DynamicSlot>,
        }
        let wire = WireBlockSnapshot::deserialize(deserializer)?;
        Ok(Self {
            template_id: wire.template_id,
            flags: wire.flags,
            slots: SmallVec::from_vec(wire.slots),
            statics: &[],
            render_ops: &[],
        })
    }
}

impl BlockSnapshot {
    #[inline]
    pub fn new(template_id: WireTemplateId) -> Self {
        Self {
            template_id,
            flags: PatchFlags::empty(),
            slots: SmallVec::new(),
            statics: &[],
            render_ops: &[],
        }
    }

    #[inline]
    pub fn with_capacity(template_id: WireTemplateId, slot_cap: usize) -> Self {
        Self {
            template_id,
            flags: PatchFlags::empty(),
            slots: SmallVec::with_capacity(slot_cap),
            statics: &[],
            render_ops: &[],
        }
    }

    #[inline]
    pub fn with_layout(
        template_id: WireTemplateId,
        slot_cap: usize,
        statics: &'static [&'static str],
        render_ops: &'static [SnapshotRenderOp],
    ) -> Self {
        Self {
            template_id,
            flags: PatchFlags::empty(),
            slots: SmallVec::with_capacity(slot_cap),
            statics,
            render_ops,
        }
    }

    #[inline]
    pub fn push_slot(&mut self, slot: DynamicSlot) {
        self.slots.push(slot);
    }

    /// 绑定编译期静态布局元数据，供惰性 HTML 物化按需重建 HTML。
    #[inline]
    pub fn set_layout(
        &mut self,
        statics: &'static [&'static str],
        render_ops: &'static [SnapshotRenderOp],
    ) {
        self.statics = statics;
        self.render_ops = render_ops;
    }

    /// 按需从静态片段与动态槽位物化完整 HTML（仅在新增/替换分支或列表项时调用）。
    pub fn materialize_html(&self) -> String {
        self.materialize_html_in_scope(EventScope::ROOT)
    }

    /// 在指定事件作用域下按需物化完整 HTML。
    pub fn materialize_html_in_scope(&self, event_scope: EventScope) -> String {
        if self.render_ops.is_empty() && self.statics.is_empty() {
            return String::new();
        }
        let est: usize = self.statics.iter().map(|s| s.len()).sum::<usize>() + self.slots.len() * 16;
        let mut buf = HtmlBuffer::with_capacity(est);
        let mut rcdata_depth = 0u16;
        self.write_materialized_with_ctx(&mut buf, &mut rcdata_depth, event_scope);
        buf.into_string()
    }

    pub fn write_materialized_to(&self, buf: &mut HtmlBuffer) {
        let mut rcdata_depth = 0u16;
        self.write_materialized_with_ctx(buf, &mut rcdata_depth, EventScope::ROOT);
    }

    fn write_materialized_with_ctx(
        &self,
        buf: &mut HtmlBuffer,
        rcdata_depth: &mut u16,
        event_scope: EventScope,
    ) {
        for &op in self.render_ops {
            match op {
                SnapshotRenderOp::Static(idx) => {
                    if let Some(&s) = self.statics.get(idx) {
                        buf.push_static(s);
                    }
                }
                SnapshotRenderOp::Slot {
                    slot_id,
                    emit_anchors,
                } => {
                    if let Some(slot) = self.slots.get(slot_id as usize) {
                        slot.write_to_buf(slot_id, emit_anchors, rcdata_depth, event_scope, buf);
                    }
                }
                SnapshotRenderOp::EnterRcdata => {
                    *rcdata_depth = rcdata_depth.saturating_add(1);
                }
                SnapshotRenderOp::ExitRcdata => {
                    *rcdata_depth = rcdata_depth.saturating_sub(1);
                }
                SnapshotRenderOp::AttrAnchor(attr) => {
                    if *rcdata_depth == 0 {
                        buf.push_static(attr);
                    }
                }
                SnapshotRenderOp::EventAttr {
                    event_name,
                    handler_id,
                } => {
                    buf.push_static(" data-kx-on-");
                    buf.push_static(event_name);
                    buf.push_static("=\"");
                    buf.push_u64(u64::from(event_scope.handler_id(handler_id)));
                    buf.push_static("\"");
                }
            }
        }
    }
}

/// `Vec`-backed 双缓冲快照 Arena（无 `Rc`、全 `Send`，整页释放一次性归还 OS）。
#[derive(Clone, Debug, Default)]
pub struct BlockArena {
    prev: Vec<BlockSnapshot>,
    curr: Vec<BlockSnapshot>,
}

impl BlockArena {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn begin_frame(&mut self) {
        std::mem::swap(&mut self.prev, &mut self.curr);
        self.curr.clear();
    }

    pub fn push_current(&mut self, snapshot: BlockSnapshot) -> usize {
        let idx = self.curr.len();
        self.curr.push(snapshot);
        idx
    }

    pub fn previous(&self, idx: usize) -> Option<&BlockSnapshot> {
        self.prev.get(idx)
    }

    pub fn current(&self, idx: usize) -> Option<&BlockSnapshot> {
        self.curr.get(idx)
    }
}

/// 会话级可复用 Diff 工作缓冲区，减少 Keyed Diff 热路径临时分配。
#[derive(Clone, Debug, Default)]
pub struct DiffScratch {
    key_to_new: HashMap<ListKey, usize>,
    new_to_old: Vec<usize>,
    lis_predecessors: Vec<usize>,
    lis_result: Vec<usize>,
}

impl DiffScratch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.key_to_new.clear();
        self.new_to_old.clear();
        self.lis_predecessors.clear();
        self.lis_result.clear();
    }
}

/// O(k log k) 最长递增子序列（跳过 0），返回严格递增的输入下标序列（与 Vue 3 `getSequence` 一致）。
pub fn longest_increasing_subsequence(arr: &[usize]) -> Vec<usize> {
    let mut p = vec![0usize; arr.len()];
    let mut result = Vec::new();
    lis_into(arr, &mut p, &mut result);
    result
}

fn lis_into(arr: &[usize], p: &mut Vec<usize>, result: &mut Vec<usize>) {
    p.clear();
    p.resize(arr.len(), 0);
    result.clear();

    for (i, &arr_i) in arr.iter().enumerate() {
        if arr_i == 0 {
            continue;
        }
        if let Some(&last_idx) = result.last() {
            if arr[last_idx] < arr_i {
                p[i] = last_idx;
                result.push(i);
                continue;
            }
        } else {
            result.push(i);
            continue;
        }
        let mut lo = 0usize;
        let mut hi = result.len() - 1;
        while lo < hi {
            let mid = (lo + hi) >> 1;
            if arr[result[mid]] < arr_i {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if arr_i < arr[result[lo]] {
            if lo > 0 {
                p[i] = result[lo - 1];
            }
            result[lo] = i;
        }
    }

    let mut u = result.len();
    if u == 0 {
        return;
    }
    let mut v = result[u - 1];
    while u > 0 {
        u -= 1;
        result[u] = v;
        v = p[v];
    }
}

/// 对比两个 `BlockSnapshot` 产出最小 `PatchOp` 列表（仅遍历动态槽位）。
pub fn diff_blocks(
    old: &BlockSnapshot,
    new: &BlockSnapshot,
    scratch: &mut DiffScratch,
) -> Vec<PatchOp> {
    let mut ops = Vec::new();
    diff_blocks_into(old, new, EventScope::ROOT, scratch, &mut ops);
    ops
}

fn diff_blocks_into(
    old: &BlockSnapshot,
    new: &BlockSnapshot,
    event_scope: EventScope,
    scratch: &mut DiffScratch,
    out: &mut Vec<PatchOp>,
) {
    if old.template_id != new.template_id || old.slots.len() != new.slots.len() {
        out.push(PatchOp::FullSync {
            html: String::new(),
        });
        return;
    }

    for (idx, (o, n)) in old.slots.iter().zip(new.slots.iter()).enumerate() {
        let slot = idx as u32;
        match (o, n) {
            (DynamicSlot::Text(ot), DynamicSlot::Text(nt)) => {
                if ot != nt {
                    out.push(PatchOp::SetText {
                        slot,
                        text: nt.clone(),
                    });
                }
            }
            (DynamicSlot::UIntText(ov), DynamicSlot::UIntText(nv)) => {
                if ov != nv {
                    out.push(PatchOp::SetText {
                        slot,
                        text: nv.to_string(),
                    });
                }
            }
            (DynamicSlot::IntText(ov), DynamicSlot::IntText(nv)) => {
                if ov != nv {
                    out.push(PatchOp::SetText {
                        slot,
                        text: nv.to_string(),
                    });
                }
            }
            (DynamicSlot::Text(ot), DynamicSlot::UIntText(nv)) => {
                let nt = nv.to_string();
                if ot != &nt {
                    out.push(PatchOp::SetText { slot, text: nt });
                }
            }
            (DynamicSlot::UIntText(ov), DynamicSlot::Text(nt)) => {
                if ov.to_string() != *nt {
                    out.push(PatchOp::SetText {
                        slot,
                        text: nt.clone(),
                    });
                }
            }
            (DynamicSlot::Text(ot), DynamicSlot::IntText(nv)) => {
                let nt = nv.to_string();
                if ot != &nt {
                    out.push(PatchOp::SetText { slot, text: nt });
                }
            }
            (DynamicSlot::IntText(ov), DynamicSlot::Text(nt)) => {
                if ov.to_string() != *nt {
                    out.push(PatchOp::SetText {
                        slot,
                        text: nt.clone(),
                    });
                }
            }
            (DynamicSlot::RawHtml(oh), DynamicSlot::RawHtml(nh)) => {
                if oh != nh {
                    out.push(PatchOp::FullSync {
                        html: String::new(),
                    });
                }
            }
            (
                DynamicSlot::Attr {
                    name: on,
                    value: ov,
                },
                DynamicSlot::Attr {
                    name: nn,
                    value: nv,
                },
            ) => {
                if on != nn || ov != nv {
                    match nv {
                        Some(val) => out.push(PatchOp::SetAttr {
                            slot,
                            name: nn.as_str().to_owned(),
                            value: val.clone(),
                            force: false,
                        }),
                        None => out.push(PatchOp::RemoveAttr {
                            slot,
                            name: nn.as_str().to_owned(),
                        }),
                    }
                }
            }
            (
                DynamicSlot::AttrUInt {
                    name: on,
                    value: ov,
                },
                DynamicSlot::AttrUInt {
                    name: nn,
                    value: nv,
                },
            ) => {
                if on != nn || ov != nv {
                    out.push(PatchOp::SetAttr {
                        slot,
                        name: nn.as_str().to_owned(),
                        value: nv.to_string(),
                        force: false,
                    });
                }
            }
            (
                DynamicSlot::AttrInt {
                    name: on,
                    value: ov,
                },
                DynamicSlot::AttrInt {
                    name: nn,
                    value: nv,
                },
            ) => {
                if on != nn || ov != nv {
                    out.push(PatchOp::SetAttr {
                        slot,
                        name: nn.as_str().to_owned(),
                        value: nv.to_string(),
                        force: false,
                    });
                }
            }
            (
                DynamicSlot::BoolAttr {
                    name: on,
                    enabled: oe,
                },
                DynamicSlot::BoolAttr {
                    name: nn,
                    enabled: ne,
                },
            ) => {
                if on != nn || oe != ne {
                    out.push(PatchOp::SetBoolProp {
                        slot,
                        name: nn.as_str().to_owned(),
                        enabled: *ne,
                    });
                }
            }
            (DynamicSlot::Spread(ob), DynamicSlot::Spread(nb)) => {
                if ob != nb {
                    // 移除旧包中已消失的属性
                    for (k, _) in ob.entries() {
                        if !nb.entries().iter().any(|(nk, _)| nk == k) {
                            out.push(PatchOp::RemoveAttr {
                                slot,
                                name: k.as_str().to_owned(),
                            });
                        }
                    }
                    // 更新或新增属性
                    for (k, nv) in nb.entries() {
                        let unchanged = ob.entries().iter().any(|(ok, ov)| ok == k && ov == nv);
                        if !unchanged {
                            match nv {
                                Some(val) => out.push(PatchOp::SetAttr {
                                    slot,
                                    name: k.as_str().to_owned(),
                                    value: val.as_str().to_owned(),
                                    force: false,
                                }),
                                None => out.push(PatchOp::SetBoolProp {
                                    slot,
                                    name: k.as_str().to_owned(),
                                    enabled: true,
                                }),
                            }
                        }
                    }
                }
            }
            (
                DynamicSlot::Branch {
                    branch_id: ob,
                    inner: oi,
                    ..
                },
                DynamicSlot::Branch {
                    branch_id: nb,
                    html: nh,
                    inner: ni,
                },
            ) => {
                if ob != nb {
                    let html = if !nh.is_empty() {
                        nh.clone()
                    } else if let Some(ns) = ni {
                        ns.materialize_html_in_scope(event_scope)
                    } else {
                        String::new()
                    };
                    out.push(PatchOp::ReplaceBlock { slot, html });
                } else if let (Some(os), Some(ns)) = (oi, ni) {
                    let mut sub = Vec::new();
                    diff_blocks_into(os, ns, event_scope, scratch, &mut sub);
                    if !sub.is_empty() {
                        out.push(PatchOp::PatchChild { slot, ops: sub });
                    }
                }
            }
            (DynamicSlot::KeyedList(ol), DynamicSlot::KeyedList(nl)) => {
                let list_ops = diff_keyed_list_scoped(ol, nl, slot, event_scope, scratch);
                if !list_ops.is_empty() {
                    out.push(PatchOp::KeyedList {
                        slot,
                        ops: list_ops,
                    });
                }
            }
            (DynamicSlot::Component { inner: oi, .. }, DynamicSlot::Component { html: nh, inner: ni }) => {
                let comp_scope = event_scope.enter_component(slot);
                if oi.template_id != ni.template_id {
                    let html = if !nh.is_empty() {
                        nh.clone()
                    } else {
                        ni.materialize_html_in_scope(comp_scope)
                    };
                    out.push(PatchOp::ReplaceBlock { slot, html });
                } else {
                    let mut sub = Vec::new();
                    diff_blocks_into(oi, ni, comp_scope, scratch, &mut sub);
                    if !sub.is_empty() {
                        out.push(PatchOp::PatchChild { slot, ops: sub });
                    }
                }
            }
            _ => {
                out.push(PatchOp::FullSync {
                    html: String::new(),
                });
            }
        }
    }
}

/// Vue 3 五步法 Keyed Diff（头尾双指针 + 哈希 + `moved` 剪枝 + O(k log k) LIS 最小移动）。
pub fn diff_keyed_list(
    old: &[KeyedItemSnapshot],
    new: &[KeyedItemSnapshot],
    scratch: &mut DiffScratch,
) -> Vec<KeyedPatchOp> {
    diff_keyed_list_scoped(old, new, 0, EventScope::ROOT, scratch)
}

fn diff_keyed_list_scoped(
    old: &[KeyedItemSnapshot],
    new: &[KeyedItemSnapshot],
    list_slot_id: u32,
    parent_scope: EventScope,
    scratch: &mut DiffScratch,
) -> Vec<KeyedPatchOp> {
    let mut ops = Vec::new();
    let mut i = 0usize;
    let l2 = new.len();
    let mut e1 = old.len() as isize - 1;
    let mut e2 = l2 as isize - 1;

    // 1. 头部同 key 同步
    while i as isize <= e1 && i as isize <= e2 {
        let o = &old[i];
        let n = &new[i];
        if o.key == n.key {
            let item_scope = parent_scope.enter_keyed_list_key(list_slot_id, &n.key);
            patch_keyed_item(o, n, item_scope, scratch, &mut ops);
            i += 1;
        } else {
            break;
        }
    }

    // 2. 尾部同 key 同步
    while i as isize <= e1 && i as isize <= e2 {
        let o = &old[e1 as usize];
        let n = &new[e2 as usize];
        if o.key == n.key {
            let item_scope = parent_scope.enter_keyed_list_key(list_slot_id, &n.key);
            patch_keyed_item(o, n, item_scope, scratch, &mut ops);
            e1 -= 1;
            e2 -= 1;
        } else {
            break;
        }
    }

    // 3. 仅剩新增节点
    if i as isize > e1 {
        if i as isize <= e2 {
            let anchor = new.get((e2 + 1) as usize).map(|it| it.key.clone());
            for n in &new[i..=e2 as usize] {
                let item_scope = parent_scope.enter_keyed_list_key(list_slot_id, &n.key);
                ops.push(KeyedPatchOp::InsertBefore {
                    before_key: anchor.clone(),
                    key: n.key.clone(),
                    html: n.resolve_html_in_scope(item_scope),
                });
            }
        }
        return ops;
    }

    // 4. 仅剩删除节点
    if i as isize > e2 {
        for o in &old[i..=e1 as usize] {
            ops.push(KeyedPatchOp::Remove { key: o.key.clone() });
        }
        return ops;
    }

    // 5. 乱序未知区间：先用局部 map（避免递归 diff 子项时污染 scratch）
    let s1 = i;
    let s2 = i;
    let to_be_patched = (e2 as usize) - s2 + 1;

    let mut key_to_new: HashMap<&ListKey, usize> = HashMap::with_capacity(to_be_patched);
    for (idx, item) in new.iter().enumerate().take(e2 as usize + 1).skip(s2) {
        key_to_new.insert(&item.key, idx);
    }

    let mut new_to_old = vec![0usize; to_be_patched];
    let mut moved = false;
    let mut max_new_index_so_far = 0usize;

    for (old_idx, o) in old.iter().enumerate().take(e1 as usize + 1).skip(s1) {
        if let Some(&new_idx) = key_to_new.get(&o.key) {
            new_to_old[new_idx - s2] = old_idx + 1;
            if new_idx >= max_new_index_so_far {
                max_new_index_so_far = new_idx;
            } else {
                moved = true;
            }
            let item_scope = parent_scope.enter_keyed_list_key(list_slot_id, &new[new_idx].key);
            patch_keyed_item(o, &new[new_idx], item_scope, scratch, &mut ops);
        } else {
            ops.push(KeyedPatchOp::Remove { key: o.key.clone() });
        }
    }

    let increasing_seq = if moved {
        lis_into(
            &new_to_old,
            &mut scratch.lis_predecessors,
            &mut scratch.lis_result,
        );
        scratch.lis_result.clone()
    } else {
        Vec::new()
    };
    let mut j = increasing_seq.len() as isize - 1;

    for rel in (0..to_be_patched).rev() {
        let next_idx = s2 + rel;
        let anchor = new.get(next_idx + 1).map(|it| it.key.clone());
        if new_to_old[rel] == 0 {
            let item = &new[next_idx];
            let item_scope = parent_scope.enter_keyed_list_key(list_slot_id, &item.key);
            ops.push(KeyedPatchOp::InsertBefore {
                before_key: anchor,
                key: item.key.clone(),
                html: item.resolve_html_in_scope(item_scope),
            });
        } else if moved {
            if j < 0 || rel != increasing_seq[j as usize] {
                ops.push(KeyedPatchOp::MoveBefore {
                    before_key: anchor,
                    key: new[next_idx].key.clone(),
                });
            } else {
                j -= 1;
            }
        }
    }

    ops
}

fn patch_keyed_item(
    old: &KeyedItemSnapshot,
    new: &KeyedItemSnapshot,
    item_scope: EventScope,
    scratch: &mut DiffScratch,
    ops: &mut Vec<KeyedPatchOp>,
) {
    if old.snapshot.template_id != new.snapshot.template_id {
        ops.push(KeyedPatchOp::Replace {
            key: new.key.clone(),
            html: new.resolve_html_in_scope(item_scope),
        });
    } else {
        let mut sub = Vec::new();
        diff_blocks_into(&old.snapshot, &new.snapshot, item_scope, scratch, &mut sub);
        if !sub.is_empty() {
            ops.push(KeyedPatchOp::Patch {
                key: new.key.clone(),
                ops: sub,
            });
        }
    }
}
