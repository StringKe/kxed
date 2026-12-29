import { expect, it, vi } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { RemountController, type RemountHost } from '../page-remount'
import { KxedHooks } from '#runtime/behavior/hooks'
import type { Command } from '#runtime/protocol/index'
import { LivecellHttpError } from '#runtime/transport/http'
import { LivecellTimeoutError } from '#runtime/transport/command-deadline'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { BrowserEvent, FakeInput, FakeWebSocket, bootBrowser, flush, makeRoot, manualTimers, remountResponse, settleFrames } from '#tests/remount-harness'

const nth = <T>(items: T[], index: number) => defined(items.at(index), `第 ${index} 项`)

const message = (detail: unknown) => (detail as { message?: string } | undefined)?.message ?? ''

it('重挂载带上 store 快照与覆盖其上的脏值，并接管新页面', async () => {
  for (let i = 0; i < 8; i++) {
    const dirty = new FakeInput()
    dirty.defaultValue = `before-${i}`
    const draft = i === 0 ? '' : `Alice ${i} 中文`
    dirty.value = draft
    const proof = i.toString(16).repeat(64)
    const wizard = { step: i }
    const root = makeRoot(JSON.stringify({ name: dirty.defaultValue, wizard }), [dirty], proof)
    root.dataset.livecellCommandTransport = 'websocket'
    const { events, morphs, scrolled, httpRequests } = bootBrowser(root)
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
    socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: nth(socket.sent, 1).event_id, revision: 4, returns: ['save'], assets: [], effects: [{ kind: 'remount', reason: 'gone' }] }) })
    await flush()

    await rejected
    const remountPost = httpRequests.find((entry) => entry.request.kind === 'remount')
    expect(remountPost, '重挂载命令必须经 HTTP POST 发出').toBeTruthy()
    const post = defined(remountPost, '重挂载 POST')
    expect(post.request.target).toBe('/a')
    expect(post.request.payload).toStrictEqual({ recovery_proof: proof })
    expect(post.request.calls).toStrictEqual([])
    expect(post.request.updates).toStrictEqual([
      { path: 'field:name', value: draft },
      { path: 'field:wizard.step', value: i },
    ])

    post.resolve(remountResponse(post.request))
    await settleFrames()

    expect(root.dataset.livecellPage).toBe('page-b')
    expect(root.dataset.livecellConnection).toBe('connection-b')
    // Alpine.morph 的第一个实参是被替换的 page region 元素（lc-page-a），不是 token 字符串。
    expect(morphs.length).toBe(1)
    expect(morphs[0]?.target).toBe(root)
    expect(morphs[0]?.html).toBe('<main id="lc-page-b">B</main>')
    const remounted = events.filter((event) => event.type === 'livecell:remounted')
    expect(remounted.map((event) => event.detail)).toStrictEqual([{ restored: 2, truncated: [], store: false }])
    expect(scrolled).toStrictEqual([[12, 34]])
    expect(events.filter((event) => event.type === 'livecell:error' && /remounting/.test(message(event.detail))).length).toBe(1)

    expect(FakeWebSocket.instances.length).toBe(2)
    const fresh = nth(FakeWebSocket.instances, 1)
    fresh.readyState = FakeWebSocket.OPEN
    fresh.emit('open')
    await flush()
    expect(fresh.sent[0]?.kind).toBe('connect')
    expect(fresh.sent[0]?.page).toBe('page-b')
    fresh.emit('message', { data: JSON.stringify({ version: 1, page: 'page-b', event_id: nth(fresh.sent, 0).event_id, revision: 0, assets: [], effects: [] }) })
    await settleFrames()
    expect(events.filter((event) => event.type === 'livecell:connected').length).toBe(2)
  }
})

it('没有 store 快照时重挂载退化为空恢复，仍能恢复页面', async () => {
  const root = makeRoot(null, [])
  const { events, httpRequests } = bootBrowser(root)
  const session = new PageSession(new KxedHooks())
  session.start()

  // WS connect 命中已死 page：服务端用一条 Remount 信号帧替代握手响应。
  const socket = nth(FakeWebSocket.instances, 0)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: nth(socket.sent, 0).event_id, revision: 3, assets: [], effects: [{ kind: 'remount', reason: 'unavailable' }] }) })
  await flush()

  const remountPost = httpRequests.find((entry) => entry.request.kind === 'remount')
  expect(remountPost, '退化的重挂载仍必须发出请求').toBeTruthy()
  const post = defined(remountPost, '重挂载 POST')
  expect(post.request.payload).toStrictEqual({})
  expect(post.request.updates).toStrictEqual([])
  post.resolve(remountResponse(post.request))
  await settleFrames()
  expect(root.dataset.livecellPage).toBe('page-b')
  expect(events.filter((event) => event.type === 'livecell:remounted').map((event) => event.detail)).toStrictEqual([{ restored: 0, truncated: [], store: false }])
})

it('暂时失败的重挂载即使重连后的 socket 再次报 Remount，也等完退避', async () => {
  const proof = '1'.repeat(64)
  const root = makeRoot(null, [], proof)
  const { httpRequests } = bootBrowser(root)
  const timers = manualTimers()
  const session = new PageSession(new KxedHooks())
  session.start()
  const remounts = () => httpRequests.filter((entry) => entry.request.kind === 'remount')
  const connectToDeadPage = async (socket: FakeWebSocket) => {
    socket.readyState = FakeWebSocket.OPEN
    socket.emit('open')
    socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: nth(socket.sent, 0).event_id, revision: 3, assets: [], effects: [{ kind: 'remount', reason: 'unavailable' }] }) })
    await flush()
  }

  await connectToDeadPage(nth(FakeWebSocket.instances, 0))
  expect(remounts().length).toBe(1)
  expect(remounts()[0]?.request.payload).toStrictEqual({ recovery_proof: proof })
  nth(remounts(), 0).resolve({ ok: false, status: 502, headers: { get: () => null }, json: async () => ({}) })
  await flush()

  // 暂时失败后 WS 立即用重挂前的 page token 重连，connect 再回 Remount 信号。
  expect(FakeWebSocket.instances.length).toBe(2)
  await connectToDeadPage(nth(FakeWebSocket.instances, 1))
  expect(remounts().length, 'Remount 信号不能打断暂时失败的退避').toBe(1)

  // 首档退避：Retry-After 0 加 500ms 的 full jitter（抖动取 0.5）。
  root.proof = '2'.repeat(64)
  timers.fire(250)
  await flush()
  expect(remounts().length).toBe(2)
  expect(remounts()[1]?.request.event_id).toBe(nth(remounts(), 0).request.event_id)
  expect(remounts()[1]?.request.payload).toStrictEqual(nth(remounts(), 0).request.payload)
})

function budgetHarness(jitter = () => 1) {
  const events: BrowserEvent[] = []
  const scheduled: (() => void)[] = []
  const delays: number[] = []
  const live = new Map<number, () => void>()
  const state: { enqueued: number; commands: Command[] } = { enqueued: 0, commands: [] }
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
    setTimeout: (callback: () => void, ms: number) => {
      scheduled.push(callback)
      delays.push(ms)
      live.set(scheduled.length, callback)
      return scheduled.length
    },
    clearTimeout: (id: number) => live.delete(id),
    addEventListener() {},
  })

  const hooks = new KxedHooks()
  const controller = new RemountController(
    fake<RemountHost>({
      hooks,
      state: { root: () => null, page: 'page-a', read: () => true },
      pump: {
        activeEventId: () => '',
        pauseForRemount() {},
        resumeFromRemount() {},
        enqueue: async (command: Command) => {
          state.commands.push(command)
          state.enqueued += 1
        },
      },
      interactions: { flushPendingTimers: () => [] },
      transports: { capabilities: async () => ({ protocol: 1, transport: [], limits: { operations: 8, request_bytes: 4096, store_bytes: 1024 } }), start() {}, stop() {} },
      abortUploads() {},
    }),
    jitter,
  )
  const fail = async (attempt: number, error: Error) => {
    const pending = controller.request()
    await flush()
    // 暂时失败后的重挂只由退避计时器发出，退避期内的 request() 只登记等待。
    for (const [id, callback] of live) {
      live.delete(id)
      callback()
    }
    await flush()
    expect(state.enqueued).toBe(attempt + 1)
    hooks.emit('message.sent', { kind: 'remount', event_id: 'r' + attempt })
    hooks.emit('message.failed', { eventId: 'r' + attempt, error })
    expect(await pending).toBe(false)
  }
  return { events, scheduled, delays, state, controller, fail }
}

it('时间窗内重挂载反复失败后，预算用尽，不再重挂载', async () => {
  const { events, scheduled, state, controller, fail } = budgetHarness()
  for (let attempt = 0; attempt < 3; attempt += 1) await fail(attempt, new LivecellHttpError(422))
  scheduled.length = 0
  expect(await controller.request()).toBe(false)
  expect(state.enqueued).toBe(3)
  expect(events.filter((event) => event.type === 'livecell:error' && /budget/.test(message(event.detail))).length).toBe(1)
  expect(events.filter((event) => event.type === 'livecell:expired').map((event) => event.detail)).toStrictEqual([{ reason: 'remount' }])
})

it('执行前就被拒绝的重挂载按 Retry-After 持续重试，不消耗预算', async () => {
  const { events, scheduled, delays, controller, fail } = budgetHarness()
  for (let attempt = 0; attempt < 8; attempt += 1) {
    await fail(attempt, new LivecellHttpError(503, true, '', 1000))
    expect(scheduled.length, '每次暂时拒绝都安排下一次重挂载').toBe(attempt + 1)
  }
  // Retry-After 是下限，其上叠加整档退避的 full jitter（测试抖动取 1），封顶 30s。
  expect(delays).toStrictEqual([1500, 2000, 3000, 5000, 9000, 17000, 30000, 30000])
  expect(events.filter((event) => event.type === 'livecell:expired').length).toBe(0)
  const pending = controller.request()
  await flush()
  expect(events.filter((event) => event.type === 'livecell:expired').length, '预算原样未动').toBe(0)
  void pending
})

it('网关错误、网络故障与超时让重挂载持续重试，不消耗预算', async () => {
  const { events, scheduled, delays, state, controller, fail } = budgetHarness(() => 0.5)
  const unreachable = [new LivecellHttpError(502), new LivecellHttpError(504), new LivecellHttpError(503), new TypeError('Failed to fetch'), new LivecellTimeoutError(), new LivecellHttpError(502, true, '', 2000)]
  for (const [attempt, error] of unreachable.entries()) {
    await fail(attempt, error)
    expect(scheduled.length).toBe(attempt + 1)
  }
  expect(delays).toStrictEqual([250, 500, 1000, 2000, 4000, 2000 + 8000])
  expect(events.filter((event) => event.type === 'livecell:expired').length).toBe(0)

  // 结构性失败照常计入预算：三次之后页面过期。
  for (let attempt = 0; attempt < 3; attempt += 1) await fail(unreachable.length + attempt, new LivecellHttpError(500))
  expect(await controller.request()).toBe(false)
  expect(state.enqueued).toBe(unreachable.length + 3)
  expect(events.filter((event) => event.type === 'livecell:expired').length).toBe(1)
})

it('结果未知的重挂载沿用同一个 event id 重发，直到遇到结构性失败', async () => {
  const { state, fail } = budgetHarness()
  await fail(0, new TypeError('Failed to fetch'))
  await fail(1, new LivecellTimeoutError())
  await fail(2, new LivecellHttpError(422))
  await fail(3, new LivecellHttpError(503, true))
  expect(state.commands.map((command) => command.resendEventId)).toStrictEqual([undefined, 'r0', 'r1', undefined])
})

it('结构性失败的重挂载重试用抖动打散退避', async () => {
  const { delays, fail } = budgetHarness(() => 0)
  await fail(0, new LivecellHttpError(422))
  await fail(1, new LivecellHttpError(422))
  expect(delays).toStrictEqual([250, 500])
})
