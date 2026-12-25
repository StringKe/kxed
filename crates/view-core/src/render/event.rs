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
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

/// 驻留路径的指纹标志位。整数行、根局部 ID 和 `EventRegistry` ID 均不设置此位。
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

    /// 在服务端保存页面代次与有序事件映射。代次须由宿主生成，在换页或模板变更后轮换。
    pub fn snapshot_for_page(&self, generation: &str) -> Option<Vec<u8>> {
        if generation.is_empty() {
            return None;
        }
        let paths: Vec<_> = self
            .id_to_path
            .iter()
            .map(|path| (path.segments.as_slice(), path.local_id))
            .collect();
        postcard::to_allocvec(&(1u8, generation, paths)).ok()
    }

    /// 从可信的服务端快照恢复，格式、页面代次或编号不匹配时返回 `None`，调用方应重挂。
    pub fn restore_for_page(bytes: &[u8], generation: &str) -> Option<Self> {
        type Snapshot<'a> = (u8, &'a str, Vec<(Vec<EventPathSegment>, u32)>);
        let ((version, saved, paths), rest) =
            postcard::take_from_bytes::<Snapshot<'_>>(bytes).ok()?;
        if version != 1
            || saved.is_empty()
            || generation != saved
            || !rest.is_empty()
            || paths.len() >= REGISTRY_EVENT_ID_BIT as usize
        {
            return None;
        }
        let mut registry = Self::new();
        for (i, (segments, local_id)) in paths.into_iter().enumerate() {
            registry.register(EventPath {
                segments: SmallVec::from_vec(segments),
                local_id,
            });
            if registry.len() != i + 1 {
                return None;
            }
        }
        Some(registry)
    }
}

// 高三位 001 独立于旧版最高位为 1 的全部指纹，滚动升级时旧指纹不会被解码成行键。
pub(super) const ROW_TAG: u32 = 0x2000_0000;
const FIELD_BITS: u32 = 4;
const FIELD_LIMIT: u32 = 1 << FIELD_BITS;
const KEY_BITS: u32 = 29 - 2 * FIELD_BITS;
const KEY_LIMIT: u32 = 1 << KEY_BITS;

fn row_id(path: &EventPath) -> Option<u32> {
    let [
        EventPathSegment::Keyed {
            slot_id,
            key: ListKey::UInt(key),
        },
    ] = path.segments.as_slice()
    else {
        return None;
    };
    if *slot_id >= FIELD_LIMIT || path.local_id >= FIELD_LIMIT || *key >= u64::from(KEY_LIMIT) {
        return None;
    }
    Some(
        ROW_TAG | (*slot_id << (KEY_BITS + FIELD_BITS)) | (path.local_id << KEY_BITS) | *key as u32,
    )
}

fn row_path(id: u32) -> EventPath {
    let slot_id = (id >> (KEY_BITS + FIELD_BITS)) & (FIELD_LIMIT - 1);
    let key = ListKey::UInt(u64::from(id & (KEY_LIMIT - 1)));
    EventPath {
        segments: smallvec::smallvec![EventPathSegment::Keyed { slot_id, key }],
        local_id: (id >> KEY_BITS) & (FIELD_LIMIT - 1),
    }
}

type EventTable = RwLock<HashMap<u32, Option<EventPath>>>;

fn global_event_table() -> &'static EventTable {
    static TABLE: OnceLock<EventTable> = OnceLock::new();
    TABLE.get_or_init(EventTable::default)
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

/// 编码短整数行，其余路径按指纹登记。不同路径共享同一指纹时永久拒绝该编号，避免登记顺序改变派发目标。
pub fn intern_event_path(path: EventPath) -> u32 {
    if let Some(id) = row_id(&path) {
        return id;
    }
    let id = deterministic_path_id(&path);
    let table = global_event_table();
    {
        let guard = table.read().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = guard.get(&id) {
            if existing.is_none() || existing.as_ref() == Some(&path) {
                return id;
            }
        }
    }
    table
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .entry(id)
        .and_modify(|existing| {
            if existing.as_ref() != Some(&path) {
                *existing = None;
            }
        })
        .or_insert(Some(path));
    id
}

pub(super) fn lookup_event_path(handler_id: u32) -> Result<EventPath, DispatchOutcome> {
    if (ROW_TAG..REGISTRY_EVENT_ID_BIT).contains(&handler_id) {
        return Ok(row_path(handler_id));
    }
    if handler_id < INTERNED_EVENT_ID_BIT {
        return Err(DispatchOutcome::NotFound);
    }
    let guard = global_event_table()
        .read()
        .unwrap_or_else(|e| e.into_inner());
    match guard.get(&handler_id) {
        Some(Some(path)) => Ok(path.clone()),
        Some(None) => Err(DispatchOutcome::Ambiguous),
        None => Err(DispatchOutcome::NotFound),
    }
}

/// 还原整数行或无歧义的驻留路径。未知或存在歧义的编号返回 `None`。
pub fn resolve_interned_event_path(handler_id: u32) -> Option<EventPath> {
    lookup_event_path(handler_id).ok()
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
