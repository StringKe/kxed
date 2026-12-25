//! `ai create` 受管区安全写入与漂移检查：保留应用在受管区之外的手工规则，默认拒绝静默覆盖无标记文件。

use kxed_core::AppErr;
use kxed_core::command::{Output, usage_error};
use std::path::Path;

pub(super) const MANAGED_BEGIN: &str = "<!-- kxed:ai-create:begin -->";
pub(super) const MANAGED_END: &str = "<!-- kxed:ai-create:end -->";

pub(super) fn wrap_managed(content: &str) -> String {
    format!("{MANAGED_BEGIN}\n{}\n{MANAGED_END}\n", content.trim_end())
}

pub(super) fn write_or_check_managed(
    out: &Path,
    content: &str,
    check: bool,
    force: bool,
) -> Result<Output, AppErr> {
    if out == Path::new("-") {
        if check {
            return Err(usage_error("--check requires an output file path, not `-`"));
        }
        return Ok(Output::text(content).with_note("wrote -"));
    }

    let managed_block = wrap_managed(content);
    let existing = match std::fs::read_to_string(out) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(usage_error(format!(
                "cannot read {}: {error}",
                out.display()
            )));
        }
    };

    if check {
        return Ok(check_existing(out, existing.as_deref(), &managed_block));
    }

    let next = match existing.as_deref() {
        None => managed_block,
        Some(current) => match locate_managed(current) {
            ManagedSpan::Valid(start, end) => {
                let mut merged = String::with_capacity(current.len() + managed_block.len());
                merged.push_str(&current[..start]);
                merged.push_str(managed_block.trim_end_matches('\n'));
                merged.push_str(&current[end..]);
                if !merged.ends_with('\n') {
                    merged.push('\n');
                }
                merged
            }
            ManagedSpan::Malformed => {
                if !force {
                    return Ok(Output::text(format!(
                        "{} has malformed kxed managed markers ({MANAGED_BEGIN} / {MANAGED_END}); fix the markers, preview with --stdout, or pass --force to overwrite",
                        out.display()
                    ))
                    .failed());
                }
                managed_block
            }
            ManagedSpan::Absent => {
                if !force {
                    return Ok(Output::text(format!(
                        "{} already exists without kxed managed markers; refusing to overwrite hand-written rules.\nOptions:\n  1. Preview with `cargo run -- ai create --stdout`\n  2. Write to a separate file with `--out AGENTS.kxed.md`\n  3. Add `{MANAGED_BEGIN}` and `{MANAGED_END}` markers to keep manual sections\n  4. Pass `--force` to replace the entire file",
                        out.display()
                    ))
                    .failed());
                }
                managed_block
            }
        },
    };

    kxed_utils::fs::atomic_write(out, next.as_bytes(), None)
        .map_err(|error| usage_error(format!("cannot write {}: {error}", out.display())))?;
    Ok(Output::text(format!("wrote {}", out.display())))
}

fn check_existing(out: &Path, existing: Option<&str>, managed_block: &str) -> Output {
    let Some(current) = existing else {
        return Output::text(format!(
            "{} does not exist; run `cargo run -- ai create --out {}` to generate it",
            out.display(),
            out.display()
        ))
        .failed();
    };
    let expected = managed_block.trim_end_matches('\n');
    match locate_managed(current) {
        ManagedSpan::Valid(start, end) if &current[start..end] == expected => {
            Output::text(format!("{} is up to date", out.display()))
        }
        ManagedSpan::Valid(_, _) => Output::text(format!(
            "{} managed section differs; run `cargo run -- ai create --out {}` to update it",
            out.display(),
            out.display()
        ))
        .failed(),
        ManagedSpan::Malformed => Output::text(format!(
            "{} has malformed kxed managed markers ({MANAGED_BEGIN} / {MANAGED_END})",
            out.display()
        ))
        .failed(),
        ManagedSpan::Absent => Output::text(format!(
            "{} has no kxed managed markers; add `{MANAGED_BEGIN}` / `{MANAGED_END}` or write to a separate file",
            out.display()
        ))
        .failed(),
    }
}

enum ManagedSpan {
    Absent,
    Malformed,
    Valid(usize, usize),
}

fn locate_managed(text: &str) -> ManagedSpan {
    let mut begin_pos: Option<usize> = None;
    let mut end_pos: Option<(usize, usize)> = None;
    let mut begin_count = 0usize;
    let mut end_count = 0usize;
    let mut offset = 0usize;
    for raw_line in text.split_inclusive('\n') {
        let trimmed = raw_line.trim_end_matches(&['\r', '\n'][..]).trim();
        if trimmed == MANAGED_BEGIN {
            begin_count += 1;
            begin_pos = Some(offset);
        } else if trimmed == MANAGED_END {
            end_count += 1;
            let line_end = offset + raw_line.trim_end_matches(&['\r', '\n'][..]).len();
            end_pos = Some((offset, line_end));
        }
        offset += raw_line.len();
    }
    if begin_count == 0 && end_count == 0 {
        return ManagedSpan::Absent;
    }
    if begin_count != 1 || end_count != 1 {
        return ManagedSpan::Malformed;
    }
    let (Some(start), Some((end_line_start, end_line_end))) = (begin_pos, end_pos) else {
        return ManagedSpan::Malformed;
    };
    if end_line_start <= start {
        return ManagedSpan::Malformed;
    }
    ManagedSpan::Valid(start, end_line_end)
}
