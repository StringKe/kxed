import { expect, it, vi } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { RemountController, type RemountHost } from '../page-remount'
import { KxedHooks } from '#runtime/behavior/hooks'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { BrowserEvent, FakeInput, FakeWebSocket, bootBrowser, flush, makeRoot, manualTimers, remountResponse, settleFrames } from '#tests/remount-harness'

const nth = <T>(items: T[], index: number) => defined(items.at(index), `第 ${index} 项`)

// 服务端合成的 gone 信号体（forward.rs remount_body）在 event_id 缺失时也必须让在途命令失败，否则 CommandPump 的 active 守卫会把 remount 命令永久卡在队列里。
function goneSignal(page: string, revision: number) {
  return { version: 1, page, revision, assets: [], effects: [{ kind: 'remount', reason: 'gone' }] }
}

it('不带 event_id 的 gone 信号仍发出重挂载 POST 并恢复页面', async () => {
  const root = makeRoot('{"name":"alice"}', [])
  const { httpRequests } = bootBrowser(root)
  const session = new PageSession(new KxedHooks())
  session.start()

  const socket = nth(FakeWebSocket.instances, 0)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: nth(socket.sent, 0).event_id, revision: 3, assets: [], effects: [] }) })
  await flush()

  const pending = window.$kxed.send('save')
  const rejected = expect(pending).rejects.toThrow(/remounting/)
  await flush()
  socket.emit('message', { data: JSON.stringify(goneSignal('page-a', 3)) })
  await flush()
  await rejected

  const remountPost = httpRequests.find((entry) => entry.request.kind === 'remount')
  expect(remountPost, '不带 event_id 的 gone 信号必须发出重挂载 POST').toBeTruthy()
  const post = defined(remountPost, '重挂载 POST')
  post.resolve(remountResponse(post.request))
  await settleFrames()
  expect(root.dataset.livecellPage).toBe('page-b')
})

it('request() 经真实的命令泵以 true 结束，不会挂住', async () => {
  const root = makeRoot('{"name":"alice"}', [])
  const { httpRequests } = bootBrowser(root)
  const session = new PageSession(new KxedHooks())
  session.start()

  const socket = nth(FakeWebSocket.instances, 0)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: nth(socket.sent, 0).event_id, revision: 3, assets: [], effects: [] }) })
  await flush()

  const settled = session.remount()
  await flush()
  const remountPost = httpRequests.find((entry) => entry.request.kind === 'remount')
  expect(remountPost, '必须发出重挂载 POST').toBeTruthy()
  const post = defined(remountPost, '重挂载 POST')
  post.resolve(remountResponse(post.request))
  await settleFrames()
  const timeout = new Promise((resolve) => setTimeout(() => resolve('pending'), 50))
  expect(await Promise.race([settled, timeout])).toBe(true)
})

it('响应之外请求重挂载时，在途的 WebSocket 命令失败，重挂载立即发出', async () => {
  const root = makeRoot('{"name":"alice"}', [])
  root.dataset.livecellCommandTransport = 'websocket'
  const { httpRequests } = bootBrowser(root)
  const session = new PageSession(new KxedHooks())
  session.start()

  const socket = nth(FakeWebSocket.instances, 0)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: nth(socket.sent, 0).event_id, revision: 3, assets: [], effects: [] }) })
  await flush()

  const pending = window.$kxed.send('save')
  const rejected = expect(pending).rejects.toThrow(/remounting/)
  await flush()
  expect(socket.sent.at(-1)?.kind).toBe('event')

  const settled = session.remount()
  await flush()
  const remountPost = httpRequests.find((entry) => entry.request.kind === 'remount')
  expect(remountPost, '重挂载 POST 不能排在被中止的命令后面').toBeTruthy()
  await rejected
  const post = defined(remountPost, '重挂载 POST')
  post.resolve(remountResponse(post.request))
  await settleFrames()
  expect(await settled).toBe(true)
})

it('一次重挂载在途时再次请求，两者等到同一个结果', async () => {
  const root = makeRoot('{"name":"alice"}', [])
  const { httpRequests } = bootBrowser(root)
  const session = new PageSession(new KxedHooks())
  session.start()

  const first = session.remount()
  const second = session.remount()
  await flush()
  const remounts = httpRequests.filter((entry) => entry.request.kind === 'remount')
  expect(remounts.length, '并发请求并入已有的重挂载，不另起一次').toBe(1)
  nth(remounts, 0).resolve(remountResponse(nth(remounts, 0).request))
  await settleFrames()
  expect(await first).toBe(true)
  expect(await second).toBe(true)
})

function isolatedWindow(events: BrowserEvent[], scheduled: (() => void)[]) {
  vi.stubGlobal('CustomEvent', BrowserEvent)
  vi.stubGlobal('HTMLElement', class {})
  vi.stubGlobal('document', { activeElement: null, addEventListener() {}, querySelectorAll: () => [] })
  vi.stubGlobal('window', {
    location: { pathname: '/a', search: '' },
    scrollX: 0,
    scrollY: 0,
    scrollTo() {},
    dispatchEvent(event: BrowserEvent) {
      events.push(event)
      return true
    },
    setTimeout: (callback: () => void) => {
      scheduled.push(callback)
      return scheduled.length
    },
    clearTimeout() {},
    addEventListener() {},
  })
}

const message = (detail: unknown) => (detail as { message?: string } | undefined)?.message ?? ''

it('重挂载的捕获阶段抛错时，页面恢复运行，控制器释放', async () => {
  const events: BrowserEvent[] = []
  isolatedWindow(events, [])
  let flushes = 0
  let enqueued = 0
  const resumed: number[] = []
  const started: number[] = []
  const controller = new RemountController(
    fake<RemountHost>({
      hooks: new KxedHooks(),
      state: { root: () => null, page: 'page-a', read: () => true },
      pump: { activeEventId: () => '', pauseForRemount() {}, resumeFromRemount: () => resumed.push(1), enqueue: async () => (enqueued += 1) },
      interactions: {
        flushPendingTimers: () => {
          if ((flushes += 1) === 1) throw new Error('pending timer failed')
          return []
        },
      },
      transports: { capabilities: async () => ({ protocol: 1, transport: [] }), start: () => started.push(1), stop() {} },
      abortUploads() {},
    }),
  )

  expect(await controller.request()).toBe(false)
  expect(resumed.length, '命令泵退出重挂载暂停').toBe(1)
  expect(started.length).toBe(1)
  expect(events.some((event) => event.type === 'livecell:error' && /pending timer failed/.test(message(event.detail)))).toBeTruthy()
  void controller.request()
  await flush()
  expect(enqueued, '控制器接受下一次重挂载').toBe(1)
})

it('重挂载命令发出前就被拒绝时返回 false，控制器释放', async () => {
  const events: BrowserEvent[] = []
  const scheduled: (() => void)[] = []
  let enqueued = 0
  isolatedWindow(events, scheduled)

  const started: number[] = []
  const controller = new RemountController(
    fake<RemountHost>({
      hooks: new KxedHooks(),
      state: { root: () => null, page: 'page-a', read: () => true },
      pump: {
        activeEventId: () => '',
        pauseForRemount() {},
        resumeFromRemount() {},
        enqueue: async () => {
          enqueued += 1
          throw new Error('Livecell page changed')
        },
      },
      interactions: { flushPendingTimers: () => [] },
      transports: {
        capabilities: async () => ({ protocol: 1, transport: [], limits: { operations: 8, request_bytes: 4096, store_bytes: 1024 } }),
        start() {
          started.push(1)
        },
        stop() {},
      },
      abortUploads() {},
    }),
  )

  expect(await controller.request()).toBe(false)
  expect(enqueued).toBe(1)
  expect(started.length, '重挂载被拒绝后传输必须回到重连路径').toBe(1)
  // active 必须复位：不复位时下一次 request() 恒返回 false 且不再 enqueue。
  expect(await controller.request()).toBe(false)
  expect(enqueued).toBe(2)
})

function httpError(status: number, body: object = { error: 'app_error', message: 'rejected', status }) {
  return { ok: false, status, headers: new Headers(), json: async () => body }
}

// 带未提交草稿的受控输入框替身。
function draftInput() {
  const dirty = new FakeInput()
  Object.assign(dirty, { type: 'text', disabled: false, readOnly: false, value: 'draft' })
  return dirty
}

it('#2.2 首次对账重挂载遇到瞬时 502 时按退避重试，页面不关闭、草稿保留', async () => {
  const dirty = draftInput()
  const root = makeRoot('{"name":"initial"}', [dirty])
  const { httpRequests, events, assigned } = bootBrowser(root)
  const timers = manualTimers()
  Object.assign(document, { activeElement: dirty })
  new PageSession(new KxedHooks()).start()

  const failure = expect(window.$kxed.send('increment')).rejects.toThrow(/Livecell HTTP 409/)
  nth(httpRequests, 0).resolve(httpError(409))
  await failure
  await flush()
  await flush()

  const remounts = () => httpRequests.filter((entry) => entry.request.kind === 'remount')
  expect(remounts().length).toBe(1)
  expect(remounts()[0]?.request.updates).toStrictEqual([{ path: 'field:name', value: 'draft' }])

  // 首笔重挂遇到瞬时 502：不得误关页或触发重载，必须等待退避重试。
  nth(remounts(), 0).resolve(httpError(502, { error: 'bad_gateway', message: 'temporarily unavailable', status: 502 }))
  await flush()
  await flush()
  expect(events.filter((e) => e.type === 'livecell:expired').length, '瞬时 502 不能让页面过期').toBe(0)
  expect(assigned, '瞬时 502 不能重新加载页面').toStrictEqual([])

  // 退避到期后以同一 event_id 与草稿重试，服务恢复返回 200。
  timers.fire(250)
  await flush()
  await flush()
  expect(remounts().length).toBe(2)
  expect(remounts()[1]?.request.event_id).toBe(nth(remounts(), 0).request.event_id)
  expect(remounts()[1]?.request.updates).toStrictEqual([{ path: 'field:name', value: 'draft' }])

  nth(remounts(), 1).resolve(remountResponse(nth(remounts(), 1).request))
  await settleFrames()
  expect(root.dataset.livecellPage).toBe('page-b')
  expect(dirty.value).toBe('draft')

  const next = window.$kxed.send('increment')
  await flush()
  const cmd = nth(httpRequests, -1)
  expect(cmd.request.kind).toBe('event')
  expect(cmd.request.page).toBe('page-b')
  cmd.resolve({ ok: true, json: async () => ({ version: 1, page: 'page-b', event_id: cmd.request.event_id, revision: 1, returns: ['increment'], assets: [], effects: [] }) })
  expect((await next).value).toBe('increment')
})

it('#2.2 重挂载先遇瞬时 502 再收到终局 409 时，有改动的页面仍过期', async () => {
  const dirty = draftInput()
  const root = makeRoot('{"name":"initial"}', [dirty])
  const { httpRequests, events } = bootBrowser(root)
  const timers = manualTimers()
  Object.assign(document, { activeElement: dirty })
  new PageSession(new KxedHooks()).start()

  const failure = expect(window.$kxed.send('increment')).rejects.toThrow(/Livecell HTTP 409/)
  nth(httpRequests, 0).resolve(httpError(409))
  await failure
  await flush()
  await flush()

  const remounts = () => httpRequests.filter((entry) => entry.request.kind === 'remount')
  nth(remounts(), 0).resolve(httpError(502))
  await flush()
  await flush()
  expect(events.filter((e) => e.type === 'livecell:expired').length).toBe(0)

  timers.fire(250)
  await flush()
  await flush()
  expect(remounts().length).toBe(2)
  nth(remounts(), 1).resolve(httpError(409))
  await flush()
  await flush()

  expect(events.filter((e) => e.type === 'livecell:expired').map((event) => event.detail)).toStrictEqual([{ reason: 'remount' }])
  await expect(window.$kxed.send('later')).rejects.toThrow(/Livecell page closed/)
})
