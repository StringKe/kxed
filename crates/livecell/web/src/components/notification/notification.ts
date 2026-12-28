import type { AlpineMagics, Component } from '#runtime/behavior/alpine'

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
  let lifetime: AbortController | undefined
  const listen = () => {
    lifetime = new AbortController()
    const { signal } = lifetime
    stack.addEventListener('mouseenter', pause, { signal })
    stack.addEventListener('mouseleave', resume, { signal })
    root.addEventListener('focusin', pause, { signal })
    root.addEventListener('focusout', resume, { signal })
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
      listen()
      if (!stack.matches(':hover')) self.start()
    },
    destroy() {
      lifetime?.abort()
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
