use super::attrs::{Arg, ArgKind, Shape};
use proc_macro2::Span;
use std::collections::BTreeMap;
use syn::LitStr;

// 规则以 `kxed_core::command` 为准：这里的副本只为把错误标在字段上（kxed-macros 不能依赖 kxed-core），展开里另有 `assert_names` 的编译期断言，`docs-check` 的 command_reserved 核对副本与 core 逐项相同。
const GLOBAL_OPTIONS: [&str; 8] = [
    "json",
    "color",
    "env",
    "config-dir",
    "env-file",
    "verbose",
    "help",
    "version",
];
const RESERVED_SHORTS: [char; 3] = ['v', 'h', 'V'];
const RESERVED_ROOTS: [&str; 2] = ["serve", "help"];
const FORCE_OPTION: &str = "force";

/// 与 `kxed_core::command::is_path_segment` 同一规则：小写 kebab-case，以字母开头。
pub(super) fn is_path_segment(segment: &str) -> bool {
    segment.starts_with(|first: char| first.is_ascii_lowercase())
        && !segment.ends_with('-')
        && !segment.contains("--")
        && segment
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

pub(super) fn kebab(name: &str) -> String {
    name.replace('_', "-")
}

pub(super) fn command_path(name: &LitStr) -> syn::Result<Vec<String>> {
    let text = name.value();
    let path: Vec<String> = text.split_whitespace().map(str::to_owned).collect();
    if path.is_empty() {
        return Err(syn::Error::new_spanned(
            name,
            "#[command] name is empty; write the space-separated path, for example name = \"orders retry\"",
        ));
    }
    if let Some(segment) = path.iter().find(|segment| !is_path_segment(segment)) {
        return Err(syn::Error::new_spanned(
            name,
            format!(
                "command path segment `{segment}` must be lowercase kebab-case starting with a letter, for example name = \"orders retry\""
            ),
        ));
    }
    if RESERVED_ROOTS.contains(&path[0].as_str()) {
        return Err(syn::Error::new_spanned(
            name,
            format!(
                "command path cannot start with `{}`: `serve` starts the server and `help` prints usage; pick another first segment",
                path[0]
            ),
        ));
    }
    Ok(path)
}

pub(super) fn check_args(args: &[Arg<'_>], destructive: bool) -> syn::Result<()> {
    let mut longs: BTreeMap<&str, &str> = BTreeMap::new();
    let mut shorts: BTreeMap<char, &str> = BTreeMap::new();
    for arg in args {
        check_names(arg, destructive)?;
        if let Some(long) = &arg.long {
            if let Some(other) = longs.insert(long, &arg.name) {
                return Err(error(
                    arg.span,
                    format!(
                        "fields `{other}` and `{}` both use --{long}; give one of them #[arg(long = \"..\")]",
                        arg.name
                    ),
                ));
            }
        }
        if let Some(short) = arg.short {
            if let Some(other) = shorts.insert(short, &arg.name) {
                return Err(error(
                    arg.span,
                    format!(
                        "fields `{other}` and `{}` both use -{short}; give one of them #[arg(short = '..')]",
                        arg.name
                    ),
                ));
            }
        }
    }
    for arg in args {
        let relations = [
            ("conflicts_with", &arg.conflicts_with),
            ("requires", &arg.requires),
            ("required_unless", &arg.required_unless),
        ];
        for (attribute, targets) in relations {
            for target in targets {
                let name = target.value();
                if name == arg.name || !args.iter().any(|other| other.name == name) {
                    return Err(syn::Error::new_spanned(
                        target,
                        format!(
                            "`{name}` is not another field of this command; {attribute} takes the name of another field"
                        ),
                    ));
                }
            }
        }
    }
    check_positionals(args)
}

fn check_names(arg: &Arg<'_>, destructive: bool) -> syn::Result<()> {
    if let Some(long) = &arg.long {
        if !is_path_segment(long) {
            return Err(error(
                arg.span,
                format!(
                    "--{long} must be lowercase kebab-case starting with a letter; write #[arg(long = \"dry-run\")]"
                ),
            ));
        }
    }
    // 只有长名会与全局选项撞：位置参数没有长名，clap 里的参数 id 是字段名，全局选项的 id 另带前缀。
    let long = arg.long.as_deref();
    if let Some(global) = long.filter(|long| GLOBAL_OPTIONS.contains(long)) {
        return Err(error(
            arg.span,
            format!(
                "`{global}` is a global option of every command (--json, --color, --env, --verbose, --help, --version); give the field and its long name another word"
            ),
        ));
    }
    if let Some(short) = arg.short {
        if !short.is_ascii_alphanumeric() {
            return Err(error(
                arg.span,
                format!("-{short} is not an ASCII letter or digit"),
            ));
        }
        if RESERVED_SHORTS.contains(&short) {
            return Err(error(
                arg.span,
                format!(
                    "-{short} is reserved for the global -v, -h and -V; write #[arg(short = '..')] with another letter"
                ),
            ));
        }
    }
    if destructive && long == Some(FORCE_OPTION) {
        return Err(error(
            arg.span,
            "a destructive command gets --force from kxed; rename this field",
        ));
    }
    Ok(())
}

/// 位置参数按字段顺序取值：可选的之后不能再有必填的，`Vec` 只能在最后，否则 clap 无法确定哪个值归哪个字段。
fn check_positionals(args: &[Arg<'_>]) -> syn::Result<()> {
    let mut optional: Option<&str> = None;
    let mut many: Option<&str> = None;
    for arg in args.iter().filter(|arg| arg.kind == ArgKind::Positional) {
        if let Some(previous) = many {
            return Err(error(
                arg.span,
                format!(
                    "positional `{}` follows the repeated positional `{previous}`; move the Vec field last",
                    arg.name
                ),
            ));
        }
        if let (true, Some(previous)) = (arg.required, optional) {
            return Err(error(
                arg.span,
                format!(
                    "required positional `{}` follows the optional positional `{previous}`; move the required field first",
                    arg.name
                ),
            ));
        }
        if !arg.required {
            optional = Some(arg.name.as_str());
        }
        if matches!(arg.shape, Shape::Many(_)) {
            many = Some(arg.name.as_str());
        }
    }
    Ok(())
}

fn error(span: Span, message: impl std::fmt::Display) -> syn::Error {
    syn::Error::new(span, message)
}
