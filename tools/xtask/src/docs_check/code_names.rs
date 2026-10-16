//! 错误码的末尾是固定的情形词，调用方看 code 的末尾就能判断类别：失败写 `_failed`，不写 `_error`；
//! 不一致写 `_mismatch`，不写 `_differs`；panic 写 `_panic`。收集口径与 `codes` 相同。

use super::{codes, read, sources, Tracked};
use crate::code_shape::naming::exceptions::ERROR_CODES;
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::Path;

/// （末尾, 现行写法）。
const ENDINGS: &[(&str, &str)] = &[
    ("_error", "`_failed`, or `_internal` for a defect"),
    ("_errors", "`_failed`"),
    ("_differs", "`_mismatch`"),
    ("_panicked", "`_panic`"),
];
/// HTTP 5xx 的行业叫法，`http_client_server_error` 说的是上游返回了 server error，不是本域失败。
const SERVER_ERROR: &str = "_server_error";

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut produced = BTreeSet::new();
    for path in tracked.files().filter(|path| sources::is_production(path)) {
        let source = read(root, path)?;
        if codes::is_source(&source) {
            produced.extend(codes::codes(&source));
        }
    }
    Ok(check(&produced))
}

pub fn check(produced: &BTreeSet<String>) -> Vec<String> {
    let mut failures = Vec::new();
    for code in produced {
        if ERROR_CODES.contains(&code.as_str()) || code.ends_with(SERVER_ERROR) {
            continue;
        }
        if let Some((ending, current)) = ENDINGS.iter().find(|(ending, _)| code.ends_with(ending)) {
            failures.push(format!("error code `{code}` ends with `{ending}`; end it with {current} (docs/NAMING.md section 6)"));
        }
    }
    failures
}
