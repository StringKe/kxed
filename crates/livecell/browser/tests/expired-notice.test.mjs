import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { announceExpired } from '../client/expired-notice.ts'

class FakeElement {
  constructor(tag) {
    this.tagName = tag.toUpperCase()
    this.attributes = new Map()
    this.listeners = new Map()
    this.children = []
    this.dataset = {}
    this.textContent = ''
  }

  setAttribute(name, value) {
    this.attributes.set(name, value)
  }

  getAttribute(name) {
    return this.attributes.get(name) ?? null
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

function bootDocument(expiredText = {}) {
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

const notices = (body) => body.children.filter((child) => child.getAttribute('role') === 'alertdialog')

test('an expired page shows an accessible notice and moves focus to the reload button', () => {
  const { events, root, body } = bootDocument()
  announceExpired('gone')

  assert.deepEqual(
    events.map((event) => [event.type, event.detail, event.cancelable]),
    [['livecell:expired', { reason: 'gone' }, true]],
  )
  const [notice] = notices(body)
  assert.ok(notice, 'the notice is attached to the body')
  assert.equal(notice.getAttribute('aria-modal'), 'true')
  const title = notice.find('kxed-expired-title')
  const message = notice.find('kxed-expired-message')
  assert.equal(notice.getAttribute('aria-labelledby'), title.id)
  assert.equal(notice.getAttribute('aria-describedby'), message.id)
  assert.equal(title.textContent, 'This page has expired', 'without page copy the built-in English applies')
  const reload = notice.find('kxed-expired-reload')
  assert.equal(reload.textContent, 'Reload')
  assert.equal(reload.className, 'kxed-button kxed-color-primary kxed-expired-reload', 'the exit is a primary SDUI button')
  assert.equal(focused, reload)
  assert.equal(root.getAttribute('inert'), '', 'the dead page no longer takes input')
})

test('the reload button reloads the page and Escape does not dismiss the notice', () => {
  const { reloads, body } = bootDocument()
  announceExpired('remount')
  const [notice] = notices(body)
  const reload = notice.find('kxed-expired-reload')

  let prevented = false
  notice.listeners.get('keydown')({ key: 'Escape', preventDefault: () => (prevented = true) })
  assert.equal(prevented, true)
  assert.equal(notices(body).length, 1)

  focused = null
  notice.listeners.get('keydown')({ key: 'Tab', preventDefault() {} })
  assert.equal(focused, reload, 'Tab stays on the only way out')

  reload.listeners.get('click')()
  assert.equal(reloads.length, 1)
})

test('text on the page root overrides the built-in copy', () => {
  const { body } = bootDocument({ livecellExpiredTitle: '页面已失效', livecellExpiredMessage: '请重新加载页面。', livecellExpiredAction: '重新加载' })
  announceExpired('gone')
  const [notice] = notices(body)

  assert.equal(notice.find('kxed-expired-title').textContent, '页面已失效')
  assert.equal(notice.find('kxed-expired-message').textContent, '请重新加载页面。')
  assert.equal(notice.find('kxed-expired-reload').textContent, '重新加载')
})

test('an application that prevents the default keeps its own UI', () => {
  const { events, root, body } = bootDocument()
  window.addEventListener('livecell:expired', (event) => event.preventDefault())
  announceExpired('gone')

  assert.equal(events.length, 1)
  assert.equal(notices(body).length, 0)
  assert.equal(root.getAttribute('inert'), null)
})

test('repeated expiry reports every event but shows a single notice', () => {
  const { events, body } = bootDocument()
  announceExpired('remount')
  announceExpired('gone')

  assert.deepEqual(
    events.map((event) => event.detail),
    [{ reason: 'remount' }, { reason: 'gone' }],
  )
  assert.equal(notices(body).length, 1)
})

test('a page with a dirty form shows a non-blocking banner instead of locking the page', () => {
  const { reloads, root, body } = bootDocument()
  const dirtyFlag = new FakeElement('div')
  globalThis.document.querySelector = (selector) => {
    if (selector === '[data-livecell-page]') return root
    if (selector.includes('data-livecell-dirty="true"')) return dirtyFlag
    return null
  }

  announceExpired('gone')

  assert.equal(notices(body).length, 0, 'must not render blocking alertdialog overlay')
  assert.equal(root.getAttribute('inert'), null, 'dirty page must remain interactive for copying drafts')
  assert.equal(focused, null, 'must not steal focus away from user input')

  const banner = body.children.find((child) => child.className === 'kxed-expired-banner')
  assert.ok(banner, 'non-blocking banner is attached')
  assert.equal(banner.getAttribute('role'), 'status')
  assert.equal(banner.getAttribute('aria-modal'), null)

  const reload = banner.find('kxed-expired-reload')
  const dismiss = banner.find('kxed-expired-dismiss')
  assert.ok(reload && dismiss, 'banner provides reload and dismiss buttons')

  reload.listeners.get('click')()
  assert.equal(reloads.length, 1)

  dismiss.listeners.get('click')()
  assert.equal(body.children.includes(banner), false, 'dismiss removes the banner')
})

test('a page with an edited textarea or focused input shows the non-blocking banner without stealing focus', () => {
  const { root, body } = bootDocument()
  class FakeTextArea extends FakeElement {
    constructor() {
      super('textarea')
      this.defaultValue = ''
      this.value = 'unsaved draft'
      this.disabled = false
      this.readOnly = false
    }
  }
  const draft = new FakeTextArea()
  body.querySelector = () => null
  body.querySelectorAll = (selector) => (selector.includes('textarea') ? [draft] : [])
  const prevTextArea = globalThis.HTMLTextAreaElement
  globalThis.HTMLTextAreaElement = FakeTextArea
  globalThis.document.activeElement = draft
  try {
    announceExpired('gone')
    assert.equal(notices(body).length, 0)
    assert.equal(root.getAttribute('inert'), null)
    assert.equal(focused, null)
    assert.ok(body.children.some((child) => child.className === 'kxed-expired-banner'))
  } finally {
    globalThis.HTMLTextAreaElement = prevTextArea
  }
})
