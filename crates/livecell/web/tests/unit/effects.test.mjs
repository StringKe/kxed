import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { KxedEffects } from '../../src/extensions/effects.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'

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

test('patch failures (missing target, false return, thrown exception) reject applyAll, emit desync, and halt trailing effects', async () => {
  const frames = []
  const dispatched = []
  const morphs = []
  let targetEl = null
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  globalThis.window = {
    Alpine: { morph() {} },
    dispatchEvent(event) {
      dispatched.push(event)
      return true
    },
  }
  globalThis.document = { getElementById: (id) => (id === 'lc-page' ? targetEl : id === 'lc-note' ? {} : null) }
  globalThis.requestAnimationFrame = (callback) => (frames.push(callback), frames.length)
  globalThis.cancelAnimationFrame = () => {}

  const hooks = new KxedHooks()
  hooks.morph = (target) => morphs.push(target)
  const effects = new KxedEffects(hooks)
  effects.ready()
  const trailing = [
    { kind: 'morph', target: 'note', html: '<p>1</p>' },
    { kind: 'event', name: 'after-patch', payload: {} },
  ]

  // 1. Missing patch target
  await assert.rejects(effects.applyAll([{ kind: 'patch', target: 'page', frame: { base_seq: 0, next_seq: 1, ops: [] } }, ...trailing]), /Missing patch target page/)
  assert.equal(dispatched.filter((e) => e.type === 'livecell:patch-desynced').length, 1)
  assert.equal(dispatched.filter((e) => e.type === 'after-patch').length, 0)
  assert.equal(morphs.length, 0)

  // 2. patchFrame returns false
  targetEl = {}
  hooks.patchFrame = () => false
  await assert.rejects(effects.applyAll([{ kind: 'patch', target: 'page', frame: { base_seq: 0, next_seq: 1, ops: [] } }, ...trailing]), /Failed to apply patch frame for page/)
  assert.equal(dispatched.filter((e) => e.type === 'livecell:patch-desynced').length, 2)
  assert.equal(morphs.length, 0)

  // 3. patchFrame throws
  hooks.patchFrame = () => {
    throw new Error('dom boom')
  }
  await assert.rejects(effects.applyAll([{ kind: 'patch', target: 'page', frame: { base_seq: 0, next_seq: 1, ops: [] } }, ...trailing]), /dom boom/)
  assert.equal(dispatched.filter((e) => e.type === 'livecell:patch-desynced').length, 3)
  assert.equal(morphs.length, 0)
})
