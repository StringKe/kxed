import { afterEach, expect, it, vi } from 'vite-plus/test'
import { fake } from '#tests/fake'
import type { KxedBrowser, KxedDirectiveHandler } from '#runtime/behavior/contract'
import { tabsPlugin } from '../tabs'

class FakeElement {
  attributes: Record<string, string>
  children: FakeElement[] = []
  parent: FakeElement | null = null
  declare focus?: () => void

  constructor(attributes: Record<string, string> = {}) {
    this.attributes = { ...attributes }
  }
  append(child: FakeElement) {
    child.parent = this
    this.children.push(child)
    return child
  }
  getAttribute(name: string) {
    return this.attributes[name] ?? null
  }
  hasAttribute(name: string) {
    return name in this.attributes
  }
  matches(selector: string) {
    const [, name, value] = selector.match(/^\[([\w-]+)(?:="?([^"\]]*)"?)?\]$/) ?? []
    if (!name) return false
    return value === undefined ? name in this.attributes : this.attributes[name] === value
  }
  closest(selector: string) {
    for (let element: FakeElement | null = this; element; element = element.parent) if (element.matches(selector)) return element
    return null
  }
  descendants(): FakeElement[] {
    return this.children.flatMap((child) => [child, ...child.descendants()])
  }
  querySelectorAll(selector: string) {
    return this.descendants().filter((element) => element.matches(selector))
  }
}

afterEach(() => {
  vi.unstubAllGlobals()
})

it('方向键只移动焦点不切换页签，并跳过禁用页签', () => {
  const list = new FakeElement({ role: 'tablist', 'data-livecell-tabs': '' })
  const tabs = [0, 1, 2].map((index) => list.append(new FakeElement({ role: 'tab', 'aria-selected': String(index === 0) })))
  tabs[1].attributes.disabled = ''
  const page: { activeElement?: FakeElement } = {}
  for (const tab of tabs) tab.focus = () => (page.activeElement = tab)
  vi.stubGlobal('Element', FakeElement)
  vi.stubGlobal('getComputedStyle', () => ({ direction: 'ltr' }))
  vi.stubGlobal('document', Object.assign(page, { readyState: 'complete', querySelectorAll: () => [], addEventListener: vi.fn<() => void>(), removeEventListener: vi.fn<() => void>() }))
  let directive: KxedDirectiveHandler = () => {}
  tabsPlugin.setup(
    fake<KxedBrowser>({
      directive(name: string, events: string[], handler: KxedDirectiveHandler) {
        expect(name).toBe('tabs')
        expect(events).toStrictEqual(['keydown', 'click'])
        directive = handler
        return () => {}
      },
      hook: () => () => {},
    }),
  )
  page.activeElement = tabs[0]
  const event = { type: 'keydown', key: 'ArrowRight', target: tabs[0], preventDefault: vi.fn<() => void>() }
  directive(fake<HTMLElement>(list), fake<KeyboardEvent>(event), '')
  expect(page.activeElement).toBe(tabs[2])
  expect(event.preventDefault.mock.calls.length).toBe(1)
  expect(tabs[0].getAttribute('aria-selected')).toBe('true')
})
