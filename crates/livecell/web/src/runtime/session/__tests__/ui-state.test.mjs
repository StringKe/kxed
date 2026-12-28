import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { KxedUiState, OFFLINE_DELAY_MS } from '../ui-state'
import { KxedHooks } from '#runtime/behavior/hooks'
import { FIELD, guardedPage } from './guarded-page.mjs'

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
      return selector === FIELD && this.dataset.livecellModel ? this : null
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
  const timers = new Map()
  globalThis.window = {
    Alpine: { morph() {}, magic() {} },
    location: { href: 'http://localhost/' },
    addEventListener(name, handler) {
      windowListeners.set(name, handler)
    },
    dispatchEvent() {
      return true
    },
    setTimeout(callback, ms) {
      timers.set(timers.size + 1, { callback, ms })
      return timers.size
    },
    clearTimeout(id) {
      timers.delete(id)
    },
  }
  const elapse = () => {
    const due = [...timers.values()]
    timers.clear()
    for (const { callback } of due) callback()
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
  assert.equal(offline.hidden, true, 'before the first handshake the page is not offline')

  documentListeners.get('input')({ target: new FakeElement({ livecellModel: 'field:name' }) })
  assert.equal(frames.length, 1)
  frames.shift()(0)
  assert.equal(dirty.hidden, false)

  // Repeated inputs on an already-dirty field must not schedule redundant animation frames.
  documentListeners.get('input')({ target: new FakeElement({ livecellModel: 'field:name' }) })
  documentListeners.get('change')({ target: new FakeElement({ livecellModel: 'field:name' }) })
  assert.equal(frames.length, 0)

  // Input on a distinct field schedules a frame.
  documentListeners.get('input')({ target: new FakeElement({ livecellModel: 'field:email' }) })
  assert.equal(frames.length, 1)
  frames.shift()(0)

  emitHook('message.received', { event_id: 'one' })
  emitHook('message.received', { event_id: 'two' })
  assert.equal(frames.length, 1)
  frames.shift()(0)
  assert.equal(loading.hidden, true)

  windowListeners.get('livecell:disconnected')()
  assert.equal(frames.length, 0, 'a disconnect shorter than the delay changes nothing')
  windowListeners.get('livecell:connected')()
  frames.shift()(0)
  elapse()
  assert.equal(offline.hidden, true)

  windowListeners.get('livecell:disconnected')()
  assert.deepEqual(
    [...timers.values()].map(({ ms }) => ms),
    [OFFLINE_DELAY_MS],
  )
  elapse()
  frames.shift()(0)
  assert.equal(offline.hidden, false)
  windowListeners.get('livecell:connected')()
  frames.shift()(0)
  assert.equal(offline.hidden, true)
})

test('a declared leave guard registers beforeunload only while input is unsaved', () => {
  const { FakeElement, documentListeners, windowListeners, hooks, page, flush, field } = guardedPage()
  documentListeners.get('input')({ target: field(null) })
  flush()
  assert.equal(windowListeners.has('beforeunload'), false)

  page.guard = new FakeElement({ livecellConfirmLeave: '' })
  documentListeners.get('input')({ target: field(page.guard) })
  flush()
  assert.equal(windowListeners.has('beforeunload'), true)

  hooks.emit('message.sent', { event_id: 'one', target: 'field:title' })
  hooks.emit('message.received', { event_id: 'one' })
  flush()
  assert.equal(windowListeners.has('beforeunload'), false)

  page.guard.setAttribute('data-kxed-unsaved', '')
  windowListeners.get('livecell:connected')()
  flush()
  assert.equal(windowListeners.has('beforeunload'), true)

  hooks.emit('page.changed', { from: 'a', to: 'b' })
  page.guard = null
  flush()
  assert.equal(windowListeners.has('beforeunload'), false)
})

test('a non-live field in a guarded form stays unsaved until the action batch carrying it is answered', () => {
  const { FakeElement, documentListeners, windowListeners, hooks, page, flush, field } = guardedPage()
  page.guard = new FakeElement({ livecellConfirmLeave: '' })
  documentListeners.get('input')({ target: field(page.guard, { livecellBind: 'field:amount' }) })
  flush()
  assert.equal(windowListeners.has('beforeunload'), true)

  hooks.emit('message.sent', { event_id: 'other', target: 'field:title', updates: [] })
  hooks.emit('message.received', { event_id: 'other' })
  flush()
  assert.equal(windowListeners.has('beforeunload'), true)

  hooks.emit('message.sent', { event_id: 'save', target: 'save', updates: [{ path: 'field:amount', value: '7' }] })
  hooks.emit('message.received', { event_id: 'save' })
  flush()
  assert.equal(windowListeners.has('beforeunload'), false)
})

// 超时与断线不是回执：服务端没收到值，守卫留到同一路径的后续批次回执。
for (const [kind, dataset, outgoing] of /** @type {Array<[string, object, object]>} */ ([
  ['a non-live field carried by a batch', { livecellBind: 'field:amount' }, { event_id: 'save', target: 'save', updates: [{ path: 'field:amount', value: '7' }] }],
  ['a live field update', { livecellModel: 'field:title' }, { event_id: 'save', target: 'field:title', updates: [{ path: 'field:title', value: 'Desk' }] }],
])) {
  test(`${kind} that fails keeps the leave guard until a later batch for the same path is answered`, () => {
    const { FakeElement, documentListeners, windowListeners, hooks, page, flush, field, click } = guardedPage()
    page.guard = new FakeElement({ livecellConfirmLeave: '' })
    documentListeners.get('input')({ target: field(page.guard, dataset) })
    hooks.emit('message.sent', outgoing)
    hooks.emit('message.failed', { eventId: 'save', target: outgoing.target, error: new Error('Livecell command timed out') })
    flush()
    assert.equal(windowListeners.has('beforeunload'), true)
    const link = new FakeElement()
    link.href = 'http://localhost/notes'
    assert.equal(click(link).defaultPrevented, true)
    assert.ok(page.body.children.find((child) => child.id === 'lc-livecell-leave'))
    page.body.children[0].find('kxed-color-primary').listeners.get('click')()

    hooks.emit('message.sent', { ...outgoing, event_id: 'retry' })
    hooks.emit('message.received', { event_id: 'retry' })
    flush()
    assert.equal(windowListeners.has('beforeunload'), false)
  })
}

function unsavedForm() {
  const harness = guardedPage()
  const { FakeElement, documentListeners, page, flush, field } = harness
  page.guard = new FakeElement({
    livecellConfirmLeave: '',
    livecellLeaveMessage: 'Your changes will be lost.',
    livecellLeaveTitle: 'Unsaved changes',
    livecellLeaveStay: 'Stay',
    livecellLeaveDiscard: 'Leave',
  })
  const link = new FakeElement()
  link.href = 'http://localhost/notes'
  link.parent = page.guard
  documentListeners.get('input')({ target: field(page.guard) })
  flush()
  const dialog = () => page.body.children.find((child) => child.id === 'lc-livecell-leave') ?? null
  return { ...harness, link, dialog }
}

test('leaving a guarded form by link opens a modal with the leave copy and focus on stay', () => {
  const { FakeElement, page, click, link, dialog } = unsavedForm()
  const anchor = new FakeElement()
  anchor.href = 'http://localhost/notes/create#body'
  assert.equal(click(anchor).defaultPrevented, false)
  assert.equal(dialog(), null)

  const blocked = click(link)
  assert.equal(blocked.defaultPrevented, true)
  assert.equal(blocked.stopped, true)
  const root = dialog()
  assert.ok(root)
  assert.deepEqual([root.tagName, root.attributes.get('role')], ['DIALOG', 'alertdialog'])
  const named = (part, attribute) => (root.attributes.get(attribute) === root.find(part).id ? root.find(part).textContent : null)
  assert.equal(named('kxed-modal-heading', 'aria-labelledby'), 'Unsaved changes')
  assert.equal(named('kxed-modal-description', 'aria-describedby'), 'Your changes will be lost.')
  const footer = root.find('kxed-modal-footer')
  assert.deepEqual(
    footer.children.map((button) => [button.textContent, button.className]),
    [
      ['Leave', 'kxed-button kxed-button-default'],
      ['Stay', 'kxed-button kxed-color-primary'],
    ],
  )
  assert.equal(globalThis.document.activeElement, footer.children[1])
  assert.equal(page.root.attributes.has('inert'), true)

  click(link)
  assert.equal(page.body.children.length, 1)
})

test('stay, Escape and the backdrop close the modal and keep the page guarded', () => {
  const { windowListeners, page, click, link, dialog } = unsavedForm()
  const dismissals = [(root) => root.find('kxed-color-primary').listeners.get('click')(), (root) => root.listeners.get('cancel')({ preventDefault() {} }), (root) => root.find('kxed-modal-backdrop').listeners.get('click')()]
  for (const dismiss of dismissals) {
    assert.equal(click(link).defaultPrevented, true)
    dismiss(dialog())
    assert.equal(dialog(), null)
    assert.equal(page.root.attributes.has('inert'), false)
    assert.equal(globalThis.document.activeElement, link)
    assert.equal(windowListeners.has('beforeunload'), true)
  }
  assert.deepEqual(page.followed, [])
})

test('Tab and Shift+Tab cycle between the close button and the modal buttons in both directions', () => {
  const { click, link, dialog } = unsavedForm()
  click(link)
  const root = dialog()
  const close = root.find('kxed-modal-close')
  const [leave, stay] = root.find('kxed-modal-footer').children
  const tab = { key: 'Tab', shiftKey: false, defaultPrevented: false, preventDefault: () => (tab.defaultPrevented = true) }
  root.listeners.get('keydown')(tab)
  assert.equal(tab.defaultPrevented, true)
  assert.equal(globalThis.document.activeElement, close)
  root.listeners.get('keydown')(tab)
  assert.equal(globalThis.document.activeElement, leave)
  root.listeners.get('keydown')(tab)
  assert.equal(globalThis.document.activeElement, stay)
  const back = { key: 'Tab', shiftKey: true, defaultPrevented: false, preventDefault: () => (back.defaultPrevented = true) }
  root.listeners.get('keydown')(back)
  assert.equal(globalThis.document.activeElement, leave)
  root.listeners.get('keydown')(back)
  assert.equal(globalThis.document.activeElement, close)
  root.listeners.get('keydown')(back)
  assert.equal(globalThis.document.activeElement, stay)
})

test('the close button dismisses the leave modal like Escape and keeps the page guarded', () => {
  const { windowListeners, page, click, link, dialog } = unsavedForm()
  click(link)
  dialog().find('kxed-modal-close').listeners.get('click')()
  assert.equal(dialog(), null)
  assert.equal(globalThis.document.activeElement, link)
  assert.equal(windowListeners.has('beforeunload'), true)
  assert.deepEqual(page.followed, [])
})

test('choosing leave replays the link without the guard and drops beforeunload', () => {
  const { windowListeners, page, flush, click, link, dialog } = unsavedForm()
  click(link)
  dialog().find('kxed-button-default').listeners.get('click')()
  assert.equal(dialog(), null)
  assert.equal(page.followed.length, 1)
  assert.equal(page.followed[0].defaultPrevented, false)
  assert.equal(windowListeners.has('beforeunload'), false)
  flush()
  assert.equal(windowListeners.has('beforeunload'), false)

  const detached = unsavedForm()
  detached.click(detached.link)
  detached.link.isConnected = false
  detached.dialog().find('kxed-button-default').listeners.get('click')()
  assert.deepEqual(detached.page.assigned, ['http://localhost/notes'])
})

test('Shift+click and Shift+Enter on multi-sort links still trigger confirmLeave on unsaved forms', () => {
  const { FakeElement, page, click, keydown, link, dialog } = unsavedForm()
  assert.equal(click(link, { shiftKey: true }).defaultPrevented, false)
  assert.equal(keydown(link, { key: 'Enter', shiftKey: true }).defaultPrevented, false)
  assert.equal(dialog(), null)

  const sortLink = new FakeElement({ kxedMultiSortUrl: '/notes?sort=created_at:desc,title:asc' })
  sortLink.href = 'http://localhost/notes?sort=title&dir=asc'
  sortLink.parent = page.guard

  const shiftClicked = click(sortLink, { shiftKey: true })
  assert.equal(shiftClicked.defaultPrevented, true)
  assert.equal(shiftClicked.stopped, true)
  assert.ok(dialog())
  dialog().find('kxed-color-primary').listeners.get('click')()
  assert.equal(dialog(), null)

  const shiftEntered = keydown(sortLink, { key: 'Enter', shiftKey: true })
  assert.equal(shiftEntered.defaultPrevented, true)
  assert.equal(shiftEntered.stopped, true)
  assert.ok(dialog())
  dialog().find('kxed-button-default').listeners.get('click')()
  assert.equal(dialog(), null)
  assert.deepEqual(page.assigned, ['http://localhost/notes?sort=created_at:desc,title:asc'])
})

test('the leave modal enters and leaves through the Modal stage classes and is removed when the fade ends', async () => {
  const { page, click, link, dialog } = unsavedForm()
  let fade
  let cancel
  const finished = new Promise((resolve) => (fade = resolve))
  const cancelled = new Promise((_, reject) => (cancel = reject))
  page.animations = [{ finished }, { finished: cancelled }]
  click(link)
  const root = dialog()
  assert.equal(root.className, 'kxed-modal kxed-modal-enter')
  root.find('kxed-color-primary').listeners.get('click')()
  assert.equal(root.className, 'kxed-modal kxed-modal-leave kxed-modal-hidden')
  assert.equal(root.inert, true)
  assert.equal(page.root.attributes.has('inert'), false)
  assert.notEqual(globalThis.document.activeElement, link, 'the page behind a modal dialog cannot take focus until it is gone')
  cancel(new Error('cancelled'))
  await new Promise((resolve) => setTimeout(resolve, 0))
  assert.equal(dialog(), root, 'a cancelled transition alone does not end the fade')
  fade()
  await new Promise((resolve) => setTimeout(resolve, 0))
  assert.equal(dialog(), null)
  assert.equal(globalThis.document.activeElement, link)

  click(link)
  dialog().find('kxed-color-primary').listeners.get('click')()
  click(link)
  assert.equal(page.body.children.length, 1, 'reopening drops the copy that is still fading out')
  await new Promise((resolve) => setTimeout(resolve, 0))
  assert.equal(globalThis.document.activeElement, dialog().find('kxed-color-primary'), 'the dropped copy does not pull focus out of the new one')
})

function installOfflineHarness(docEl, offline, createElement) {
  const windowListeners = new Map()
  const frames = []
  const timers = new Map()
  globalThis.document = {
    documentElement: docEl,
    ...(createElement ? { createElement } : {}),
    addEventListener() {},
    querySelectorAll: (selector) => (selector === '[data-livecell-offline]' ? [offline] : []),
    querySelector: () => null,
  }
  globalThis.window = {
    location: { href: 'http://localhost/' },
    addEventListener: (name, handler) => windowListeners.set(name, handler),
    setTimeout: (callback, ms) => (timers.set(timers.size + 1, { callback, ms }), timers.size),
    clearTimeout: (id) => timers.delete(id),
  }
  globalThis.requestAnimationFrame = (callback) => (frames.push(callback), frames.length)
  globalThis.cancelAnimationFrame = () => {}
  new KxedUiState(new KxedHooks()).start()
  const flush = () => {
    while (frames.length) frames.shift()(0)
  }
  const elapse = () => {
    for (const { callback } of timers.values()) callback()
    timers.clear()
    flush()
  }
  return { windowListeners, flush, elapse }
}

test('disconnect detail populates diagnostic dataset attributes and clears on reconnect', () => {
  class FakeElement {
    constructor(dataset = {}) {
      this.dataset = dataset
      this.hidden = true
      this.attributes = new Map()
      this.classList = { toggle() {} }
    }
    setAttribute(name, value) {
      this.attributes.set(name, value)
    }
    hasAttribute(name) {
      return this.attributes.has(name)
    }
  }
  const docEl = new FakeElement()
  const offline = new FakeElement()
  globalThis.Element = FakeElement
  const { windowListeners, flush, elapse } = installOfflineHarness(docEl, offline)

  windowListeners.get('livecell:disconnected')({ detail: { reason: 'handshake_failed', code: 1006, stage: 'connecting', attempts: 0 } })
  assert.equal(docEl.dataset.kxedDisconnectReason, undefined, 'not populated before offline delay')

  elapse()
  assert.equal(offline.hidden, false)
  assert.equal(docEl.dataset.kxedDisconnectReason, 'handshake_failed')
  assert.equal(docEl.dataset.kxedDisconnectCode, '1006')
  assert.equal(docEl.dataset.kxedDisconnectStage, 'connecting')
  assert.equal(offline.dataset.kxedDisconnectReason, 'handshake_failed')
  assert.equal(offline.dataset.kxedDisconnectCode, '1006')
  assert.equal(offline.dataset.kxedDisconnectStage, 'connecting')

  windowListeners.get('livecell:offline')({ detail: { attempts: 8, reason: 'exhausted', code: 1006, stage: 'connecting' } })
  flush()
  assert.equal(docEl.dataset.kxedDisconnectReason, 'exhausted')
  assert.equal(offline.dataset.kxedDisconnectReason, 'exhausted')

  windowListeners.get('livecell:connected')()
  flush()
  for (const el of [docEl, offline]) {
    assert.equal(el.dataset.kxedDisconnectReason, undefined)
    assert.equal(el.dataset.kxedDisconnectCode, undefined)
    assert.equal(el.dataset.kxedDisconnectStage, undefined)
  }
})

test('offline scent appends inside .kxed-alert-body instead of flexing beside it in .kxed-alert', () => {
  class FakeElement {
    constructor(className = '') {
      this.className = className
      this.dataset = {}
      this.hidden = true
      this.attributes = new Map()
      this.children = []
      this.classList = { toggle() {} }
    }
    setAttribute(name, value) {
      this.attributes.set(name, value)
    }
    hasAttribute(name) {
      return this.attributes.has(name)
    }
    append(child) {
      this.children.push(child)
    }
    querySelector(selector) {
      if (selector === '.kxed-alert-body') return this.alertBody ?? null
      if (selector === '.kxed-alert') return this.alert ?? null
      if (selector === '.kxed-offline-scent') return (this.alertBody ?? this.alert ?? this).children.find((c) => c.className === 'kxed-offline-scent') ?? null
      return null
    }
  }
  globalThis.Element = FakeElement
  for (const host of ['alertBody', 'alert', 'root']) {
    const offline = new FakeElement('kxed-offline-notice')
    if (host !== 'root') offline.alert = new FakeElement('kxed-alert')
    if (host === 'alertBody') offline.alertBody = new FakeElement('kxed-alert-body')
    const { windowListeners, elapse } = installOfflineHarness(new FakeElement(), offline, () => new FakeElement())
    for (const attempts of [0, 1, 3]) {
      windowListeners.get('livecell:disconnected')({ detail: { reason: 'handshake_failed', code: 1006, stage: 'connecting', attempts } })
      elapse()
      const target = offline[host] ?? offline
      assert.deepEqual(
        target.children.map((item) => item.className),
        ['kxed-offline-scent'],
        host,
      )
      if (offline.alertBody) assert.equal(offline.alert.children.length, 0)
    }
  }
})
