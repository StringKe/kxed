import { vi } from 'vite-plus/test'
import { KxedUiState } from '../ui-state'
import { KxedHooks } from '#runtime/behavior/hooks'
import { defined } from '#tests/defined'

export const CONFIRM_LEAVE = '[data-livecell-confirm-leave]'
export const FIELD = '[data-livecell-model],[data-livecell-bind]'

export type GuardedPage = ReturnType<typeof guardedPage>
export type GuardedElement = InstanceType<GuardedPage['FakeElement']>

type Listener = (event?: object) => void

// 带离开守卫的页面：document、window 与节点都是最小替身，离开对话框挂在 page.body 上。
export function guardedPage() {
  const documentListeners = new Map<string, Listener>()
  const windowListeners = new Map<string, Listener>()
  const frames: FrameRequestCallback[] = []

  class FakeElement {
    tagName?: string
    id?: string
    href?: string
    inert?: boolean
    dataset: Record<string, string | undefined>
    attributes: Map<string, string>
    parent: FakeElement | null = null
    children: FakeElement[] = []
    listeners = new Map<string, Listener>()
    className = ''
    textContent = ''
    isConnected = true

    constructor(dataset: Record<string, string | undefined> = {}, attributes: Record<string, string> = {}) {
      this.dataset = dataset
      this.attributes = new Map(Object.entries(attributes))
    }

    append(...children: FakeElement[]) {
      for (const child of children) child.parent = this
      this.children.push(...children)
    }

    remove() {
      if (this.parent) this.parent.children = this.parent.children.filter((child) => child !== this)
      this.parent = null
    }

    addEventListener(name: string, handler: Listener) {
      this.listeners.set(name, handler)
    }

    removeAttribute(name: string) {
      this.attributes.delete(name)
    }

    showModal() {}

    // 替身页面缺省没有在跑的过渡：对话框关闭时与减少动态效果下一样立即移除。
    getAnimations() {
      return page.animations
    }

    focus() {
      Object.assign(document, { activeElement: this })
    }

    // 浏览器的 element.click() 会再派发一次 click，替身同样经捕获监听器重放。
    click() {
      page.followed.push(click(this))
    }

    find(className: string): FakeElement | null {
      for (const child of this.children) {
        if (String(child.className).split(' ').includes(className)) return child
        const nested = child.find(className)
        if (nested) return nested
      }
      return null
    }

    closest(selector: string) {
      const data = selector.match(/^\[data-([\w-]+)\]$/)?.[1].replace(/-([a-z])/g, (_, letter: string) => letter.toUpperCase())
      for (let element: FakeElement | null = this; element; element = element.parent) {
        if (selector === FIELD && (element.dataset.livecellModel || element.dataset.livecellBind)) return element
        if (data && element.dataset[data] !== undefined) return element
        if (selector === 'a[href]' && element.href) return element
      }
      return null
    }

    hasAttribute(name: string) {
      return this.attributes.has(name)
    }

    getAttribute(name: string) {
      return this.attributes.get(name) ?? null
    }

    setAttribute(name: string, value: string) {
      this.attributes.set(name, value)
    }
  }

  interface FakeEvent {
    target: FakeElement | null
    button?: number
    key?: string
    shiftKey?: boolean
    defaultPrevented: boolean
    stopped: boolean
    preventDefault?: () => void
    stopImmediatePropagation?: () => void
  }

  const page = {
    guard: null as FakeElement | null,
    root: new FakeElement({ livecellPage: 'page-a' }),
    body: new FakeElement(),
    followed: [] as FakeEvent[],
    assigned: [] as string[],
    animations: [] as { finished: Promise<unknown> }[],
  }
  vi.stubGlobal('Element', FakeElement)
  vi.stubGlobal('document', {
    activeElement: null,
    body: page.body,
    addEventListener(name: string, handler: Listener) {
      documentListeners.set(name, handler)
    },
    createElement(tag: string) {
      const element = new FakeElement()
      element.tagName = tag.toUpperCase()
      return element
    },
    querySelectorAll() {
      return []
    },
    querySelector(selector: string) {
      if (selector === CONFIRM_LEAVE) return page.guard
      return selector === '[data-livecell-page]' ? page.root : null
    },
  })
  vi.stubGlobal(
    'CustomEvent',
    class {
      type: string
      detail: unknown
      constructor(type: string, options: { detail?: unknown } = {}) {
        this.type = type
        this.detail = options.detail
      }
    },
  )
  vi.stubGlobal('window', {
    Alpine: { morph() {}, magic() {} },
    location: {
      href: 'http://localhost/notes/create',
      pathname: '/notes/create',
      search: '',
      assign: (url: string) => page.assigned.push(url),
    },
    dispatchEvent() {
      return true
    },
    addEventListener(name: string, handler: Listener) {
      windowListeners.set(name, handler)
    },
    removeEventListener(name: string, handler: Listener) {
      if (windowListeners.get(name) === handler) windowListeners.delete(name)
    },
    setTimeout: () => 0,
    clearTimeout() {},
  })
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => frames.push(callback))
  vi.stubGlobal('cancelAnimationFrame', () => {})

  const hooks = new KxedHooks()
  new KxedUiState(hooks).start()
  const flush = () => {
    for (let frame = frames.shift(); frame; frame = frames.shift()) frame(0)
  }
  const field = (parent: FakeElement | null, dataset: Record<string, string> = { livecellModel: 'field:title' }) => {
    const input = new FakeElement(dataset)
    input.parent = parent
    return input
  }
  const click = (target: FakeElement, overrides: Partial<FakeEvent> = {}) => {
    const event: FakeEvent = { target, button: 0, defaultPrevented: false, stopped: false, ...overrides }
    event.preventDefault = () => (event.defaultPrevented = true)
    event.stopImmediatePropagation = () => (event.stopped = true)
    defined(documentListeners.get('click'), 'click 监听')(event)
    return event
  }
  const keydown = (target: FakeElement, overrides: Partial<FakeEvent> = {}) => {
    const event: FakeEvent = { target, key: 'Enter', shiftKey: false, defaultPrevented: false, stopped: false, ...overrides }
    event.preventDefault = () => (event.defaultPrevented = true)
    event.stopImmediatePropagation = () => (event.stopped = true)
    defined(documentListeners.get('keydown'), 'keydown 监听')(event)
    return event
  }
  return { FakeElement, documentListeners, windowListeners, hooks, page, flush, field, click, keydown }
}
