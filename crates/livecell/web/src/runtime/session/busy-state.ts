import { reveal } from './client-validation'
import { cssMilliseconds } from '#runtime/dom/css-time'

// 忙碌不设原生 disabled：disabled 会让按钮立即换成禁用灰并丢掉焦点。
// 点击由派发层按 data-kxed-busy 拦截；视觉旋转指示与忙碌光标由 data-kxed-busy-delayed 在 150ms（或 --kxed-delay-busy）后才挂载，短往返零闪烁且保留按下触觉反馈。
export const BUSY_DELAY_MS = 150

const cachedBusyDelayByRoot = new WeakMap<Element, number>()

function busyDelayMs(target: HTMLElement): number {
  if (typeof window === 'undefined' || typeof window.getComputedStyle !== 'function') return BUSY_DELAY_MS
  const root = typeof document !== 'undefined' ? document.documentElement : null
  if (root && cachedBusyDelayByRoot.has(root)) return cachedBusyDelayByRoot.get(root)!
  try {
    const parsed = cssMilliseconds(window.getComputedStyle(root || target), '--kxed-delay-busy', BUSY_DELAY_MS)
    const value = parsed >= 0 ? parsed : BUSY_DELAY_MS
    if (root) cachedBusyDelayByRoot.set(root, value)
    return value
  } catch {
    return BUSY_DELAY_MS
  }
}

function busyTitle(target: HTMLElement): string {
  const override = target.dataset?.kxedBusyTitle
  if (override) return override
  const lang = typeof document !== 'undefined' ? (document.documentElement?.lang || '').toLowerCase() : ''
  return lang.startsWith('zh') ? '正在处理，请稍候…' : 'Processing, please wait…'
}

// 组件在自己的状态元素上写 data-kxed-pending，表示还有没结束的本地工作（如图片上传），此刻提交会漏掉它。状态元素自己说明原因，这里只把焦点带过去。
export function blockedByPending(scope: Element | null): boolean {
  const pending = scope?.querySelector?.<HTMLElement>('[data-kxed-pending]')
  if (!pending) return false
  focusPending(pending, reveal(pending) ? 5 : 0)
  return true
}

// 状态元素在页签、折叠或收起的条目里时先打开它们；页签与条目由 Alpine 异步切换，多等几帧才接得住焦点。
function focusPending(pending: HTMLElement, waits: number) {
  pending.scrollIntoView({ block: 'center', behavior: 'smooth' })
  pending.focus({ preventScroll: true })
  if (waits > 0 && document.activeElement !== pending) requestAnimationFrame(() => focusPending(pending, waits - 1))
}

export class BusyState {
  private readonly ariaDisabled = new WeakMap<HTMLElement, string | null>()
  private readonly titles = new WeakMap<HTMLElement, string | null>()
  private readonly timers = new WeakMap<HTMLElement, ReturnType<typeof setTimeout>>()

  set(target: HTMLElement | null, busy: boolean) {
    if (!target) return
    // morph 按服务端 HTML 同步属性会抹掉 data-kxed-busy，此时 aria-disabled 已是服务端的新值，不能写回调用前的值。
    const morphed = !busy && target.dataset.kxedBusy !== 'true'
    // aria-busy 是 true/false 枚举：空值按默认 false 处理，必须写字面 token。
    target.setAttribute('aria-busy', busy ? 'true' : 'false')
    target.dataset.kxedBusy = busy ? 'true' : 'false'
    if (busy) {
      this.scheduleDelayed(target)
    } else {
      this.clearDelayed(target, morphed)
    }
    if (typeof HTMLButtonElement === 'undefined' || !(target instanceof HTMLButtonElement)) return
    if (busy) {
      if (!this.ariaDisabled.has(target)) this.ariaDisabled.set(target, target.getAttribute('aria-disabled'))
      target.setAttribute('aria-disabled', 'true')
      return
    }
    if (!this.ariaDisabled.has(target)) return
    const original = this.ariaDisabled.get(target)
    this.ariaDisabled.delete(target)
    if (morphed) return
    if (original === null || original === undefined) target.removeAttribute('aria-disabled')
    else target.setAttribute('aria-disabled', original)
  }

  private scheduleDelayed(target: HTMLElement) {
    if (target.dataset.kxedBusyDelayed === 'true' || this.timers.has(target) || typeof setTimeout !== 'function') return
    const delay = busyDelayMs(target)
    const apply = () => {
      this.timers.delete(target)
      if (target.dataset.kxedBusy !== 'true' || target.isConnected === false) return
      target.dataset.kxedBusyDelayed = 'true'
      if (!this.titles.has(target) && (typeof target.getAttribute !== 'function' || !target.getAttribute('title'))) {
        this.titles.set(target, null)
        target.setAttribute?.('title', busyTitle(target))
      }
    }
    if (delay === 0) {
      apply()
      return
    }
    this.timers.set(target, setTimeout(apply, delay))
  }

  private clearDelayed(target: HTMLElement, morphed: boolean) {
    const timer = this.timers.get(target)
    if (timer !== undefined) {
      clearTimeout(timer)
      this.timers.delete(target)
    }
    delete target.dataset.kxedBusyDelayed
    if (!this.titles.has(target)) return
    const original = this.titles.get(target)
    this.titles.delete(target)
    if (morphed) return
    if (original === null || original === undefined) target.removeAttribute?.('title')
    else target.setAttribute('title', original)
  }
}
