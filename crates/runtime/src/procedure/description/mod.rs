//! 客户端生成器读的描述文件：`./app rpc describe` 的输出，桌面端另有一份时合并。TS、Java、PHP 生成器共用这一份读取与 schema 形态判断。

mod shapes;

pub use shapes::{
    is_unit, is_wide_int64, merge_all_of, ref_name, split_nullable, string_enum, tagged_union,
    Variant,
};

use super::ProcedureKind;
use kxed_core::command::{usage_error, Output};
use kxed_core::AppErr;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// 生成一个方法需要的全部信息；`input` 与 `output` 是规范化后的根 schema，`output` 在流式时是元素的 schema。
#[derive(Clone, Debug, PartialEq)]
pub struct DescribedProcedure {
    pub name: String,
    pub kind: ProcedureKind,
    pub stream: bool,
    pub description: String,
    pub input: Value,
    pub output: Value,
}

#[derive(Debug, Default)]
pub struct ProcedureDescription {
    pub api_version: u64,
    pub procedures: Vec<DescribedProcedure>,
    pub types: BTreeMap<String, Value>,
}

impl ProcedureDescription {
    /// 同名 procedure 或同名类型在几份文件里定义不同时失败，否则合并；`api_version` 取第一份。
    pub fn read(documents: &[&Value]) -> Result<Self, String> {
        let mut description = Self::default();
        let mut by_name: BTreeMap<String, DescribedProcedure> = BTreeMap::new();
        for (index, document) in documents.iter().enumerate() {
            if index == 0 {
                description.api_version =
                    document.get("api_version").and_then(Value::as_u64).ok_or(
                        "the description has no api_version; produce it with ./app rpc describe",
                    )?;
            }
            let listed = document.get("procedures").and_then(Value::as_array).ok_or(
                "the description has no procedures array; produce it with ./app rpc describe",
            )?;
            for entry in listed {
                let procedure = procedure(entry, &mut description.types)?;
                match by_name.get(&procedure.name) {
                    Some(existing) if *existing != procedure => {
                        return Err(format!(
                            "procedure `{}` is described differently in the two files",
                            procedure.name
                        ))
                    }
                    _ => {
                        by_name.insert(procedure.name.clone(), procedure);
                    }
                }
            }
        }
        description.procedures = by_name.into_values().collect();
        Ok(description)
    }
}

fn valid_procedure_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.contains("..")
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'.' || byte == b'-'
        })
}

fn valid_type_ident(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && name.len() <= 128
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn procedure(
    entry: &Value,
    types: &mut BTreeMap<String, Value>,
) -> Result<DescribedProcedure, String> {
    let name = entry
        .get("name")
        .and_then(Value::as_str)
        .ok_or("a procedure entry has no name")?
        .to_owned();
    if !valid_procedure_name(&name) {
        return Err(format!(
            "procedure `{name}` is not a valid procedure identifier"
        ));
    }
    let kind = match entry.get("kind").and_then(Value::as_str) {
        Some("query") => ProcedureKind::Query,
        Some("mutation") => ProcedureKind::Mutation,
        Some("subscription") => ProcedureKind::Subscription,
        other => return Err(format!("procedure `{name}` has an unknown kind {other:?}")),
    };
    let schema = |key: &str| -> Result<Value, String> {
        let set = entry
            .get(key)
            .ok_or_else(|| format!("procedure `{name}` has no {key} schema"))?;
        if let Some(reason) = set.get("error").and_then(Value::as_str) {
            return Err(format!("procedure `{name}`: {key} schema {reason}"));
        }
        Ok(set.clone())
    };
    let input = schema("input")?;
    let output = schema("output")?;
    for set in [&input, &output] {
        for (type_name, value) in set
            .get("types")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if !valid_type_ident(type_name) {
                return Err(format!(
                    "type `{type_name}` in `{name}` is not a valid ASCII identifier"
                ));
            }
            match types.get(type_name) {
                Some(existing) if existing != value => return Err(format!("type `{type_name}` has two different definitions (seen again in `{name}`); give one of them #[schema(as = ..)]")),
                _ => {
                    types.insert(type_name.clone(), value.clone());
                }
            }
        }
    }
    Ok(DescribedProcedure {
        stream: entry
            .get("stream")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        description: entry
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        input: input.get("root").cloned().unwrap_or(Value::Null),
        output: output.get("root").cloned().unwrap_or(Value::Null),
        name,
        kind,
    })
}

/// 读一份描述文件（path 为 `-` 时从 stdin 读）；读不到或不是 JSON 是用法错误（64）。
pub fn read_document(path: &Path) -> Result<Value, AppErr> {
    let mut stdin = io::stdin().lock();
    read_document_from(path, &mut stdin)
}

/// 从给定路径或传入的 `stdin` 读取描述文档，便于单测在不替换进程标准输入时验证 `-` 路径。
pub fn read_document_from(path: &Path, stdin: &mut impl Read) -> Result<Value, AppErr> {
    let (label, text) = if path == Path::new("-") {
        let mut buffer = String::new();
        stdin
            .read_to_string(&mut buffer)
            .map_err(|error| usage_error(format!("cannot read stdin: {error}")))?;
        ("stdin".to_owned(), buffer)
    } else {
        let content = std::fs::read_to_string(path)
            .map_err(|error| usage_error(format!("cannot read {}: {error}", path.display())))?;
        (path.display().to_string(), content)
    };
    serde_json::from_str(&text)
        .map_err(|error| usage_error(format!("{label} is not a description document: {error}")))
}

/// 生成器的写盘与 `--check`：`out` 为 `-` 时写 stdout 并把 `wrote -` 提示写到 stderr（不得与 `--check` 同用）；写文件用同目录临时文件加 `rename` 原子替换。
pub fn write_or_check(
    out: &Path,
    source: &str,
    check: bool,
    command: &str,
) -> Result<Output, AppErr> {
    if out == Path::new("-") {
        if check {
            return Err(usage_error("--check requires an output file path, not `-`"));
        }
        return Ok(Output::text(source).with_note("wrote -"));
    }
    if check {
        let current = std::fs::read_to_string(out).unwrap_or_default();
        if current == source {
            return Ok(Output::text(format!("{} is up to date", out.display())));
        }
        return Ok(Output::text(format!(
            "{} differs from the description; run ./app {command} without --check to regenerate it",
            out.display()
        ))
        .failed());
    }
    atomic_write(out, source.as_bytes())
        .map_err(|error| usage_error(format!("cannot write {}: {error}", out.display())))?;
    Ok(Output::text(format!("wrote {}", out.display())))
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn atomic_write(out: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = match out.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    let file_name = out
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_else(|| "output".into());
    let (temp_path, mut file) = create_temp_file(parent, &file_name)?;
    let write_result = file.write_all(bytes).and_then(|()| file.flush());
    drop(file);
    if let Err(error) = write_result.and_then(|()| std::fs::rename(&temp_path, out)) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(error);
    }
    Ok(())
}

fn create_temp_file(parent: &Path, file_name: &str) -> io::Result<(PathBuf, std::fs::File)> {
    let pid = std::process::id();
    for _ in 0..16 {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{file_name}.tmp-{pid}-{seq}"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate temporary file",
    ))
}

#[cfg(test)]
mod tests {
    use super::{read_document_from, write_or_check};
    use kxed_core::command::{CommandExit, Output};
    use std::io::Cursor;
    use std::path::Path;

    #[test]
    fn read_document_supports_dash_as_stdin() {
        let raw = br#"{"api_version":2,"procedures":[]}"#;
        let doc = read_document_from(Path::new("-"), &mut Cursor::new(&raw[..])).unwrap();
        assert_eq!(doc["api_version"], 2);

        let err = read_document_from(Path::new("-"), &mut Cursor::new(&b"not json"[..]))
            .expect_err("invalid JSON from stdin must fail");
        assert_eq!(err.command_exit(), Some(CommandExit::Usage));
    }

    #[test]
    fn write_or_check_supports_dash_stdout_rejects_check_and_writes_atomically() {
        let out = write_or_check(
            Path::new("-"),
            "export const API_VERSION = 1;\n",
            false,
            "rpc ts",
        )
        .unwrap();
        assert_eq!(
            out.body(),
            &Output::Text("export const API_VERSION = 1;\n".to_owned())
        );
        assert_eq!(out.notes(), vec!["wrote -"]);

        let err = write_or_check(
            Path::new("-"),
            "export const API_VERSION = 1;\n",
            true,
            "rpc ts",
        )
        .expect_err("--check with `-` must be a usage error");
        assert_eq!(err.command_exit(), Some(CommandExit::Usage));

        let dir = std::env::temp_dir().join(format!(
            "kxed-desc-atomic-{}-{}",
            std::process::id(),
            super::TEMP_SEQ.fetch_add(1, super::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("kxed-rpc.ts");
        write_or_check(&target, "v1\n", false, "rpc ts").unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "v1\n");
        write_or_check(&target, "v2\n", false, "rpc ts").unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "v2\n");
        let entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["kxed-rpc.ts".to_owned()]);
        let missing = dir.join("no-such-dir").join("kxed-rpc.ts");
        let err = write_or_check(&missing, "v3\n", false, "rpc ts")
            .expect_err("missing parent dir must fail");
        assert_eq!(err.command_exit(), Some(CommandExit::Usage));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
