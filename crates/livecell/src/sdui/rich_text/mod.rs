//! 富文本文档：字段值与数据库 JSON 列共用的文档 JSON。`RichTextDoc::parse` 按白名单一次完成节点、标记、属性、链接协议与限额的校验，
//! 通过后的文档按构造就在规则内，读取与转 HTML 不再重复判定。

mod error;
mod html;
mod node;
mod parse;
mod read;
#[cfg(test)]
mod tests;
mod tool;

pub use error::{RichTextError, RichTextErrorKind};
pub(crate) use read::blank_value;
pub use tool::RichTextTool;

use node::Block;
use serde_json::Value;

/// 文字颜色与背景色的档位名。文档只存档位名，具体颜色由展示方按自己的底色配。
pub(crate) const COLORS: &[&str] = &["gray", "red", "orange", "green", "blue", "purple"];
/// 字号档位，标准字号不写属性。
pub(crate) const SIZES: &[&str] = &["small", "large", "huge"];
/// 行距档位，标准行距不写属性。
pub(crate) const LINE_HEIGHTS: &[&str] = &["compact", "relaxed", "loose"];

/// 解析规则：由工具推出允许的节点、标记与属性，加链接协议白名单。
#[derive(Clone, Debug)]
pub struct RichTextRules {
    tools: u32,
    protocols: Vec<String>,
}

impl RichTextRules {
    /// 紧凑 JSON 序列化后的字节数上限。它只约束解析器的资源占用，字段提交、展示与数据库读取都受它限制。
    pub const MAX_BYTES: usize = 256 * 1024;
    /// 节点嵌套上限，`doc` 记第 1 层，文字节点也算一层。它只约束解析器的递归深度。
    pub const MAX_DEPTH: usize = 12;
    /// 一个字段值随单条客户端消息送达时的字节数上限，留 4 KiB 给消息信封。
    pub(crate) const MAX_WIRE_BYTES: usize = crate::MAX_CLIENT_MESSAGE_BYTES - 4 * 1024;
    pub const DEFAULT_LINK_PROTOCOLS: &'static [&'static str] = &["http", "https", "mailto"];

    pub fn new(tools: &[RichTextTool]) -> Self {
        Self {
            tools: tools.iter().fold(0, |bits, tool| bits | tool.bit()),
            protocols: Vec::new(),
        }
        .link_protocols(Self::DEFAULT_LINK_PROTOCOLS)
    }

    /// 全部工具。展示侧用它，字段后来收窄工具也不影响旧文档渲染。
    pub fn all() -> Self {
        Self {
            tools: u32::MAX,
            ..Self::new(&[])
        }
    }

    /// 允许的链接协议，不带冒号，大小写不敏感。
    pub fn link_protocols(mut self, protocols: &[&str]) -> Self {
        self.protocols = protocols
            .iter()
            .map(|protocol| protocol.to_ascii_lowercase())
            .collect();
        self
    }

    pub(super) const fn allows(&self, tool: RichTextTool) -> bool {
        self.tools & tool.bit() != 0
    }

    /// 链接地址的判定，浏览器端逐条相同：长度、不含空白与控制字符、带白名单内的协议，`http` 与 `https` 还要带主机部分。
    /// 相对地址一律拒绝，站内链接走字段声明的目标。
    pub(super) fn accepts_href(&self, href: &str) -> bool {
        let blank = |glyph: char| glyph <= '\u{20}' || ('\u{7f}'..='\u{9f}').contains(&glyph);
        if href.len() > MAX_HREF_BYTES || href.chars().any(blank) {
            return false;
        }
        let Some((scheme, rest)) = href.split_once(':') else {
            return false;
        };
        let mut bytes = scheme.bytes();
        let well_formed = bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic())
            && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'.' | b'-'));
        let scheme = scheme.to_ascii_lowercase();
        if !well_formed || !self.protocols.contains(&scheme) {
            return false;
        }
        !matches!(scheme.as_str(), "http" | "https")
            || rest.strip_prefix("//").is_some_and(|host| !host.is_empty())
    }
}

const MAX_HREF_BYTES: usize = 2048;

/// 已按白名单校验的富文本文档。不透明，只能经 `parse` 得到。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RichTextDoc {
    blocks: Vec<Block>,
}

impl RichTextDoc {
    /// 字段值与数据库 JSON 列的入口。`Value::Null` 得到空文档。
    pub fn parse(value: &Value, rules: &RichTextRules) -> Result<Self, RichTextError> {
        parse::parse(value, rules).map(|blocks| Self { blocks })
    }
}
