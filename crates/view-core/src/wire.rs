//! Wire 增量更新协议与水合清单（C4 JS 安全 `u32` 模板 ID + C6 JSON/postcard 双帧解耦）。

use crate::block::{ListKey, WireTemplateId};
use serde::{Deserialize, Serialize};

/// 服务端下发给浏览器 Patcher 的原子更新指令（使用 externally tagged enum，同时兼容 JSON 与 `postcard` 非自描述二进制格式）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PatchOp {
    SetText {
        slot: u32,
        text: String,
    },
    SetAttr {
        slot: u32,
        name: String,
        value: String,
        #[serde(default)]
        force: bool,
    },
    RemoveAttr {
        slot: u32,
        name: String,
    },
    SetBoolProp {
        slot: u32,
        name: String,
        enabled: bool,
    },
    ReplaceBlock {
        slot: u32,
        html: String,
    },
    PatchChild {
        slot: u32,
        ops: Vec<PatchOp>,
    },
    KeyedList {
        slot: u32,
        ops: Vec<KeyedPatchOp>,
    },
    /// 按页内唯一稳定标识（`id:<val>` 或 `key:<val>`）局部比对更新最小区域。
    RegionPatch {
        target: String,
        html: String,
    },
    /// 在唯一父标识内按可选锚点标识插入新区域。
    RegionInsert {
        parent: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
        html: String,
    },
    /// 移除页内唯一稳定标识对应的元素。
    RegionRemove {
        target: String,
    },
    /// 在唯一父标识内移动唯一子元素到锚点前（或末尾）。
    RegionMove {
        parent: String,
        target: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
    },
    FullSync {
        html: String,
    },
}

/// Keyed 列表局部增量指令（由 Vue 3 五步法 + LIS 生成）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyedPatchOp {
    Remove {
        key: ListKey,
    },
    Patch {
        key: ListKey,
        ops: Vec<PatchOp>,
    },
    Replace {
        key: ListKey,
        html: String,
    },
    InsertBefore {
        before_key: Option<ListKey>,
        key: ListKey,
        html: String,
    },
    MoveBefore {
        before_key: Option<ListKey>,
        key: ListKey,
    },
}

/// 会话级去重模板定义（wire 传输使用 `WireTemplateId(u32)` 保证 JS 安全整数）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireTemplateDef {
    pub id: WireTemplateId,
    pub html: String,
    pub slot_count: u32,
}

/// JSON 传输帧：自描述格式，允许省略空 `templates` 节省文本字节。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonPatchFrame {
    pub base_seq: u32,
    pub next_seq: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub templates: Vec<WireTemplateDef>,
    pub ops: Vec<PatchOp>,
}

/// `postcard` 二进制传输帧：非自描述格式，**严禁**使用 `skip_serializing_if`（空 `Vec` 仅占 1 字节 `0x00`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BinaryPatchFrame {
    pub base_seq: u32,
    pub next_seq: u32,
    pub templates: Vec<WireTemplateDef>,
    pub ops: Vec<PatchOp>,
}

impl JsonPatchFrame {
    pub fn to_json_bytes(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec(self)
    }

    pub fn from_json_bytes(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        serde_json::from_slice(bytes)
    }

    pub fn into_binary(self) -> BinaryPatchFrame {
        BinaryPatchFrame {
            base_seq: self.base_seq,
            next_seq: self.next_seq,
            templates: self.templates,
            ops: self.ops,
        }
    }
}

impl BinaryPatchFrame {
    pub fn to_postcard_bytes(&self) -> Result<Vec<u8>, postcard::Error> {
        postcard::to_allocvec(self)
    }

    pub fn from_postcard_bytes(bytes: &[u8]) -> Result<Self, postcard::Error> {
        postcard::from_bytes(bytes)
    }

    pub fn into_json(self) -> JsonPatchFrame {
        JsonPatchFrame {
            base_seq: self.base_seq,
            next_seq: self.next_seq,
            templates: self.templates,
            ops: self.ops,
        }
    }
}

/// 首屏 `<script type="application/json" data-kx-hydrate>` 水合清单。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HydrateManifest {
    pub version: u16,
    pub seq: u32,
    pub root_template: WireTemplateId,
    pub slot_count: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub templates: Vec<WireTemplateDef>,
}

impl HydrateManifest {
    pub fn to_safe_json(&self) -> Result<String, serde_json::Error> {
        let raw = serde_json::to_string(self)?;
        // 防止 `</script>` 注入提前闭合脚本标签
        Ok(raw.replace("</", "<\\/"))
    }
}
