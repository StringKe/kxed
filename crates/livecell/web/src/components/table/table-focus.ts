import { isRtl } from '#runtime/dom/direction'
import type { KxedPlugin } from '#runtime/behavior/contract'

const TABLE_SCROLL = '.kxed-table-scroll'
// 服务端带 tabindex="0" 输出的横向滚动区，与 tables.css 里不画焦点环的选择器一致。
const FOCUSABLE_SCROLL = `${TABLE_SCROLL}, .kxed-fly-pat-table-wrap, .kxed-infolist-code`

// 不并进 tableGridPlugin：账户页的令牌表和详情代码块也靠它，那些页面不一定加载 kxed-table-grid.js。
export const tableFocusPlugin: KxedPlugin = {
  name: 'kxed:table-focus',
  setup() {
    const lifetime = new AbortController()
    document.addEventListener('focusin', handleTableFocus, { signal: lifetime.signal })
    return () => lifetime.abort()
  },
}

// 固定列 sticky 盖在内容列上方，浏览器的聚焦滚动只看滚动区边界、不知道被盖住；
// scroll-padding 会把固定列自身里的控件也判成被盖而乱滚，所以只对非固定格里的焦点补滚。
function handleTableFocus(event: Event) {
  const target = event.target
  if (!(target instanceof HTMLElement)) return
  // 在滚动区的文字上按下时浏览器把焦点给滚动区，之后按任意键都会让它变成 :focus-visible；记下焦点来自指针，样式据此不画焦点环。
  if (target.matches(FOCUSABLE_SCROLL)) {
    target.toggleAttribute('data-kxed-pointer-focus', !target.matches(':focus-visible'))
    return
  }
  const scroll = target.closest<HTMLElement>(TABLE_SCROLL)
  const cell = target.closest('td, th')
  const row = cell?.parentElement
  if (!scroll || !cell || !row || cell.hasAttribute('data-pin')) return
  const sign = isRtl(scroll) ? -1 : 1
  // 换成行内方向坐标：start 小、end 大，RTL 下镜像。
  const span = (rect: DOMRect) => (sign === 1 ? [rect.left, rect.right] : [-rect.right, -rect.left])
  const [from, to] = span(target.getBoundingClientRect())
  let move = 0
  for (const pinned of row.querySelectorAll<HTMLElement>('[data-pin]')) {
    const [pinFrom, pinTo] = span(pinned.getBoundingClientRect())
    if (to <= pinFrom || from >= pinTo) continue
    if (pinned.getAttribute('data-pin') === 'end') move = Math.max(move, to - pinFrom)
    else move = Math.min(move, from - pinTo)
  }
  if (move !== 0) scroll.scrollBy({ left: sign * move })
}
