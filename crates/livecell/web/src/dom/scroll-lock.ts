import { nextFrame } from './frame'

export interface ScrollLockOptions {
  /** 只在窄屏盖住页面，宽屏时是页面里的普通内容。 */
  narrow?: boolean
}

// 内置的两种由 runtime 自己画：对话框与会话过期提示。其余浮层由组件经 ModalStack.lockScrollOn 登记。
export class ScrollLock {
  // 选择器 -> 是否只在窄屏生效。
  private readonly layers = new Map([
    ['.kxed-modal:not([x-cloak], .kxed-modal-leave)', false],
    ['.kxed-expired', false],
  ])
  private mediaBound = false

  register(selector: string, { narrow = false }: ScrollLockOptions = {}) {
    this.layers.set(selector, narrow)
  }

  sync() {
    if (typeof document === 'undefined' || !document.documentElement?.toggleAttribute) return
    const media = typeof window !== 'undefined' && typeof window.matchMedia === 'function' ? window.matchMedia.bind(window) : null
    if (media && !this.mediaBound) {
      this.mediaBound = true
      for (const query of ['(width < 36rem)', '(width < 48rem)']) media(query).addEventListener('change', () => this.schedule())
    }
    const narrow = media?.('(width < 36rem)').matches === true
    const selectors = [...this.layers].filter(([, narrowOnly]) => narrow || !narrowOnly).map(([selector]) => selector)
    const visible = Array.from(document.querySelectorAll(selectors.join(','))).some((item) => item.getClientRects().length > 0)
    document.documentElement.toggleAttribute('data-kxed-scroll-lock', visible)
  }

  schedule() {
    nextFrame(() => this.sync())
  }
}
