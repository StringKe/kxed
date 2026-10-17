import assert from 'node:assert/strict'
import { afterEach, test, vi } from 'vite-plus/test'
import { inkMetrics, placeInk, selectedTab, tabsPlugin } from '../extensions/tabs.ts'

class FakeElement {
  constructor(attributes = {}, box = { left: 0, top: 0, width: 0, height: 0 }, className = '') {
    this.attributes = { ...attributes }
    this.className = className
    this.box = box
    this.children = []
    this.parent = null
    this.scrollLeft = 0
    this.scrollTop = 0
    this.properties = {}
    this.style = { setProperty: (name, value) => (this.properties[name] = value) }
  }
  append(child) {
    child.parent = this
    this.children.push(child)
    return child
  }
  getAttribute(name) {
    return this.attributes[name] ?? null
  }
  setAttribute(name, value) {
    this.attributes[name] = String(value)
  }
  hasAttribute(name) {
    return name in this.attributes
  }
  matches(selector) {
    if (selector.startsWith('.')) return this.className === selector.slice(1)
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
  querySelector(selector) {
    return this.querySelectorAll(selector)[0] ?? null
  }
  getBoundingClientRect() {
    return this.box
  }
}

function tablist({ orientation, selected = 0, ink = true } = {}) {
  const attributes = { role: 'tablist', 'data-livecell-tabs': '' }
  if (orientation) attributes['aria-orientation'] = orientation
  const list = new FakeElement(attributes, { left: 100, top: 50, width: 400, height: 36 })
  const tabs = [0, 1, 2].map((index) => list.append(new FakeElement({ role: 'tab', 'aria-selected': String(index === selected) }, { left: 100 + index * 80, top: 50 + index * 40, width: 60 + index * 10, height: 36 })))
  if (ink) list.append(new FakeElement({ 'aria-hidden': 'true' }, undefined, 'kxed-tab-ink'))
  return { list, tabs }
}

function install(lists) {
  vi.stubGlobal('Element', FakeElement)
  vi.stubGlobal('document', { readyState: 'complete', querySelectorAll: () => lists, addEventListener: vi.fn(), removeEventListener: vi.fn() })
  let directive
  let morph
  const dispose = tabsPlugin.setup({
    directive(name, events, handler) {
      assert.equal(name, 'tabs')
      assert.deepEqual(events, ['keydown', 'click'])
      directive = handler
      return () => {}
    },
    hook(name, handler) {
      assert.equal(name, 'morph.updated')
      morph = handler
      return () => {}
    },
  })
  return { dispatch: (list, event) => directive(list, event, ''), morph: (element) => morph({ target: 'page', element }), dispose }
}

afterEach(() => {
  vi.unstubAllGlobals()
})

test('ink metrics follow the tab along the list orientation and its scroll offset', () => {
  const horizontal = tablist()
  horizontal.list.scrollLeft = 30
  assert.deepEqual(inkMetrics(horizontal.list, horizontal.tabs[1]), { offset: 110, length: 70 })
  const upright = tablist({ orientation: 'vertical' })
  assert.deepEqual(inkMetrics(upright.list, upright.tabs[2]), { offset: 80, length: 36 })
})

test('placing the ink writes offset and scale variables and marks the list', () => {
  const { list, tabs } = tablist()
  placeInk(list, tabs[2])
  assert.equal(list.properties['--kxed-ink-left'], '160px')
  assert.equal(list.properties['--kxed-ink-width'], '80')
  assert.equal(list.getAttribute('data-kxed-ink'), '')
  const upright = tablist({ orientation: 'vertical' })
  placeInk(upright.list, upright.tabs[1])
  assert.equal(upright.list.properties['--kxed-ink-top'], '40px')
  assert.equal(upright.list.properties['--kxed-ink-height'], '36')
})

test('lists without an ink element, such as card tabs, are left untouched', () => {
  const { list, tabs } = tablist({ ink: false })
  placeInk(list, tabs[0])
  assert.deepEqual(list.properties, {})
  assert.equal(list.hasAttribute('data-kxed-ink'), false)
})

test('setup places the ink under the selected tab and a click moves it before aria-selected updates', () => {
  const { list, tabs } = tablist({ selected: 1 })
  const { dispatch } = install([list])
  assert.equal(selectedTab(list), tabs[1])
  assert.equal(list.properties['--kxed-ink-left'], '80px')
  dispatch(list, { type: 'click', target: tabs[2] })
  assert.equal(list.properties['--kxed-ink-left'], '160px')
  assert.equal(list.properties['--kxed-ink-width'], '80')
})

test('clicks on disabled tabs keep the ink where it was', () => {
  const { list, tabs } = tablist()
  tabs[1].setAttribute('disabled', '')
  const { dispatch } = install([list])
  dispatch(list, { type: 'click', target: tabs[1] })
  assert.equal(list.properties['--kxed-ink-left'], '0px')
})

test('morph rebuilds the ink from the server selected tab', () => {
  const { list, tabs } = tablist()
  const { morph } = install([list])
  tabs[0].setAttribute('aria-selected', 'false')
  tabs[2].setAttribute('aria-selected', 'true')
  delete list.attributes['data-kxed-ink']
  morph(list)
  assert.equal(list.properties['--kxed-ink-left'], '160px')
  assert.equal(list.getAttribute('data-kxed-ink'), '')
})

test('a morph only measures the tab lists it touched', () => {
  const first = tablist()
  const second = tablist()
  const panel = new FakeElement()
  const label = first.tabs[1].append(new FakeElement())
  const { morph } = install([first.list, second.list])
  let reads = 0
  for (const element of [first.list, second.list, ...first.tabs, ...second.tabs]) {
    const box = element.box
    element.getBoundingClientRect = () => (reads++, box)
  }
  morph(panel)
  assert.equal(reads, 0)
  first.tabs[0].setAttribute('aria-selected', 'false')
  first.tabs[1].setAttribute('aria-selected', 'true')
  morph(label)
  assert.equal(reads, 2)
  assert.equal(first.list.properties['--kxed-ink-left'], '80px')
  assert.equal(second.list.properties['--kxed-ink-left'], '0px')
})

test('one resize observer watches each tab once and drops tabs a morph removed', () => {
  const observers = []
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(callback) {
        this.callback = callback
        this.watched = new Set()
        observers.push(this)
      }
      observe(target) {
        assert.equal(this.watched.has(target), false)
        this.watched.add(target)
      }
      unobserve(target) {
        this.watched.delete(target)
      }
      disconnect() {
        this.watched.clear()
      }
    },
  )
  const { list, tabs } = tablist()
  for (const tab of tabs) tab.isConnected = true
  const { morph, dispose } = install([list])
  morph(list)
  assert.equal(observers.length, 1)
  assert.deepEqual([...observers[0].watched], tabs)

  tabs[2].isConnected = false
  list.children.splice(2, 1)
  morph(list)
  assert.deepEqual([...observers[0].watched], tabs.slice(0, 2))
  tabs[0].setAttribute('aria-selected', 'false')
  tabs[1].setAttribute('aria-selected', 'true')
  observers[0].callback([{ target: tabs[1] }])
  assert.equal(list.properties['--kxed-ink-left'], '80px')
  dispose()
  assert.equal(observers[0].watched.size, 0)
})

test('arrow keys still move focus without switching tabs and skip disabled tabs', () => {
  const { list, tabs } = tablist()
  tabs[1].setAttribute('disabled', '')
  for (const tab of tabs) tab.focus = () => (globalThis.document.activeElement = tab)
  const { dispatch } = install([list])
  globalThis.document.activeElement = tabs[0]
  const event = { type: 'keydown', key: 'ArrowRight', target: tabs[0], preventDefault: vi.fn() }
  dispatch(list, event)
  assert.equal(globalThis.document.activeElement, tabs[2])
  assert.equal(event.preventDefault.mock.calls.length, 1)
  assert.equal(tabs[0].getAttribute('aria-selected'), 'true')
})
