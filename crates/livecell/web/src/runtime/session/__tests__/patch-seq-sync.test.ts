import { expect, it, vi } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import type { WireMessage, WirePatchOp } from '#runtime/protocol/index'
import { deferAlpine } from '#tests/alpine-boot'
import { defined } from '#tests/defined'
import { BrowserEvent, FakeWebSocket, flush, settleFrames } from '#tests/remount-harness'

const nth = <T>(items: T[], index: number) => defined(items.at(index), `第 ${index} 项`)

function createSyncHarness({ transport = 'post', revision = 0 } = {}) {
  const events: BrowserEvent[] = []
  const listeners = new Map<string, Set<(event: BrowserEvent) => void>>()
  const httpRequests: { request: WireMessage; reply: (body: object) => void }[] = []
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
  vi.stubGlobal('CustomEvent', BrowserEvent)
  vi.stubGlobal('WebSocket', FakeWebSocket)
  vi.stubGlobal('HTMLElement', class {})
  vi.stubGlobal('HTMLInputElement', class {})
  vi.stubGlobal('HTMLSelectElement', class {})
  vi.stubGlobal('HTMLTextAreaElement', class {})
  vi.stubGlobal('document', {
    readyState: 'complete',
    visibilityState: 'visible',
    activeElement: null,
    head: { querySelectorAll: () => [] },
    addEventListener() {},
    querySelector: (sel: string) => (sel === '[data-livecell-page]' ? root : null),
    querySelectorAll: () => [],
    getElementById: (id: string) => (id === 'lc-' + root.dataset.livecellId ? root : id === 'lc-livecell-notifications' ? notifications : null),
  })
  vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => setTimeout(() => cb(0), 0))
  vi.stubGlobal('cancelAnimationFrame', () => {})
  vi.stubGlobal('fetch', (_url: string, init?: { body?: string }) => {
    if (!init?.body) {
      return Promise.resolve({ ok: true, json: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'], limits: { operations: 128, request_bytes: 65536, store_bytes: 262144 } }) })
    }
    const request = JSON.parse(init.body) as WireMessage
    return new Promise<object>((resolve) => {
      httpRequests.push({ request, reply: (body) => resolve({ ok: true, status: 200, headers: { get: () => null }, json: async () => body }) })
    })
  })
  vi.stubGlobal('window', {
    matchMedia: () => new EventTarget(),
    Alpine: { magic() {} },
    Kxed: {
      patchDomTree(target: unknown, html: string) {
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
    addEventListener(type: string, fn: (event: BrowserEvent) => void) {
      const set = listeners.get(type) ?? new Set()
      set.add(fn)
      listeners.set(type, set)
    },
    removeEventListener(type: string, fn: (event: BrowserEvent) => void) {
      listeners.get(type)?.delete(fn)
    },
    dispatchEvent(event: BrowserEvent) {
      events.push(event)
      for (const fn of listeners.get(event.type) ?? []) fn(event)
      return true
    },
    setTimeout,
    clearTimeout,
    scrollX: 0,
    scrollY: 0,
    scrollTo() {},
  })
  vi.stubGlobal('history', window.history)
  vi.stubGlobal('navigator', { sendBeacon: () => true })
  deferAlpine(window, document)
  const hooks = new KxedHooks()
  hooks.patchFrame = (_target, _element, frame) => {
    const fullSync = frame.ops.find((op: WirePatchOp) => 'FullSync' in op)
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

const wire = (page: string, revision: number, effects: object[], extra: object = {}) => ({ version: 1, page, revision, assets: [], effects, ...extra })
const patch = (page: string, baseSeq: number, nextSeq: number, ops: object[] = []) => ({ kind: 'patch', target: page, frame: { base_seq: baseSeq, next_seq: nextSeq, templates: [], ops } })

it('同一字段的更新重叠时补丁序号保持连续，之后点击仍能更新按钮与通知', async () => {
  const h = createSyncHarness()
  let rev = 0
  let seq = 0
  let count = 0

  const respondNext = async () => {
    while (h.httpRequests.length === 0) await flush()
    const next = defined(h.httpRequests.shift(), '下一个请求')
    rev += 1
    if (rev === 1) {
      next.reply(wire('page-a', rev, [{ kind: 'morph', target: 'page-a', html: 'Count 0' }], { event_id: next.request.event_id }))
    } else if (next.request.calls.some((c) => c.method === 'increment')) {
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
  expect(h.domText).toBe('Count 1')
  expect(h.notificationText).toBe('1')
  expect(h.appliedSeq).toBe(4)

  const click2 = window.$kxed.request.call('increment', [], { transport: 'post' })
  await respondNext()
  await click2
  expect(h.domText).toBe('Count 2')
  expect(h.notificationText).toBe('2')
  expect(h.appliedSeq).toBe(5)
  expect(h.events.filter((e) => e.type === 'livecell:patch-desynced').length).toBe(0)
  expect(h.events.filter((e) => e.type === 'livecell:error').length).toBe(0)
})

it('过期命令带的非空补丁帧照常按序应用，过期的校验错误被抑制', async () => {
  const h = createSyncHarness()
  const p1 = window.$kxed.request.update('field:name', 'A', { transport: 'post' })
  const p2 = window.$kxed.request.update('field:name', 'B', { transport: 'post' })
  await flush()

  const req1 = defined(h.httpRequests.shift(), '第一个请求')
  req1.reply(wire('page-a', 1, [patch('page-a', 0, 1, [{ SetText: { slot: 0, text: 'A' } }]), { kind: 'validation', errors: { name: ['too short'] } }], { event_id: req1.request.event_id }))
  await p1
  expect(h.domText).toBe('A')
  expect(h.appliedSeq).toBe(1)
  expect(h.events.filter((e) => e.type === 'livecell:validation').length).toBe(0)

  await flush()
  const req2 = defined(h.httpRequests.shift(), '第二个请求')
  req2.reply(wire('page-a', 2, [patch('page-a', 1, 2, [{ SetText: { slot: 0, text: 'B' } }])], { event_id: req2.request.event_id }))
  await p2
  expect(h.domText).toBe('B')
  expect(h.appliedSeq).toBe(2)
  expect(h.events.filter((e) => e.type === 'livecell:patch-desynced').length).toBe(0)
})

it('重复的命令响应与重复推送的补丁帧不会让 appliedSeq 失步', async () => {
  const h = createSyncHarness({ transport: 'websocket' })
  const ws = nth(FakeWebSocket.instances, 0)
  ws.readyState = FakeWebSocket.OPEN
  ws.emit('open')
  ws.emit('message', { data: JSON.stringify(wire('page-a', 0, [], { event_id: nth(ws.sent, 0).event_id })) })
  await flush()

  const p1 = window.$kxed.request.update('field:name', 'first', { transport: 'websocket' })
  await flush()
  const cmdReply = JSON.stringify(wire('page-a', 1, [patch('page-a', 0, 1, [{ SetText: { slot: 0, text: 'first' } }])], { event_id: nth(ws.sent, 1).event_id }))
  ws.emit('message', { data: cmdReply })
  ws.emit('message', { data: cmdReply })
  await p1
  await flush()
  expect(h.domText).toBe('first')
  expect(h.appliedSeq).toBe(1)

  const pushFrame = JSON.stringify(wire('page-a', 1, [patch('page-a', 1, 2, [{ SetText: { slot: 0, text: 'pushed' } }])]))
  ws.emit('message', { data: pushFrame })
  ws.emit('message', { data: pushFrame })
  await flush()
  expect(h.domText).toBe('pushed')
  expect(h.appliedSeq).toBe(2)

  ws.emit('message', { data: JSON.stringify(wire('page-a', 1, [patch('page-a', 2, 3, [{ SetText: { slot: 0, text: 'pushed-2' } }])])) })
  await flush()
  expect(h.domText).toBe('pushed-2')
  expect(h.appliedSeq).toBe(3)
  expect(h.events.filter((e) => e.type === 'livecell:patch-desynced').length).toBe(0)
})

it('断线回退到 POST 再重连 WS 时，过期的更新之间补丁序号仍然连续', async () => {
  const h = createSyncHarness({ transport: 'websocket' })
  const ws1 = nth(FakeWebSocket.instances, 0)
  ws1.readyState = FakeWebSocket.OPEN
  ws1.emit('open')
  ws1.emit('message', { data: JSON.stringify(wire('page-a', 0, [], { event_id: nth(ws1.sent, 0).event_id })) })
  await flush()

  const p1 = window.$kxed.request.update('field:name', 'v1')
  const p2 = window.$kxed.request.update('field:name', 'v2')
  await flush()
  expect(ws1.sent[1]?.updates[0]?.value).toBe('v1')

  // WS 断线后 v1 回退 POST，随后 WS 重连但等待 POST 结算再握手。
  ws1.emit('close', { code: 1006, reason: '' })
  await flush()
  const post1 = defined(h.httpRequests.shift(), 'v1 的 POST')
  expect(post1.request.event_id).toBe(nth(ws1.sent, 1).event_id)
  post1.reply(wire('page-a', 1, [patch('page-a', 0, 1, [{ SetText: { slot: 0, text: 'v1' } }])], { event_id: post1.request.event_id }))
  await p1
  expect(h.domText).toBe('v1')
  expect(h.appliedSeq).toBe(1)

  await flush()
  const post2 = defined(h.httpRequests.shift(), 'v2 的 POST')
  expect(post2.request.updates[0]?.value).toBe('v2')
  post2.reply(wire('page-a', 2, [patch('page-a', 1, 2, [{ SetText: { slot: 0, text: 'v2' } }])], { event_id: post2.request.event_id }))
  await p2
  expect(h.domText).toBe('v2')
  expect(h.appliedSeq).toBe(2)
  expect(h.events.filter((e) => e.type === 'livecell:patch-desynced').length).toBe(0)
})

it('补丁意外失步时不再应用后面的通知 morph，拒绝同步上报并触发重挂载恢复', async () => {
  const h = createSyncHarness({ revision: 1 })
  const received: unknown[] = []
  h.hooks.hook('message.received', (detail) => received.push(detail))

  const pending = window.$kxed.request.call('increment', [], { transport: 'post' })
  const rejected = expect(pending).rejects.toThrow(/patch desynced/)
  await flush()

  const req = defined(h.httpRequests.shift(), 'increment 请求')
  req.reply(wire('page-a', 5, [patch('page-a', 3, 4, [{ SetText: { slot: 0, text: 'Count 1' } }]), { kind: 'morph', target: 'livecell-notifications', html: '1' }], { event_id: req.request.event_id }))
  await rejected
  await settleFrames()

  expect(h.domText).toBe('Count 0')
  expect(h.notificationText).toBe('0')
  expect(h.root.dataset.livecellRevision).toBe('1')
  expect(received.length).toBe(0)
  expect(h.events.filter((e) => e.type === 'livecell:patch-desynced').length).toBe(1)

  // 自动触发 remount 恢复，换页后序号归零并可继续正常增量更新。
  const remountReq = h.httpRequests.find((entry) => entry.request.kind === 'remount')
  expect(remountReq, '补丁失步必须触发对账重挂载').toBeTruthy()
  const remount = defined(remountReq, '重挂载请求')
  remount.reply(wire('page-b', 0, [{ kind: 'morph', target: 'page-a', html: 'Count 1' }], { event_id: remount.request.event_id, connection: 'conn-b', csrf: 'csrf-b' }))
  await settleFrames()
  expect(h.root.dataset.livecellPage).toBe('page-b')
  expect(h.domText).toBe('Count 1')
  expect(h.appliedSeq).toBe(0)

  const clickNext = window.$kxed.request.call('increment', [], { transport: 'post' })
  await flush()
  const req2 = defined(h.httpRequests.pop(), '换页后的请求')
  req2.reply(wire('page-b', 1, [patch('page-b', 0, 1, [{ SetText: { slot: 0, text: 'Count 2' } }]), { kind: 'morph', target: 'livecell-notifications', html: '2' }], { event_id: req2.request.event_id }))
  await clickNext
  await settleFrames()
  expect(h.domText).toBe('Count 2')
  expect(h.notificationText).toBe('2')
  expect(h.appliedSeq).toBe(1)
})

it('#2.1 补丁目标缺失或 patchFrame 抛异常时不应用通知 morph，序号与 revision 不变并触发对账', async () => {
  for (const mode of ['missing-target', 'exception']) {
    const h = createSyncHarness({ revision: 1 })
    const received: unknown[] = []
    h.hooks.hook('message.received', (detail) => received.push(detail))
    if (mode === 'missing-target') {
      const origGetById = document.getElementById.bind(document)
      document.getElementById = (id) => (id === 'lc-page-a' ? null : origGetById(id))
    } else {
      h.hooks.patchFrame = () => {
        throw new Error('slot index out of bounds')
      }
    }

    const pending = window.$kxed.request.call('increment', [], { transport: 'post' })
    const rejected = expect(pending).rejects.toThrow(/patch desynced/)
    await flush()
    const req = defined(h.httpRequests.shift(), 'increment 请求')
    req.reply(wire('page-a', 2, [patch('page-a', 0, 1, [{ SetText: { slot: 0, text: 'Count 1' } }]), { kind: 'morph', target: 'livecell-notifications', html: '1' }], { event_id: req.request.event_id }))
    await rejected
    await settleFrames()

    expect(h.domText).toBe('Count 0')
    expect(h.notificationText).toBe('0')
    expect(h.appliedSeq).toBe(0)
    expect(h.root.dataset.livecellRevision).toBe('1')
    expect(received.length).toBe(0)
    expect(h.events.filter((e) => e.type === 'livecell:patch-desynced').length).toBe(1)
    expect(
      h.httpRequests.some((entry) => entry.request.kind === 'remount'),
      `${mode} 必须触发对账重挂载`,
    ).toBeTruthy()
  }
})
