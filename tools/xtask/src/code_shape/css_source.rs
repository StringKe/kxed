use super::css_tokens::strip_comments;

/// 去掉注释后以 `{`、`}` 或 `;` 收尾的一段：选择器、at 规则或一条声明，值换行时仍是同一段。
pub(super) struct Segment {
    /// 段里第一个非空白字符所在的行，从 1 起；空段取收尾符号所在的行。
    pub(super) line: usize,
    pub(super) text: String,
    /// 文件末尾没有收尾符号的段是 `None`。
    pub(super) end: Option<char>,
}

pub(super) fn segments(lines: &[&str]) -> Vec<Segment> {
    let mut found = Vec::new();
    let mut in_comment = false;
    let mut line = 0;
    let mut text = String::new();
    for (index, source) in lines.iter().enumerate() {
        for character in strip_comments(source, &mut in_comment).chars() {
            if text.is_empty() {
                line = index + 1;
            }
            if matches!(character, '{' | '}' | ';') {
                found.push(Segment {
                    line,
                    text: text.trim_end().to_owned(),
                    end: Some(character),
                });
                text.clear();
            } else if !text.is_empty() || !character.is_whitespace() {
                text.push(character);
            }
        }
        if !text.is_empty() {
            text.push(' ');
        }
    }
    if !text.is_empty() {
        found.push(Segment {
            line,
            text: text.trim_end().to_owned(),
            end: None,
        });
    }
    found
}
