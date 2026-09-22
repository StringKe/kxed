import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { BusyState } from '../dom/busy-state.ts'

test('busy state does not reuse loading directives and restores disabled buttons', () => {
  class FakeButton {
    constructor(disabled) {
      this.disabled = disabled
      this.dataset = { livecellLoading: 'slot-marker' }
      this.attributes = new Map()
    }

    toggleAttribute(name, active) {
      if (active) this.attributes.set(name, '')
      else this.attributes.delete(name)
    }
  }
  globalThis.HTMLButtonElement = FakeButton
  const busy = new BusyState()
  const enabled = new FakeButton(false)
  const disabled = new FakeButton(true)

  busy.set(enabled, true)
  busy.set(disabled, true)
  assert.equal(enabled.disabled, true)
  assert.equal(disabled.disabled, true)
  assert.equal(enabled.dataset.livecellLoading, 'slot-marker')
  assert.equal(enabled.dataset.kxedBusy, 'true')

  busy.set(enabled, false)
  busy.set(disabled, false)
  assert.equal(enabled.disabled, false)
  assert.equal(disabled.disabled, true)
  assert.equal(enabled.dataset.kxedBusy, 'false')
})
