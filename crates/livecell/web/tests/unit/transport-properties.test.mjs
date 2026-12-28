import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../../src/client/page-session.ts'
import { createSseClient } from '../../src/clients/index.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { bootBrowser, FakeWebSocket, flush, makeRoot, manualTimers, remountResponse } from './support/remount-harness.mjs'

test('SSE 重连仅在稳定连接收到有效事件或心跳后重置退避', async () => {
  const plans = []
  for (const chunk of ['', 'data: rejected\n\n', 'data: ready\n\n', ': ping\r\n\r\n']) {
    for (const age of [0, 999, 1000, 1001]) {
      plans.push({ age, chunk }, { age: 1, chunk: '' })
    }
  }
  const encoder = new TextEncoder()
  let clock = 0
  let connection = 0
  let timer
  const client = createSseClient({
    url: '/stream',
    retry: { baseDelayMs: 250, maxDelayMs: 30000, jitter: () => 1 },
    minStableMs: 1000,
    now: () => clock,
    isHealthyEvent: (event) => event.data === 'ready',
    setTimeout(callback, delay) {
      timer = { callback, delay }
      return connection
    },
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
      return { ok: true, status: 200, body }
    },
  })
  try {
    let delay = 250
    client.connect()
    for (const [i, { age, chunk }] of plans.entries()) {
      await flush()
      if (age >= 1000 && (chunk.startsWith(':') || chunk.includes('ready'))) delay = 250
      assert.equal(connection, i + 1)
      assert.equal(timer?.delay, delay, JSON.stringify({ i, age, chunk }))
      delay = Math.min(delay * 2, 30000)
      if (i + 1 < plans.length) timer.callback()
    }
  } finally {
    client.close()
  }
})

function start(transport) {
  const root = makeRoot('{}', [])
  root.dataset.livecellCommandTransport = transport
  root.dataset.livecellRevision = '0'
  const browser = bootBrowser(root)
  const timers = manualTimers()
  const hooks = new KxedHooks()
  const applied = []
  hooks.patchFrame = (_target, _element, frame) => {
    applied.push(frame)
    return true
  }
  new PageSession(hooks).start()
  return { ...browser, applied, timers }
}

function response(revision, base, ops, eventId, stale = false) {
  const frame = { base_seq: base, next_seq: (base + 1) >>> 0, templates: [], ops }
  const effects = [{ kind: 'patch', target: 'page-a', frame }]
  if (stale) effects.push({ kind: 'validation', errors: { name: ['old'] } })
  return { version: 1, page: 'page-a', revision, assets: [], effects, ...(eventId ? { event_id: eventId } : {}) }
}

test('同字段的旧命令保留空帧和非空帧的序号，过期校验结果不会重放', async () => {
  const { applied, events, httpRequests } = start('post')
  const expected = []
  for (let round = 0; round < 12; round++) {
    const update = (value) => window.$kxed.request.update('field:name', value, { transport: 'post' })
    const pair = [update(`old${round}`), update(`new${round}`)]
    for (const [position, pending] of pair.entries()) {
      await flush()
      const { request, resolve } = httpRequests.shift()
      const seq = expected.length
      const ops = round & (1 << position) ? [] : [{ SetText: { slot: 0, text: request.updates[0].value } }]
      const reply = response(seq + 1, seq, ops, request.event_id, position === 0)
      expected.push(reply.effects[0].frame)
      resolve({ ok: true, status: 200, headers: new Headers(), json: async () => reply })
      await pending
      assert.deepEqual(applied, expected)
    }
  }
  assert.deepEqual(
    events.filter((e) => ['livecell:validation', 'livecell:error', 'livecell:patch-desynced'].includes(e.type)),
    [],
  )
})

test('重连同步后重复推送不重复执行，跨过 32 位序号上限仍连续', async () => {
  for (const base of [0, 0x7ffffffd, 0xfffffffd]) {
    const { events, applied, timers } = start('websocket')
    const initial = FakeWebSocket.instances[0]
    initial.readyState = FakeWebSocket.OPEN
    initial.emit('open')
    initial.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', revision: 0, event_id: initial.sent[0].event_id, assets: [], effects: [] }) })
    await flush()
    initial.emit('close', { code: 1006 })
    timers.fire(125)
    const socket = FakeWebSocket.instances[1]
    socket.readyState = FakeWebSocket.OPEN
    socket.emit('open')
    const send = (wire) => socket.emit('message', { data: JSON.stringify(wire) })
    const first = response(0, base, [{ FullSync: { html: '<p>initial</p>' } }], socket.sent[0].event_id)
    send(first)
    await flush()
    const expected = [first.effects[0].frame]
    const history = []
    for (let step = 1; step <= 12; step++) {
      const wire = response(0, (base + step) >>> 0, [{ SetText: { slot: 0, text: String(step) } }])
      expected.push(wire.effects[0].frame)
      history.push(wire)
      send(wire)
      for (let copy = 0; copy <= step % 4; copy++) send(history[(step - 1 - copy + step) % step])
      await flush()
      assert.deepEqual(applied, expected, `base=${base} step=${step}`)
    }
    assert.deepEqual(
      events.filter((e) => ['livecell:error', 'livecell:patch-desynced'].includes(e.type)),
      [],
    )
  }
})

test('重挂只修复唯一外层渲染区，嵌套同名子区不抢占目标', async () => {
  for (let count = 0; count <= 3; count++) {
    for (let depth = 0; depth <= 3; depth++) {
      const root = makeRoot('{}', [])
      delete root.dataset.livecellId
      const nodes = []
      for (let owner = 0; owner < count; owner++) {
        for (let level = 0; level <= depth; level++) {
          nodes.push({ owner, level, dataset: { livecellId: 'page-a' }, closest: () => root, contains: (node) => node.owner === owner && node.level > level })
        }
      }
      root.querySelectorAll = (selector) => (selector === '[data-livecell-id]' ? nodes : [])
      const { httpRequests, morphs } = bootBrowser(root)
      manualTimers()
      document.getElementById = (id) => nodes.find((node) => node.id === id) ?? null
      const session = new PageSession(new KxedHooks())
      session.start()
      const settled = session.remount()
      await flush()
      const post = httpRequests.find((entry) => entry.request.kind === 'remount')
      post.resolve(remountResponse(post.request))
      assert.equal(await settled, count === 1, JSON.stringify({ count, depth }))
      assert.equal(root.dataset.livecellPage, count === 1 ? 'page-b' : 'page-a')
      assert.equal(root.dataset.livecellConnection, count === 1 ? 'connection-b' : 'connection-a')
      assert.deepEqual(
        nodes.filter((node) => node.id === 'lc-page-a'),
        count === 1 ? [nodes[0]] : [],
      )
      assert.deepEqual(
        morphs.map((morph) => morph.target),
        count === 1 ? [nodes[0]] : [],
      )
    }
  }
})
