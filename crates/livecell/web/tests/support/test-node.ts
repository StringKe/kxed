import { vi } from 'vite-plus/test'
import type { KxedBrowser, KxedDirectiveHandler, KxedPlugin } from '#runtime/behavior/contract'
import { fake } from './fake'

export class TestNode {
  readonly tagName: string
  readonly classList: Set<string>
  readonly dataset: Record<string, string | undefined>
  readonly attributes: Record<string, string>
  readonly styleMap: Record<string, string> = {}
  readonly style = {
    backgroundColor: '',
    setProperty: (k: string, v: string) => {
      this.styleMap[k] = v
    },
  }
  readonly children: TestNode[] = []
  parentElement: TestNode | null = null
  value = ''
  disabled = false
  readOnly = false
  textContent = ''
  readonly events: string[] = []
  rect = { left: 0, top: 0, right: 200, width: 200, height: 100 }
  readonly captured: number[] = []
  focused = false

  constructor(tagName: string, classes: string[] = [], dataset: Record<string, string> = {}, attrs: Record<string, string> = {}) {
    this.tagName = tagName.toUpperCase()
    this.classList = new Set(classes)
    this.dataset = { ...dataset }
    this.attributes = { ...attrs }
  }
  append(...nodes: TestNode[]) {
    for (const node of nodes) {
      node.parentElement = this
      this.children.push(node)
    }
    return this
  }
  setPointerCapture(id: number) {
    this.captured.push(id)
  }
  focus() {
    this.focused = true
  }
  getBoundingClientRect() {
    return this.rect
  }
  setAttribute(name: string, value: unknown) {
    this.attributes[name] = String(value as string | number | boolean)
  }
  getAttribute(name: string) {
    return this.attributes[name] ?? null
  }
  hasAttribute(name: string) {
    return name in this.attributes || (name.startsWith('data-') && this.dataKey(name) in this.dataset)
  }
  dataKey(attr: string) {
    return attr.slice(5).replace(/-([a-z])/g, (_, ch: string) => ch.toUpperCase())
  }
  matches(selector: string): boolean {
    if (selector.includes(' > ')) {
      const [parentSel, childSel] = selector.split(' > ')
      return Boolean(this.parentElement?.matches(parentSel)) && this.matches(childSel)
    }
    let rest = selector.trim()
    const tag = rest.match(/^[a-z]+/i)?.[0]
    if (tag) {
      if (this.tagName !== tag.toUpperCase()) return false
      rest = rest.slice(tag.length)
    }
    for (const cls of rest.matchAll(/\.([a-z0-9_-]+)/gi)) {
      if (!this.classList.has(cls[1])) return false
    }
    for (const attr of rest.matchAll(/\[([a-z0-9_-]+)(?:="([^"]*)")?\]/gi)) {
      const [, name, expected] = attr
      const val = name.startsWith('data-') ? this.dataset[this.dataKey(name)] : this.attributes[name]
      if (val === undefined) return false
      if (expected !== undefined && val !== expected) return false
    }
    return true
  }
  closest(selector: string) {
    let cur: TestNode | null = this
    while (cur) {
      if (cur.matches(selector)) return cur
      cur = cur.parentElement
    }
    return null
  }
  descendants(): TestNode[] {
    return this.children.flatMap((child) => [child, ...child.descendants()])
  }
  querySelectorAll(selector: string) {
    return this.descendants().filter((el) => el.matches(selector))
  }
  querySelector(selector: string) {
    return this.querySelectorAll(selector)[0] || null
  }
  dispatchEvent(event: Event) {
    this.events.push(event.type)
    return true
  }
}

type FakeEvent = Parameters<typeof fake<PointerEvent & KeyboardEvent>>[0]

// 插件经 setup 注册指令；返回按指令名索引的回调，用例直接派发事件。
export function registerPlugin(plugin: KxedPlugin) {
  vi.stubGlobal('Element', TestNode)
  const map: Record<string, { events: string[]; callback: (element: TestNode, event: FakeEvent, expression: string) => void }> = {}
  plugin.setup(
    fake<KxedBrowser>({
      directive(name: string, events: string[], callback: KxedDirectiveHandler) {
        map[name] = { events, callback: (element, event, expression) => callback(fake<HTMLElement>(element), fake<PointerEvent & KeyboardEvent>(event), expression) }
        return () => {}
      },
    }),
  )
  return map
}
