//! 客户端生成器共用的标识符与文档注释写法：procedure 名与字段名按非字母数字切词，各语言再按自己的关键字表补后缀。

/// `shop_id`、`orders.create` 写成 `shopId`、`ordersCreate`；空串或以数字开头时前加下划线。
pub fn camel_case(name: &str) -> String {
    let mut out = String::new();
    for (index, word) in words(name).enumerate() {
        if index == 0 {
            out.push_str(&word[..1].to_ascii_lowercase());
            out.push_str(&word[1..]);
        } else {
            out.push_str(&capitalize(word));
        }
    }
    if out.is_empty() || out.starts_with(|first: char| first.is_ascii_digit()) {
        out.insert(0, '_');
    }
    out
}

/// `orders.create` 写成 `OrdersCreate`。
pub fn pascal_case(name: &str) -> String {
    capitalize(&camel_case(name))
}

/// enum 值 `rush_order` 写成常量名 `RUSH_ORDER`。
pub fn upper_snake(value: &str) -> String {
    let joined = words(value)
        .map(str::to_ascii_uppercase)
        .collect::<Vec<_>>()
        .join("_");
    if joined.is_empty() || joined.starts_with(|first: char| first.is_ascii_digit()) {
        format!("_{joined}")
    } else {
        joined
    }
}

/// `/** .. */` 文档块，单行写在一行里；正文里的 `*/` 拆开，空文本返回空串。
pub fn doc_block(text: &str, pad: &str) -> String {
    let lines: Vec<String> = text
        .trim()
        .lines()
        .map(|line| line.trim_end().replace("*/", "* /"))
        .collect();
    match lines.as_slice() {
        [] => String::new(),
        [line] => format!("{pad}/** {line} */\n"),
        lines => {
            let body: Vec<String> = lines
                .iter()
                .map(|line| format!("{pad} * {line}").trim_end().to_owned())
                .collect();
            format!("{pad}/**\n{}\n{pad} */\n", body.join("\n"))
        }
    }
}

/// 多行说明压成一行，用在 `@param` 这类只占一行的标签里。
pub fn one_line(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace("*/", "* /")
}

fn words(name: &str) -> impl Iterator<Item = &str> {
    name.split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
        .unwrap_or_default()
}
