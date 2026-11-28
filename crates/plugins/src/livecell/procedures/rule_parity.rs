//! 绑定 procedure 的表单只用 input 上的 garde 规则：这里把 SDUI `Rule` 的单字段规则逐条在 garde 上核对一致；garde 无对应写法的规则见 SDUI.md「绑定 procedure 的表单」。

use garde::Validate;
use kxed_livecell::sdui::{Rule, TextInput, Validator};
use serde_json::json;

fn sdui(rule: Rule, value: &str) -> bool {
    Validator::new()
        .field(&TextInput::make("v").rule(rule))
        .run(&json!({ "v": value }))
        .is_empty()
}

macro_rules! garde_case {
    ($name:ident, $ty:ty, $($rule:tt)+) => {
        #[derive(Validate)]
        struct $name {
            #[garde($($rule)+)]
            v: $ty,
        }
    };
}

garde_case!(Required, String, length(min = 1));
garde_case!(MinLength, String, length(chars, min = 3));
garde_case!(MaxLength, String, length(chars, max = 3));
garde_case!(Size, String, length(chars, equal = 3));
garde_case!(Email, String, email);
garde_case!(Url, String, url);
garde_case!(Pattern, String, pattern(r"^[a-z]{2}-[0-9]+$"));
garde_case!(Alpha, String, pattern(r"^[A-Za-z]+$"));
garde_case!(AlphaNum, String, pattern(r"^[A-Za-z0-9]+$"));
garde_case!(AlphaDash, String, pattern(r"^[A-Za-z0-9_\-]+$"));
garde_case!(StartsWith, String, prefix("kx"));
garde_case!(EndsWith, String, suffix(".rs"));
garde_case!(MinValue, f64, range(min = 2.0));
garde_case!(MaxValue, f64, range(max = 5.0));
garde_case!(Between, f64, range(min = 2.0, max = 5.0));

type Garde = fn(&str) -> bool;

fn text<T: Validate<Context = ()>>(make: fn(String) -> T, value: &str) -> bool {
    make(value.to_owned()).validate().is_ok()
}

fn number<T: Validate<Context = ()>>(make: fn(f64) -> T, value: &str) -> bool {
    make(value.parse().unwrap()).validate().is_ok()
}

#[test]
fn every_single_field_rule_has_the_same_verdict_on_garde() {
    let texts: Vec<(Rule, Garde, &[&str])> = vec![
        (
            Rule::required(),
            |v| text(|v| Required { v }, v),
            &["", "a"],
        ),
        (
            Rule::min_length(3),
            |v| text(|v| MinLength { v }, v),
            &["工工", "工工工", "abcd"],
        ),
        (
            Rule::max_length(3),
            |v| text(|v| MaxLength { v }, v),
            &["工工工", "工工工工"],
        ),
        (
            Rule::size(3),
            |v| text(|v| Size { v }, v),
            &["ab", "abc", "工工工"],
        ),
        (
            Rule::email(),
            |v| text(|v| Email { v }, v),
            &["ann@example.com", "ann"],
        ),
        (
            Rule::url(),
            |v| text(|v| Url { v }, v),
            &["https://example.com/a", "example"],
        ),
        (
            Rule::regex(r"^[a-z]{2}-[0-9]+$", "code"),
            |v| text(|v| Pattern { v }, v),
            &["ab-12", "AB-12", "ab-"],
        ),
        (
            Rule::alpha(),
            |v| text(|v| Alpha { v }, v),
            &["abc", "ab1", "工"],
        ),
        (
            Rule::alpha_num(),
            |v| text(|v| AlphaNum { v }, v),
            &["ab1", "ab-1"],
        ),
        (
            Rule::alpha_dash(),
            |v| text(|v| AlphaDash { v }, v),
            &["ab-1_c", "ab 1"],
        ),
        (
            Rule::starts_with("kx"),
            |v| text(|v| StartsWith { v }, v),
            &["kxed", "xed"],
        ),
        (
            Rule::ends_with(".rs"),
            |v| text(|v| EndsWith { v }, v),
            &["a.rs", "a.ts"],
        ),
    ];
    for (rule, garde, values) in texts {
        for value in values {
            assert_eq!(sdui(rule.clone(), value), garde(value), "{value:?}");
        }
    }
    let numbers: Vec<(Rule, Garde)> = vec![
        (Rule::min_value(2.0), |v| number(|v| MinValue { v }, v)),
        (Rule::max_value(5.0), |v| number(|v| MaxValue { v }, v)),
        (Rule::between(2.0, 5.0), |v| number(|v| Between { v }, v)),
    ];
    for (rule, garde) in numbers {
        for value in ["1", "2", "3.5", "5", "6"] {
            assert_eq!(sdui(rule.clone(), value), garde(value), "{value:?}");
        }
    }
}
