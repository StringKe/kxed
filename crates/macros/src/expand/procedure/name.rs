/// 名字缺省取函数名；每段以小写字母开头，字符集 `[a-z0-9_.]`，不超过 128 字节，下划线后必须是小写字母，这样 `create_order` 与 `rpc.createOrder` 能来回转换；以 `_` 开头的段留给内置路径。
const MAX_NAME_BYTES: usize = 128;
const RESERVED: [&str; 3] = ["task.", "session.", "upload."];
const BUILTIN_OWNERS: [&str; 2] = ["kxed", "kxed-procedure"];

pub(super) fn check(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > MAX_NAME_BYTES {
        return Err(format!(
            "procedure name `{name}` must be 1..={MAX_NAME_BYTES} bytes"
        ));
    }
    for segment in name.split('.') {
        check_segment(name, segment)?;
    }
    let owner = std::env::var("CARGO_PKG_NAME").unwrap_or_default();
    if let Some(prefix) = RESERVED.iter().find(|prefix| name.starts_with(**prefix)) {
        if !BUILTIN_OWNERS.contains(&owner.as_str()) {
            return Err(format!(
                "procedure name `{name}` uses the reserved prefix `{prefix}`; pick another name"
            ));
        }
    }
    Ok(())
}

fn check_segment(name: &str, segment: &str) -> Result<(), String> {
    let mut chars = segment.chars().peekable();
    if !chars.next().is_some_and(|first| first.is_ascii_lowercase()) {
        return Err(format!(
            "procedure name `{name}`: each dot-separated segment starts with a lowercase letter"
        ));
    }
    while let Some(current) = chars.next() {
        let allowed = current.is_ascii_lowercase() || current.is_ascii_digit() || current == '_';
        if !allowed {
            return Err(format!(
                "procedure name `{name}` may only contain a-z, 0-9, `_` and `.`"
            ));
        }
        if current == '_' && !chars.peek().is_some_and(char::is_ascii_lowercase) {
            return Err(format!(
                "procedure name `{name}`: `_` must be followed by a lowercase letter so the TypeScript name converts back"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::check;

    #[test]
    fn names_that_convert_to_camel_case_and_back_are_accepted() {
        for name in ["create_order", "orders.create", "v2.list_items"] {
            assert_eq!(check(name), Ok(()), "{name}");
        }
        for name in [
            "",
            "Orders",
            "a__b",
            "a_1",
            "a_",
            "orders._describe",
            "a-b",
            "a..b",
        ] {
            assert!(check(name).is_err(), "{name}");
        }
        assert!(check("task.status").is_err());
    }
}
