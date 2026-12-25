use crate::overlay::{format_message_source, validate_message_ftl};
use crate::{I18nError, Locale};
use fluent_bundle::FluentResource;
use fluent_syntax::ast::{
    CallArguments, Entry, Expression, InlineExpression, Message, Pattern, PatternElement, Resource,
};
use fluent_syntax::{parser, serializer};
use std::collections::BTreeSet;

/// 从 FTL 源码提取出的单条消息摘要：供按前缀导出与词库完整性检查共用。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParsedMessage {
    pub(crate) key: String,
    pub(crate) has_value: bool,
    pub(crate) variables: BTreeSet<String>,
}

/// 一条消息的键、FTL 正文与正文用到的外部变量。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageEntry {
    pub key: String,
    /// 等号右边的 FTL 写法，多行正文已去掉公共缩进，可以直接交给 [`write_messages`]。
    pub value: String,
    pub variables: BTreeSet<String>,
}

/// 按出现顺序列出一份 FTL 里的消息，供翻译和逐条核对。注释与术语不列出；没有正文或带属性的消息返回 [`I18nError::Syntax`]。
pub fn read_messages(locale: &Locale, ftl: &str) -> Result<Vec<MessageEntry>, I18nError> {
    let syntax_error = |errors: String| I18nError::Syntax {
        locale: locale.to_string(),
        errors,
    };
    if let Err((_, errors)) = FluentResource::try_new(ftl.to_owned()) {
        return Err(syntax_error(crate::catalog::join_errors(errors.iter())));
    }
    let mut seen = BTreeSet::new();
    messages(&parse(ftl))
        .map(|message| {
            let key = message.id.name.to_owned();
            let value = match &message.value {
                Some(value) if message.attributes.is_empty() => value,
                _ => {
                    return Err(syntax_error(format!(
                        "message `{key}` must have a value and no attributes"
                    )));
                }
            };
            if !seen.insert(key.clone()) {
                return Err(I18nError::Duplicate {
                    locale: locale.to_string(),
                    errors: format!("message `{key}`"),
                });
            }
            let mut variables = BTreeSet::new();
            pattern_variables(value, &mut variables);
            Ok(MessageEntry {
                value: pattern_source(message),
                key,
                variables,
            })
        })
        .collect()
}

/// 把 `(键, FTL 正文)` 写成一份 FTL。每条先按 [`validate_message_ftl`] 核对，正文不能夹带别的消息。
pub fn write_messages<'a>(
    locale: &Locale,
    entries: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<String, I18nError> {
    let mut source = String::new();
    for (key, value) in entries {
        validate_message_ftl(locale, key, value)?;
        source.push_str(&format_message_source(key, value));
    }
    Ok(source)
}

/// 列出 FTL 源码里的顶层消息，解析不了的片段跳过；属性里的变量也算这条消息的变量。
pub(crate) fn extract_messages(source: &str) -> Vec<ParsedMessage> {
    messages(&parse(source))
        .map(|message| {
            let mut variables = BTreeSet::new();
            let attributes = message.attributes.iter().map(|attribute| &attribute.value);
            for pattern in message.value.iter().chain(attributes) {
                pattern_variables(pattern, &mut variables);
            }
            ParsedMessage {
                key: message.id.name.to_owned(),
                has_value: message.value.is_some(),
                variables,
            }
        })
        .collect()
}

fn parse(source: &str) -> Resource<&str> {
    parser::parse(source).unwrap_or_else(|(partial, _)| partial)
}

fn messages<'a, 's>(resource: &'a Resource<&'s str>) -> impl Iterator<Item = &'a Message<&'s str>> {
    resource.body.iter().filter_map(|entry| match entry {
        Entry::Message(message) => Some(message),
        _ => None,
    })
}

/// 单独写出这条消息再去掉键名与序列化器加的 4 格缩进。
fn pattern_source(message: &Message<&str>) -> String {
    let bare = Message {
        comment: None,
        ..message.clone()
    };
    let text = serializer::serialize(&Resource {
        body: vec![Entry::Message(bare)],
    });
    let value = &text[message.id.name.len() + " =".len()..];
    value
        .trim_end_matches('\n')
        .trim_start_matches([' ', '\n'])
        .replace("\n    ", "\n")
}

fn pattern_variables(pattern: &Pattern<&str>, out: &mut BTreeSet<String>) {
    for element in &pattern.elements {
        if let PatternElement::Placeable { expression } = element {
            expression_variables(expression, out);
        }
    }
}

fn expression_variables(expression: &Expression<&str>, out: &mut BTreeSet<String>) {
    match expression {
        Expression::Inline(inline) => inline_variables(inline, out),
        Expression::Select { selector, variants } => {
            inline_variables(selector, out);
            for variant in variants {
                pattern_variables(&variant.value, out);
            }
        }
    }
}

fn inline_variables(inline: &InlineExpression<&str>, out: &mut BTreeSet<String>) {
    match inline {
        InlineExpression::VariableReference { id } => {
            out.insert(id.name.to_owned());
        }
        InlineExpression::Placeable { expression } => expression_variables(expression, out),
        InlineExpression::FunctionReference { arguments, .. } => argument_variables(arguments, out),
        InlineExpression::TermReference {
            arguments: Some(arguments),
            ..
        } => argument_variables(arguments, out),
        _ => {}
    }
}

fn argument_variables(arguments: &CallArguments<&str>, out: &mut BTreeSet<String>) {
    let named = arguments.named.iter().map(|argument| &argument.value);
    for value in arguments.positional.iter().chain(named) {
        inline_variables(value, out);
    }
}
