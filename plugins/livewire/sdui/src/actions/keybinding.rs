//! 快捷键：把 `mod+s` 这类声明编译成一段 Alpine keydown 表达式。判定逻辑整段写进属性，
//! browser runtime 因此不需要新的事件监听，也不引入任何 vendor。

/// 触发按钮在 Alpine 作用域里的 `x-ref` 名字，快捷键表达式与 modal 关闭都靠它回到触发点。
pub const TRIGGER_REF: &str = "kxedActionTrigger";

/// 一组绑定编译成的 `x-on:keydown.window` 表达式。没有任何一条绑定可解析时返回 `None`，
/// 属性因此整个不出现，而不是留一段永不成立的表达式。
pub(super) fn keydown_expression(bindings: &[String]) -> Option<String> {
    let conditions: Vec<_> = bindings
        .iter()
        .filter_map(|binding| condition(binding))
        .collect();
    if conditions.is_empty() {
        return None;
    }
    Some(format!(
        "if ({}) {{ $event.preventDefault(); $refs.{TRIGGER_REF}?.click() }}",
        conditions.join("||")
    ))
}

/// 单条绑定的判定表达式。`mod` 同时接受 Command 与 Control，其余修饰键按名字对应。
fn condition(binding: &str) -> Option<String> {
    let mut tests = Vec::new();
    let mut key = None;
    for token in binding
        .split('+')
        .map(str::trim)
        .filter(|token| !token.is_empty())
    {
        match token.to_ascii_lowercase().as_str() {
            "mod" => tests.push("($event.metaKey||$event.ctrlKey)".to_string()),
            "ctrl" | "control" => tests.push("$event.ctrlKey".to_string()),
            "cmd" | "command" | "meta" | "super" => tests.push("$event.metaKey".to_string()),
            "alt" | "option" => tests.push("$event.altKey".to_string()),
            "shift" => tests.push("$event.shiftKey".to_string()),
            other => key = Some(other.to_string()),
        }
    }
    // 主键只放行 ASCII 字母数字：生成的是一段会被浏览器执行的 JS 字面量，
    // 允许引号或反斜杠进来就等于把表达式的边界交给调用方。
    let key =
        key.filter(|key| !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric()))?;
    tests.push(format!("$event.key.toLowerCase()==='{key}'"));
    Some(format!("({})", tests.join("&&")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiles_modifier_combinations_and_rejects_unusable_keys() {
        let expression = keydown_expression(&["mod+s".to_string()]).expect("binding compiles");
        assert!(expression.contains("($event.metaKey||$event.ctrlKey)"));
        assert!(expression.contains("$event.key.toLowerCase()==='s'"));
        assert!(expression.starts_with("if ("));
        assert!(expression.contains("$refs.kxedActionTrigger?.click()"));

        let combined = keydown_expression(&["shift+d".to_string(), "escape".to_string()])
            .expect("bindings compile");
        assert!(combined.contains("$event.shiftKey&&$event.key.toLowerCase()==='d'"));
        assert!(combined.contains("||"));
        assert!(combined.contains("'escape'"));

        assert_eq!(keydown_expression(&["mod+'".to_string()]), None);
        assert_eq!(keydown_expression(&["ctrl".to_string()]), None);
        assert_eq!(keydown_expression(&[]), None);
    }
}
