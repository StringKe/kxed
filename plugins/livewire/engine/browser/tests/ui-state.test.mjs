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
      return selector === '[data-livewire-model]' && this.dataset.livewireModel ? this : null
    }

    setAttribute(name, value) {
      this.attributes.set(name, value)
    }
  }

  const loading = new FakeElement({ livewireTarget: 'save', livewireClass: 'active' })
  const dirty = new FakeElement({ livewireTarget: 'name' })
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
      if (selector === '[data-livewire-loading]') return [loading]
      if (selector === '[data-livewire-dirty]') return [dirty]
      if (selector === '[data-livewire-offline]') return [offline]
      return []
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

  documentListeners.get('input')({ target: new FakeElement({ livewireModel: 'field:name' }) })
  assert.equal(frames.length, 1)
  frames.shift()(0)
  assert.equal(dirty.hidden, false)

  emitHook('message.received', { event_id: 'one' })
  emitHook('message.received', { event_id: 'two' })
  assert.equal(frames.length, 1)
  frames.shift()(0)
  assert.equal(loading.hidden, true)

  windowListeners.get('livewire:disconnected')()
  frames.shift()(0)
  assert.equal(offline.hidden, false)
})
