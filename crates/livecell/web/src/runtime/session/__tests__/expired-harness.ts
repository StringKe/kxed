import { vi } from 'vite-plus/test'
import { resetAutoReloadGuardForTest } from '../expired-notice'

type Listener = (event?: object) => void

// 只实现过期提示与草稿恢复用到的 DOM 面：子树、dataset、属性、事件监听、按 class 查找与 id 注册表。
export class FakeElement {
  tagName: string
  id?: string
  className?: string
  parentElement?: FakeElement | null
  attributes = new Map<string, string>()
  listeners = new Map<string, Listener>()
  children: FakeElement[] = []
  dataset: Record<string, string | undefined> = {}
  style: Record<string, string | undefined> = {}
  offsetHeight = 0
  textContent = ''

  constructor(tag: string) {
    this.tagName = tag.toUpperCase()
  }

  setAttribute(name: string, value: string) {
    this.attributes.set(name, value)
  }

  getAttribute(name: string) {
    return this.attributes.get(name) ?? null
  }

  removeAttribute(name: string) {
    this.attributes.delete(name)
  }

  querySelector(selector: string) {
    if (selector === '.kxed-notifications') return this.find('kxed-notifications')
    return null
  }

  closest(selector: string): FakeElement | null {
    if (selector !== '.kxed-notifications') return null
    return String(this.className).split(' ').includes('kxed-notifications') ? this : (this.parentElement?.closest(selector) ?? null)
  }

  addEventListener(name: string, handler: Listener) {
    this.listeners.set(name, handler)
  }

  append(...children: FakeElement[]) {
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

  find(className: string): FakeElement | null {
    for (const child of this.children) {
      if (String(child.className).split(' ').includes(className)) return child
      const nested = child.find(className)
      if (nested) return nested
    }
    return null
  }
}

let registry = new Map<string, FakeElement>()
let focused: FakeElement | null = null

export const focusedElement = () => focused

class FakeEvent {
  type: string
  detail: unknown
  cancelable: boolean
  defaultPrevented = false

  constructor(type: string, options: { detail?: unknown; cancelable?: boolean } = {}) {
    this.type = type
    this.detail = options.detail
    this.cancelable = Boolean(options.cancelable)
  }

  preventDefault() {
    if (this.cancelable) this.defaultPrevented = true
  }
}

export function bootDocument(expiredText: Record<string, string> = {}) {
  resetAutoReloadGuardForTest()
  const events: FakeEvent[] = []
  const reloads: boolean[] = []
  registry = new Map()
  focused = null
  const root = new FakeElement('main')
  Object.assign(root.dataset, { livecellPage: 'page-a' }, expiredText)
  const body = new FakeElement('body')
  vi.stubGlobal('CustomEvent', FakeEvent)
  vi.stubGlobal('document', {
    body,
    createElement: (tag: string) => new FakeElement(tag),
    getElementById: (id: string) => registry.get(id) ?? null,
    querySelector: (selector: string) => (selector === '[data-livecell-page]' ? root : null),
  })
  const listeners: { name: string; handler: (event: FakeEvent) => void }[] = []
  vi.stubGlobal('window', {
    location: { reload: () => reloads.push(true) },
    addEventListener: (name: string, handler: (event: FakeEvent) => void) => listeners.push({ name, handler }),
    dispatchEvent(event: FakeEvent) {
      events.push(event)
      for (const listener of listeners) if (listener.name === event.type) listener.handler(event)
      return !event.defaultPrevented
    },
  })
  return { events, reloads, root, body }
}
