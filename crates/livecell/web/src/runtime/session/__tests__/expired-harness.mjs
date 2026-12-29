import { resetAutoReloadGuardForTest } from '../expired-notice'

// 只实现过期提示与草稿恢复用到的 DOM 面：子树、dataset、属性、事件监听、按 class 查找与 id 注册表。
export class FakeElement {
  constructor(tag) {
    this.tagName = tag.toUpperCase()
    this.attributes = new Map()
    this.listeners = new Map()
    this.children = []
    this.dataset = {}
    this.style = {}
    this.offsetHeight = 0
    this.textContent = ''
  }

  setAttribute(name, value) {
    this.attributes.set(name, value)
  }

  getAttribute(name) {
    return this.attributes.get(name) ?? null
  }

  removeAttribute(name) {
    this.attributes.delete(name)
  }

  querySelector(selector) {
    if (selector === '.kxed-notifications') return this.find('kxed-notifications')
    return null
  }

  closest(selector) {
    if (selector !== '.kxed-notifications') return null
    return String(this.className).split(' ').includes('kxed-notifications') ? this : (this.parentElement?.closest(selector) ?? null)
  }

  addEventListener(name, handler) {
    this.listeners.set(name, handler)
  }

  append(...children) {
    this.children.push(...children)
    for (const child of children) {
      child.parentElement = this
      if (child.id) registry.set(child.id, child)
    }
  }

  remove() {
    if (this.parentElement) {
      this.parentElement.children = this.parentElement.children.filter((child) => child !== this)
      this.parentElement = null
    }
    if (this.id) registry.delete(this.id)
  }

  focus() {
    focused = this
  }

  find(className) {
    for (const child of this.children) {
      if (String(child.className).split(' ').includes(className)) return child
      const nested = child.find(className)
      if (nested) return nested
    }
    return null
  }
}

let registry = new Map()
let focused = null

export const focusedElement = () => focused

export function bootDocument(expiredText = {}) {
  resetAutoReloadGuardForTest()
  const events = []
  const reloads = []
  registry = new Map()
  focused = null
  const root = new FakeElement('main')
  Object.assign(root.dataset, { livecellPage: 'page-a' }, expiredText)
  const body = new FakeElement('body')
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
      this.cancelable = Boolean(options.cancelable)
      this.defaultPrevented = false
    }

    preventDefault() {
      if (this.cancelable) this.defaultPrevented = true
    }
  }
  globalThis.document = {
    body,
    createElement: (tag) => new FakeElement(tag),
    getElementById: (id) => registry.get(id) ?? null,
    querySelector: (selector) => (selector === '[data-livecell-page]' ? root : null),
  }
  const listeners = []
  globalThis.window = {
    location: { reload: () => reloads.push(true) },
    addEventListener: (name, handler) => listeners.push({ name, handler }),
    dispatchEvent(event) {
      events.push(event)
      for (const listener of listeners) if (listener.name === event.type) listener.handler(event)
      return !event.defaultPrevented
    },
  }
  return { events, reloads, root, body }
}
