import { expect, it } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { PageSession } from '#runtime/session/page-session'
import { createSseClient } from '#sdk'
import { KxedHooks } from '#runtime/behavior/hooks'
import { bootBrowser, FakeWebSocket, flush, makeRoot, manualTimers, remountResponse } from '#tests/remount-harness'

it('SSE 重连仅在稳定连接收到有效事件或心跳后重置退避', async () => {
  const plans: { age: number; chunk: string }[] = []
  for (const chunk of ['', 'data: rejected\n\n', 'data: ready\n\n', ': ping\r\n\r\n']) {
    for (const age of [0, 999, 1000, 1001]) {
      plans.push({ age, chunk }, { age: 1, chunk: '' })
    }
  }
  const encoder = new TextEncoder()
  let clock = 0
  let connection = 0
  let timer: { callback: () => void; delay?: number } | null | undefined
  const client = createSseClient({
    url: '/stream',
    retry: { baseDelayMs: 250, maxDelayMs: 30000, jitter: () => 1 },
    minStableMs: 1000,
    now: () => clock,
    isHealthyEvent: (event) => event.data === 'ready',
    setTimeout: ((callback: () => void, delay?: number) => {
      timer = { callback, delay }
      return connection
    }) as typeof setTimeout,
    clearTimeout() {
      timer = null
    },
    fetch: async () => {
      const { age, chunk } = plans[connection++]
      const body = new ReadableStream(
        {
          pull(controller) {
            clock += age
            if (chunk) controller.enqueue(encoder.encode(chunk))
            controller.close()
          },
        },
        { highWaterMark: 0 },
      )
      return fake<Response>({ ok: true, status: 200, body })
    },
  })
  try {
    let delay = 250
    client.connect()
    for (const [i, { age, chunk }] of plans.entries()) {
      await flush()
      if (age >= 1000 && (chunk.startsWith(':') || chunk.includes('ready'))) delay = 250
      expect(connection).toBe(i + 1)
      expect(timer?.delay, JSON.stringify({ i, age, chunk })).toBe(delay)
      delay = Math.min(delay * 2, 30000)
      if (i + 1 < plans.length) defined(timer, '重连定时器').callback()
    }
  } finally {
    client.close()
  }
})

function start(transport: string) {
  const root = makeRoot('{}', [])
  root.dataset.livecellCommandTransport = transport
  root.dataset.livecellRevision = '0'
  const browser = bootBrowser(root)
  const timers = manualTimers()
  const hooks = new KxedHooks()
  const applied: unknown[] = []
  hooks.patchFrame = (_target, _element, frame) => {
    applied.push(frame)
    return true
  }
  new PageSession(hooks).start()
  return { ...browser, applied, timers }
}

function response(revision: number, base: number, ops: object[], eventId?: string, stale = false) {
  const frame = { base_seq: base, next_seq: (base + 1) >>> 0, templates: [], ops }
  const effects: { kind: string; target?: string; frame?: typeof frame; errors?: Record<string, string[]> }[] = [{ kind: 'patch', target: 'page-a', frame }]
  if (stale) effects.push({ kind: 'validation', errors: { name: ['old'] } })
  return { version: 1, page: 'page-a', revision, assets: [], effects, ...(eventId ? { event_id: eventId } : {}) }
}

it('同字段的旧命令保留空帧和非空帧的序号，过期校验结果不会重放', async () => {
  const { applied, events, httpRequests } = start('post')
  const expected: unknown[] = []
  for (let round = 0; round < 12; round++) {
    const update = (value: string) => window.$kxed.request.update('field:name', value, { transport: 'post' })
    const pair = [update(`old${round}`), update(`new${round}`)]
    for (const [position, pending] of pair.entries()) {
      await flush()
      const { request, resolve } = defined(httpRequests.shift(), '命令请求')
      const seq = expected.length
      const ops = round & (1 << position) ? [] : [{ SetText: { slot: 0, text: request.updates[0]?.value } }]
      const reply = response(seq + 1, seq, ops, request.event_id, position === 0)
      expected.push(reply.effects[0]?.frame)
      resolve({ ok: true, status: 200, headers: new Headers(), json: async () => reply })
      await pending
      expect(applied).toStrictEqual(expected)
    }
  }
  expect(events.filter((e) => ['livecell:validation', 'livecell:error', 'livecell:patch-desynced'].includes(e.type))).toStrictEqual([])
})

it('重连同步后重复推送不重复执行，跨过 32 位序号上限仍连续', async () => {
  for (const base of [0, 0x7ffffffd, 0xfffffffd]) {
    const { events, applied, timers } = start('websocket')
    const initial = FakeWebSocket.instances[0]
    initial.readyState = FakeWebSocket.OPEN
    initial.emit('open')
    initial.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', revision: 0, event_id: initial.sent[0]?.event_id, assets: [], effects: [] }) })
    await flush()
    initial.emit('close', { code: 1006 })
    timers.fire(125)
    const socket = FakeWebSocket.instances[1]
    socket.readyState = FakeWebSocket.OPEN
    socket.emit('open')
    const send = (wire: object | undefined) => socket.emit('message', { data: JSON.stringify(wire) })
    const first = response(0, base, [{ FullSync: { html: '<p>initial</p>' } }], socket.sent[0]?.event_id)
    send(first)
    await flush()
    const expected = [first.effects[0]?.frame]
    const history: ReturnType<typeof response>[] = []
    for (let step = 1; step <= 12; step++) {
      const wire = response(0, (base + step) >>> 0, [{ SetText: { slot: 0, text: String(step) } }])
      expected.push(wire.effects[0]?.frame)
      history.push(wire)
      send(wire)
      for (let copy = 0; copy <= step % 4; copy++) send(history[(step - 1 - copy + step) % step])
      await flush()
      expect(applied, `base=${base} step=${step}`).toStrictEqual(expected)
    }
    expect(events.filter((e) => ['livecell:error', 'livecell:patch-desynced'].includes(e.type))).toStrictEqual([])
  }
})

it('重挂只修复唯一外层渲染区，嵌套同名子区不抢占目标', async () => {
  for (let count = 0; count <= 3; count++) {
    for (let depth = 0; depth <= 3; depth++) {
      const root = makeRoot('{}', [])
      delete root.dataset.livecellId
      const nodes: { owner: number; level: number; id?: string; dataset: Record<string, string>; closest: () => object; contains: (node: { owner: number; level: number }) => boolean }[] = []
      for (let owner = 0; owner < count; owner++) {
        for (let level = 0; level <= depth; level++) {
          nodes.push({ owner, level, dataset: { livecellId: 'page-a' }, closest: () => root, contains: (node) => node.owner === owner && node.level > level })
        }
      }
      root.querySelectorAll = (selector) => (selector === '[data-livecell-id]' ? nodes : [])
      const { httpRequests, morphs } = bootBrowser(root)
      manualTimers()
      Object.assign(document, { getElementById: (id: string) => nodes.find((node) => node.id === id) ?? null })
      const session = new PageSession(new KxedHooks())
      session.start()
      const settled = session.remount()
      await flush()
      const post = defined(
        httpRequests.find((entry) => entry.request.kind === 'remount'),
        '重挂请求',
      )
      post.resolve(remountResponse(post.request))
      expect(await settled, JSON.stringify({ count, depth })).toBe(count === 1)
      expect(root.dataset.livecellPage).toBe(count === 1 ? 'page-b' : 'page-a')
      expect(root.dataset.livecellConnection).toBe(count === 1 ? 'connection-b' : 'connection-a')
      expect(nodes.filter((node) => node.id === 'lc-page-a')).toStrictEqual(count === 1 ? [nodes[0]] : [])
      expect(morphs.map((morph) => morph.target)).toStrictEqual(count === 1 ? [nodes[0]] : [])
    }
  }
})
