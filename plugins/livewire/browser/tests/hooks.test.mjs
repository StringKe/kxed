import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { KxedHooks } from '../extensions/hooks.ts'

test('core hooks always run before ordered extension hooks', () => {
  const order = []
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  globalThis.window = { dispatchEvent: () => true }

  const hooks = new KxedHooks()
  hooks.hook('message.received', () => order.push('normal'))
  hooks.hook('message.received', () => order.push('high'), { priority: 100 })
  hooks.core('message.received', () => order.push('core'))
  hooks.hook('message.received', () => order.push('low'), { priority: -100 })
  hooks.emit('message.received')

  assert.deepEqual(order, ['core', 'high', 'normal', 'low'])
})

test('morph keys preserve one region but replace a different page root', () => {
  let options
  globalThis.CustomEvent = class {
    constructor(type, value = {}) {
      this.type = type
      this.detail = value.detail
    }
  }
  globalThis.window = {
    dispatchEvent: () => true,
    Alpine: {
      morph(_element, _html, value) {
        options = value
      },
    },
  }

  new KxedHooks().morph('page-a', {}, '<main id="lw-page-b"></main>')

  const element = (attributes, id = '') => ({ id, getAttribute: (name) => attributes[name] || null })
  assert.equal(options.lookahead, true)
  assert.equal(options.key(element({ 'data-livewire-key': 'row:1', 'data-livewire-id': 'region' }, 'lw-region')), 'row:1')
  assert.equal(options.key(element({ 'data-livewire-id': 'page-a' }, 'lw-page-a')), 'page-a')
  assert.equal(options.key(element({}, 'control')), 'control')
  assert.equal(options.key(element({})), null)
})
