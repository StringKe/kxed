//! Shell：注释、字符串、变量、选项与命令名。

use super::{escape, is_word, span, string_end, take};

/// 环境变量赋值不改变「下一个词是命令」的状态，这样多行续写的赋值之后的命令仍被认出。
pub(super) fn shell(code: &str) -> String {
    let mut out = String::with_capacity(code.len() * 2);
    let mut command = true;
    let mut at = 0;
    while at < code.len() {
        let rest = &code[at..];
        let Some(character) = rest.chars().next() else {
            break;
        };
        let end = match character {
            '#' if at == 0 || code[..at].ends_with([' ', '\n', '\t']) => {
                let end = rest.find('\n').map_or(code.len(), |length| at + length);
                span(&mut out, "c", &code[at..end]);
                end
            }
            '"' | '\'' => {
                let end = string_end(code, at, character);
                span(&mut out, "s", &code[at..end]);
                end
            }
            '$' if rest.starts_with("$ ") && (at == 0 || code[..at].ends_with('\n')) => {
                span(&mut out, "p", "$");
                at + 1
            }
            '$' => {
                let end = if rest[1..].starts_with('{') {
                    rest.find('}').map_or(code.len(), |length| at + length + 1)
                } else {
                    take(code, at + 1, is_word)
                };
                span(&mut out, "a", &code[at..end]);
                end
            }
            '|' | ';' | '&' => {
                command = true;
                out.push(character);
                at + 1
            }
            '\n' => {
                let continued = code[..at].trim_end_matches([' ', '\t']).ends_with('\\');
                command = command || !continued;
                out.push('\n');
                at + 1
            }
            '\\' | ' ' | '\t' | '(' | ')' | '<' | '>' => {
                out.push_str(&escape(&character.to_string()));
                at + character.len_utf8()
            }
            _ => {
                let end = take(code, at, |next| !" \t\n;|&()<>\"'$\\".contains(next));
                shell_word(&mut out, &code[at..end], &mut command);
                end
            }
        };
        at = end;
    }
    out
}

fn shell_word(out: &mut String, word: &str, command: &mut bool) {
    let name_end = word
        .find('=')
        .filter(|at| *at > 0 && word[..*at].chars().all(is_word));
    if let Some(at) = name_end {
        span(out, "a", &word[..at]);
        out.push('=');
        out.push_str(&escape(&word[at + 1..]));
    } else if word.starts_with('-') {
        span(out, "n", word);
        *command = false;
    } else if *command {
        span(out, "f", word);
        *command = false;
    } else {
        out.push_str(&escape(word));
    }
}
