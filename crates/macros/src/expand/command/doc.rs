use syn::{Attribute, Expr, Lit, Meta};

/// rustdoc 按行取出：`///` 每行去掉首个空格，`/** */` 按换行拆开。
pub(super) fn doc_lines(attrs: &[Attribute]) -> Vec<String> {
    let mut lines = Vec::new();
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("doc")) {
        let Meta::NameValue(pair) = &attr.meta else {
            continue;
        };
        let Expr::Lit(syn::ExprLit {
            lit: Lit::Str(text),
            ..
        }) = &pair.value
        else {
            continue;
        };
        // 空的 `///` 是段落分隔，`str::lines` 对空串不产出任何行。
        for line in text.value().split('\n') {
            lines.push(line.strip_prefix(' ').unwrap_or(line).trim_end().to_owned());
        }
    }
    lines
}

/// 第一段（到第一个空行）是 about，其余是 long_about；各自去掉首尾空行后用 `\n` 连接。
pub(super) fn split_doc(lines: &[String]) -> (String, String) {
    let start = lines
        .iter()
        .position(|line| !line.is_empty())
        .unwrap_or(lines.len());
    let rest = &lines[start..];
    let end = rest.iter().position(String::is_empty).unwrap_or(rest.len());
    (join(&rest[..end]), join(&rest[end..]))
}

fn join(lines: &[String]) -> String {
    let start = lines.iter().position(|line| !line.is_empty());
    let end = lines.iter().rposition(|line| !line.is_empty());
    match (start, end) {
        (Some(start), Some(end)) => lines[start..=end].join("\n"),
        _ => String::new(),
    }
}
