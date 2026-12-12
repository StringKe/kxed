//! 静态模板表、扁平 `BlockSnapshot` / `DynamicSlot`、`PatchFlags`、双缓冲 `BlockArena` 与 Keyed Diff。

mod diff;
mod keyed;
mod slot;
mod snapshot;

pub use diff::{diff_blocks, diff_blocks_with_registry};
pub use keyed::{diff_keyed_list, longest_increasing_subsequence};
pub use slot::DynamicSlot;
pub use snapshot::{BlockArena, BlockSnapshot, DiffScratch};

use crate::render::{EventPathSegment, EventRegistry};
use bitflags::bitflags;
use serde::{Deserialize, Serialize, Serializer};
use smallvec::SmallVec;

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
        let mut path = SmallVec::new();
        self.resolve_html_at_path(&mut path)
    }

    /// 在给定完整事件路径下获取该项的完整 HTML。
    #[inline]
    pub fn resolve_html_at_path(&self, event_path: &mut SmallVec<[EventPathSegment; 4]>) -> String {
        self.resolve_html_at_path_opt_registry(event_path, None)
    }

    pub(super) fn resolve_html_at_path_opt_registry(
        &self,
        event_path: &mut SmallVec<[EventPathSegment; 4]>,
        registry: Option<&mut EventRegistry>,
    ) -> String {
        if !self.html.is_empty() {
            self.html.clone()
        } else {
            self.snapshot
                .materialize_html_at_path_opt_registry(event_path, registry)
        }
    }
}

/// 编译期静态快照重建指令（存入 `.rodata`，供惰性 HTML 物化零成本使用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotRenderOp {
    Static(usize),
    Slot {
        slot_id: u32,
        emit_anchors: bool,
    },
    EnterRcdata,
    ExitRcdata,
    AttrAnchor(&'static str),
    EventAttr {
        event_name: &'static str,
        handler_id: u32,
    },
}
