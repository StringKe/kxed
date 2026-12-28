import { cssMilliseconds } from '#runtime/dom/css-time'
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
