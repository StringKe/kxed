import { expect, it } from 'vite-plus/test'
import { KxedEffects } from '../effects'
import { KxedHooks } from '../hooks'

it('effects 等 rAF 里的 morph 提交完，才执行后面的 effect', async () => {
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
  expect(order).toStrictEqual([])
  frames.shift()(0)
  await applied
  expect(order).toStrictEqual(['morph', 'after-morph'])
})

it('morph 目标缺失时，这次响应的提交失败', async () => {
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
  await expect(applied).rejects.toThrow(/Missing morph target missing/)
})

it('自定义 effect 走注册的处理器，重定向仍交给浏览器', async () => {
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
  expect(handled).toStrictEqual([{ message: 'saved' }])
  expect(assigned).toStrictEqual(['https://example.test/done'])

  dispose()
  await effects.applyAll([
    { kind: 'plugin:toast', payload: { message: 'fallback' } },
    { kind: 'redirect', url: 'javascript:alert(1)' },
  ])
  expect(events[0].type).toBe('kxed:effect')
  expect(events[0].detail.payload).toStrictEqual({ message: 'fallback' })
  expect(events[1].type).toBe('livecell:error')
  expect(assigned).toStrictEqual(['https://example.test/done'])
})

it('补丁失败（目标缺失、返回 false、抛异常）时 applyAll 报错、发出 desync 事件并停掉后续 effect', async () => {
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
  await expect(effects.applyAll([{ kind: 'patch', target: 'page', frame: { base_seq: 0, next_seq: 1, ops: [] } }, ...trailing])).rejects.toThrow(/Missing patch target page/)
  expect(dispatched.filter((e) => e.type === 'livecell:patch-desynced').length).toBe(1)
  expect(dispatched.filter((e) => e.type === 'after-patch').length).toBe(0)
  expect(morphs.length).toBe(0)

  // 2. patchFrame returns false
  targetEl = {}
  hooks.patchFrame = () => false
  await expect(effects.applyAll([{ kind: 'patch', target: 'page', frame: { base_seq: 0, next_seq: 1, ops: [] } }, ...trailing])).rejects.toThrow(/Failed to apply patch frame for page/)
  expect(dispatched.filter((e) => e.type === 'livecell:patch-desynced').length).toBe(2)
  expect(morphs.length).toBe(0)

  // 3. patchFrame throws
  hooks.patchFrame = () => {
    throw new Error('dom boom')
  }
  await expect(effects.applyAll([{ kind: 'patch', target: 'page', frame: { base_seq: 0, next_seq: 1, ops: [] } }, ...trailing])).rejects.toThrow(/dom boom/)
  expect(dispatched.filter((e) => e.type === 'livecell:patch-desynced').length).toBe(3)
  expect(morphs.length).toBe(0)
})
