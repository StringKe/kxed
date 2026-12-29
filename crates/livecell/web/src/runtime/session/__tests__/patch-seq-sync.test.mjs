import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import { deferAlpine } from '#tests/alpine-boot'
import { BrowserEvent, FakeWebSocket, flush, settleFrames } from '#tests/remount-harness'

function createSyncHarness({ transport = 'post', revision = 0 } = {}) {
  const events = []
  const listeners = new Map()
  const httpRequests = []
  let appliedSeq = 0
  let domText = 'Count 0'
  let notificationText = '0'
  const root = {
    isConnected: true,
    dataset: {
      livecellEndpoint: '/_livecell',
      livecellConnection: 'conn-a',
      livecellPage: 'page-a',
      livecellId: 'page-a',
      livecellCommandTransport: transport,
      livecellCsrf: 'csrf-a',
      livecellRevision: String(revision),
      livecellGuard: 'app',
    },
    querySelector: () => null,
    querySelectorAll: () => [],
    addEventListener() {},
    removeEventListener() {},
    getAttribute: () => null,
    setAttribute() {},
  }
  const notifications = { isConnected: true, dataset: {}, setAttribute() {}, querySelectorAll: () => [] }
  FakeWebSocket.instances.length = 0
  globalThis.CustomEvent = BrowserEvent
  globalThis.WebSocket = FakeWebSocket
  globalThis.HTMLElement = class {}
  globalThis.HTMLInputElement = class {}
  globalThis.HTMLSelectElement = class {}
  globalThis.HTMLTextAreaElement = class {}
  globalThis.document = {
    readyState: 'complete',
    visibilityState: 'visible',
    activeElement: null,
    head: { querySelectorAll: () => [] },
    addEventListener() {},
    querySelector: (sel) => (sel === '[data-livecell-page]' ? root : null),
    querySelectorAll: () => [],
    getElementById: (id) => (id === 'lc-' + root.dataset.livecellId ? root : id === 'lc-livecell-notifications' ? notifications : null),
  }
  globalThis.requestAnimationFrame = (cb) => setTimeout(() => cb(0), 0)
  globalThis.cancelAnimationFrame = () => {}
  globalThis.fetch = (_url, init) => {
    if (!init?.body) {
      return Promise.resolve({ ok: true, json: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'], limits: { operations: 128, request_bytes: 65536, store_bytes: 262144 } }) })
    }
    const request = JSON.parse(init.body)
    return new Promise((resolve) => {
      httpRequests.push({ request, reply: (body) => resolve({ ok: true, status: 200, headers: { get: () => null }, json: async () => body }) })
    })
  }
  globalThis.window = {
    matchMedia: () => new EventTarget(),
    Alpine: { magic() {} },
    Kxed: {
      patchDomTree(target, html) {
        if (target === notifications) notificationText = html
        else if (target === root) {
          domText = html
          root.dataset.livecellId = root.dataset.livecellPage
        }
        return target
      },
    },
    location: { href: 'http://example.test/', origin: 'http://example.test', pathname: '/', search: '', assign() {} },
    history: { pushState() {} },
    addEventListener(type, fn) {
      const set = listeners.get(type) || new Set()
      set.add(fn)
      listeners.set(type, set)
    },
    removeEventListener(type, fn) {
      listeners.get(type)?.delete(fn)
    },
    dispatchEvent(event) {
      events.push(event)
      for (const fn of listeners.get(event.type) || []) fn(event)
      return true
    },
    setTimeout,
    clearTimeout,
    scrollX: 0,
    scrollY: 0,
    scrollTo() {},
  }
  globalThis.history = globalThis.window.history
  Object.defineProperty(globalThis, 'navigator', { value: { sendBeacon: () => true }, configurable: true })
  deferAlpine(globalThis.window, globalThis.document)
  const hooks = new KxedHooks()
  hooks.patchFrame = (_target, _element, frame) => {
    const fullSync = frame.ops.find((op) => 'FullSync' in op)
    if (fullSync) {
      domText = fullSync.FullSync.html
      appliedSeq = frame.next_seq
      return true
    }
    if (frame.base_seq !== appliedSeq) return false
    for (const op of frame.ops) if ('SetText' in op) domText = op.SetText.text
    appliedSeq = frame.next_seq
    return true
  }
  hooks.core('page.changed', () => {
    appliedSeq = 0
  })

  const session = new PageSession(hooks)
  session.start()
  return {
    root,
    hooks,
    events,
    httpRequests,
    get appliedSeq() {
      return appliedSeq
    },
    get domText() {
      return domText
    },
    get notificationText() {
      return notificationText
    },
  }
}

const wire = (page, revision, effects, extra = {}) => ({ version: 1, page, revision, assets: [], effects, ...extra })
const patch = (page, baseSeq, nextSeq, ops = []) => ({ kind: 'patch', target: page, frame: { base_seq: baseSeq, next_seq: nextSeq, templates: [], ops } })

test('overlapping same-field updates keep patch seq continuous so subsequent clicks update both button and notification', async () => {
  const h = createSyncHarness()
  let rev = 0
  let seq = 0
  let count = 0

  const respondNext = async () => {
    while (h.httpRequests.length === 0) await flush()
    const next = h.httpRequests.shift()
    rev += 1
    if (rev === 1) {
      next.reply(wire('page-a', rev, [{ kind: 'morph', target: 'page-a', html: 'Count 0' }], { event_id: next.request.event_id }))
    } else if (next.request.calls?.some((c) => c.method === 'increment')) {
      count += 1
      next.reply(wire('page-a', rev, [patch('page-a', seq, ++seq, [{ SetText: { slot: 0, text: `Count ${count}` } }]), { kind: 'morph', target: 'livecell-notifications', html: String(count) }], { event_id: next.request.event_id }))
    } else {
      next.reply(wire('page-a', rev, [patch('page-a', seq, ++seq, [])], { event_id: next.request.event_id }))
    }
    await settleFrames()
  }

  const send = () => window.$kxed.request.update('field:name', 'first', { transport: 'post' })
  const p1 = send()
  await respondNext()
  await p1

  // 复现报告第 2 节：Promise.all([send(), send()]) 产生 superseded 命令，随后再 send() 并连续点击两次按钮。
  const overlap = Promise.all([send(), send()])
  await respondNext()
  await respondNext()
  await overlap

  const p4 = send()
  await respondNext()
  await p4

  const click1 = window.$kxed.request.call('increment', [], { transport: 'post' })
  await respondNext()
  await click1
  assert.equal(h.domText, 'Count 1')
  assert.equal(h.notificationText, '1')
  assert.equal(h.appliedSeq, 4)

  const click2 = window.$kxed.request.call('increment', [], { transport: 'post' })
  await respondNext()
  await click2
  assert.equal(h.domText, 'Count 2')
  assert.equal(h.notificationText, '2')
  assert.equal(h.appliedSeq, 5)
  assert.equal(h.events.filter((e) => e.type === 'livecell:patch-desynced').length, 0)
  assert.equal(h.events.filter((e) => e.type === 'livecell:error').length, 0)
})

test('superseded non-empty patch frames apply sequentially while suppressing stale validation errors', async () => {
  const h = createSyncHarness()
  const p1 = window.$kxed.request.update('field:name', 'A', { transport: 'post' })
  const p2 = window.$kxed.request.update('field:name', 'B', { transport: 'post' })
  await flush()

  const req1 = h.httpRequests.shift()
  req1.reply(wire('page-a', 1, [patch('page-a', 0, 1, [{ SetText: { slot: 0, text: 'A' } }]), { kind: 'validation', errors: { name: ['too short'] } }], { event_id: req1.request.event_id }))
  await p1
  assert.equal(h.domText, 'A')
  assert.equal(h.appliedSeq, 1)
  assert.equal(h.events.filter((e) => e.type === 'livecell:validation').length, 0)

  await flush()
  const req2 = h.httpRequests.shift()
  req2.reply(wire('page-a', 2, [patch('page-a', 1, 2, [{ SetText: { slot: 0, text: 'B' } }])], { event_id: req2.request.event_id }))
  await p2
  assert.equal(h.domText, 'B')
  assert.equal(h.appliedSeq, 2)
  assert.equal(h.events.filter((e) => e.type === 'livecell:patch-desynced').length, 0)
})

test('duplicate command responses and duplicate push patch frames do not desync appliedSeq', async () => {
  const h = createSyncHarness({ transport: 'websocket' })
  const ws = FakeWebSocket.instances[0]
  ws.readyState = FakeWebSocket.OPEN
  ws.emit('open')
  ws.emit('message', { data: JSON.stringify(wire('page-a', 0, [], { event_id: ws.sent[0].event_id })) })
  await flush()

  const p1 = window.$kxed.request.update('field:name', 'first', { transport: 'websocket' })
  await flush()
  const cmdReply = JSON.stringify(wire('page-a', 1, [patch('page-a', 0, 1, [{ SetText: { slot: 0, text: 'first' } }])], { event_id: ws.sent[1].event_id }))
  ws.emit('message', { data: cmdReply })
  ws.emit('message', { data: cmdReply })
  await p1
  await flush()
  assert.equal(h.domText, 'first')
  assert.equal(h.appliedSeq, 1)

  const pushFrame = JSON.stringify(wire('page-a', 1, [patch('page-a', 1, 2, [{ SetText: { slot: 0, text: 'pushed' } }])]))
  ws.emit('message', { data: pushFrame })
  ws.emit('message', { data: pushFrame })
  await flush()
  assert.equal(h.domText, 'pushed')
  assert.equal(h.appliedSeq, 2)

  ws.emit('message', { data: JSON.stringify(wire('page-a', 1, [patch('page-a', 2, 3, [{ SetText: { slot: 0, text: 'pushed-2' } }])])) })
  await flush()
  assert.equal(h.domText, 'pushed-2')
  assert.equal(h.appliedSeq, 3)
  assert.equal(h.events.filter((e) => e.type === 'livecell:patch-desynced').length, 0)
})

test('disconnect fallback to POST and WS reconnect preserve continuous patch seq across superseded updates', async () => {
  const h = createSyncHarness({ transport: 'websocket' })
  const ws1 = FakeWebSocket.instances[0]
  ws1.readyState = FakeWebSocket.OPEN
  ws1.emit('open')
  ws1.emit('message', { data: JSON.stringify(wire('page-a', 0, [], { event_id: ws1.sent[0].event_id })) })
  await flush()

  const p1 = window.$kxed.request.update('field:name', 'v1')
  const p2 = window.$kxed.request.update('field:name', 'v2')
  await flush()
  assert.equal(ws1.sent[1].updates[0].value, 'v1')

  // WS 断线后 v1 回退 POST，随后 WS 重连但等待 POST 结算再握手。
  ws1.emit('close', { code: 1006, reason: '' })
  await flush()
  const post1 = h.httpRequests.shift()
  assert.equal(post1.request.event_id, ws1.sent[1].event_id)
  post1.reply(wire('page-a', 1, [patch('page-a', 0, 1, [{ SetText: { slot: 0, text: 'v1' } }])], { event_id: post1.request.event_id }))
  await p1
  assert.equal(h.domText, 'v1')
  assert.equal(h.appliedSeq, 1)

  await flush()
  const post2 = h.httpRequests.shift()
  assert.equal(post2.request.updates[0].value, 'v2')
  post2.reply(wire('page-a', 2, [patch('page-a', 1, 2, [{ SetText: { slot: 0, text: 'v2' } }])], { event_id: post2.request.event_id }))
  await p2
  assert.equal(h.domText, 'v2')
  assert.equal(h.appliedSeq, 2)
  assert.equal(h.events.filter((e) => e.type === 'livecell:patch-desynced').length, 0)
})

test('unexpected patch desync halts trailing notification morph, rejects sync report, and triggers remount recovery', async () => {
  const h = createSyncHarness({ revision: 1 })
  const received = []
  h.hooks.hook('message.received', (detail) => received.push(detail))

  const pending = window.$kxed.request.call('increment', [], { transport: 'post' })
  const rejected = assert.rejects(pending, /patch desynced/)
  await flush()

  const req = h.httpRequests.shift()
  req.reply(wire('page-a', 5, [patch('page-a', 3, 4, [{ SetText: { slot: 0, text: 'Count 1' } }]), { kind: 'morph', target: 'livecell-notifications', html: '1' }], { event_id: req.request.event_id }))
  await rejected
  await settleFrames()

  assert.equal(h.domText, 'Count 0')
  assert.equal(h.notificationText, '0')
  assert.equal(h.root.dataset.livecellRevision, '1')
  assert.equal(received.length, 0)
  assert.equal(h.events.filter((e) => e.type === 'livecell:patch-desynced').length, 1)

  // 自动触发 remount 恢复，换页后序号归零并可继续正常增量更新。
  const remountReq = h.httpRequests.find((entry) => entry.request.kind === 'remount')
  assert.ok(remountReq, 'patch desync must trigger reconcile remount')
  remountReq.reply(wire('page-b', 0, [{ kind: 'morph', target: 'page-a', html: 'Count 1' }], { event_id: remountReq.request.event_id, connection: 'conn-b', csrf: 'csrf-b' }))
  await settleFrames()
  assert.equal(h.root.dataset.livecellPage, 'page-b')
  assert.equal(h.domText, 'Count 1')
  assert.equal(h.appliedSeq, 0)

  const clickNext = window.$kxed.request.call('increment', [], { transport: 'post' })
  await flush()
  const req2 = h.httpRequests.pop()
  req2.reply(wire('page-b', 1, [patch('page-b', 0, 1, [{ SetText: { slot: 0, text: 'Count 2' } }]), { kind: 'morph', target: 'livecell-notifications', html: '2' }], { event_id: req2.request.event_id }))
  await clickNext
  await settleFrames()
  assert.equal(h.domText, 'Count 2')
  assert.equal(h.notificationText, '2')
  assert.equal(h.appliedSeq, 1)
})

test('#2.1 missing patch target or patchFrame exception halts notification morph, keeps seq/revision, and triggers reconcile', async () => {
  for (const mode of ['missing-target', 'exception']) {
    const h = createSyncHarness({ revision: 1 })
    const received = []
    h.hooks.hook('message.received', (detail) => received.push(detail))
    if (mode === 'missing-target') {
      const origGetById = globalThis.document.getElementById.bind(globalThis.document)
      globalThis.document.getElementById = (id) => (id === 'lc-page-a' ? null : origGetById(id))
    } else {
      h.hooks.patchFrame = () => {
        throw new Error('slot index out of bounds')
      }
    }

    const pending = window.$kxed.request.call('increment', [], { transport: 'post' })
    const rejected = assert.rejects(pending, /patch desynced/)
    await flush()
    const req = h.httpRequests.shift()
    req.reply(wire('page-a', 2, [patch('page-a', 0, 1, [{ SetText: { slot: 0, text: 'Count 1' } }]), { kind: 'morph', target: 'livecell-notifications', html: '1' }], { event_id: req.request.event_id }))
    await rejected
    await settleFrames()

    assert.equal(h.domText, 'Count 0')
    assert.equal(h.notificationText, '0')
    assert.equal(h.appliedSeq, 0)
    assert.equal(h.root.dataset.livecellRevision, '1')
    assert.equal(received.length, 0)
    assert.equal(h.events.filter((e) => e.type === 'livecell:patch-desynced').length, 1)
    assert.ok(
      h.httpRequests.some((entry) => entry.request.kind === 'remount'),
      `${mode} must trigger reconcile remount`,
    )
  }
})
