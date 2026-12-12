use super::{DynamicSlot, ListKey, PatchFlags, SnapshotRenderOp, WireTemplateId};
use crate::buffer::HtmlBuffer;
use crate::render::{emit_event_id_for_path, EventPathSegment, EventRegistry};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use smallvec::SmallVec;
use std::collections::HashMap;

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
        self.has_same_layout(other) && self.flags == other.flags && self.slots == other.slots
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

    /// 核对模板布局身份：先比 `template_id`，再比静态布局指针快路径与静态片段内容，彻底防止 32 位指纹碰撞漏更新。
    #[inline]
    pub fn has_same_layout(&self, other: &Self) -> bool {
        if self.template_id != other.template_id {
            return false;
        }
        if core::ptr::eq(self.statics, other.statics)
            && core::ptr::eq(self.render_ops, other.render_ops)
        {
            return true;
        }
        self.statics == other.statics && self.render_ops == other.render_ops
    }

    /// 按需从静态片段与动态槽位物化完整 HTML（仅在新增/替换分支或列表项时调用）。
    pub fn materialize_html(&self) -> String {
        let mut path = SmallVec::new();
        self.materialize_html_at_path_opt_registry(&mut path, None)
    }

    /// 使用指定页级 `EventRegistry` 按需物化完整 HTML（与注册表 SSR 共享同一事件 ID 表）。
    pub fn materialize_html_with_registry(&self, registry: &mut EventRegistry) -> String {
        let mut path = SmallVec::new();
        self.materialize_html_at_path_opt_registry(&mut path, Some(registry))
    }

    /// 在指定完整事件路径下按需物化完整 HTML（与直接 SSR 走同一无碰撞事件路径）。
    pub fn materialize_html_at_path(
        &self,
        event_path: &mut SmallVec<[EventPathSegment; 4]>,
    ) -> String {
        self.materialize_html_at_path_opt_registry(event_path, None)
    }

    /// 在指定完整事件路径与页级 `EventRegistry` 下按需物化完整 HTML。
    pub fn materialize_html_at_path_with_registry(
        &self,
        event_path: &mut SmallVec<[EventPathSegment; 4]>,
        registry: &mut EventRegistry,
    ) -> String {
        self.materialize_html_at_path_opt_registry(event_path, Some(registry))
    }

    pub(super) fn materialize_html_at_path_opt_registry(
        &self,
        event_path: &mut SmallVec<[EventPathSegment; 4]>,
        registry: Option<&mut EventRegistry>,
    ) -> String {
        if self.render_ops.is_empty() && self.statics.is_empty() {
            return String::new();
        }
        let est: usize =
            self.statics.iter().map(|s| s.len()).sum::<usize>() + self.slots.len() * 16;
        let mut buf = HtmlBuffer::with_capacity(est);
        let mut rcdata_depth = 0u16;
        self.write_materialized_with_ctx(&mut buf, &mut rcdata_depth, event_path, registry);
        buf.into_string()
    }

    pub fn write_materialized_to(&self, buf: &mut HtmlBuffer) {
        let mut rcdata_depth = 0u16;
        let mut path = SmallVec::new();
        self.write_materialized_with_ctx(buf, &mut rcdata_depth, &mut path, None);
    }

    pub(super) fn write_materialized_with_ctx(
        &self,
        buf: &mut HtmlBuffer,
        rcdata_depth: &mut u16,
        event_path: &mut SmallVec<[EventPathSegment; 4]>,
        mut registry: Option<&mut EventRegistry>,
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
                        slot.write_to_buf(
                            slot_id,
                            emit_anchors,
                            rcdata_depth,
                            event_path,
                            registry.as_deref_mut(),
                            buf,
                        );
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
                    let ev_id =
                        emit_event_id_for_path(event_path, handler_id, registry.as_deref_mut());
                    buf.push_u64(u64::from(ev_id));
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
    pub(super) key_to_new: HashMap<ListKey, usize>,
    pub(super) new_to_old: Vec<usize>,
    pub(super) lis_predecessors: Vec<usize>,
    pub(super) lis_result: Vec<usize>,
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
