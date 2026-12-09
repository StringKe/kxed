//! 一个值在 PHP 里的形态：原生类型声明、PHPDoc 类型，以及 JSON 数组与对象之间的转换表达式。

use crate::rpc::codegen::php::names::literal;

pub enum Shape {
    Scalar(&'static str),
    Object(String),
    Enum(String),
    List(Box<Shape>),
    Map(Box<Shape>),
    Mixed,
    Nullable(Box<Shape>),
}

impl Shape {
    pub fn nullable(self) -> Self {
        match self {
            Self::Nullable(_) | Self::Mixed => self,
            other => Self::Nullable(Box::new(other)),
        }
    }

    pub fn is_nullable(&self) -> bool {
        matches!(self, Self::Nullable(_) | Self::Mixed)
    }

    pub fn native(&self) -> String {
        match self {
            Self::Scalar(name) => (*name).to_owned(),
            Self::Object(name) | Self::Enum(name) => name.clone(),
            Self::List(_) | Self::Map(_) => "array".to_owned(),
            Self::Mixed => "mixed".to_owned(),
            Self::Nullable(inner) => format!("?{}", inner.native()),
        }
    }

    pub fn doc(&self) -> String {
        match self {
            Self::List(inner) => format!("list<{}>", inner.doc()),
            Self::Map(inner) => format!("array<string, {}>", inner.doc()),
            Self::Nullable(inner) => format!("{}|null", inner.doc()),
            other => other.native(),
        }
    }

    /// 原生声明不足以表达元素类型时才需要 `@var` 或 `@return`。
    pub fn needs_doc(&self) -> bool {
        match self {
            Self::List(_) | Self::Map(_) => true,
            Self::Nullable(inner) => inner.needs_doc(),
            _ => false,
        }
    }

    /// `json_decode(.., true)` 得到的值转成本形态；`value` 只出现一次时直接内联。
    pub fn decode(&self, value: &str) -> String {
        match self {
            Self::Scalar(_) | Self::Mixed => value.to_owned(),
            Self::Object(name) => format!("{name}::fromArray({value})"),
            Self::Enum(name) => format!("{name}::from({value})"),
            Self::List(inner) | Self::Map(inner) => match inner.decode("$v").as_str() {
                "$v" => value.to_owned(),
                each => format!("array_map(static fn ($v) => {each}, {value})"),
            },
            Self::Nullable(inner) => match inner.decode(value) {
                same if same == value => same,
                each => format!("{value} === null ? null : {each}"),
            },
        }
    }

    /// 本形态转回 `json_encode` 的输入；map 写成对象，空 map 也编码成 `{}`。
    pub fn encode(&self, value: &str) -> String {
        match self {
            Self::Scalar(_) | Self::Mixed => value.to_owned(),
            Self::Object(_) => format!("{value}->toArray()"),
            Self::Enum(_) => format!("{value}->value"),
            Self::List(inner) => match inner.encode("$v").as_str() {
                "$v" => value.to_owned(),
                each => format!("array_map(static fn ($v) => {each}, {value})"),
            },
            Self::Map(inner) => match inner.encode("$v").as_str() {
                "$v" => format!("(object) {value}"),
                each => format!("(object) array_map(static fn ($v) => {each}, {value})"),
            },
            Self::Nullable(inner) => match inner.encode(value) {
                same if same == value => same,
                each => format!("{value} === null ? null : {each}"),
            },
        }
    }
}

/// 对象字段在 `fromArray` 里的读取：可选字段缺省为 null。
pub fn field_read(key: &str, optional: bool) -> String {
    if optional {
        format!("($data[{}] ?? null)", literal(key))
    } else {
        format!("$data[{}]", literal(key))
    }
}
