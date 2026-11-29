import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { FakeEl, makeIslandNode, setupIslandHarness } from './support/island-dom.mjs'

test('registerIsland runs full mount -> morph update keepalive -> emit -> unmount lifecycle', async () => {
  const { island, script, mount } = makeIslandNode({
    id: 'sales-chart',
    kind: 'echarts',
    hash: 'h1',
    payload: '{"series":[10,20],"note":"\\u003c/script\\u003e"}',
    events: ['select_point'],
  })
  const env = setupIslandHarness([island])
  await new Promise((resolve) => setTimeout(resolve, 0))

  const log = []
  let activeCtx = null
  const dispose = window.$kxed.registerIsland('echarts', {
    mount(el, payload, ctx) {
      log.push({ step: 'mount', el, payload, id: ctx.id, events: ctx.events })
      activeCtx = ctx
      const canvas = new FakeEl('canvas')
      el.append(canvas)
      el._echartsInstance = { alive: true, payload }
      return { token: 'inst-1', canvas, updates: [] }
    },
    update(instance, payload, ctx) {
      log.push({ step: 'update', token: instance.token, payload, id: ctx.id })
      instance.updates.push(payload)
      activeCtx = ctx
    },
    unmount(instance, el) {
      log.push({ step: 'unmount', token: instance.token, el })
    },
  })

  assert.equal(log.length, 1)
  assert.equal(log[0].step, 'mount')
  assert.equal(log[0].el, mount)
  assert.deepEqual(log[0].payload, { series: [10, 20], note: '</script>' })
  assert.deepEqual(log[0].events, ['select_point'])

  // 同 hash 的 morph 不触发 update，也不破坏挂载槽。
  env.hooks.morph('page-a', env.root, (_target, options) => {
    let skipped = false
    let skippedChildren = false
    options.updating(
      mount,
      new FakeEl('div', { 'data-livecell-ignore': '' }),
      () => {},
      () => (skipped = true),
      () => (skippedChildren = true),
    )
    assert.equal(skipped, true)
    assert.equal(skippedChildren, false)
  })
  assert.equal(log.length, 1)
  assert.equal(mount.children.length, 1)
  assert.equal(mount._echartsInstance.alive, true)

  // hash 变化的 morph 只调用 update 保活原实例，不重新 mount。
  env.hooks.morph('page-a', env.root, () => {
    island.setAttribute('data-livecell-island-hash', 'h2')
    script.textContent = '{"series":[30,40,50]}'
  })
  assert.equal(log.length, 2)
  assert.equal(log[1].step, 'update')
  assert.equal(log[1].token, 'inst-1')
  assert.deepEqual(log[1].payload, { series: [30, 40, 50] })
  assert.equal(mount.children.length, 1)

  // ctx.emit 回传声明过的事件，拒绝未声明的事件。
  await assert.rejects(activeCtx.emit('forbidden_event', { x: 1 }), /Undeclared Livecell island event/)
  await assert.rejects(activeCtx.emit('', {}), /event name is required/)
  const pending = activeCtx.emit('select_point', { index: 2, value: 50 })
  const sent = env.calls.at(-1)
  assert.deepEqual(sent.calls, [{ method: 'select_point', params: [{ index: 2, value: 50 }], metadata: { island: 'sales-chart', kind: 'echarts' } }])
  env.socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: sent.event_id, revision: 1, returns: ['ok'], assets: [], effects: [] }) })
  assert.equal((await pending).value, 'ok')

  // morph 移除节点后自动调用 unmount，且再次 morph 不会重复 unmount。
  env.hooks.morph('page-a', env.root, () => {
    island.remove()
  })
  assert.equal(log.length, 3)
  assert.equal(log[2].step, 'unmount')
  assert.equal(log[2].token, 'inst-1')
  assert.equal(log[2].el, mount)
  env.hooks.morph('page-a', env.root, () => {})
  assert.equal(log.length, 3)

  dispose()
  assert.deepEqual(env.errors, [])
})

test('island handles dynamic insert, kind switch, children-only ignore, observer removal and dispose cleanup', async () => {
  const env = setupIslandHarness([])
  await new Promise((resolve) => setTimeout(resolve, 0))

  const events = []
  const disposeA = window.$kxed.registerIsland('alpha', {
    mount(el, payload) {
      events.push(`alpha:mount:${payload.n}`)
      return { el, n: payload.n }
    },
    unmount(inst) {
      events.push(`alpha:unmount:${inst.n}`)
    },
  })
  const disposeB = window.$kxed.registerIsland('beta', {
    mount(_el, payload) {
      events.push(`beta:mount:${payload.n}`)
      return { n: payload.n }
    },
    unmount(inst) {
      events.push(`beta:unmount:${inst.n}`)
    },
  })

  // 先注册 driver，再经 morph 动态插入节点。
  const first = makeIslandNode({ id: 'dyn', kind: 'alpha', hash: 'h1', payload: '{"n":1}', ignoreValue: 'children' })
  env.hooks.morph('page-a', env.root, (_target, options) => {
    env.root.append(first.island)
    let skipped = false
    let skippedChildren = false
    options.updating(
      first.mount,
      new FakeEl('div', { 'data-livecell-ignore': 'children' }),
      () => {},
      () => (skipped = true),
      () => (skippedChildren = true),
    )
    assert.equal(skipped, false)
    assert.equal(skippedChildren, true)
  })
  assert.deepEqual(events, ['alpha:mount:1'])

  // 无 update 的 driver 在 hash 变化时安全降级为 unmount + mount。
  env.hooks.morph('page-a', env.root, () => {
    first.island.setAttribute('data-livecell-island-hash', 'h2')
    first.script.textContent = '{"n":2}'
  })
  assert.deepEqual(events, ['alpha:mount:1', 'alpha:unmount:1', 'alpha:mount:2'])

  // 同节点切换 kind 时卸载旧 driver 并挂载新 driver。
  env.hooks.morph('page-a', env.root, () => {
    first.island.setAttribute('data-livecell-island-kind', 'beta')
    first.island.setAttribute('data-livecell-island-hash', 'h3')
    first.script.textContent = '{"n":3}'
  })
  assert.deepEqual(events, ['alpha:mount:1', 'alpha:unmount:1', 'alpha:mount:2', 'alpha:unmount:2', 'beta:mount:3'])

  // 外部直接摘除节点时经 MutationObserver 自动 unmount，且活跃数归零后断开观察器。
  const observer = env.observerCallbacks.at(-1)
  assert.equal(observer.connected, true)
  first.island.remove()
  observer.triggerRemoved([first.island])
  assert.deepEqual(events, ['alpha:mount:1', 'alpha:unmount:1', 'alpha:mount:2', 'alpha:unmount:2', 'beta:mount:3', 'beta:unmount:3'])
  assert.equal(observer.connected, false)

  // 再挂一个节点后测试异常隔离与 pagehide 卸载。
  const second = makeIslandNode({ id: 'bad', kind: 'alpha', hash: 'h1', payload: '{bad json' })
  const third = makeIslandNode({ id: 'ok', kind: 'beta', hash: 'h1', payload: '{"n":9}' })
  env.hooks.morph('page-a', env.root, () => {
    env.root.append(second.island, third.island)
  })
  assert.equal(env.errors.length, 1)
  assert.equal(events.at(-1), 'beta:mount:9')

  env.windowListeners.get('pagehide')()
  assert.equal(events.at(-1), 'beta:unmount:9')
  disposeA()
  disposeB()
})
