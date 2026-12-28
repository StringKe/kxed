import { KxedUiState } from '../../../src/dom/ui-state.ts'
import { KxedHooks } from '../../../src/extensions/hooks.ts'

export const CONFIRM_LEAVE = '[data-livecell-confirm-leave]'
export const FIELD = '[data-livecell-model],[data-livecell-bind]'

// 带离开守卫的页面：document、window 与节点都是最小替身，离开对话框挂在 page.body 上。
export function guardedPage() {
  const documentListeners = new Map()
  const windowListeners = new Map()
  const frames = []
  const page = { guard: null, root: null, body: null, followed: [], assigned: [], animations: [] }

  class FakeElement {
    constructor(dataset = {}, attributes = {}) {
      this.dataset = dataset
      this.attributes = new Map(Object.entries(attributes))
      this.parent = null
      this.children = []
      this.listeners = new Map()
      this.className = ''
      this.textContent = ''
      this.isConnected = true
    }

    append(...children) {
      for (const child of children) child.parent = this
      this.children.push(...children)
    }

    remove() {
      if (this.parent) this.parent.children = this.parent.children.filter((child) => child !== this)
      this.parent = null
    }

    addEventListener(name, handler) {
      this.listeners.set(name, handler)
    }

    removeAttribute(name) {
      this.attributes.delete(name)
    }

    // 替身页面缺省没有在跑的过渡：对话框关闭时与减少动态效果下一样立即移除。
    getAnimations() {
      return page.animations
    }

    focus() {
      globalThis.document.activeElement = this
    }

    // 浏览器的 element.click() 会再派发一次 click，替身同样经捕获监听器重放。
    click() {
      page.followed.push(click(this))
    }

    find(className) {
      for (const child of this.children) {
        if (String(child.className).split(' ').includes(className)) return child
        const nested = child.find(className)
        if (nested) return nested
      }
      return null
    }

    closest(selector) {
      const data = selector.match(/^\[data-([\w-]+)\]$/)?.[1].replace(/-([a-z])/g, (_, letter) => letter.toUpperCase())
      for (let element = this; element; element = element.parent) {
        if (selector === FIELD && (element.dataset.livecellModel || element.dataset.livecellBind)) return element
        if (data && element.dataset[data] !== undefined) return element
        if (selector === 'a[href]' && element.href) return element
      }
      return null
    }

    hasAttribute(name) {
      return this.attributes.has(name)
    }

    getAttribute(name) {
      return this.attributes.get(name) ?? null
    }

    setAttribute(name, value) {
      this.attributes.set(name, value)
    }
  }

  page.root = new FakeElement({ livecellPage: 'page-a' })
  page.body = new FakeElement()
  globalThis.Element = FakeElement
  globalThis.document = {
    activeElement: null,
    body: page.body,
    addEventListener(name, handler) {
      documentListeners.set(name, handler)
    },
    createElement(tag) {
      const element = new FakeElement()
      element.tagName = tag.toUpperCase()
      return element
    },
    querySelectorAll() {
      return []
    },
    querySelector(selector) {
      if (selector === CONFIRM_LEAVE) return page.guard
      return selector === '[data-livecell-page]' ? page.root : null
    },
  }
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  globalThis.window = {
    Alpine: { morph() {}, magic() {} },
    location: {
      href: 'http://localhost/notes/create',
      pathname: '/notes/create',
      search: '',
      assign: (url) => page.assigned.push(url),
    },
    dispatchEvent() {
      return true
    },
    addEventListener(name, handler) {
      windowListeners.set(name, handler)
    },
    removeEventListener(name, handler) {
      if (windowListeners.get(name) === handler) windowListeners.delete(name)
    },
    setTimeout: () => 0,
    clearTimeout() {},
  }
  globalThis.requestAnimationFrame = (callback) => frames.push(callback)
  globalThis.cancelAnimationFrame = () => {}

  const hooks = new KxedHooks()
  new KxedUiState(hooks).start()
  const flush = () => {
    while (frames.length) frames.shift()(0)
  }
  const field = (parent, dataset = { livecellModel: 'field:title' }) => {
    const input = new FakeElement(dataset)
    input.parent = parent
    return input
  }
  const click = (target, overrides = {}) => {
    const event = { target, button: 0, defaultPrevented: false, stopped: false, ...overrides }
    event.preventDefault = () => (event.defaultPrevented = true)
    event.stopImmediatePropagation = () => (event.stopped = true)
    documentListeners.get('click')(event)
    return event
  }
  const keydown = (target, overrides = {}) => {
    const event = { target, key: 'Enter', shiftKey: false, defaultPrevented: false, stopped: false, ...overrides }
    event.preventDefault = () => (event.defaultPrevented = true)
    event.stopImmediatePropagation = () => (event.stopped = true)
    documentListeners.get('keydown')(event)
    return event
  }
  return { FakeElement, documentListeners, windowListeners, hooks, page, flush, field, click, keydown }
}
