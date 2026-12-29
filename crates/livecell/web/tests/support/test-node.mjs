import { vi } from 'vite-plus/test'

export class TestNode {
  constructor(tagName, classes = [], dataset = {}, attrs = {}) {
    this.tagName = tagName.toUpperCase()
    this.classList = new Set(classes)
    this.dataset = { ...dataset }
    this.attributes = { ...attrs }
    this.styleMap = {}
    this.style = {
      backgroundColor: '',
      setProperty: (k, v) => {
        this.styleMap[k] = v
      },
    }
    this.children = []
    this.parentElement = null
    this.value = ''
    this.disabled = false
    this.readOnly = false
    this.textContent = ''
    this.events = []
    this.rect = { left: 0, top: 0, right: 200, width: 200, height: 100 }
    this.captured = []
    this.focused = false
  }
  append(...nodes) {
    for (const node of nodes) {
      node.parentElement = this
      this.children.push(node)
    }
    return this
  }
  setPointerCapture(id) {
    this.captured.push(id)
  }
  focus() {
    this.focused = true
  }
  getBoundingClientRect() {
    return this.rect
  }
  setAttribute(name, value) {
    this.attributes[name] = String(value)
  }
  getAttribute(name) {
    return this.attributes[name] ?? null
  }
  hasAttribute(name) {
    return name in this.attributes || (name.startsWith('data-') && this.dataKey(name) in this.dataset)
  }
  dataKey(attr) {
    return attr.slice(5).replace(/-([a-z])/g, (_, ch) => ch.toUpperCase())
  }
  matches(selector) {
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
  closest(selector) {
    let cur = this
    while (cur) {
      if (cur.matches(selector)) return cur
      cur = cur.parentElement
    }
    return null
  }
  descendants() {
    return this.children.flatMap((child) => [child, ...child.descendants()])
  }
  querySelectorAll(selector) {
    return this.descendants().filter((el) => el.matches(selector))
  }
  querySelector(selector) {
    return this.querySelectorAll(selector)[0] || null
  }
  dispatchEvent(event) {
    this.events.push(event.type)
    return true
  }
}

// 插件经 setup 注册指令；返回按指令名索引的回调，用例直接派发事件。
export function registerPlugin(plugin) {
  vi.stubGlobal('Element', TestNode)
  const map = {}
  plugin.setup({
    directive(name, events, callback) {
      map[name] = { events, callback }
      return () => {}
    },
  })
  return map
}
