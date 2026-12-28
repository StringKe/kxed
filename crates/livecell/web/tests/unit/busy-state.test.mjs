import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { BusyState } from '../../src/dom/busy-state.ts'

class FakeButton {
  constructor(disabled, ariaDisabled = null) {
    this.disabled = disabled
    this.dataset = { livecellLoading: 'slot-marker' }
    this.attributes = new Map()
    if (ariaDisabled !== null) this.attributes.set('aria-disabled', ariaDisabled)
  }

  getAttribute(name) {
    return this.attributes.has(name) ? this.attributes.get(name) : null
  }

  setAttribute(name, value) {
    this.attributes.set(name, String(value))
  }

  removeAttribute(name) {
    this.attributes.delete(name)
  }
}

test('busy buttons stay enabled and expose aria-busy and aria-disabled instead', () => {
  globalThis.HTMLButtonElement = FakeButton
  const busy = new BusyState()
  const enabled = new FakeButton(false)
  const disabled = new FakeButton(true)

  busy.set(enabled, true)
  busy.set(disabled, true)
  assert.equal(enabled.disabled, false)
  assert.equal(disabled.disabled, true)
  assert.equal(enabled.dataset.livecellLoading, 'slot-marker')
  assert.equal(enabled.dataset.kxedBusy, 'true')
  assert.equal(enabled.getAttribute('aria-busy'), 'true')
  assert.equal(enabled.getAttribute('aria-disabled'), 'true')

  busy.set(enabled, false)
  busy.set(disabled, false)
  assert.equal(enabled.disabled, false)
  assert.equal(disabled.disabled, true)
  assert.equal(enabled.dataset.kxedBusy, 'false')
  assert.equal(enabled.getAttribute('aria-busy'), 'false')
  assert.equal(enabled.getAttribute('aria-disabled'), null)
})

test('a server-declared aria-disabled survives a busy round trip', () => {
  globalThis.HTMLButtonElement = FakeButton
  const busy = new BusyState()
  const declared = new FakeButton(false, 'false')

  busy.set(declared, true)
  busy.set(declared, true)
  assert.equal(declared.getAttribute('aria-disabled'), 'true')
  busy.set(declared, false)
  assert.equal(declared.getAttribute('aria-disabled'), 'false')
  busy.set(declared, false)
  assert.equal(declared.getAttribute('aria-disabled'), 'false')
})

// morph 按服务端 HTML 同步属性：忙碌标记被抹掉，aria-disabled 换成服务端本次渲染的值。
function morphFromServer(button, ariaDisabled) {
  delete button.dataset.kxedBusy
  button.removeAttribute('aria-busy')
  if (ariaDisabled === null) button.removeAttribute('aria-disabled')
  else button.setAttribute('aria-disabled', ariaDisabled)
}

test('aria-disabled rendered by the server during the command survives clearing busy', () => {
  globalThis.HTMLButtonElement = FakeButton
  const busy = new BusyState()
  const button = new FakeButton(false)

  busy.set(button, true)
  morphFromServer(button, 'true')
  busy.set(button, false)
  assert.equal(button.getAttribute('aria-disabled'), 'true')
  assert.equal(button.getAttribute('aria-busy'), 'false')
  assert.equal(button.dataset.kxedBusy, 'false')
})

test('aria-disabled removed by the server during the command stays removed', () => {
  globalThis.HTMLButtonElement = FakeButton
  const busy = new BusyState()
  const button = new FakeButton(false, 'true')

  busy.set(button, true)
  morphFromServer(button, null)
  busy.set(button, false)
  assert.equal(button.getAttribute('aria-disabled'), null)

  busy.set(button, true)
  assert.equal(button.getAttribute('aria-disabled'), 'true')
  busy.set(button, false)
  assert.equal(button.getAttribute('aria-disabled'), null)
})

test('non-button targets only carry aria-busy', () => {
  globalThis.HTMLButtonElement = FakeButton
  const busy = new BusyState()
  const form = { dataset: {}, attributes: new Map(), setAttribute: FakeButton.prototype.setAttribute, getAttribute: FakeButton.prototype.getAttribute }

  busy.set(form, true)
  assert.equal(form.getAttribute('aria-busy'), 'true')
  assert.equal(form.getAttribute('aria-disabled'), null)
  assert.equal(form.dataset.kxedBusy, 'true')
})
