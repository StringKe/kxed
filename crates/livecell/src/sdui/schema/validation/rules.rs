//! `Rule` 的构造入口。规则是纯数据，判定与 HTML 映射分别在 `check` 与 `attributes`。

use super::{Rule, RuleKind};
use crate::sdui::schema::ClosureCtx;
use serde_json::Value;
use std::sync::Arc;

impl Rule {
    pub fn required() -> Self {
        Self::of(RuleKind::Required)
    }

    /// 另一字段等于给定值时本字段必填。字段上收闭包的 `.required_if(c)` 是 `required()` 的条件形状，名字因此带 `_equals`。取值比较是宽松的：store 里的 `"1"` 与 JSON `1` 相等。
    pub fn required_if_equals(other: impl Into<String>, value: impl Into<Value>) -> Self {
        Self::of(RuleKind::RequiredIf {
            other: other.into(),
            value: value.into(),
        })
    }

    pub fn required_unless_equals(other: impl Into<String>, value: impl Into<Value>) -> Self {
        Self::of(RuleKind::RequiredUnless {
            other: other.into(),
            value: value.into(),
        })
    }

    pub fn min_length(length: usize) -> Self {
        Self::of(RuleKind::MinLength(length))
    }

    pub fn max_length(length: usize) -> Self {
        Self::of(RuleKind::MaxLength(length))
    }

    /// 文本按字符数、数组按元素数、数字按取值判定「恰好等于」。
    pub fn size(size: usize) -> Self {
        Self::of(RuleKind::Size(size))
    }

    pub fn min_value(min: f64) -> Self {
        Self::of(RuleKind::MinValue(min))
    }

    pub fn max_value(max: f64) -> Self {
        Self::of(RuleKind::MaxValue(max))
    }

    pub fn between(min: f64, max: f64) -> Self {
        Self::of(RuleKind::Between(min, max))
    }

    pub fn multiple_of(step: f64) -> Self {
        Self::of(RuleKind::MultipleOf(step))
    }

    pub fn email() -> Self {
        Self::of(RuleKind::Email)
    }

    pub fn url() -> Self {
        Self::of(RuleKind::Url)
    }

    /// 必须是有效的 `http://` 或 `https://` 网址（拒绝空白、缺失主机名与非 HTTP(S) 协议）。
    pub fn http_url() -> Self {
        Self::of(RuleKind::HttpUrl)
    }

    /// 必须是有效的多段域名（如 `example.com`、`api.example.co.uk`，不含协议、端口、路径或纯 IPv4）。
    pub fn domain() -> Self {
        Self::of(RuleKind::Domain)
    }

    /// 必须是合法的 JSON 对象（接受 JSON `Object` 或可解析为 JSON 对象的文本，如 `{}`、`{"k":"v"}`）。
    pub fn json_object() -> Self {
        Self::of(RuleKind::JsonObject)
    }

    /// 以最小货币单位（如分、厘）表示的整数金额区间 `[min, max]`（闭区间，拒绝小数与非整数）。
    pub fn minor_money_range(min: i64, max: i64) -> Self {
        Self::of(RuleKind::MinorMoneyRange(min, max))
    }

    /// `pattern` 直接写进 HTML `pattern` 属性并按同一份语义在服务端整串匹配；`description` 是给人看的格式说明，进默认失败文案。
    pub fn regex(pattern: impl Into<String>, description: impl Into<String>) -> Self {
        Self::of(RuleKind::Pattern {
            pattern: pattern.into(),
            description: description.into(),
        })
    }

    pub fn alpha() -> Self {
        Self::of(RuleKind::Alpha)
    }

    pub fn alpha_num() -> Self {
        Self::of(RuleKind::AlphaNum)
    }

    pub fn alpha_dash() -> Self {
        Self::of(RuleKind::AlphaDash)
    }

    pub fn numeric() -> Self {
        Self::of(RuleKind::Numeric)
    }

    pub fn integer() -> Self {
        Self::of(RuleKind::Integer)
    }

    pub fn starts_with(prefix: impl Into<String>) -> Self {
        Self::of(RuleKind::StartsWith(prefix.into()))
    }

    pub fn ends_with(suffix: impl Into<String>) -> Self {
        Self::of(RuleKind::EndsWith(suffix.into()))
    }

    pub fn in_values(values: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::of(RuleKind::In(collect(values)))
    }

    pub fn not_in(values: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::of(RuleKind::NotIn(collect(values)))
    }

    /// 与 `{name}_confirmation` 字段相等。名字取自字段自己的 store 路径，repeater 作用域下也指向同一条 item。
    pub fn confirmed() -> Self {
        Self::of(RuleKind::Confirmed)
    }

    pub fn same(other: impl Into<String>) -> Self {
        Self::of(RuleKind::Same(other.into()))
    }

    pub fn different(other: impl Into<String>) -> Self {
        Self::of(RuleKind::Different(other.into()))
    }

    pub fn accepted() -> Self {
        Self::of(RuleKind::Accepted)
    }

    pub fn declined() -> Self {
        Self::of(RuleKind::Declined)
    }

    /// 任意判定：闭包拿到本字段取值与完整 `ClosureCtx`，因此表达力没有上限。
    pub fn custom(
        check: impl Fn(Option<&Value>, &ClosureCtx<'_>) -> Result<(), String> + Send + Sync + 'static,
    ) -> Self {
        Self::custom_with_key("custom", check)
    }

    /// 带 key 的自定义规则，字段级 `validation_messages` 能按这个 key 覆盖文案。
    pub fn custom_with_key(
        key: &'static str,
        check: impl Fn(Option<&Value>, &ClosureCtx<'_>) -> Result<(), String> + Send + Sync + 'static,
    ) -> Self {
        Self::of(RuleKind::Custom {
            key,
            check: Arc::new(check),
        })
    }
}

fn collect(values: impl IntoIterator<Item = impl Into<String>>) -> Vec<String> {
    values.into_iter().map(Into::into).collect()
}
