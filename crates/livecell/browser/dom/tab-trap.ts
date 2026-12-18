// Tab 焦点陷阱：items 首尾相接，焦点在列表外时拉回首（Tab）或尾（Shift+Tab）。列表为空时仍拦下默认行为，焦点不漏到被遮住的页面。
export function trapTab(event: KeyboardEvent, items: readonly HTMLElement[]) {
  event.preventDefault()
  if (items.length === 0) return
  const at = items.indexOf(document.activeElement as HTMLElement)
  const next = event.shiftKey ? (at <= 0 ? items.length - 1 : at - 1) : at < 0 || at === items.length - 1 ? 0 : at + 1
  items[next].focus()
}
