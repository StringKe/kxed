use super::{BlockSnapshot, KeyedItemSnapshot, ListKey};
use crate::buffer::{AttrBag, AttrStr, HtmlBuffer};
use crate::render::{EventPathSegment, EventRegistry};
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

#[inline]
pub(super) fn write_list_key_anchor(key: &ListKey, buf: &mut HtmlBuffer) {
    match key {
        ListKey::UInt(v) => buf.push_u64(*v),
        ListKey::Int(v) => buf.push_i64_comment_key(*v),
        ListKey::Str(s) => buf.push_comment_key(s),
    }
}

#[inline]
pub(super) fn diff_text_slot(old: &DynamicSlot, new: &DynamicSlot) -> Option<String> {
    match (old, new) {
        (DynamicSlot::Text(ot), DynamicSlot::Text(nt)) => (ot != nt).then(|| nt.clone()),
        (DynamicSlot::UIntText(ov), DynamicSlot::UIntText(nv)) => {
            (ov != nv).then(|| nv.to_string())
        }
        (DynamicSlot::IntText(ov), DynamicSlot::IntText(nv)) => (ov != nv).then(|| nv.to_string()),
        (DynamicSlot::Text(ot), DynamicSlot::UIntText(nv)) => {
            let nt = nv.to_string();
            (ot != &nt).then_some(nt)
        }
        (DynamicSlot::UIntText(ov), DynamicSlot::Text(nt)) => {
            (ov.to_string() != *nt).then(|| nt.clone())
        }
        (DynamicSlot::Text(ot), DynamicSlot::IntText(nv)) => {
            let nt = nv.to_string();
            (ot != &nt).then_some(nt)
        }
        (DynamicSlot::IntText(ov), DynamicSlot::Text(nt)) => {
            (ov.to_string() != *nt).then(|| nt.clone())
        }
        (DynamicSlot::UIntText(ov), DynamicSlot::IntText(nv)) => {
            let nt = nv.to_string();
            (ov.to_string() != nt).then_some(nt)
        }
        (DynamicSlot::IntText(ov), DynamicSlot::UIntText(nv)) => {
            let nt = nv.to_string();
            (ov.to_string() != nt).then_some(nt)
        }
        _ => None,
    }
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
    /// 动态子视图快照（保留 `Dynamic(slot_id)` 事件路径，避免切分支物化丢失父路径）。
    DynamicView(Box<BlockSnapshot>),
    /// 动态子视图列表快照（保留索引级 `Dynamic` 事件路径）。
    DynamicList(Vec<DynamicSlot>),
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

    pub(super) fn write_to_buf(
        &self,
        slot_id: u32,
        emit_anchors: bool,
        rcdata_depth: &mut u16,
        event_path: &mut SmallVec<[EventPathSegment; 4]>,
        mut registry: Option<&mut EventRegistry>,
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
            Self::Branch {
                branch_id,
                html,
                inner,
            } => {
                if emit {
                    buf.push_static("<!--kx:b:");
                    buf.push_u64(u64::from(slot_id));
                    buf.push_static("-->");
                }
                if !html.is_empty() {
                    buf.push_raw(html);
                } else if let Some(sub) = inner {
                    event_path.push(EventPathSegment::Branch {
                        slot_id,
                        branch_id: *branch_id,
                    });
                    sub.write_materialized_with_ctx(
                        buf,
                        rcdata_depth,
                        event_path,
                        registry.as_deref_mut(),
                    );
                    event_path.pop();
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
                        write_list_key_anchor(&item.key, buf);
                        buf.push_static("-->");
                    }
                    if !item.html.is_empty() {
                        buf.push_raw(&item.html);
                    } else {
                        event_path.push(EventPathSegment::Keyed {
                            slot_id,
                            key: item.key.clone(),
                        });
                        item.snapshot.write_materialized_with_ctx(
                            buf,
                            rcdata_depth,
                            event_path,
                            registry.as_deref_mut(),
                        );
                        event_path.pop();
                    }
                    if emit {
                        buf.push_static("<!--/kx:k:");
                        write_list_key_anchor(&item.key, buf);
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
                    event_path.push(EventPathSegment::Component { slot_id });
                    inner.write_materialized_with_ctx(
                        buf,
                        rcdata_depth,
                        event_path,
                        registry.as_deref_mut(),
                    );
                    event_path.pop();
                }
                if emit {
                    buf.push_static("<!--/kx:b:");
                    buf.push_u64(u64::from(slot_id));
                    buf.push_static("-->");
                }
            }
            Self::DynamicView(sub) => {
                if emit {
                    buf.push_static("<!--kx:t-->");
                }
                event_path.push(EventPathSegment::Dynamic { slot_id });
                sub.write_materialized_with_ctx(
                    buf,
                    rcdata_depth,
                    event_path,
                    registry.as_deref_mut(),
                );
                event_path.pop();
                if emit {
                    buf.push_static("<!--/kx:t-->");
                }
            }
            Self::DynamicList(items) => {
                if emit {
                    buf.push_static("<!--kx:t-->");
                }
                event_path.push(EventPathSegment::Dynamic { slot_id });
                for (idx, item) in items.iter().enumerate() {
                    item.write_to_buf(
                        idx as u32,
                        false,
                        rcdata_depth,
                        event_path,
                        registry.as_deref_mut(),
                        buf,
                    );
                }
                event_path.pop();
                if emit {
                    buf.push_static("<!--/kx:t-->");
                }
            }
        }
    }
}
