import assert from 'node:assert/strict'
import { afterEach, test, vi } from 'vite-plus/test'
import { tabsPlugin } from '../tabs'

class FakeElement {
  constructor(attributes = {}) {
    this.attributes = { ...attributes }
    this.children = []
    this.parent = null
  }
  append(child) {
    child.parent = this
    this.children.push(child)
    return child
  }
  getAttribute(name) {
    return this.attributes[name] ?? null
  }
  hasAttribute(name) {
    return name in this.attributes
  }
  matches(selector) {
    const [, name, value] = selector.match(/^\[([\w-]+)(?:="?([^"\]]*)"?)?\]$/) || []
    if (!name) return false
    return value === undefined ? name in this.attributes : this.attributes[name] === value
  }
  closest(selector) {
    for (let element = this; element; element = element.parent) if (element.matches(selector)) return element
    return null
  }
  descendants() {
    return this.children.flatMap((child) => [child, ...child.descendants()])
  }
  querySelectorAll(selector) {
    return this.descendants().filter((element) => element.matches(selector))
  }
}

afterEach(() => {
  vi.unstubAllGlobals()
})

test('arrow keys move focus without switching tabs and skip disabled tabs', () => {
  const list = new FakeElement({ role: 'tablist', 'data-livecell-tabs': '' })
  const tabs = [0, 1, 2].map((index) => list.append(new FakeElement({ role: 'tab', 'aria-selected': String(index === 0) })))
  tabs[1].attributes.disabled = ''
  for (const tab of tabs) tab.focus = () => (globalThis.document.activeElement = tab)
  vi.stubGlobal('Element', FakeElement)
  vi.stubGlobal('getComputedStyle', () => ({ direction: 'ltr' }))
  vi.stubGlobal('document', { readyState: 'complete', querySelectorAll: () => [], addEventListener: vi.fn(), removeEventListener: vi.fn() })
  let directive
  tabsPlugin.setup({
    directive(name, events, handler) {
      assert.equal(name, 'tabs')
      assert.deepEqual(events, ['keydown'])
      directive = handler
      return () => {}
    },
    hook: () => () => {},
  })
  globalThis.document.activeElement = tabs[0]
  const event = { type: 'keydown', key: 'ArrowRight', target: tabs[0], preventDefault: vi.fn() }
  directive(list, event, '')
  assert.equal(globalThis.document.activeElement, tabs[2])
  assert.equal(event.preventDefault.mock.calls.length, 1)
  assert.equal(tabs[0].getAttribute('aria-selected'), 'true')
})
