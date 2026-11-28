import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { KxedEffects } from '../extensions/effects.ts'
import { KxedHooks } from '../extensions/hooks.ts'

test('effects wait for the rAF morph commit before later effects resolve', async () => {
  const frames = []
  const order = []
  const target = {}
  globalThis.CustomEvent = class {
    constructor(type) {
      this.type = type
    }
  }
  globalThis.window = {
    Alpine: { morph: () => order.push('morph') },
    dispatchEvent: (event) => (order.push(event.type), true),
    location: { href: 'https://example.test/', origin: 'https://example.test', pathname: '/', search: '' },
  }
  globalThis.document = { getElementById: () => target }
  globalThis.requestAnimationFrame = (callback) => (frames.push(callback), frames.length)
  globalThis.cancelAnimationFrame = () => {}

  const hooks = new KxedHooks()
  hooks.morph = () => order.push('morph')
  const effects = new KxedEffects(hooks)
  effects.ready()
  const applied = effects.applyAll([
    { kind: 'morph', target: 'page', html: '<main></main>' },
    { kind: 'event', name: 'after-morph', payload: {} },
  ])
  await Promise.resolve()
  assert.deepEqual(order, [])
  frames.shift()(0)
  await applied
  assert.deepEqual(order, ['morph', 'after-morph'])
})

test('a missing morph target rejects the response commit', async () => {
  const frames = []
  globalThis.CustomEvent = class {
    constructor(type) {
      this.type = type
    }
  }
  globalThis.window = { Alpine: { morph() {} }, dispatchEvent: () => true }
  globalThis.document = { getElementById: () => null }
  globalThis.requestAnimationFrame = (callback) => (frames.push(callback), frames.length)
  globalThis.cancelAnimationFrame = () => {}
  const effects = new KxedEffects(new KxedHooks())
  effects.ready()

  const applied = effects.applyAll([{ kind: 'morph', target: 'missing', html: '<main></main>' }])
  frames.shift()(0)
  await assert.rejects(applied, /Missing morph target missing/)
})

test('custom effects use registered handlers and redirects keep browser ownership', async () => {
  const assigned = []
  const events = []
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  globalThis.window = {
    dispatchEvent(event) {
      events.push(event)
      return true
    },
    location: {
      href: 'https://example.test/form',
      origin: 'https://example.test',
      pathname: '/form',
      search: '',
      assign: (url) => assigned.push(url),
    },
  }

  const effects = new KxedEffects(new KxedHooks())
  const handled = []
  const dispose = effects.register('plugin:toast', (effect) => handled.push(effect.payload))
  await effects.applyAll([
    { kind: 'plugin:toast', payload: { message: 'saved' } },
    { kind: 'redirect', url: '/done' },
  ])
  assert.deepEqual(handled, [{ message: 'saved' }])
  assert.deepEqual(assigned, ['https://example.test/done'])

  dispose()
  await effects.applyAll([
    { kind: 'plugin:toast', payload: { message: 'fallback' } },
    { kind: 'redirect', url: 'javascript:alert(1)' },
  ])
  assert.equal(events[0].type, 'kxed:effect')
  assert.deepEqual(events[0].detail.payload, { message: 'fallback' })
  assert.equal(events[1].type, 'livecell:error')
  assert.deepEqual(assigned, ['https://example.test/done'])
})
