import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { KxedUiState } from '../dom/ui-state.ts'
import { KxedHooks } from '../extensions/hooks.ts'

test('UI state coalesces DOM writes into animation frames', () => {
  const documentListeners = new Map()
  const windowListeners = new Map()
  const frames = []

  class FakeElement {
    constructor(dataset = {}) {
      this.dataset = dataset
      this.hidden = false
      this.attributes = new Map()
      this.classes = new Set()
      this.classList = { toggle: (name, active) => (active ? this.classes.add(name) : this.classes.delete(name)) }
    }

    closest(selector) {
      return selector === '[data-livecell-model]' && this.dataset.livecellModel ? this : null
    }

    setAttribute(name, value) {
      this.attributes.set(name, value)
    }
  }

  const loading = new FakeElement({ livecellTarget: 'save', livecellClass: 'active' })
  const dirty = new FakeElement({ livecellTarget: 'name' })
  const offline = new FakeElement()
  globalThis.Element = FakeElement
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  globalThis.document = {
    addEventListener(name, handler) {
      documentListeners.set(name, handler)
    },
    querySelectorAll(selector) {
      if (selector === '[data-livecell-loading]') return [loading]
      if (selector === '[data-livecell-dirty]') return [dirty]
      if (selector === '[data-livecell-offline]') return [offline]
      return []
    },
    querySelector() {
      return null
    },
  }
  globalThis.window = {
    Alpine: { morph() {}, magic() {} },
    addEventListener(name, handler) {
      windowListeners.set(name, handler)
    },
    dispatchEvent() {
      return true
    },
  }
  globalThis.requestAnimationFrame = (callback) => {
    frames.push(callback)
    return frames.length
  }
  globalThis.cancelAnimationFrame = () => {}

  const hooks = new KxedHooks()
  new KxedUiState(hooks).start()
  const emitHook = (name, detail) => hooks.emit(name, detail)

  emitHook('message.sent', { event_id: 'one', target: 'save' })
  emitHook('message.sent', { event_id: 'two', target: 'save' })
  assert.equal(frames.length, 1)
  frames.shift()(0)
  assert.equal(loading.hidden, false)
  assert.equal(loading.classes.has('active'), true)

  documentListeners.get('input')({ target: new FakeElement({ livecellModel: 'field:name' }) })
  assert.equal(frames.length, 1)
  frames.shift()(0)
  assert.equal(dirty.hidden, false)

  emitHook('message.received', { event_id: 'one' })
  emitHook('message.received', { event_id: 'two' })
  assert.equal(frames.length, 1)
  frames.shift()(0)
  assert.equal(loading.hidden, true)

  windowListeners.get('livecell:disconnected')()
  frames.shift()(0)
  assert.equal(offline.hidden, false)
})

const GUARD = '[data-livecell-guard-leave]'

function guardedPage() {
  const documentListeners = new Map()
  const windowListeners = new Map()
  const frames = []
  const page = { guard: null, confirmed: false, prompts: [] }

  class FakeElement {
    constructor(dataset = {}, attributes = {}) {
      this.dataset = dataset
      this.attributes = new Map(Object.entries(attributes))
      this.parent = null
    }

    closest(selector) {
      for (let element = this; element; element = element.parent) {
        if (selector === '[data-livecell-model]' && element.dataset.livecellModel) return element
        if (selector === GUARD && element.dataset.livecellGuardLeave !== undefined) return element
        if (selector === 'a[href]' && element.href) return element
      }
      return null
    }

    hasAttribute(name) {
      return this.attributes.has(name)
    }

    setAttribute(name, value) {
      this.attributes.set(name, value)
    }
  }

  globalThis.Element = FakeElement
  globalThis.document = {
    addEventListener(name, handler) {
      documentListeners.set(name, handler)
    },
    querySelectorAll() {
      return []
    },
    querySelector(selector) {
      return selector === GUARD ? page.guard : null
    },
  }
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  globalThis.window = {
    Alpine: { morph() {}, magic() {} },
    location: { href: 'http://localhost/notes/create', pathname: '/notes/create', search: '' },
    dispatchEvent() {
      return true
    },
    addEventListener(name, handler) {
      windowListeners.set(name, handler)
    },
    removeEventListener(name, handler) {
      if (windowListeners.get(name) === handler) windowListeners.delete(name)
    },
    confirm(prompt) {
      page.prompts.push(prompt)
      return page.confirmed
    },
  }
  globalThis.requestAnimationFrame = (callback) => frames.push(callback)
  globalThis.cancelAnimationFrame = () => {}

  const hooks = new KxedHooks()
  new KxedUiState(hooks).start()
  const flush = () => {
    while (frames.length) frames.shift()(0)
  }
  const field = (parent) => {
    const input = new FakeElement({ livecellModel: 'field:title' })
    input.parent = parent
    return input
  }
  const click = (target) => {
    const event = { target, button: 0, defaultPrevented: false, stopped: false }
    event.preventDefault = () => (event.defaultPrevented = true)
    event.stopImmediatePropagation = () => (event.stopped = true)
    documentListeners.get('click')(event)
    return event
  }
  return { FakeElement, documentListeners, windowListeners, hooks, page, flush, field, click }
}

test('a declared leave guard registers beforeunload only while input is unsaved', () => {
  const { FakeElement, documentListeners, windowListeners, hooks, page, flush, field } = guardedPage()
  documentListeners.get('input')({ target: field(null) })
  flush()
  assert.equal(windowListeners.has('beforeunload'), false)

  page.guard = new FakeElement({ livecellGuardLeave: 'Leave?' })
  documentListeners.get('input')({ target: field(page.guard) })
  flush()
  assert.equal(windowListeners.has('beforeunload'), true)

  hooks.emit('message.sent', { event_id: 'one', target: 'field:title' })
  hooks.emit('message.received', { event_id: 'one' })
  flush()
  assert.equal(windowListeners.has('beforeunload'), false)

  page.guard.setAttribute('data-livecell-guard-active', '')
  windowListeners.get('livecell:connected')()
  flush()
  assert.equal(windowListeners.has('beforeunload'), true)

  hooks.emit('page.changed', { from: 'a', to: 'b' })
  page.guard = null
  flush()
  assert.equal(windowListeners.has('beforeunload'), false)
})

test('leaving a guarded form by link asks once and cancels the click when declined', () => {
  const { FakeElement, documentListeners, windowListeners, page, flush, field, click } = guardedPage()
  page.guard = new FakeElement({ livecellGuardLeave: 'Leave this page?' })
  const cancel = new FakeElement()
  cancel.href = 'http://localhost/notes'
  cancel.parent = page.guard
  const declined = click(cancel)
  assert.equal(declined.defaultPrevented, false)
  assert.deepEqual(page.prompts, [])

  documentListeners.get('input')({ target: field(page.guard) })
  flush()
  const kept = click(cancel)
  assert.deepEqual(page.prompts, ['Leave this page?'])
  assert.equal(kept.defaultPrevented, true)
  assert.equal(kept.stopped, true)

  const anchor = new FakeElement()
  anchor.href = 'http://localhost/notes/create#body'
  assert.equal(click(anchor).defaultPrevented, false)

  page.confirmed = true
  const left = click(cancel)
  assert.equal(left.defaultPrevented, false)
  assert.equal(windowListeners.has('beforeunload'), false)
  flush()
  assert.equal(windowListeners.has('beforeunload'), false)
})
