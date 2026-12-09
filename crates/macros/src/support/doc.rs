//! 宏展开期共享的 `#[doc = "..."]` 注释提取与段落切分助手。

use syn::{Attribute, Expr, Lit, Meta};

/// 按出现顺序提取所有 `#[doc = "..."]` 字符串字面量。
pub(crate) fn doc_lit_values(attrs: &[Attribute]) -> impl Iterator<Item = String> + '_ {
    attrs
        .iter()
        .filter(|attr| attr.path().is_ident("doc"))
        .filter_map(|attr| match &attr.meta {
            Meta::NameValue(pair) => match &pair.value {
                Expr::Lit(syn::ExprLit {
                    lit: Lit::Str(text),
                    ..
                }) => Some(text.value()),
                _ => None,
            },
            _ => None,
        })
}

/// rustdoc 按行取出：`///` 每行去掉首个空格，`/** */` 按换行拆开。
pub(crate) fn doc_lines(attrs: &[Attribute]) -> Vec<String> {
    let mut lines = Vec::new();
    for text in doc_lit_values(attrs) {
        // 空的 `///` 是段落分隔，`str::lines` 对空串不产出任何行。
        for line in text.split('\n') {
            lines.push(line.strip_prefix(' ').unwrap_or(line).trim_end().to_owned());
        }
    }
    lines
}

/// 第一段（到第一个空行）是 about，其余是 long_about；各自去掉首尾空行后用 `\n` 连接。
pub(crate) fn split_doc(lines: &[String]) -> (String, String) {
    let start = lines
        .iter()
        .position(|line| !line.is_empty())
        .unwrap_or(lines.len());
    let rest = &lines[start..];
    let end = rest.iter().position(String::is_empty).unwrap_or(rest.len());
    (join(&rest[..end]), join(&rest[end..]))
}

/// 提取每条 `#[doc = "..."]` 去掉首尾空白后按 `\n` 拼接的摘要文本。
pub(crate) fn doc_description(attrs: &[Attribute]) -> String {
    doc_lit_values(attrs)
        .map(|text| text.trim().to_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 将属性列表按是否为 `#[doc]` 拆分为 `(docs, non_docs)`。
pub(crate) fn partition_doc_attrs(attrs: &[Attribute]) -> (Vec<&Attribute>, Vec<&Attribute>) {
    attrs.iter().partition(|attr| attr.path().is_ident("doc"))
}

fn join(lines: &[String]) -> String {
    let start = lines.iter().position(|line| !line.is_empty());
    let end = lines.iter().rposition(|line| !line.is_empty());
    match (start, end) {
        (Some(start), Some(end)) => lines[start..=end].join("\n"),
        _ => String::new(),
    }
}
