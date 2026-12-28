// Tab 焦点陷阱：items 按文档顺序排列，首尾相接。列表为空时仍拦下默认行为，焦点不漏到被遮住的页面。
export function trapTab(event: KeyboardEvent, items: readonly HTMLElement[]) {
  event.preventDefault()
  if (items.length === 0) return
  const at = items.indexOf(document.activeElement as HTMLElement)
  const before = at < 0 ? items.filter(precedesFocus).length : at
  const after = at < 0 ? before : at + 1
  enter(event.shiftKey ? (items[before - 1] ?? items[items.length - 1]) : (items[after] ?? items[0]))
}

// 点击、方向键与脚本能把焦点放在 tabindex="-1" 的元素上，它不在列表里：从它在文档里的位置接着走，与普通页面一致。
// 包住焦点的元素算在前面，焦点里面的元素算在后面，焦点在 body 上时全部算在后面。
function precedesFocus(item: HTMLElement): boolean {
  return ((document.activeElement?.compareDocumentPosition(item) ?? 0) & Node.DOCUMENT_POSITION_PRECEDING) !== 0
}

// 富文本正文在 iframe 里，焦点落到 body 才有光标。先聚焦 iframe 元素：正文不可聚焦时焦点留在它上面，不会原地不动。
function enter(item: HTMLElement) {
  item.focus()
  if (item.tagName !== 'IFRAME') return
  const inner = (item as HTMLIFrameElement).contentDocument
  if (inner) {
    inner.addEventListener('keydown', forwardTab)
    inner.body?.focus()
  } else if (document.activeElement !== item) {
    // Firefox 处理按键期间不让焦点进入跨源 iframe，等这次按键结束再聚焦。
    setTimeout(() => item.focus())
  }
}

// iframe 里的按键不冒泡到外层，陷阱收不到，下一站就由浏览器定：Firefox 跳回页面开头，Safari 跳过按钮。
// 在 iframe 元素上重发一次，由陷阱决定落点。正文自己用掉的 Tab（列表缩进、表格换格）不转；不可编辑的页面里可能还有链接与按钮，也不转。
export function forwardTab(event: KeyboardEvent) {
  const inner = event.currentTarget as Document
  if (event.key !== 'Tab' || event.defaultPrevented || !inner.body.isContentEditable) return
  const frame = inner.defaultView?.frameElement
  if (!frame) return
  const untouched = frame.dispatchEvent(new KeyboardEvent('keydown', event))
  // Safari 对脚本派发的 Tab 也移动焦点，再放行原来的按键就会一次跳过两站。
  if (!untouched || document.activeElement !== frame) event.preventDefault()
}
