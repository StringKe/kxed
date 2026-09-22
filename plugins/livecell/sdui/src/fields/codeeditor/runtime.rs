//! CodeEditor 的浏览器行为。Alpine 局部作用域负责上色、行号与缩进，
//! 一段 inline script 负责在 morph 之后把颜色补回来。

use crate::Script;

/// 首屏上色推迟到 `$nextTick`：`x-init` 在子节点之前执行，此刻 `$refs` 还没登记，
/// 直接读会拿到 undefined。
pub(super) const INIT: &str = "$nextTick(()=>paint($refs))";

/// 三个事件入口都把 `$refs` 显式传进方法，方法体因此不依赖 `this.$refs` 的注入时机。
pub(super) const PAINT: &str = "paint($refs)";
pub(super) const FOLLOW: &str = "follow($refs)";
pub(super) const INDENT: &str = "indent($event,$refs)";

/// 写 `textContent` 而不是 `innerHTML` 是这个字段的安全边界：代码里的 `<script>` 与
/// `<img onerror>` 因此永远是文本节点，Prism 只在已经转义好的文本上加 token 元素。
const PAINT_METHOD: &str = r#"paint(r){const i=r.input,c=r.code;c.textContent=i.value;if(window.Prism)window.Prism.highlightElement(c);if(r.gutter)r.gutter.textContent=Array.from({length:i.value.split('\n').length},(_,k)=>k+1).join('\n');this.follow(r)}"#;

/// textarea 是唯一能滚动的层，高亮层与行号列跟着它抄 scrollTop/scrollLeft。
/// 两层的字体、字号、行高与 padding 由 codeeditor.css 保证同源，否则光标与高亮逐字符错位。
const FOLLOW_METHOD: &str = r#"follow(r){r.highlight.scrollTop=r.input.scrollTop;r.highlight.scrollLeft=r.input.scrollLeft;if(r.gutter)r.gutter.scrollTop=r.input.scrollTop}"#;

/// Tab 插入缩进而不是跳焦点，Shift+Tab 去掉行首一级缩进；行首没有缩进可去时不拦截默认行为，
/// 键盘用户仍然能用 Shift+Tab 退出编辑器。`setRangeText` 不触发 input，因此手动派发一个冒泡的
/// input 事件，让 Alpine 重新上色的同时 livecell model 也能收到新值。
const INDENT_METHOD: &str = r#"indent(e,r){const i=r.input,s=i.selectionStart,t=i.selectionEnd,v=i.value,h=v.lastIndexOf('\n',s-1)+1;if(e.shiftKey){if(!v.startsWith(this.tab,h))return;e.preventDefault();i.setRangeText('',h,h+this.tab.length,'preserve')}else{e.preventDefault();i.setRangeText(this.tab,s,t,'end')}i.dispatchEvent(new Event('input',{bubbles:true}))}"#;

/// wrapper 的 `x-data`：缩进串按字段配置求值后写进 `tab`，三个方法读它。
pub(super) fn editor_data(indent: &str) -> String {
    format!(
        "{{tab:{},{},{},{}}}",
        serde_json::to_string(indent).expect("code editor indent serialize"),
        PAINT_METHOD,
        FOLLOW_METHOD,
        INDENT_METHOD,
    )
}

/// morph 把 `<code>` 里的 token 元素换回纯文本，而 Alpine 不会为此重跑 `x-init`，
/// 所以 morph 之后向每个 textarea 派发一次 input 事件重新上色。事件不冒泡是关键：
/// 冒泡会命中 document 上的 livecell model 监听，morph 与回传就会互相触发成环。
pub(super) fn repaint_script() -> Script {
    crate::script!(inline: r#"(()=>{const repaint=(scope)=>{const root=scope instanceof Element?scope:document;for(const editor of root.querySelectorAll("textarea.kxed-code-editor"))editor.dispatchEvent(new Event("input"))};window.addEventListener("kxed:morph.updated",(event)=>repaint(event.detail&&event.detail.element));if(document.readyState==="loading")document.addEventListener("DOMContentLoaded",()=>repaint(),{once:true});else repaint()})()"#)
}
