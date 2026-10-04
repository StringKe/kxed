//! 测试用的 Alpine CSP 子集检查。页面在 `script-src 'self'` 下只跑 Alpine CSP 构建，它不能求值多语句、
//! 箭头函数与全局对象；`x-on` 只在事件触发时才求值，浏览器回归点不到的表达式靠这里在渲染输出上拦下。
//! 只看 `x-*`、`:` 与 `@` 开头的属性值，`style` 里的 `;` 不在检查范围内。

const FORBIDDEN: [&str; 21] = [
    "=>",
    "?.",
    "...",
    "`",
    "window",
    "document",
    "navigator",
    "localStorage",
    "setTimeout",
    "setInterval",
    "Math.",
    "JSON.",
    "new ",
    "typeof ",
    "instanceof ",
    "function",
    "if (",
    "if(",
    "const ",
    "let ",
    "return",
];

/// 渲染输出里每个 Alpine 属性值都必须落在 CSP 子集里，`x-html` 一律不允许。
pub(crate) fn assert_csp_subset(html: &str) {
    for (name, value) in alpine_attributes(html) {
        assert!(
            name != "x-html",
            "x-html is not available in the CSP build: {html}"
        );
        let code = without_strings(&value);
        for token in FORBIDDEN {
            assert!(!code.contains(token), "{name}=\"{value}\" uses `{token}`");
        }
        assert!(
            !code.trim_end().trim_end_matches(';').contains(';'),
            "{name}=\"{value}\" has more than one statement"
        );
        assert!(
            !code.contains(',') || balanced_comma(&code),
            "{name}=\"{value}\" uses a comma expression"
        );
    }
}

fn alpine_attributes(html: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find("=\"") {
        let name_start = rest[..at]
            .rfind(|character: char| character.is_whitespace() || character == '<')
            .map_or(0, |index| index + 1);
        let name = &rest[name_start..at];
        let value_start = at + 2;
        let Some(length) = rest[value_start..].find('"') else {
            break;
        };
        if name.starts_with("x-") || name.starts_with(':') || name.starts_with('@') {
            found.push((
                name.to_string(),
                unescape(&rest[value_start..value_start + length]),
            ));
        }
        rest = &rest[value_start + length + 1..];
    }
    found
}

fn unescape(value: &str) -> String {
    value
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// 字符串字面量里的文字可以是任意内容，检查前替换成空串。
fn without_strings(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    let mut quote = None;
    let mut escaped = false;
    for character in code.chars() {
        match quote {
            Some(open) => {
                if escaped {
                    escaped = false;
                } else if character == '\\' {
                    escaped = true;
                } else if character == open {
                    quote = None;
                    out.push(character);
                }
            }
            None => {
                if character == '\'' || character == '"' {
                    quote = Some(character);
                }
                out.push(character);
            }
        }
    }
    out
}

/// 逗号只能出现在调用参数、数组与对象字面量里。紧跟标识符、`)` 或 `]` 的 `(` 是调用，
/// 其余 `(` 是分组括号，分组括号里与最外层的逗号都是逗号表达式。
fn balanced_comma(code: &str) -> bool {
    let mut stack = Vec::new();
    let mut previous = ' ';
    for character in code.chars() {
        match character {
            '(' => {
                stack.push(previous.is_alphanumeric() || matches!(previous, '_' | '$' | ')' | ']'))
            }
            '[' | '{' => stack.push(true),
            ')' | ']' | '}' => {
                stack.pop();
            }
            ',' if !stack.last().copied().unwrap_or(false) => return false,
            _ => {}
        }
        if !character.is_whitespace() {
            previous = character;
        }
    }
    true
}

#[test]
fn the_checker_accepts_the_subset_and_rejects_statements_globals_and_arrows() {
    assert_csp_subset(
        "<div x-data=\"kxedDisclosure({trigger: &#39;a; b&#39;})\" x-on:click=\"open = $event.target.closest(&#39;[x]&#39;) ? false : open\" style=\"a:b;c:d\"></div>",
    );
    for bad in [
        "<i x-on:click=\"open=false; focus()\"></i>",
        "<i x-init=\"$nextTick(() =&gt; paint())\"></i>",
        "<i x-on:click=\"navigator.clipboard.writeText(x)\"></i>",
        "<i x-on:input=\"(active=-1, open=true)\"></i>",
        "<i x-html=\"body\"></i>",
    ] {
        assert!(
            std::panic::catch_unwind(|| assert_csp_subset(bad)).is_err(),
            "{bad}"
        );
    }
}
