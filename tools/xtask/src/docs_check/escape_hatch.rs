//! 原生协议层仅承担 IO 与协议适配，业务动作须写成 procedure 并经 `Session::call` 或 `ctx.call` 进入。
//! 文档代码块与示例函数体同时出现原生协议适配与绕开 procedure 的直接业务动作时报错。

use super::markdown::outline;
use super::{Tracked, read};
use anyhow::Result;
use std::path::Path;

/// 原生协议层入口：协议级 IO、底层 HTTP 路由挂载与自定义长连接流。
const HATCHES: &[&str] = &[
    "http_router",
    "from_http",
    "merge_http",
    "nest_http",
    "Sse::new(",
    "Socket::relay",
    "TcpService",
    "UdpService",
    "App::ws",
    "ws_with_protocols",
    "WsRoutes",
    "subscribe_topic(",
];

/// 绕开 procedure 的直接业务动作：提交 Task、调用 Resident、发布订阅事件与按账户限额；应写成 procedure 再经 `ctx.call` 或 `Session::call` 调用。
const BUSINESS: &[&str] = &[
    "ctx.submit",
    "ctx.resident",
    "ctx.publish",
    "ctx.rate_limiter",
    "RateLimiter::check",
];

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut failures = Vec::new();
    for document in tracked
        .markdown()
        .filter(|document| document.starts_with("docs/guide/"))
    {
        failures.extend(fences(document, &read(root, document)?));
    }
    for example in tracked
        .files()
        .filter(|path| path.starts_with("examples/") && path.ends_with(".rs"))
    {
        failures.extend(functions(example, &read(root, example)?));
    }
    Ok(failures)
}

/// 文档按代码块判定：同一块里的逃生口 handler 又把业务写进来。
pub fn fences(document: &str, source: &str) -> Vec<String> {
    let outline = outline(source);
    outline
        .fences
        .iter()
        .filter(|fence| fence.info.starts_with("rust"))
        .filter_map(|fence| {
            let hatch = HATCHES.iter().find(|name| fence.body.contains(**name))?;
            let business = BUSINESS
                .iter()
                .find(|name| fence.body.contains(**name))?;
            Some(format!("{document}:{}: the `{hatch}` handler also performs `{business}`; write the business action as a procedure and reach it through Session::call or ctx.call", fence.line))
        })
        .collect()
}

/// 示例按函数体判定：同一个 handler 里既接逃生口又写业务动作。
pub fn functions(example: &str, source: &str) -> Vec<String> {
    bodies(source)
        .into_iter()
        .filter_map(|(line, body)| {
            let hatch = HATCHES.iter().find(|name| body.contains(**name))?;
            let business = BUSINESS.iter().find(|name| body.contains(**name))?;
            Some(format!("{example}:{line}: the `{hatch}` handler also performs `{business}`; write the business action as a procedure and reach it through Session::call or ctx.call"))
        })
        .collect()
}

/// 每个 `fn` 到配平的右花括号是一个单元；字符串与行注释里的括号不计数。
pub(crate) fn bodies(source: &str) -> Vec<(usize, &str)> {
    let bytes = source.as_bytes();
    let mut found = Vec::new();
    let mut index = 0;
    while let Some(offset) = source[index..].find("fn ") {
        let start = index + offset;
        let Some(open) = source[start..].find('{').map(|at| start + at) else {
            break;
        };
        let (mut depth, mut cursor, mut in_string, mut in_comment) = (0usize, open, false, false);
        while cursor < bytes.len() {
            let byte = bytes[cursor];
            if in_comment {
                in_comment = byte != b'\n';
            } else if in_string {
                match byte {
                    b'\\' => cursor += 1,
                    b'"' => in_string = false,
                    _ => {}
                }
            } else {
                match byte {
                    b'"' => in_string = true,
                    b'/' if bytes.get(cursor + 1) == Some(&b'/') => in_comment = true,
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            let line = source[..cursor].lines().count().max(1);
                            found.push((line, &source[start..=cursor]));
                            break;
                        }
                    }
                    _ => {}
                }
            }
            cursor += 1;
        }
        index = cursor.saturating_add(1).max(start + 3);
        if index >= source.len() {
            break;
        }
    }
    found
}
