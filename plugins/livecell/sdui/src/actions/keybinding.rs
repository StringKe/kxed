//! 快捷键：`mod+s` 这类声明写成触发按钮上的 `data-livecell-shortcut`，由 runtime 在 window keydown
//! 时匹配并点击该按钮。语法与 runtime 的 `matchesShortcut` 相同。

/// 触发按钮在 Alpine 作用域里的 `x-ref` 名字，modal 关闭后靠它把焦点还给触发点。
pub const TRIGGER_REF: &str = "kxedActionTrigger";

/// 可用绑定的 JSON 数组。没有任何一条可解析时返回 `None`，属性因此整个不出现。
pub(super) fn shortcut_bindings(bindings: &[String]) -> Option<String> {
    let usable: Vec<&str> = bindings
        .iter()
        .map(String::as_str)
        .filter(|binding| usable(binding))
        .collect();
    (!usable.is_empty()).then(|| serde_json::to_string(&usable).expect("bindings serialize"))
}

/// 主键只放行 ASCII 字母数字，修饰键 `mod`、`ctrl`、`cmd`、`alt`、`shift` 及其别名都不算主键。
fn usable(binding: &str) -> bool {
    let mut key = None;
    for token in binding
        .split('+')
        .map(str::trim)
        .filter(|token| !token.is_empty())
    {
        match token.to_ascii_lowercase().as_str() {
            "mod" | "ctrl" | "control" | "cmd" | "command" | "meta" | "super" | "alt"
            | "option" | "shift" => {}
            other => key = Some(other.to_string()),
        }
    }
    key.is_some_and(|key| !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_usable_bindings_and_rejects_unusable_keys() {
        assert_eq!(
            shortcut_bindings(&["mod+s".to_string()]).as_deref(),
            Some(r#"["mod+s"]"#)
        );
        assert_eq!(
            shortcut_bindings(&[
                "shift+d".to_string(),
                "mod+'".to_string(),
                "escape".to_string()
            ])
            .as_deref(),
            Some(r#"["shift+d","escape"]"#)
        );
        assert_eq!(shortcut_bindings(&["mod+'".to_string()]), None);
        assert_eq!(shortcut_bindings(&["ctrl".to_string()]), None);
        assert_eq!(shortcut_bindings(&[]), None);
    }
}
