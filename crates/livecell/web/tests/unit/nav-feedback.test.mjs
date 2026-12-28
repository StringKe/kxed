import assert from 'node:assert/strict'
import { afterEach, test } from 'vite-plus/test'
import { FullPageNavFeedback } from '../../src/dom/nav-feedback.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'

class FakeNode {
  constructor(tag = 'div', attributes = {}) {
    this.tagName = tag.toUpperCase()
    this.attributes = new Map(Object.entries(attributes))
    this.children = []
    this.isConnected = true
    this.style = { removeProperty() {} }
    this.offsetWidth = 0
    this.parent = null
  }
  getAttribute(name) {
    return this.attributes.get(name) ?? null
  }
  hasAttribute(name) {
    return this.attributes.has(name)
  }
  setAttribute(name, value) {
    this.attributes.set(name, value)
  }
  removeAttribute(name) {
    this.attributes.delete(name)
  }
  closest(selector) {
    if (selector === 'a[href]' && this.tagName === 'A' && this.attributes.has('href')) return this
    return this.parent?.closest?.(selector) ?? null
  }
  appendChild(child) {
    this.children.push(child)
    child.parent = this
  }
  querySelectorAll(selector) {
    if (selector === '.kxed-route-progress:not([data-done])') {
      return this.children.filter((child) => child.className === 'kxed-route-progress' && !child.hasAttribute('data-done'))
    }
    return []
  }
  remove() {
    if (!this.parent) return
    this.parent.children = this.parent.children.filter((child) => child !== this)
    this.isConnected = false
  }
}

function setup() {
  const docListeners = new Map()
  const winListeners = new Map()
  const timers = new Map()
  let timerId = 0
  const body = new FakeNode('body')
  globalThis.Element = FakeNode
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  globalThis.document = {
    body,
    documentElement: new FakeNode('html'),
    createElement: (tag) => new FakeNode(tag),
    addEventListener: (name, handler) => docListeners.set(name, [...(docListeners.get(name) || []), handler]),
  }
  globalThis.window = {
    location: { href: 'http://example.test/admin/users', origin: 'http://example.test', pathname: '/admin/users', search: '' },
    getComputedStyle: () => ({ getPropertyValue: () => '0s', transform: 'none' }),
    addEventListener: (name, handler) => winListeners.set(name, [...(winListeners.get(name) || []), handler]),
    dispatchEvent: () => true,
    setTimeout(callback, delay) {
      const id = ++timerId
      timers.set(id, { callback, delay })
      return id
    },
    clearTimeout(id) {
      timers.delete(id)
    },
  }
  const hooks = new KxedHooks()
  const feedback = new FullPageNavFeedback(hooks)
  feedback.start(true)
  const click = (target, overrides = {}) => {
    const event = { target, button: 0, metaKey: false, ctrlKey: false, shiftKey: false, altKey: false, defaultPrevented: false, ...overrides }
    for (const handler of docListeners.get('click') || []) handler(event)
  }
  const fireWindow = (name, event = {}) => {
    for (const handler of winListeners.get(name) || []) handler(event)
  }
  const anchor = (href, attrs = {}, props = {}) => {
    const node = new FakeNode('a', { href, ...attrs })
    node.href = new URL(href, window.location.href).href
    node.target = attrs.target ?? ''
    node.download = attrs.download ?? ''
    return Object.assign(node, props)
  }
  return { body, hooks, timers, click, fireWindow, anchor }
}

afterEach(() => {
  delete globalThis.Element
  delete globalThis.document
  delete globalThis.window
})

test('plain same-origin anchor clicks immediately show the progress bar and link loading state, and reset on pageshow or page.changed', () => {
  const { body, hooks, click, fireWindow, anchor } = setup()
  const link = anchor('/account/profile')
  click(link)
  assert.equal(body.children.length, 1)
  assert.equal(body.children[0].className, 'kxed-route-progress')
  assert.equal(link.getAttribute('data-kxed-nav-loading'), 'true')
  assert.equal(link.getAttribute('aria-busy'), 'true')

  fireWindow('pageshow', { persisted: true })
  assert.equal(body.children.length, 0)
  assert.equal(link.getAttribute('data-kxed-nav-loading'), null)
  assert.equal(link.getAttribute('aria-busy'), null)

  const second = anchor('/admin/audit-logs')
  click(second)
  assert.equal(body.children.length, 1)
  assert.equal(second.getAttribute('data-kxed-nav-loading'), 'true')
  hooks.emit('page.changed', { from: 'a', to: 'b' })
  assert.equal(body.children.length, 0)
  assert.equal(second.getAttribute('data-kxed-nav-loading'), null)
  assert.equal(second.getAttribute('aria-busy'), null)
})

test('non-navigating or intercepted anchor clicks never show full-page feedback', () => {
  const { body, click, anchor } = setup()
  const cases = [
    [anchor('/account/profile', { target: '_blank' }), {}],
    [anchor('/export.csv', { download: '' }), {}],
    [anchor('/account/profile'), { metaKey: true }],
    [anchor('/account/profile'), { ctrlKey: true }],
    [anchor('/account/profile'), { shiftKey: true }],
    [anchor('/account/profile'), { altKey: true }],
    [anchor('/account/profile'), { button: 1 }],
    [anchor('#section-1'), {}],
    [anchor('/admin/users#details'), {}],
    [anchor('https://external.example/docs'), {}],
    [anchor('/account/profile'), { defaultPrevented: true }],
  ]
  for (const [link, eventOverrides] of cases) {
    click(link, eventOverrides)
    assert.equal(body.children.length, 0, `unexpected progress bar for ${link.getAttribute('href')}`)
    assert.equal(link.getAttribute('data-kxed-nav-loading'), null)
  }
})

test('clicking a second link clears the first link loading state and never stacks progress bars', () => {
  const { body, click, anchor } = setup()
  const first = anchor('/admin/users')
  const second = anchor('/admin/audit-logs')
  click(first)
  click(second)
  assert.equal(body.children.length, 1)
  assert.equal(first.getAttribute('data-kxed-nav-loading'), null)
  assert.equal(first.getAttribute('aria-busy'), null)
  assert.equal(second.getAttribute('data-kxed-nav-loading'), 'true')
  assert.equal(second.getAttribute('aria-busy'), 'true')
})
