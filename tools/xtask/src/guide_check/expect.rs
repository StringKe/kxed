//! 预期输出逐行比对。`<n>` 匹配一个正整数，用于随运行时长增长的计数、pid 与自增 id；其余字符按原文比对。

const NUMBER: &str = "<n>";

/// 行尾空白与末尾空行不参与比对。
pub(super) fn matches(expected: &str, actual: &str) -> bool {
    let expected = lines(expected);
    let actual = lines(actual);
    expected.len() == actual.len()
        && expected
            .iter()
            .zip(&actual)
            .all(|(pattern, line)| line_matches(pattern, line))
}

fn lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    lines
}

fn line_matches(pattern: &str, line: &str) -> bool {
    let mut pieces = pattern.split(NUMBER);
    let Some(first) = pieces.next() else {
        return line.is_empty();
    };
    let Some(mut rest) = line.strip_prefix(first) else {
        return false;
    };
    for piece in pieces {
        let digits = rest
            .find(|character: char| !character.is_ascii_digit())
            .unwrap_or(rest.len());
        if digits == 0 || rest.starts_with('0') {
            return false;
        }
        let Some(after) = rest[digits..].strip_prefix(piece) else {
            return false;
        };
        rest = after;
    }
    rest.is_empty()
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn literal_lines_must_match_exactly_apart_from_trailing_whitespace() {
        assert!(matches("ok\nready\n", "ok  \nready\n\n"));
        assert!(!matches("ok\nready\n", "ok\n"));
        assert!(!matches("{\"words\":3}\n", "{\"words\":4}\n"));
    }

    #[test]
    fn a_number_placeholder_matches_one_positive_integer() {
        assert!(matches(
            "chat_heartbeats_total <n>\n",
            "chat_heartbeats_total 12\n"
        ));
        assert!(!matches(
            "chat_heartbeats_total <n>\n",
            "chat_heartbeats_total 0\n"
        ));
        assert!(!matches(
            "chat_heartbeats_total <n>\n",
            "chat_heartbeats_total \n"
        ));
        assert!(matches(
            "{\"id\":<n>,\"by\":<n>}",
            "{\"id\":1,\"by\":51728}"
        ));
        assert!(!matches("{\"id\":<n>}", "{\"id\":\"1\"}"));
    }
}
