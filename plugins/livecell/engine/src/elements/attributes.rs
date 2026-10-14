use crate::escape_attribute;
use std::collections::BTreeMap;
use std::fmt::{Display, Formatter};

#[derive(Clone, Debug, PartialEq, Eq)]
enum AttributeValue {
    Text(String),
    Boolean,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HtmlAttributes {
    id: Option<String>,
    classes: Vec<String>,
    title: Option<String>,
    lang: Option<String>,
    dir: Option<String>,
    hidden: bool,
    autofocus: bool,
    inert: bool,
    tabindex: Option<i32>,
    spellcheck: Option<bool>,
    inputmode: Option<String>,
    role: Option<String>,
    extra: BTreeMap<String, AttributeValue>,
}

impl HtmlAttributes {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn id(mut self, value: impl Into<String>) -> Self {
        self.set_id(value);
        self
    }

    pub fn class(mut self, value: impl Into<String>) -> Self {
        self.push_class(value);
        self
    }

    pub fn title(mut self, value: impl Into<String>) -> Self {
        self.title = Some(value.into());
        self
    }

    pub fn lang(mut self, value: impl Into<String>) -> Self {
        self.set_lang(value);
        self
    }

    pub fn dir(mut self, value: impl Into<String>) -> Self {
        self.set_dir(value);
        self
    }

    pub fn hidden(mut self, value: bool) -> Self {
        self.hidden = value;
        self
    }

    pub fn autofocus(mut self, value: bool) -> Self {
        self.autofocus = value;
        self
    }

    pub fn inert(mut self, value: bool) -> Self {
        self.inert = value;
        self
    }

    pub fn tabindex(mut self, value: i32) -> Self {
        self.tabindex = Some(value);
        self
    }

    pub fn spellcheck(mut self, value: bool) -> Self {
        self.spellcheck = Some(value);
        self
    }

    pub fn inputmode(mut self, value: impl Into<String>) -> Self {
        self.inputmode = Some(value.into());
        self
    }

    pub fn role(mut self, value: impl Into<String>) -> Self {
        self.role = Some(value.into());
        self
    }

    pub fn data(mut self, name: impl AsRef<str>, value: impl Into<String>) -> Self {
        self.insert_extra(
            format!("data-{}", name.as_ref()),
            AttributeValue::Text(value.into()),
        );
        self
    }

    pub fn aria(mut self, name: impl AsRef<str>, value: impl Into<String>) -> Self {
        self.insert_extra(
            format!("aria-{}", name.as_ref()),
            AttributeValue::Text(value.into()),
        );
        self
    }

    /// 属性名在运行期才确定时的通用入口。命中具名槽位的属性写进那个槽位而不是 extra，
    /// 否则同一个属性会被写出两次，浏览器只认第一次，morph 的属性 patch 也会跟着漂移。
    pub fn attr(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let name = name.into();
        let value = value.into();
        match name.as_str() {
            "class" => self.push_class(value),
            "id" => self.id = Some(value),
            "title" => self.title = Some(value),
            "lang" => self.lang = Some(value),
            "dir" => self.dir = Some(value),
            "inputmode" => self.inputmode = Some(value),
            "role" => self.role = Some(value),
            "hidden" => self.hidden = boolean_attribute(&value),
            "autofocus" => self.autofocus = boolean_attribute(&value),
            "inert" => self.inert = boolean_attribute(&value),
            "spellcheck" => self.spellcheck = Some(boolean_attribute(&value)),
            // 浏览器把解析不出整数的 tabindex 当作未设置；运行期数据来的值不能让渲染 panic。
            "tabindex" => self.tabindex = value.parse().ok(),
            _ => self.insert_extra(name, AttributeValue::Text(value)),
        }
        self
    }

    pub fn without(mut self, name: impl AsRef<str>) -> Self {
        let name = name.as_ref();
        match name {
            "id" => self.id = None,
            "class" => self.classes.clear(),
            "title" => self.title = None,
            "lang" => self.lang = None,
            "dir" => self.dir = None,
            "hidden" => self.hidden = false,
            "autofocus" => self.autofocus = false,
            "inert" => self.inert = false,
            "tabindex" => self.tabindex = None,
            "spellcheck" => self.spellcheck = None,
            "inputmode" => self.inputmode = None,
            "role" => self.role = None,
            _ => {
                self.extra.remove(name);
            }
        }
        self
    }

    pub fn set_id(&mut self, value: impl Into<String>) {
        self.id = Some(value.into());
    }

    pub fn push_class(&mut self, value: impl Into<String>) {
        let value = value.into();
        if !value.trim().is_empty() {
            self.classes.push(value);
        }
    }

    pub fn set_lang(&mut self, value: impl Into<String>) {
        self.lang = Some(value.into());
    }

    pub fn set_dir(&mut self, value: impl Into<String>) {
        self.dir = Some(value.into());
    }

    pub fn classes(&self) -> String {
        self.classes.join(" ")
    }

    pub fn merge(mut self, other: Self) -> Self {
        if other.id.is_some() {
            self.id = other.id;
        }
        self.classes.extend(other.classes);
        if other.title.is_some() {
            self.title = other.title;
        }
        if other.lang.is_some() {
            self.lang = other.lang;
        }
        if other.dir.is_some() {
            self.dir = other.dir;
        }
        self.hidden = self.hidden || other.hidden;
        self.autofocus = self.autofocus || other.autofocus;
        self.inert = self.inert || other.inert;
        if other.tabindex.is_some() {
            self.tabindex = other.tabindex;
        }
        if other.spellcheck.is_some() {
            self.spellcheck = other.spellcheck;
        }
        if other.inputmode.is_some() {
            self.inputmode = other.inputmode;
        }
        if other.role.is_some() {
            self.role = other.role;
        }
        self.extra.extend(other.extra);
        self
    }

    /// 无值 boolean 属性（`required`、`disabled`）。schema 层的字段外壳与 typed 元素共用同一条写入路径。
    pub fn boolean(mut self, name: &'static str, value: bool) -> Self {
        validate_name(name).expect("typed HTML attribute name");
        if value {
            self.extra.insert(name.to_string(), AttributeValue::Boolean);
        } else {
            self.extra.remove(name);
        }
        self
    }

    pub(crate) fn write(&self, output: &mut String) {
        write_text(output, "id", self.id.as_deref());
        let classes = self.classes();
        write_text(
            output,
            "class",
            (!classes.is_empty()).then_some(classes.as_str()),
        );
        write_text(output, "title", self.title.as_deref());
        write_text(output, "lang", self.lang.as_deref());
        write_text(output, "dir", self.dir.as_deref());
        write_boolean(output, "hidden", self.hidden);
        write_boolean(output, "autofocus", self.autofocus);
        write_boolean(output, "inert", self.inert);
        let tabindex = self.tabindex.map(|value| value.to_string());
        write_text(output, "tabindex", tabindex.as_deref());
        let spellcheck = self.spellcheck.map(|value| value.to_string());
        write_text(output, "spellcheck", spellcheck.as_deref());
        write_text(output, "inputmode", self.inputmode.as_deref());
        write_text(output, "role", self.role.as_deref());
        for (name, value) in &self.extra {
            match value {
                AttributeValue::Text(value) => write_text(output, name, Some(value)),
                AttributeValue::Boolean => write_boolean(output, name, true),
            }
        }
    }

    fn insert_extra(&mut self, name: String, value: AttributeValue) {
        validate_name(&name).unwrap_or_else(|error| panic!("invalid HTML attribute name: {error}"));
        self.extra.insert(name, value);
    }
}

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttributeNameError(String);

impl Display for AttributeNameError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for AttributeNameError {}

/// 按 HTML 规范的属性名字符集拒绝控制字符、空白、`" ' > / =` 与 noncharacter；
/// `/` 会被 tokenizer 当成自闭合标记而截断名称，控制字符不属于空白却同样破坏标签。
pub(crate) fn validate_name(name: &str) -> Result<(), AttributeNameError> {
    if name.is_empty()
        || name.chars().any(|character| {
            character.is_whitespace()
                || character.is_control()
                || is_noncharacter(character)
                || matches!(character, '=' | '>' | '"' | '\'' | '<' | '/')
        })
    {
        Err(AttributeNameError(name.to_string()))
    } else {
        Ok(())
    }
}

fn is_noncharacter(character: char) -> bool {
    let code = u32::from(character);
    (0xFDD0..=0xFDEF).contains(&code) || code & 0xFFFE == 0xFFFE
}

/// HTML 的 boolean 属性只看是否存在，唯一的关闭写法是显式取值 `false`，与 `spellcheck` 这类枚举属性的取值一致。
fn boolean_attribute(value: &str) -> bool {
    !value.eq_ignore_ascii_case("false")
}

fn write_text(output: &mut String, name: &str, value: Option<&str>) {
    if let Some(value) = value {
        output.push(' ');
        output.push_str(name);
        output.push_str("=\"");
        output.push_str(&escape_attribute(value));
        output.push('"');
    }
}

fn write_boolean(output: &mut String, name: &str, value: bool) {
    if value {
        output.push(' ');
        output.push_str(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_named_boolean_and_sorted_extra_attributes() {
        let attributes = HtmlAttributes::new()
            .id("a\"b")
            .class("panel")
            .attr("class", "active")
            .hidden(true)
            .autofocus(false)
            .spellcheck(false)
            .data("z", "<last>")
            .aria("label", "A & B")
            .attr("x-show", "open");
        let mut output = String::new();
        attributes.write(&mut output);
        assert_eq!(
            output,
            " id=\"a&quot;b\" class=\"panel active\" hidden spellcheck=\"false\" aria-label=\"A &amp; B\" data-z=\"&lt;last&gt;\" x-show=\"open\""
        );
        assert!(!output.contains("autofocus"));
    }

    #[test]
    #[should_panic(expected = "invalid HTML attribute name")]
    fn rejects_attribute_names_that_can_break_a_tag() {
        let _ = HtmlAttributes::new().attr("x on", "bad");
    }

    #[test]
    fn rejects_slash_control_and_noncharacter_names() {
        for name in ["a/b", "a\u{0}b", "a\u{7f}", "a\u{fdd0}", "a\u{1fffe}"] {
            assert!(validate_name(name).is_err(), "{name:?}");
        }
        assert!(validate_name("x-on:click.prevent").is_ok());
    }
}
