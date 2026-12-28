import { cssMilliseconds } from '#runtime/dom/css-time'
import type { KxedBrowser } from '#runtime/behavior/contract'
import { attachFloating, type FloatingHandle } from '#runtime/behavior/floating'
import { finishLeaveIfStalled, type AlpineMagics, type Component } from '#runtime/behavior/alpine'

export interface HoverOptions {
  openDelay?: number
  closeDelay?: number
}

interface HoverState {
  open: boolean
  init(): void
  destroy(): void
  enter(): void
  leave(): void
  focusIn(): void
  focusOut(event: FocusEvent): void
  escape(event: Event): void
}

// Tooltip 与 HoverCard：指针进入按 openDelay 延时显示、离开按 closeDelay 延时收起，聚焦立即显示。
// 没传的延时读 --kxed-delay-hover-open/close，主题改 token 即可统一调整；token 在第一次指针进出时才读并留在实例上，一页几十个 Tooltip 的 init 不各做一次样式计算，两个延时都显式传入的实例完全不读。
export function hover(options: HoverOptions = {}): Component<HoverState> {
  let self: HoverState & AlpineMagics
  let timer: ReturnType<typeof setTimeout> | undefined
  let tokens: { open: number; close: number } | undefined
  let floating: FloatingHandle | null = null
  const resolveHoverPanel = () => self.$el.querySelector<HTMLElement>(':scope > .kxed-tooltip-panel, :scope > .kxed-overlay-panel')
  const resolveHoverTrigger = (panel: HTMLElement) => {
    for (const child of Array.from(self.$el.children)) {
      if (!(child instanceof HTMLElement) || child === panel || child.hasAttribute('hidden')) continue
      if (child.tagName === 'INPUT' && (child as HTMLInputElement).type === 'hidden') continue
      if (typeof child.getClientRects === 'function' && child.getClientRects().length === 0) continue
      return child
    }
    return self.$el
  }
  const delays = () => {
    if (tokens) return tokens
    const style = options.openDelay === undefined || options.closeDelay === undefined ? getComputedStyle(self.$el) : null
    tokens = {
      open: options.openDelay ?? cssMilliseconds(style!, '--kxed-delay-hover-open'),
      close: options.closeDelay ?? cssMilliseconds(style!, '--kxed-delay-hover-close'),
    }
    return tokens
  }
  const schedule = (open: boolean, delay: number) => {
    clearTimeout(timer)
    if (delay <= 0) self.open = open
    else timer = setTimeout(() => (self.open = open), delay)
  }
  return {
    open: false,
    init() {
      self = this
      self.$watch('open', (value) => {
        const panel = resolveHoverPanel()
        if (!panel) return
        if (value) {
          floating?.stop(true)
          floating = attachFloating(resolveHoverTrigger(panel), panel, { gap: 8 })
          self.$nextTick(() => floating?.update())
          return
        }
        floating?.stop()
        floating = null
        finishLeaveIfStalled(panel)
      })
    },
    destroy() {
      clearTimeout(timer)
      floating?.stop(true)
      floating = null
    },
    enter() {
      schedule(true, delays().open)
    },
    leave() {
      schedule(false, delays().close)
    },
    focusIn() {
      schedule(true, 0)
    },
    focusOut(event) {
      if (!(event.currentTarget as Element).contains(event.relatedTarget as Node | null)) schedule(false, 0)
    },
    escape(event) {
      if (!self.open) return
      // 被样式藏起的说明（展开侧栏里的导航名称）不拦 Escape，外层侧栏与对话框照常收起。
      if (shown(self.$el)) event.stopPropagation()
      schedule(false, 0)
    },
  }
}

// Tooltip 与 HoverCard 的根先放目标、后放面板，面板有布局盒才算用户看得见。
function shown(root: Element): boolean {
  return Array.from(root.children)
    .slice(1)
    .some((panel) => panel.getClientRects().length > 0)
}

export interface NotificationOptions {
  ms: number
}

interface NotificationState {
  left: number
  init(): void
  destroy(): void
  start(): void
  stop(): void
}

const TICK_MS = 250

// 自动消失的通知：指针停在通知栈上时全部停表，焦点只停自己那一条，离开后按完整时长重新计；到点点击通知里的关闭按钮，关闭走同一条 delegated click。
// 焦点不停全栈：带焦点的通知被关掉、从 DOM 移除时不派发 focusout，其余通知会一直停着。
export function notification(options: NotificationOptions): Component<NotificationState> {
  let self: NotificationState & AlpineMagics
  let root: HTMLElement
  let stack: HTMLElement
  let timer: ReturnType<typeof setInterval> | undefined
  let last = 0
  const pause = () => self.stop()
  const resume = (event: Event) => {
    const focused = event.type === 'focusout' ? ((event as FocusEvent).relatedTarget as Node | null) : document.activeElement
    if (root.contains(focused) || (event.type === 'focusout' && stack.matches(':hover'))) return
    self.left = options.ms
    self.start()
  }
  const listen = (method: 'addEventListener' | 'removeEventListener') => {
    stack[method]('mouseenter', pause)
    stack[method]('mouseleave', resume)
    root[method]('focusin', pause)
    root[method]('focusout', resume)
  }
  const tick = () => {
    if (!root.isConnected) return self.stop()
    // 后台标签页的定时器会被降频，按真实流逝时间扣减才不会拉长停留。
    const now = Date.now()
    self.left -= now - last
    last = now
    if (self.left > 0) return
    self.stop()
    root.querySelector<HTMLElement>('[data-kxed-notification-dismiss]')?.click()
  }
  return {
    left: options.ms,
    init() {
      self = this
      root = this.$el
      stack = root.closest<HTMLElement>('.kxed-notifications') ?? root
      listen('addEventListener')
      if (!stack.matches(':hover')) self.start()
    },
    destroy() {
      listen('removeEventListener')
      self.stop()
    },
    start() {
      self.stop()
      last = Date.now()
      if (self.left > 0) timer = setInterval(tick, TICK_MS)
    },
    stop() {
      clearInterval(timer)
      timer = undefined
    },
  }
}

interface CountdownState {
  text: string
  init(): void
  destroy(): void
}

// 截止时刻与格式读 data-kxed-deadline 与 data-kxed-format，morph 换掉截止时刻后下一秒即按新值计算；
// 每个截止时刻归零时发一次 data-kxed-finish 声明的动作；挂载时已到期的不发，服务端渲染的就是结束态。
export function countdown(kxed: KxedBrowser): Component<CountdownState> {
  let self: CountdownState & AlpineMagics
  let root: HTMLElement
  let timer: ReturnType<typeof setInterval> | undefined
  let finished: number | undefined
  const tick = () => {
    const deadline = Number(root.dataset.kxedDeadline)
    if (!Number.isFinite(deadline)) return
    const left = Math.max(0, deadline - Date.now())
    self.text = formatRemaining(left, root.dataset.kxedFormat || 'HH:mm:ss')
    if (left > 0 || finished === deadline) return
    finished = deadline
    if (timer === undefined) return
    const action = root.dataset.kxedFinish
    if (action) void kxed.send(action).catch(() => {})
  }
  return {
    text: '',
    init() {
      self = this
      root = this.$el
      self.text = root.textContent || ''
      tick()
      timer = setInterval(tick, 1000)
    },
    destroy() {
      clearInterval(timer)
    },
  }
}

// 与 sdui 的 format_remaining 同一套规则：出现 D 时 HH 只取一天之内的小时，否则 HH 累计全部小时。
export function formatRemaining(left: number, pattern: string) {
  const total = Math.floor(left / 1000)
  const pad = (value: number) => (value < 10 ? '0' : '') + value
  const hours = pattern.indexOf('D') >= 0 ? Math.floor((total % 86400) / 3600) : Math.floor(total / 3600)
  return pattern
    .split('HH')
    .join(pad(hours))
    .split('mm')
    .join(pad(Math.floor((total % 3600) / 60)))
    .split('ss')
    .join(pad(total % 60))
    .split('D')
    .join(String(Math.floor(total / 86400)))
}
