use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Display, Formatter};
use std::ops::RangeBounds;
use std::str::FromStr;

/// 参数在命令行上的形态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgKind {
    /// 没有 `#[arg]` 的非 bool 字段，按声明顺序取值。
    Positional,
    /// `--long <VALUE>`，可带 `-s`。
    Value,
    /// bool 字段，出现即为 true。
    Flag,
}

/// 一个参数的静态声明，由 `#[derive(Command)]` 生成。`name` 是字段名，也是 [`ParsedArgs`] 的键；
/// `validate` 由 facade 挂成 clap 的 value parser，类型错误因此在执行前以用法错误报出。
#[derive(Clone, Copy, Debug)]
pub struct ArgSpec {
    pub name: &'static str,
    pub kind: ArgKind,
    /// kebab-case 长名；`Positional` 为 `None`。
    pub long: Option<&'static str>,
    pub short: Option<char>,
    /// 字段 rustdoc 的第一段。
    pub help: &'static str,
    /// 帮助里的占位名，缺省是大写的字段名。
    pub value_name: Option<&'static str>,
    pub required: bool,
    /// `Vec<_>` 字段：可重复的选项或吃掉其余位置参数。
    pub multiple: bool,
    /// `#[arg(default = ..)]` 的字面量文本，clap 缺省值按它填入。
    pub default: Option<&'static str>,
    /// 不能同时出现的参数，写字段名。
    pub conflicts_with: &'static [&'static str],
    /// 出现时必须同时出现的参数，写字段名。
    pub requires: &'static [&'static str],
    pub validate: Option<Validate>,
}

/// 参数文本的校验：derive 按字段的 `FromStr` 生成，facade 把它挂成 clap 的 value parser。
pub type Validate = fn(&str) -> Result<(), String>;

/// derive 为 `FromStr` 字段生成的 [`ArgSpec::validate`]。
#[doc(hidden)]
pub fn validate_as<T>(value: &str) -> Result<(), String>
where
    T: FromStr,
    T::Err: Display,
{
    value
        .parse::<T>()
        .map(drop)
        .map_err(|error| error.to_string())
}

/// derive 为 `#[arg(range = ..)]` 字段生成的 [`ArgSpec::validate`]：先按类型解析，再核对取值范围。
#[doc(hidden)]
pub fn validate_in<T, R>(value: &str, range: R, text: &str) -> Result<(), String>
where
    T: FromStr + PartialOrd,
    T::Err: Display,
    R: RangeBounds<T>,
{
    let parsed = value.parse::<T>().map_err(|error| error.to_string())?;
    if range.contains(&parsed) {
        Ok(())
    } else {
        Err(format!("must be in {text}"))
    }
}

/// clap 解析结果的原始文本，按 [`ArgSpec::name`] 存放；缺省值已由 facade 填入。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedArgs {
    values: BTreeMap<&'static str, Vec<String>>,
    flags: BTreeSet<&'static str>,
}

impl ParsedArgs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, name: &'static str, value: impl Into<String>) -> &mut Self {
        self.values.entry(name).or_default().push(value.into());
        self
    }

    pub fn set_flag(&mut self, name: &'static str) -> &mut Self {
        self.flags.insert(name);
        self
    }

    pub fn flag(&self, name: &str) -> bool {
        self.flags.contains(name)
    }

    pub fn raw(&self, name: &str) -> &[String] {
        self.values.get(name).map_or(&[], Vec::as_slice)
    }

    /// 可选参数；出现多次时取最后一次。
    pub fn value<T>(&self, name: &'static str) -> Result<Option<T>, ArgError>
    where
        T: FromStr,
        T::Err: Display,
    {
        self.raw(name)
            .last()
            .map(|value| parse(name, value))
            .transpose()
    }

    pub fn required<T>(&self, name: &'static str) -> Result<T, ArgError>
    where
        T: FromStr,
        T::Err: Display,
    {
        self.value(name)?.ok_or_else(|| ArgError::missing(name))
    }

    pub fn values<T>(&self, name: &'static str) -> Result<Vec<T>, ArgError>
    where
        T: FromStr,
        T::Err: Display,
    {
        self.raw(name)
            .iter()
            .map(|value| parse(name, value))
            .collect()
    }
}

fn parse<T>(name: &'static str, value: &str) -> Result<T, ArgError>
where
    T: FromStr,
    T::Err: Display,
{
    value
        .parse()
        .map_err(|error| ArgError::invalid(name, value, error))
}

/// 参数缺失或取值不合法；命令进程以 64 退出。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArgError {
    pub arg: &'static str,
    pub message: String,
}

impl ArgError {
    pub fn missing(arg: &'static str) -> Self {
        Self {
            arg,
            message: format!("missing required argument '{arg}'"),
        }
    }

    pub fn invalid(arg: &'static str, value: &str, reason: impl Display) -> Self {
        Self {
            arg,
            message: format!("invalid value '{value}' for '{arg}': {reason}"),
        }
    }
}

impl Display for ArgError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ArgError {}
