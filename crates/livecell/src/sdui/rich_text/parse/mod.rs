//! 按白名单把文档 JSON 解析成已校验的树。取值来自浏览器或数据库，只要有一处不在表内就整份拒绝，并给出出错位置。
//! 报错位置的约定：节点或标记本身不被接受时指向它自己，键、属性与子节点的问题指向对应的键。

mod block;
mod inline;
mod style;
mod table;

use super::error::{RichTextError, RichTextErrorKind as Kind};
use super::node::Block;
use super::{RichTextRules, RichTextTool as Tool};
use serde_json::{Map, Value};
use std::fmt::{Display, Write as _};
use std::io;

type Object = Map<String, Value>;
type Parsed<T> = Result<T, RichTextError>;

const NODE_KEYS: &[&str] = &["type", "attrs", "content"];

pub(super) fn parse(value: &Value, rules: &RichTextRules) -> Parsed<Vec<Block>> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    let mut parser = Parser {
        rules,
        path: String::new(),
    };
    if serde_json::to_writer(Budget(RichTextRules::MAX_BYTES), value).is_err() {
        return Err(parser.fail(Kind::TooLarge));
    }
    let (node, kind) = parser.open(value, 1)?;
    if kind != "doc" {
        return Err(parser.fail(Kind::InvalidContent));
    }
    parser.keys(node, NODE_KEYS)?;
    parser.attrs(node, &[])?;
    parser.children(node, 2, Parser::block)
}

/// 字节预算用完就让写入失败，序列化随即中止，超大的取值不必完整走一遍。
struct Budget(usize);

impl io::Write for Budget {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(bytes.len())
            .ok_or(io::ErrorKind::WriteZero)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Parser<'a> {
    rules: &'a RichTextRules,
    path: String,
}

impl Parser<'_> {
    fn fail(&self, kind: Kind) -> RichTextError {
        RichTextError::new(self.path.clone(), kind)
    }

    fn fail_in(&self, segment: impl Display, kind: Kind) -> RichTextError {
        let dot = if self.path.is_empty() { "" } else { "." };
        RichTextError::new(format!("{}{dot}{segment}", self.path), kind)
    }

    /// 进入一段子路径再解析，出来时路径复原。
    fn at<T>(
        &mut self,
        segment: impl Display,
        parse: impl FnOnce(&mut Self) -> Parsed<T>,
    ) -> Parsed<T> {
        let len = self.path.len();
        let dot = if len == 0 { "" } else { "." };
        let _ = write!(self.path, "{dot}{segment}");
        let parsed = parse(self);
        self.path.truncate(len);
        parsed
    }

    /// 每个节点的入口：深度、形状、类型名是否在白名单内且已被工具放开。
    fn open<'v>(&self, value: &'v Value, depth: usize) -> Parsed<(&'v Object, &'v str)> {
        if depth > RichTextRules::MAX_DEPTH {
            return Err(self.fail(Kind::TooDeep));
        }
        let malformed = || self.fail(Kind::InvalidContent);
        let node = value.as_object().ok_or_else(malformed)?;
        let kind = node
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(malformed)?;
        let rules = self.rules;
        let enabled = match kind {
            "doc" | "paragraph" | "text" | "hardBreak" => true,
            "heading" => rules.allows(Tool::Heading2) || rules.allows(Tool::Heading3),
            "blockquote" => rules.allows(Tool::Quote),
            "codeBlock" => rules.allows(Tool::Code),
            "bulletList" => rules.allows(Tool::BulletList),
            "orderedList" => rules.allows(Tool::NumberList),
            "listItem" => rules.allows(Tool::BulletList) || rules.allows(Tool::NumberList),
            "image" => rules.allows(Tool::Image),
            "table" | "tableRow" | "tableHeader" | "tableCell" => rules.allows(Tool::Table),
            _ => false,
        };
        if enabled {
            Ok((node, kind))
        } else {
            Err(self.fail(Kind::UnknownNode))
        }
    }

    /// 值为 `null` 的键与表外的键同样拒绝：规范形态里不存在的属性不该出现。
    fn keys(&self, object: &Object, allowed: &[&str]) -> Parsed<()> {
        let unexpected = object
            .iter()
            .find(|(key, value)| !allowed.contains(&key.as_str()) || value.is_null());
        match unexpected {
            Some((key, _)) => Err(self.fail_in(key, Kind::UnknownAttribute)),
            None => Ok(()),
        }
    }

    /// `attrs` 缺省等同空对象；出现时键只能落在 `allowed` 里。
    fn attrs<'v>(&mut self, node: &'v Object, allowed: &[&str]) -> Parsed<Option<&'v Object>> {
        let Some(value) = node.get("attrs") else {
            return Ok(None);
        };
        self.at("attrs", |parser| {
            let attrs = value
                .as_object()
                .ok_or_else(|| parser.fail(Kind::InvalidContent))?;
            parser.keys(attrs, allowed)?;
            Ok(Some(attrs))
        })
    }

    fn attr<'v, T>(
        &self,
        attrs: Option<&'v Object>,
        key: &str,
        read: impl FnOnce(&'v Value) -> Option<T>,
    ) -> Parsed<Option<T>> {
        let Some(value) = attrs.and_then(|attrs| attrs.get(key)) else {
            return Ok(None);
        };
        let invalid = || self.fail_in(format_args!("attrs.{key}"), Kind::InvalidAttribute);
        read(value).map(Some).ok_or_else(invalid)
    }

    fn required<'v, T>(
        &self,
        attrs: Option<&'v Object>,
        key: &str,
        read: impl FnOnce(&'v Value) -> Option<T>,
    ) -> Parsed<T> {
        let missing = || self.fail_in(format_args!("attrs.{key}"), Kind::MissingAttribute);
        self.attr(attrs, key, read)?.ok_or_else(missing)
    }

    /// `content` 缺省等同空数组。
    fn children<'v, T>(
        &mut self,
        node: &'v Object,
        depth: usize,
        mut parse: impl FnMut(&mut Self, &'v Value, usize) -> Parsed<T>,
    ) -> Parsed<Vec<T>> {
        let Some(value) = node.get("content") else {
            return Ok(Vec::new());
        };
        self.at("content", |parser| {
            let items = value
                .as_array()
                .ok_or_else(|| parser.fail(Kind::InvalidContent))?;
            let mut parsed = Vec::new();
            for (index, item) in items.iter().enumerate() {
                parsed.push(parser.at(index, |parser| parse(parser, item, depth))?);
            }
            Ok(parsed)
        })
    }

    /// 没有子节点的节点：文字、换行与图片。
    fn leaf(&self, node: &Object) -> Parsed<()> {
        match node.get("content") {
            None => Ok(()),
            Some(Value::Array(items)) if items.is_empty() => Ok(()),
            Some(_) => Err(self.fail_in("content", Kind::InvalidContent)),
        }
    }
}
