//! 工具栏的 Alpine 作用域与调用表达式，真正改写 textarea 的逻辑集中在这里。

/// textarea 的 `x-ref` 名，工具栏表达式按这个名字取控件，两处必须一致。
pub(super) const EDITOR_REF: &str = "mdEditor";

/// 字段 wrapper 的 `x-data`。改完 value 必须手动派发 input 事件：browser runtime 只在
/// document 上监听 click、submit、input、change、focusin、focusout 六个事件，脚本赋值
/// 不产生任何原生事件，live 绑定收不到新值，服务端预览也就不会跟着更新。
pub(super) const TOOLBAR_SCOPE: &str = concat!(
    "{mdRun(editor,before,after,mode){",
    "if(!editor||editor.disabled||editor.readOnly)return;",
    "const text=editor.value;",
    "let from=editor.selectionStart;",
    "const to=editor.selectionEnd;",
    r"if(mode!=='wrap')from=text.lastIndexOf('\n',from-1)+1;",
    "const picked=text.slice(from,to);",
    "let inserted=before+picked+after;",
    r"if(mode==='line')inserted=picked.split('\n').map(function(line){return before+line}).join('\n');",
    r"if(mode==='block')inserted=before+'\n'+picked+'\n'+after;",
    "editor.value=text.slice(0,from)+inserted+text.slice(to);",
    "const caret=mode==='wrap'&&picked===''?from+before.length:from+inserted.length;",
    "editor.focus();",
    "editor.setSelectionRange(caret,caret);",
    "editor.dispatchEvent(new Event('input',{bubbles:true}));",
    "}}"
);

/// 一个按钮的 `x-on:click` 表达式。控件由 `$refs` 直接传进 `mdRun` 而不是在方法里读 `this`，
/// 因此不依赖 Alpine 往 x-data 方法的 `this` 注入 magic，作用域嵌套时行为一致。
pub(super) fn insert_call(before: &str, after: &str, mode: &str) -> String {
    format!(
        "mdRun($refs.{EDITOR_REF},{},{},{})",
        js_string(before),
        js_string(after),
        js_string(mode)
    )
}

/// 把标记写成 JS 单引号字符串字面量。自定义按钮可以带任意字符，
/// 引号与反斜杠不转义会让整段表达式解析失败。
fn js_string(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('\'');
    for character in value.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '\'' => escaped.push_str("\\'"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            _ => escaped.push(character),
        }
    }
    escaped.push('\'');
    escaped
}
