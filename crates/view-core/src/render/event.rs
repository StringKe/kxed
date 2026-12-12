use super::event_scope::EventScope;
use crate::block::ListKey;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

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

/// 精确事件路径段（用于无碰撞事件路径登记与路径剪枝派发）。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum EventPathSegment {
    Branch { slot_id: u32, branch_id: u32 },
    Component { slot_id: u32 },
    Keyed { slot_id: u32, key: ListKey },
    Dynamic { slot_id: u32 },
}

/// 完整事件处理器实例路径（分支、组件、行键、本地处理器 ID 全部纳入）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct EventPath {
    pub segments: SmallVec<[EventPathSegment; 4]>,
    pub local_id: u32,
}

/// 页级 `EventRegistry` 顺序 ID 标志位（第 30 位为 1，与根局部 ID 和驻留路径 ID 互斥）。
pub const REGISTRY_EVENT_ID_BIT: u32 = 0x4000_0000;

/// 进程级无碰撞事件路径驻留 ID 标志位（最高位为 1，与根局部 ID 和 `EventRegistry` ID 互斥）。
pub const INTERNED_EVENT_ID_BIT: u32 = 0x8000_0000;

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
        let seq = (self.id_to_path.len() as u32) + 1;
        let id = REGISTRY_EVENT_ID_BIT | seq;
        self.path_to_id.insert(path.clone(), id);
        self.id_to_path.push(path);
        id
    }

    #[inline]
    pub fn resolve(&self, handler_id: u32) -> Option<&EventPath> {
        if (handler_id & REGISTRY_EVENT_ID_BIT) == 0 || handler_id >= INTERNED_EVENT_ID_BIT {
            return None;
        }
        let idx = (handler_id & !REGISTRY_EVENT_ID_BIT).checked_sub(1)? as usize;
        self.id_to_path.get(idx)
    }
}

#[derive(Default)]
struct GlobalEventTable {
    path_to_id: HashMap<EventPath, u32>,
    id_to_path: HashMap<u32, EventPath>,
}

fn global_event_table() -> &'static RwLock<GlobalEventTable> {
    static TABLE: OnceLock<RwLock<GlobalEventTable>> = OnceLock::new();
    TABLE.get_or_init(|| RwLock::new(GlobalEventTable::default()))
}

fn deterministic_path_id(path: &EventPath) -> u32 {
    let mut scope = EventScope::ROOT;
    for seg in &path.segments {
        scope = match seg {
            EventPathSegment::Branch { slot_id, branch_id } => {
                scope.enter_branch(*slot_id, *branch_id)
            }
            EventPathSegment::Component { slot_id } => scope.enter_component(*slot_id),
            EventPathSegment::Keyed { slot_id, key } => scope.enter_keyed_list_key(*slot_id, key),
            EventPathSegment::Dynamic { slot_id } => scope.enter_dynamic(*slot_id),
        };
    }
    scope.scoped_handler_id(path.local_id)
}

/// 为完整 `EventPath` 分配确定性且进程内双射唯一的 `u32` ID（跨进程顺序无关、同进程零碰撞）。
pub fn intern_event_path(path: EventPath) -> u32 {
    let table = global_event_table();
    if let Ok(guard) = table.read() {
        if let Some(&id) = guard.path_to_id.get(&path) {
            return id;
        }
    }
    let mut guard = table.write().unwrap_or_else(|e| e.into_inner());
    if let Some(&id) = guard.path_to_id.get(&path) {
        return id;
    }
    let mut candidate = deterministic_path_id(&path);
    while guard.id_to_path.contains_key(&candidate) {
        candidate = INTERNED_EVENT_ID_BIT | (candidate.wrapping_add(1) & !INTERNED_EVENT_ID_BIT);
    }
    guard.path_to_id.insert(path.clone(), candidate);
    guard.id_to_path.insert(candidate, path);
    candidate
}

/// 将驻留事件 ID 还原为精确 `EventPath`。
pub fn resolve_interned_event_path(handler_id: u32) -> Option<EventPath> {
    if handler_id < INTERNED_EVENT_ID_BIT {
        return None;
    }
    let guard = global_event_table()
        .read()
        .unwrap_or_else(|e| e.into_inner());
    guard.id_to_path.get(&handler_id).cloned()
}

/// 统一按完整路径产出事件 ID：有显式 `EventRegistry` 时优先登记，否则根路径返回局部 ID，嵌套路径走确定性驻留表。
#[inline]
pub fn emit_event_id_for_path(
    segments: &[EventPathSegment],
    local_id: u32,
    registry: Option<&mut EventRegistry>,
) -> u32 {
    if let Some(reg) = registry {
        return reg.register(EventPath {
            segments: segments.iter().cloned().collect(),
            local_id,
        });
    }
    if segments.is_empty() {
        return local_id;
    }
    intern_event_path(EventPath {
        segments: segments.iter().cloned().collect(),
        local_id,
    })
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
