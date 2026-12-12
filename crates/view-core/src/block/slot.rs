use super::{BlockSnapshot, KeyedItemSnapshot, ListKey};
use crate::buffer::{AttrBag, AttrStr, HtmlBuffer};
use crate::render::EventPathSegment;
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

    pub(super) fn write_to_buf(
        &self,
        slot_id: u32,
        emit_anchors: bool,
        rcdata_depth: &mut u16,
        event_path: &mut SmallVec<[EventPathSegment; 4]>,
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
                    sub.write_materialized_with_ctx(buf, rcdata_depth, event_path);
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
                        item.snapshot
                            .write_materialized_with_ctx(buf, rcdata_depth, event_path);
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
                    inner.write_materialized_with_ctx(buf, rcdata_depth, event_path);
                    event_path.pop();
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
