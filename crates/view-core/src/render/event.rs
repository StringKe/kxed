use super::key::RenderKey;
use crate::block::ListKey;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use std::collections::HashMap;

/// 客户端回传的 DOM 交互事件载荷。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub name: String,
    pub value: Option<String>,
    pub payload: serde_json::Value,
}

impl Event {
    pub fn click() -> Self {
        Self {
            name: "click".to_owned(),
            value: None,
            payload: serde_json::Value::Null,
        }
    }

    pub fn input(value: impl Into<String>) -> Self {
        Self {
            name: "input".to_owned(),
            value: Some(value.into()),
            payload: serde_json::Value::Null,
        }
    }
}

/// 事件派发结果：区分精准命中、已失效/不存在与哈希歧义拒绝。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchOutcome {
    Handled,
    NotFound,
    Ambiguous,
}

/// 精确事件路径段（用于无碰撞页级 `EventRegistry` 登记与路径剪枝派发）。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum EventPathSegment {
    Branch { slot_id: u32, branch_id: u32 },
    Component { slot_id: u32 },
    Keyed { slot_id: u32, key: ListKey },
}

/// 完整事件处理器实例路径（分支、组件、行键、本地处理器 ID 全部纳入）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct EventPath {
    pub segments: SmallVec<[EventPathSegment; 4]>,
    pub local_id: u32,
}

/// 页级无碰撞事件注册表：为每个完整 `EventPath` 分配稳定且双射唯一的 `u32` ID。
#[derive(Clone, Debug, Default)]
pub struct EventRegistry {
    path_to_id: HashMap<EventPath, u32>,
    id_to_path: Vec<EventPath>,
}

impl EventRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.path_to_id.clear();
        self.id_to_path.clear();
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.id_to_path.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.id_to_path.is_empty()
    }

    pub fn register(&mut self, path: EventPath) -> u32 {
        if let Some(&id) = self.path_to_id.get(&path) {
            return id;
        }
        let id = (self.id_to_path.len() as u32) + 1;
        self.path_to_id.insert(path.clone(), id);
        self.id_to_path.push(path);
        id
    }

    #[inline]
    pub fn resolve(&self, handler_id: u32) -> Option<&EventPath> {
        let idx = handler_id.checked_sub(1)? as usize;
        self.id_to_path.get(idx)
    }
}

/// 零分配事件作用域哈希构造器（64 位强雪崩混合）。
#[derive(Clone, Copy, Debug)]
pub struct ScopeHasher(u64);

impl ScopeHasher {
    #[inline]
    const fn new(seed: u64) -> Self {
        Self(seed)
    }

    #[inline]
    fn mix_u64(&mut self, v: u64) {
        let mut x = self.0 ^ v.wrapping_add(0x9e37_79b9_7f4a_7c15);
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        self.0 = x ^ (x >> 31);
    }

    #[inline]
    fn write_bytes(&mut self, bytes: &[u8]) {
        let (chunks, rem) = bytes.as_chunks::<8>();
        for &chunk in chunks {
            self.mix_u64(u64::from_le_bytes(chunk));
        }
        if !rem.is_empty() {
            let mut tail = [0u8; 8];
            tail[..rem.len()].copy_from_slice(rem);
            self.mix_u64(u64::from_le_bytes(tail) ^ ((rem.len() as u64) << 56));
        }
    }

    #[inline]
    pub fn write_u64_key(&mut self, value: u64) {
        self.mix_u64(0x5555_0001);
        self.mix_u64(value);
    }

    #[inline]
    pub fn write_i64_key(&mut self, value: i64) {
        self.mix_u64(0x4949_0002);
        self.mix_u64(value as u64);
    }

    #[inline]
    pub fn write_str_key(&mut self, value: &str) {
        self.mix_u64(0x5353_0003 ^ (value.len() as u64));
        self.write_bytes(value.as_bytes());
    }

    #[inline]
    pub fn write_list_key(&mut self, key: &ListKey) {
        match key {
            ListKey::UInt(v) => self.write_u64_key(*v),
            ListKey::Int(v) => self.write_i64_key(*v),
            ListKey::Str(s) => self.write_str_key(s),
        }
    }

    #[inline]
    const fn finish(self) -> u64 {
        self.0
    }
}

/// 零堆分配事件作用域指纹：区分条件分支、`@for` 多行与多子组件实例的同模板事件处理器。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EventScope {
    hash: u64,
    scoped: bool,
}

impl Default for EventScope {
    #[inline]
    fn default() -> Self {
        Self::ROOT
    }
}

impl EventScope {
    pub const ROOT: Self = Self {
        hash: 0x243f_6a88_85a3_08d3,
        scoped: false,
    };

    #[inline]
    pub fn enter_branch(self, slot_id: u32, branch_id: u32) -> Self {
        let mut h = ScopeHasher::new(self.hash);
        h.mix_u64(0x4242_0004);
        h.mix_u64((u64::from(slot_id) << 32) | u64::from(branch_id));
        Self {
            hash: h.finish(),
            scoped: true,
        }
    }

    #[inline]
    pub fn enter_keyed<K: RenderKey + ?Sized>(self, slot_id: u32, key: &K) -> Self {
        let mut h = ScopeHasher::new(self.hash);
        h.mix_u64(0x4b4b_0005 ^ u64::from(slot_id));
        key.hash_into_scope(&mut h);
        Self {
            hash: h.finish(),
            scoped: true,
        }
    }

    #[inline]
    pub fn enter_keyed_list_key(self, slot_id: u32, key: &ListKey) -> Self {
        let mut h = ScopeHasher::new(self.hash);
        h.mix_u64(0x4b4b_0005 ^ u64::from(slot_id));
        h.write_list_key(key);
        Self {
            hash: h.finish(),
            scoped: true,
        }
    }

    #[inline]
    pub fn enter_component(self, slot_id: u32) -> Self {
        let mut h = ScopeHasher::new(self.hash);
        h.mix_u64(0x4343_0006 ^ u64::from(slot_id));
        Self {
            hash: h.finish(),
            scoped: true,
        }
    }

    #[inline]
    pub const fn handler_id(self, local_id: u32) -> u32 {
        if !self.scoped {
            return local_id;
        }
        let mut x = self.hash ^ (local_id as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^= x >> 31;
        ((x as u32) ^ ((x >> 32) as u32)) | 0x8000_0000
    }
}

/// 事件处理器适配器：同时支持 `move || ...` 无参闭包与 `move |ev: &Event| ...` 带参闭包。
pub trait EventHandler<Marker> {
    fn invoke(&self, event: &Event);
}

pub struct NoArgHandler;
pub struct WithEventHandler;

impl<F: Fn()> EventHandler<NoArgHandler> for F {
    #[inline]
    fn invoke(&self, _event: &Event) {
        self();
    }
}

impl<F: Fn(&Event)> EventHandler<WithEventHandler> for F {
    #[inline]
    fn invoke(&self, event: &Event) {
        self(event);
    }
}

/// 供 `view!` 宏生成的事件派发代码调用，自动适配无参或带 `&Event` 参数的处理器。
#[inline]
pub fn call_event_handler<M, H: EventHandler<M>>(handler: &H, event: &Event) {
    handler.invoke(event);
}
