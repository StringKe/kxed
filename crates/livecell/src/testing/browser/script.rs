/// 每个新文档开头执行：给文档一个随机 id，记下 Livecell 是否已连上。`leaving` 由 `visit` 或 `beforeunload` 写在原文档上：
/// Chrome 在发起跨文档导航时同步派发 `beforeunload`，新文档出现前动作不会落到原页；跳转被取消时由驱动以 `stay` 清回。
pub(super) const TRACKER: &str = r#"
window.__kxedLiveBrowser = { document: Math.random().toString(36).slice(2) + Date.now().toString(36), connected: false, leaving: false };
addEventListener('livecell:connected', () => { window.__kxedLiveBrowser.connected = true });
addEventListener('livecell:disconnected', () => { window.__kxedLiveBrowser.connected = false });
addEventListener('beforeunload', () => { window.__kxedLiveBrowser.leaving = true });
addEventListener('pageshow', (event) => { if (event.persisted) window.__kxedLiveBrowser.leaving = false });
"#;

/// `click` 派发鼠标事件后求值：让出一个宏任务，点击排进队列的表单提交先跑完、派发 `beforeunload`。
pub(super) const YIELD: &str = "new Promise((resolve) => setTimeout(resolve, 0))";

/// 页面侧的全部动作。返回 `{pending}` 表示稍后重试，`{error}` 表示不会自行好转，其余是动作结果。
/// 元素只按用户看得见的文字找：按钮与链接按文本、`aria-label`、`value` 或 `title`，控件按 `<label>`、`aria-label` 或 `aria-labelledby`。
/// `clicked` 是上一次点击所在文档的 id：仍在这个文档上且有 Livecell 命令在途时继续等，命令的结果可能是整页跳转。
const PAGE: &str = r#"(function (op, target, value, clicked) {
  const normalize = (text) => (text || '').replace(/\s+/g, ' ').trim();
  const visible = (element) => element.getClientRects().length > 0 && getComputedStyle(element).visibility !== 'hidden';
  const shown = () => `on ${location.pathname}; the page shows: ${normalize(document.body ? document.body.innerText : '').slice(0, 1000)}`;
  const describe = (element) => element ? `<${element.tagName.toLowerCase()}> ${JSON.stringify(normalize(element.innerText || element.value || element.getAttribute('aria-label')).slice(0, 60))}` : 'nothing';
  if (op === 'leave') {
    window.__kxedLiveBrowser = Object.assign(window.__kxedLiveBrowser || {}, { leaving: true });
    return { done: true };
  }
  const state = window.__kxedLiveBrowser;
  if (op === 'stay') {
    if (state && state.document === target) state.leaving = false;
    return { done: true };
  }
  if (document.readyState !== 'complete' || !state) return { pending: 'the page is still loading' };
  if (state.leaving) return { pending: 'the page is still loading', leaving: state.document };
  if (document.querySelector('[data-livecell-page]') && !state.connected) return { pending: 'Livecell has not connected yet' };
  if (state.document === clicked && document.querySelector('[data-kxed-busy="true"]')) return { pending: 'the page is still handling the click' };  if (op === 'text') return { text: normalize(document.body ? document.body.innerText : ''), path: location.pathname };
  if (op === 'click') {
    const clickable = 'a[href], button, input[type=submit], input[type=button], input[type=reset], summary, label, [role=button], [role=link], [role=menuitem], [role=tab], [role=option], [role=checkbox], [role=switch], [data-livecell-click]';
    const names = (element) => [element.innerText, element.getAttribute('aria-label'), element.getAttribute('title'), element instanceof HTMLInputElement ? element.value : ''].map(normalize);
    const found = [...document.querySelectorAll(clickable)].find((element) => visible(element) && names(element).includes(target));
    if (!found) return { pending: `no visible button, link or other clickable element is named ${JSON.stringify(target)} ${shown()}` };
    if (found.disabled || found.getAttribute('aria-disabled') === 'true') return { pending: `${describe(found)} is disabled` };
    found.scrollIntoView({ block: 'center', inline: 'center' });
    const rect = found.getBoundingClientRect();
    const x = rect.left + rect.width / 2;
    const y = rect.top + rect.height / 2;
    const hit = document.elementFromPoint(x, y);
    if (!hit || !found.contains(hit)) return { pending: `${describe(found)} is covered by ${describe(hit)}` };
    return { x, y, document: state.document };
  }
  if (op === 'fill') {
    const skipped = 'select, textarea, [aria-hidden="true"]';
    const labelText = (label) => {
      let text = '';
      const walker = document.createTreeWalker(label, NodeFilter.SHOW_TEXT);
      for (let node = walker.nextNode(); node; node = walker.nextNode()) {
        const inner = node.parentElement.closest(skipped);
        if (!inner || !label.contains(inner)) text += node.textContent + ' ';
      }
      return normalize(text).replace(/\s*\*$/, '');
    };
    const labelledBy = (element) => normalize((element.getAttribute('aria-labelledby') || '').split(/\s+/).map((id) => document.getElementById(id)?.innerText || '').join(' '));
    let control = [...document.querySelectorAll('label')].find((label) => label.control && visible(label.control) && labelText(label) === target)?.control;
    control ||= [...document.querySelectorAll('input, textarea, select')].find((element) => visible(element) && (normalize(element.getAttribute('aria-label')) === target || labelledBy(element) === target));
    if (!control) return { pending: `no visible field is labelled ${JSON.stringify(target)} ${shown()}` };
    if (control.disabled || control.readOnly) return { pending: `${describe(control)} is not editable` };
    control.scrollIntoView({ block: 'center' });
    control.focus();
    if (control instanceof HTMLSelectElement) {
      const option = [...control.options].find((item) => item.value === value || normalize(item.text) === value);
      if (!option) return { error: `the field labelled ${JSON.stringify(target)} has no option ${JSON.stringify(value)}` };
      control.value = option.value;
    } else {
      const prototype = control instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
      Object.getOwnPropertyDescriptor(prototype, 'value').set.call(control, value);
    }
    control.dispatchEvent(new Event('input', { bubbles: true }));
    control.dispatchEvent(new Event('change', { bubbles: true }));
    return { done: true };
  }
  return { error: `unknown LiveBrowser operation ${op}` };
})"#;

/// 一次动作的完整表达式；参数经 JSON 编码，文本里的引号与换行不会改变脚本结构。
pub(super) fn action(op: &str, target: &str, value: &str, clicked: Option<&str>) -> String {
    let encode = |text: &str| serde_json::Value::from(text).to_string();
    format!(
        "{PAGE}({}, {}, {}, {})",
        encode(op),
        encode(target),
        encode(value),
        serde_json::Value::from(clicked)
    )
}
