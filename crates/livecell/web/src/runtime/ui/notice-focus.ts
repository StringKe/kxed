import { noticeText } from './notice-text'

const STACK = '.kxed-notifications'
const NOTIFICATION = '.kxed-notification'

declare global {
  interface HTMLElement {
    /** 通知第一次出现在栈里的时刻。服务端 morph 按 key 复用节点，改写属性时这个值还在。 */
    kxedArrived?: number
    /** 焦点进通知之前所在的元素，记在 body 上：几份脚本包共用。 */
    kxedFocusOrigin?: HTMLElement
  }
}

// 最后出现、还没在离场的那一条。
function latest() {
  let found: HTMLElement | undefined
  for (const item of document.querySelectorAll<HTMLElement>(`${STACK} ${NOTIFICATION}:not([data-state="leaving"])`)) {
    if ((item.kxedArrived ?? 0) >= (found?.kxedArrived ?? 0)) found = item
  }
  return found
}

function rememberOrigin(event: FocusEvent) {
  const from = event.relatedTarget
  if (from instanceof HTMLElement && !from.closest(STACK)) document.body.kxedFocusOrigin = from
}

// F6 从页面任意处到最新一条通知，焦点已在通知里时回到原处。焦点没有移动时不拦，浏览器照常处理。
function cycle(event: KeyboardEvent) {
  if (event.key !== 'F6' || event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return
  const target = document.activeElement?.closest(STACK) ? document.body.kxedFocusOrigin : latest()
  if (!target?.isConnected) return
  target.focus()
  if (document.activeElement === target) event.preventDefault()
}

/** 有通知的栈是一个有名称的地标；空栈不进地标列表。 */
export function markStack(stack: HTMLElement, filled: boolean) {
  if (!filled) {
    stack.removeAttribute('role')
    stack.removeAttribute('aria-label')
    return
  }
  stack.setAttribute('role', 'region')
  stack.setAttribute('aria-label', noticeText('notifications', stack).label)
  for (const item of stack.querySelectorAll<HTMLElement>(NOTIFICATION)) item.kxedArrived ??= performance.now()
  // 同一个函数引用重复注册只生效一次。
  stack.addEventListener('focusin', rememberOrigin)
  window.addEventListener('keydown', cycle)
}

/** 带着键盘焦点的通知开始离场时，焦点交给最新的另一条，没有时回到原处。指针点击关闭不搬焦点，免得别的通知因此停表。 */
export function releaseFocus(node: HTMLElement) {
  const active = typeof document === 'undefined' ? null : document.activeElement
  if (!active || !node.contains(active) || !active.matches(':focus-visible')) return
  const next = latest() ?? document.body.kxedFocusOrigin
  next?.focus()
}
