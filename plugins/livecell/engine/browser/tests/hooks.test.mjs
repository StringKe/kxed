import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { KxedHooks } from '../extensions/hooks.ts'

// 只实现离场逻辑用到的 DOM 面：父子关系、兄弟、dataset、style 与按类名和 key 的查询。
class FakeNode {
  constructor(key = null) {
    this.key = key
    this.children = []
    this.parentElement = null
    this.dataset = {}
    this.style = {}
    this.offsetHeight = 48
  }
  get isConnected() {
    let node = this
    while (node.parentElement) node = node.parentElement
    return node.root === true
  }
  get nextElementSibling() {
    const siblings = this.parentElement?.children || []
    return siblings[siblings.indexOf(this) + 1] || null
  }
  get previousElementSibling() {
    const siblings = this.parentElement?.children || []
    return siblings[siblings.indexOf(this) - 1] || null
  }
  get firstElementChild() {
    return this.children[0] || null
  }
  getAttribute(name) {
    return name === 'data-livecell-key' ? this.key : null
  }
  append(...nodes) {
    for (const node of nodes) this.insertBefore(node, null)
    return this
  }
  insertBefore(node, before) {
    node.remove()
    node.parentElement = this
    const at = before ? this.children.indexOf(before) : -1
    this.children.splice(at < 0 ? this.children.length : at, 0, node)
  }
  remove() {
    if (!this.parentElement) return
    this.parentElement.children.splice(this.parentElement.children.indexOf(this), 1)
    this.parentElement = null
  }
  querySelectorAll(selector) {
    assert.equal(selector, '.kxed-notification[data-livecell-key]')
    return this.children.flatMap((child) => [...(child.key ? [child] : []), ...child.querySelectorAll(selector)])
  }
}

// 替身 morph 与 Alpine morph 对 key 的处理一致：子节点按新 HTML 的 key 顺序重排，缺的摘掉、新的创建，
// 留下的节点换成服务端属性；服务端 HTML 从不带 data-state，所以留下的节点 data-state 被清掉。
function notificationsPage(duration, keys = ['a', 'b']) {
  const root = new FakeNode()
  root.root = true
  const list = new FakeNode()
  const nodes = keys.map((key) => new FakeNode(`notification:${key}`))
  root.append(list.append(...nodes))
  globalThis.CustomEvent = class {}
  globalThis.getComputedStyle = () => ({ transitionDuration: duration })
  globalThis.window = {
    dispatchEvent: () => true,
    Alpine: {
      morph(_element, html) {
        const existing = new Map(list.children.map((node) => [node.key, node]))
        for (const node of list.children.splice(0)) node.parentElement = null
        for (const [, key] of html.matchAll(/data-livecell-key="([^"]+)"/g)) {
          const node = existing.get(key) || new FakeNode(key)
          delete node.dataset.state
          list.insertBefore(node, null)
        }
      },
    },
  }
  return { root, list, nodes, first: nodes[0], second: nodes[1] }
}

const only = (...keys) => `<div id="lc-livecell-notifications"><section>${keys.map((key) => `<div data-livecell-key="notification:${key}"></div>`).join('')}</section></div>`

test('a notification the server removed leaves in place first and is detached after its transition', () => {
  vi.useFakeTimers()
  try {
    const { root, list, first, second } = notificationsPage('0.2s, 0.2s')
    const hooks = new KxedHooks()
    hooks.morph('livecell-notifications', root, only('b'))
    assert.deepEqual(list.children, [first, second], 'put back in its own place')
    assert.equal(first.dataset.state, 'leaving')
    assert.equal(first.style.height, '0px')
    hooks.morph('livecell-notifications', root, only('b'))
    assert.deepEqual(list.children, [first, second], 'a second morph keeps one leaving copy')
    vi.advanceTimersByTime(199)
    assert.equal(first.isConnected, true)
    vi.advanceTimersByTime(1)
    assert.deepEqual(list.children, [second])
  } finally {
    vi.useRealTimers()
  }
})

test('without a transition the removed notification goes at once and a returning key is not removed later', () => {
  vi.useFakeTimers()
  try {
    const still = notificationsPage('0s')
    new KxedHooks().morph('livecell-notifications', still.root, only('b'))
    assert.deepEqual(still.list.children, [still.second])

    const back = notificationsPage('0.2s')
    const hooks = new KxedHooks()
    hooks.morph('livecell-notifications', back.root, only('b'))
    assert.equal(back.first.dataset.state, 'leaving')
    hooks.morph('livecell-notifications', back.root, only('a', 'b'))
    assert.equal(back.first.dataset.state, undefined)
    vi.advanceTimersByTime(200)
    assert.deepEqual(back.list.children, [back.first, back.second])
  } finally {
    vi.useRealTimers()
  }
})

test('leaving notifications keep their order and stay above a notification that took their place', () => {
  const arriving = notificationsPage('0.2s')
  new KxedHooks().morph('livecell-notifications', arriving.root, only('c', 'b'))
  assert.deepEqual(
    arriving.list.children.map((node) => node.key),
    ['notification:a', 'notification:c', 'notification:b'],
  )

  const run = notificationsPage('0.2s', ['a', 'b', 'd'])
  new KxedHooks().morph('livecell-notifications', run.root, only('d'))
  assert.deepEqual(run.list.children, run.nodes)
  assert.deepEqual(
    run.nodes.map((node) => node.dataset.state),
    ['leaving', 'leaving', undefined],
  )
})

test('other morph targets are not scanned for leaving notifications', () => {
  const { root, list, first, second } = notificationsPage('0.2s')
  new KxedHooks().morph('page-a', root, only('b'))
  assert.deepEqual(list.children, [second])
  assert.equal(first.dataset.state, undefined)
})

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

  new KxedHooks().morph('page-a', {}, '<main id="lc-page-b"></main>')

  const element = (attributes, id = '') => ({ id, getAttribute: (name) => attributes[name] || null })
  assert.equal(options.lookahead, true)
  assert.equal(options.key(element({ 'data-livecell-key': 'row:1', 'data-livecell-id': 'region' }, 'lc-region')), 'row:1')
  assert.equal(options.key(element({ 'data-livecell-id': 'page-a' }, 'lc-page-a')), 'page-a')
  assert.equal(options.key(element({}, 'control')), 'control')
  assert.equal(options.key(element({})), null)
})
