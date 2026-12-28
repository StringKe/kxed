import assert from 'node:assert/strict'
import { afterEach, test, vi } from 'vite-plus/test'
import { activeIndex, anchorPlugin, markActive, scrollTop } from '../../src/extensions/anchor.ts'

class FakeElement {
  constructor(tagName, attributes = {}, top = 0) {
    this.tagName = tagName
    this.attributes = { ...attributes }
    this.children = []
    this.parent = null
    this.top = top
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
  removeAttribute(name) {
    delete this.attributes[name]
  }
  matches(selector) {
    const [, name, value] = selector.match(/^\[([\w-]+)(?:="([^"]*)")?\]$/) || []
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
  getBoundingClientRect() {
    return { top: this.top }
  }
}

class FakeObserver {
  static instances = []
  constructor(callback, options) {
    this.callback = callback
    this.options = options
    this.targets = []
    this.disconnected = false
    FakeObserver.instances.push(this)
  }
  observe(target) {
    this.targets.push(target)
  }
  disconnect() {
    this.disconnected = true
  }
}

function link(list, id, depth = '0') {
  const item = list.append(new FakeElement('LI', { 'data-depth': depth }))
  return item.append(new FakeElement('A', { href: '#' + encodeURIComponent(id), 'data-kxed-anchor-target': id }))
}

function mount({ reduced = false, scrollY = 1000, offset = '64' } = {}) {
  FakeObserver.instances = []
  const sections = { intro: new FakeElement('SECTION', {}, -400), usage: new FakeElement('SECTION', {}, 40), install: new FakeElement('SECTION', {}, 500) }
  const root = new FakeElement('NAV', { 'data-livecell-anchor': '', 'data-offset': offset })
  const list = root.append(new FakeElement('UL'))
  const links = { intro: link(list, 'intro'), usage: link(list, 'usage'), install: link(list, 'install', '1'), missing: link(list, 'elsewhere') }
  const roots = [root]
  const scrollTo = vi.fn()
  const replaceState = vi.fn()
  vi.stubGlobal('Element', FakeElement)
  vi.stubGlobal('IntersectionObserver', FakeObserver)
  vi.stubGlobal('document', {
    readyState: 'complete',
    scrollingElement: { scrollHeight: 5000 },
    getElementById: (id) => sections[id] ?? null,
    querySelectorAll: () => roots,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  })
  vi.stubGlobal('window', { scrollY, innerHeight: 800, scrollTo, matchMedia: (query) => ({ matches: reduced && query === '(prefers-reduced-motion: reduce)' }) })
  vi.stubGlobal('history', { state: { page: 'p1' }, replaceState })
  let clickHandler
  let morphHandler
  const dispose = anchorPlugin.setup({
    directive(name, events, callback) {
      assert.equal(name, 'anchor')
      assert.deepEqual(events, ['click'])
      clickHandler = callback
      return () => {}
    },
    hook(name, callback) {
      assert.equal(name, 'morph.updated')
      morphHandler = callback
      return () => {}
    },
  })
  const click = (target, extra = {}) => {
    const event = { type: 'click', target, button: 0, defaultPrevented: false, preventDefault: vi.fn(), ...extra }
    clickHandler(root, event, '')
    return event
  }
  return { root, sections, links, scrollTo, replaceState, click, morph: () => morphHandler({}), dispose }
}

const current = (links) => Object.keys(links).filter((key) => links[key].getAttribute('aria-current') === 'location')

afterEach(() => {
  vi.unstubAllGlobals()
})

test('the active section is the last one whose top passed the offset line', () => {
  assert.equal(activeIndex([-500, -10, 300], 0, false), 1)
  assert.equal(activeIndex([-500, 60, 300], 64, false), 1)
  assert.equal(activeIndex([50, 300], 0, false), -1)
  assert.equal(activeIndex([-500, -10, 300], 0, true), 2)
  assert.equal(activeIndex([], 0, true), -1)
})

test('scroll target subtracts the offset and never goes negative', () => {
  assert.equal(scrollTop(200, 1000, 64), 1136)
  assert.equal(scrollTop(-50, 10, 64), 0)
})

test('markActive keeps aria-current on exactly one link', () => {
  const links = [new FakeElement('A', { 'aria-current': 'location' }), new FakeElement('A')]
  markActive(links, links[1])
  assert.equal(links[0].getAttribute('aria-current'), null)
  assert.equal(links[1].getAttribute('aria-current'), 'location')
  markActive(links, null)
  assert.equal(links[1].getAttribute('aria-current'), null)
})

test('scrollspy observes existing targets below the offset line and highlights on intersection', () => {
  const { sections, links } = mount()
  assert.equal(FakeObserver.instances.length, 1)
  const observer = FakeObserver.instances[0]
  assert.equal(observer.options.rootMargin, '-64px 0px 0px 0px')
  assert.deepEqual(observer.targets, [sections.intro, sections.usage, sections.install])
  observer.callback([])
  assert.deepEqual(current(links), ['usage'])
  sections.install.top = 10
  observer.callback([])
  assert.deepEqual(current(links), ['install'])
})

test('morph rebuilds observers and dispose releases them', () => {
  const { morph, dispose } = mount()
  const first = FakeObserver.instances[0]
  morph()
  assert.equal(first.disconnected, true)
  assert.equal(FakeObserver.instances.length, 2)
  dispose()
  assert.equal(FakeObserver.instances[1].disconnected, true)
})

test('clicking a link scrolls smoothly past the offset and records the fragment', () => {
  const { links, sections, scrollTo, replaceState, click } = mount()
  const event = click(links.install)
  assert.equal(event.preventDefault.mock.calls.length, 1)
  assert.deepEqual(scrollTo.mock.calls[0][0], { top: sections.install.top + 1000 - 64, behavior: 'smooth' })
  assert.deepEqual(replaceState.mock.calls[0], [{ page: 'p1' }, '', '#install'])
  assert.deepEqual(current(links), ['install'])
})

test('reduced motion jumps without animation', () => {
  const { links, scrollTo, click } = mount({ reduced: true })
  click(links.usage)
  assert.equal(scrollTo.mock.calls[0][0].behavior, 'auto')
})

test('modified clicks, handled clicks and missing targets fall back to the browser', () => {
  const { links, scrollTo, click } = mount()
  assert.equal(click(links.usage, { metaKey: true }).preventDefault.mock.calls.length, 0)
  assert.equal(click(links.usage, { button: 1 }).preventDefault.mock.calls.length, 0)
  assert.equal(click(links.usage, { defaultPrevented: true }).preventDefault.mock.calls.length, 0)
  assert.equal(click(links.missing).preventDefault.mock.calls.length, 0)
  assert.equal(scrollTo.mock.calls.length, 0)
})
