//! 静态模板表、扁平 `BlockSnapshot` / `DynamicSlot`、`PatchFlags`、
//! 双缓冲 `BlockArena`、会话级 `DiffScratch` 与 Vue 3 五步法（头尾双指针 + LIS）Keyed Diff。

use crate::buffer::AttrBag;
use crate::wire::{KeyedPatchOp, PatchOp};
use bitflags::bitflags;
use serde::{Deserialize, Serialize};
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
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ListKey {
    UInt(u64),
    Int(i64),
    Str(String),
}

impl ListKey {
    pub fn as_wire_string(&self) -> String {
        match self {
            Self::UInt(v) => v.to_string(),
            Self::Int(v) => v.to_string(),
            Self::Str(s) => s.clone(),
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

/// Keyed 列表单项快照。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyedItemSnapshot {
    pub key: ListKey,
    pub html: String,
    pub snapshot: BlockSnapshot,
}

/// 扁平动态槽位枚举（仅记录动态点，静态子树零节点、零遍历）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DynamicSlot {
    Text(String),
    Attr {
        name: String,
        value: Option<String>,
    },
    BoolAttr {
        name: String,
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
            name: name.to_owned(),
            value,
        }
    }

    pub fn bool_attr(name: &'static str, enabled: bool) -> Self {
        Self::BoolAttr {
            name: name.to_owned(),
            enabled,
        }
    }
}

/// 单个模板实例的动态槽位快照。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockSnapshot {
    pub template_id: WireTemplateId,
    pub flags: PatchFlags,
    pub slots: Vec<DynamicSlot>,
}

impl BlockSnapshot {
    pub fn new(template_id: WireTemplateId) -> Self {
        Self {
            template_id,
            flags: PatchFlags::empty(),
            slots: Vec::new(),
        }
    }

    pub fn with_capacity(template_id: WireTemplateId, slot_cap: usize) -> Self {
        Self {
            template_id,
            flags: PatchFlags::empty(),
            slots: Vec::with_capacity(slot_cap),
        }
    }

    #[inline]
    pub fn push_slot(&mut self, slot: DynamicSlot) {
        self.slots.push(slot);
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
    diff_blocks_into(old, new, scratch, &mut ops);
    ops
}

fn diff_blocks_into(
    old: &BlockSnapshot,
    new: &BlockSnapshot,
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
                            name: nn.clone(),
                            value: val.clone(),
                            force: false,
                        }),
                        None => out.push(PatchOp::RemoveAttr {
                            slot,
                            name: nn.clone(),
                        }),
                    }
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
                        name: nn.clone(),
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
                                name: k.clone(),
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
                                    name: k.clone(),
                                    value: val.clone(),
                                    force: false,
                                }),
                                None => out.push(PatchOp::SetBoolProp {
                                    slot,
                                    name: k.clone(),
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
                    out.push(PatchOp::ReplaceBlock {
                        slot,
                        html: nh.clone(),
                    });
                } else if let (Some(os), Some(ns)) = (oi, ni) {
                    let sub = diff_blocks(os, ns, scratch);
                    if !sub.is_empty() {
                        out.push(PatchOp::PatchChild { slot, ops: sub });
                    }
                }
            }
            (DynamicSlot::KeyedList(ol), DynamicSlot::KeyedList(nl)) => {
                let list_ops = diff_keyed_list(ol, nl, scratch);
                if !list_ops.is_empty() {
                    out.push(PatchOp::KeyedList {
                        slot,
                        ops: list_ops,
                    });
                }
            }
            (DynamicSlot::Component { inner: oi, .. }, DynamicSlot::Component { html: nh, inner: ni }) => {
                if oi.template_id != ni.template_id {
                    out.push(PatchOp::ReplaceBlock {
                        slot,
                        html: nh.clone(),
                    });
                } else {
                    let sub = diff_blocks(oi, ni, scratch);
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
            patch_keyed_item(o, n, scratch, &mut ops);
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
            patch_keyed_item(o, n, scratch, &mut ops);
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
                ops.push(KeyedPatchOp::InsertBefore {
                    before_key: anchor.clone(),
                    key: n.key.clone(),
                    html: n.html.clone(),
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
            patch_keyed_item(o, &new[new_idx], scratch, &mut ops);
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
            ops.push(KeyedPatchOp::InsertBefore {
                before_key: anchor,
                key: item.key.clone(),
                html: item.html.clone(),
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
    scratch: &mut DiffScratch,
    ops: &mut Vec<KeyedPatchOp>,
) {
    if old.snapshot.template_id != new.snapshot.template_id {
        ops.push(KeyedPatchOp::Replace {
            key: new.key.clone(),
            html: new.html.clone(),
        });
    } else {
        let sub = diff_blocks(&old.snapshot, &new.snapshot, scratch);
        if !sub.is_empty() {
            ops.push(KeyedPatchOp::Patch {
                key: new.key.clone(),
                ops: sub,
            });
        }
    }
}
