import type { KxedIslandContext } from '#runtime/behavior/contract'
import { expect, it } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { FakeEl, makeIslandNode, setupIslandHarness } from './island-dom'

interface Instance {
  token: string
  canvas: FakeEl
  updates: unknown[]
}

interface Step {
  step: string
  el?: HTMLElement
  payload?: unknown
  id?: string
  events?: readonly string[]
  token?: string
}

it('registerIsland 走完 mount、morph 更新保活、emit、unmount 的完整生命周期', async () => {
  const { island, script, mount } = makeIslandNode({
    id: 'sales-chart',
    kind: 'echarts',
    hash: 'h1',
    payload: '{"series":[10,20],"note":"\\u003c/script\\u003e"}',
    events: ['select_point'],
  })
  const env = setupIslandHarness([island])
  await new Promise((resolve) => setTimeout(resolve, 0))

  const log: Step[] = []
  let activeCtx: KxedIslandContext | null = null
  const dispose = window.$kxed.registerIsland<Instance>('echarts', {
    mount(el, payload, ctx) {
      log.push({ step: 'mount', el, payload, id: ctx.id, events: ctx.events })
      activeCtx = ctx
      const canvas = new FakeEl('canvas')
      el.append(fake<Node>(canvas))
      Object.assign(el, { _echartsInstance: { alive: true, payload } })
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

  expect(log.length).toBe(1)
  expect(log[0]?.step).toBe('mount')
  expect(log[0]?.el).toBe(mount)
  expect(log[0]?.payload).toStrictEqual({ series: [10, 20], note: '</script>' })
  expect(log[0]?.events).toStrictEqual(['select_point'])

  // 同 hash 的 morph 不触发 update，也不破坏挂载槽。
  env.morph((options) => {
    let skipped = false
    let skippedChildren = false
    defined(options.updating, 'updating 回调')(
      fake<Node>(mount),
      fake<Node>(new FakeEl('div', { 'data-livecell-ignore': '' })),
      () => (skipped = true),
      () => (skippedChildren = true),
    )
    expect(skipped).toBe(true)
    expect(skippedChildren).toBe(false)
  })
  expect(log.length).toBe(1)
  expect(mount.children.length).toBe(1)
  expect(mount._echartsInstance?.alive).toBe(true)

  // hash 变化的 morph 只调用 update 保活原实例，不重新 mount。
  env.morph(() => {
    island.setAttribute('data-livecell-island-hash', 'h2')
    script.textContent = '{"series":[30,40,50]}'
  })
  expect(log.length).toBe(2)
  expect(log[1]?.step).toBe('update')
  expect(log[1]?.token).toBe('inst-1')
  expect(log[1]?.payload).toStrictEqual({ series: [30, 40, 50] })
  expect(mount.children.length).toBe(1)

  // ctx.emit 回传声明过的事件，拒绝未声明的事件。
  // TypeScript 看不到回调里的赋值，会把变量收窄成 null。
  const ctx = defined(activeCtx as KxedIslandContext | null, '岛屿上下文')
  await expect(ctx.emit('forbidden_event', { x: 1 })).rejects.toThrow(/Undeclared Livecell island event/)
  await expect(ctx.emit('', {})).rejects.toThrow(/event name is required/)
  const pending = ctx.emit('select_point', { index: 2, value: 50 })
  const sent = defined(env.calls.at(-1), '回传帧')
  expect(sent.calls).toStrictEqual([{ method: 'select_point', params: [{ index: 2, value: 50 }], metadata: { island: 'sales-chart', kind: 'echarts' } }])
  env.socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: sent.event_id, revision: 1, returns: ['ok'], assets: [], effects: [] }) })
  expect((await pending).value).toBe('ok')

  // morph 移除节点后自动调用 unmount，且再次 morph 不会重复 unmount。
  env.morph(() => {
    island.remove()
  })
  expect(log.length).toBe(3)
  expect(log[2]?.step).toBe('unmount')
  expect(log[2]?.token).toBe('inst-1')
  expect(log[2]?.el).toBe(mount)
  env.morph(() => {})
  expect(log.length).toBe(3)

  dispose()
  expect(env.errors).toStrictEqual([])
})

it('岛屿处理动态插入、kind 切换、只忽略子节点、观察器移除与 dispose 清理', async () => {
  const env = setupIslandHarness([])
  await new Promise((resolve) => setTimeout(resolve, 0))

  const events: string[] = []
  const disposeA = window.$kxed.registerIsland('alpha', {
    mount(el, payload: { n: number }) {
      events.push(`alpha:mount:${payload.n}`)
      return { el, n: payload.n }
    },
    unmount(inst) {
      events.push(`alpha:unmount:${inst.n}`)
    },
  })
  const disposeB = window.$kxed.registerIsland('beta', {
    mount(_el, payload: { n: number }) {
      events.push(`beta:mount:${payload.n}`)
      return { n: payload.n }
    },
    unmount(inst) {
      events.push(`beta:unmount:${inst.n}`)
    },
  })

  // 先注册 driver，再经 morph 动态插入节点。
  const first = makeIslandNode({ id: 'dyn', kind: 'alpha', hash: 'h1', payload: '{"n":1}', ignoreValue: 'children' })
  env.morph((options) => {
    env.root.append(first.island)
    let skipped = false
    let skippedChildren = false
    defined(options.updating, 'updating 回调')(
      fake<Node>(first.mount),
      fake<Node>(new FakeEl('div', { 'data-livecell-ignore': 'children' })),
      () => (skipped = true),
      () => (skippedChildren = true),
    )
    expect(skipped).toBe(false)
    expect(skippedChildren).toBe(true)
  })
  expect(events).toStrictEqual(['alpha:mount:1'])

  // 无 update 的 driver 在 hash 变化时安全降级为 unmount + mount。
  env.morph(() => {
    first.island.setAttribute('data-livecell-island-hash', 'h2')
    first.script.textContent = '{"n":2}'
  })
  expect(events).toStrictEqual(['alpha:mount:1', 'alpha:unmount:1', 'alpha:mount:2'])

  // 同节点切换 kind 时卸载旧 driver 并挂载新 driver。
  env.morph(() => {
    first.island.setAttribute('data-livecell-island-kind', 'beta')
    first.island.setAttribute('data-livecell-island-hash', 'h3')
    first.script.textContent = '{"n":3}'
  })
  expect(events).toStrictEqual(['alpha:mount:1', 'alpha:unmount:1', 'alpha:mount:2', 'alpha:unmount:2', 'beta:mount:3'])

  // 外部直接摘除节点时经 MutationObserver 自动 unmount，且活跃数归零后断开观察器。
  const observer = defined(env.observerCallbacks.at(-1), '移除观察器')
  expect(observer.connected).toBe(true)
  first.island.remove()
  observer.triggerRemoved([first.island])
  expect(events).toStrictEqual(['alpha:mount:1', 'alpha:unmount:1', 'alpha:mount:2', 'alpha:unmount:2', 'beta:mount:3', 'beta:unmount:3'])
  expect(observer.connected).toBe(false)

  // 再挂一个节点后测试异常隔离与 pagehide 卸载。
  const second = makeIslandNode({ id: 'bad', kind: 'alpha', hash: 'h1', payload: '{bad json' })
  const third = makeIslandNode({ id: 'ok', kind: 'beta', hash: 'h1', payload: '{"n":9}' })
  env.morph(() => {
    env.root.append(second.island, third.island)
  })
  expect(env.errors.length).toBe(1)
  expect(events.at(-1)).toBe('beta:mount:9')

  defined(env.windowListeners.get('pagehide'), 'pagehide 监听器')()
  expect(events.at(-1)).toBe('beta:unmount:9')
  disposeA()
  disposeB()
})
