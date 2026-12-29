import { expect, it, vi } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import type { WireMessage } from '#runtime/protocol/index'
import { defined } from '#tests/defined'
import { FakeWebSocket, bootBrowser, flush, makeRoot, manualTimers } from '#tests/remount-harness'

type HttpRequests = ReturnType<typeof bootBrowser>['httpRequests']

const nth = <T>(items: T[], index: number) => defined(items.at(index), `第 ${index} 项`)

function wireResponse(request: WireMessage, revision: number, extra: object = {}) {
  return { version: 1, page: 'page-a', event_id: request.event_id, revision, returns: [request.calls[0]?.method], assets: [], effects: [], ...extra }
}

// `prepare` 在 session 启动之前运行：runtime 在首屏就取 capability，GET 的替身要先装好。
async function connectedSession<T extends object>(prepare: () => T) {
  const root = makeRoot('{"name":"alice"}', [])
  root.dataset.livecellCommandTransport = 'websocket'
  const browser = bootBrowser(root)
  const prepared = prepare()
  new PageSession(new KxedHooks()).start()
  const socket = nth(FakeWebSocket.instances, 0)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: nth(socket.sent, 0).event_id, revision: 3, assets: [], effects: [] }) })
  await flush()
  return { ...browser, ...prepared, root, socket }
}

function captureBeacons() {
  const beacons: Blob[] = []
  vi.stubGlobal('navigator', { sendBeacon: (_url: string, body: Blob) => beacons.push(body) })
  return beacons
}

it('beforeunload 之后文档没有卸载时，页面继续可用', async () => {
  const { socket, windowEvents } = await connectedSession(() => ({}))
  const beacons = captureBeacons()
  // 导航最终成为下载，或被其他 beforeunload 处理器取消：文档留在原处。
  windowEvents.fire('beforeunload')

  const pending = window.$kxed.send('save')
  const request = nth(socket.sent, -1)
  expect(request.kind).toBe('event')
  expect(request.calls[0]?.method).toBe('save')
  socket.emit('message', { data: JSON.stringify(wireResponse(request, 4)) })
  expect((await pending).value).toBe('save')
  expect(beacons.length).toBe(0)
})

it('pagehide 时丢弃服务端页面，从往返缓存恢复时重新加载文档', async () => {
  const { windowEvents, assigned } = await connectedSession(() => ({}))
  const beacons = captureBeacons()
  windowEvents.fire('pageshow', { persisted: false })
  expect(assigned).toStrictEqual([])

  windowEvents.fire('pagehide', { persisted: true })
  expect(beacons.length).toBe(1)
  const drop = JSON.parse(await nth(beacons, 0).text()) as WireMessage
  expect(drop.kind).toBe('drop')
  expect(drop.page).toBe('page-a')

  windowEvents.fire('pageshow', { persisted: true })
  expect(assigned).toStrictEqual(['http://example.test/a'])
  windowEvents.fire('pagehide', { persisted: false })
  expect(beacons.length, '一个页面只丢弃一次').toBe(1)
})

const httpError = (status: number, body: object = { error: 'app_error', message: 'rejected', status }) => ({ ok: false, status, headers: new Headers(), json: async () => body })
const remountPosts = (httpRequests: HttpRequests) => httpRequests.filter((entry) => entry.request.kind === 'remount')

function httpSession() {
  const browser = bootBrowser(makeRoot('{}', []))
  const session = new PageSession(new KxedHooks())
  session.start()
  return { ...browser, session }
}

it('页面丢弃后，在途命令被拒绝，不再发送任何请求，也拒绝重挂载', async () => {
  const { httpRequests, windowEvents, session } = httpSession()
  const beacons = captureBeacons()
  const inflight = expect(window.$kxed.send('save')).rejects.toThrow(/Livecell page closed/)
  expect(httpRequests.length).toBe(1)

  windowEvents.fire('pagehide', { persisted: false })
  await inflight
  expect(beacons.length).toBe(1)
  await expect(window.$kxed.send('later')).rejects.toThrow(/Livecell page closed/)
  expect(await session.remount()).toBe(false)
  await flush()
  expect(httpRequests.length, '丢弃之后命令与重挂载都不再发出').toBe(1)
})

it('失败关闭的页面在 pagehide 时仍丢弃一次，从往返缓存恢复时重新加载', async () => {
  const { httpRequests, events, assigned, windowEvents, session } = httpSession()
  const failure = expect(window.$kxed.send('save')).rejects.toThrow()
  nth(httpRequests, 0).resolve(httpError(404, { error: 'page_gone', message: 'gone', status: 404 }))
  await failure
  await flush()
  expect(events.filter((event) => event.type === 'livecell:expired').length).toBe(1)
  expect(await session.remount()).toBe(false)
  await expect(window.$kxed.send('later')).rejects.toThrow(/Livecell page closed/)
  expect(httpRequests.length, '失败的页面既不发命令也不重挂载').toBe(1)

  const beacons = captureBeacons()
  windowEvents.fire('pagehide', { persisted: true })
  expect(beacons.length, '失败关闭不影响发出 drop beacon').toBe(1)
  expect(assigned).toStrictEqual([])
  windowEvents.fire('pageshow', { persisted: true })
  expect(assigned).toStrictEqual(['http://example.test/a'])
  windowEvents.fire('pagehide', { persisted: false })
  expect(beacons.length).toBe(1)
})

it('重挂载被 403 拒绝时以 false 结束，页面失败关闭后不再重试', async () => {
  const { httpRequests, session } = httpSession()
  const timers = manualTimers()
  const settled = session.remount()
  await flush()
  expect(remountPosts(httpRequests).length).toBe(1)

  nth(remountPosts(httpRequests), 0).resolve(httpError(403))
  expect(await settled).toBe(false)
  timers.fire()
  await flush()
  expect(remountPosts(httpRequests).length, '失败退避不能重挂载已关闭的页面').toBe(1)
  await expect(window.$kxed.send('later')).rejects.toThrow(/Livecell page closed/)
})

const morphResponse = (request: WireMessage, revision: number, html: string) => ({ ok: true, json: async () => wireResponse(request, revision, { effects: [{ kind: 'morph', target: 'page-a', html }] }) })

for (const code of ['page_gone', 'unauthorized']) {
  it(`pagehide 之后才应用的 ${code} 回执不通知、不重新加载、不发请求`, async () => {
    const { httpRequests, events, assigned, windowEvents } = bootBrowser(makeRoot('{}', []))
    const frames: FrameRequestCallback[] = []
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => frames.push(callback))
    new PageSession(new KxedHooks()).start()
    const socket = nth(FakeWebSocket.instances, 0)
    socket.readyState = FakeWebSocket.OPEN
    socket.emit('open')
    const connect = nth(socket.sent, 0)
    // 前一条回执的 morph 等着绘制帧，connect 的失败回执排在它后面，pagehide 之后才轮到应用。
    const saved = window.$kxed.send('save').catch(() => undefined)
    nth(httpRequests, 0).resolve(morphResponse(nth(httpRequests, 0).request, 4, '<main id="lc-page-a">saved</main>'))
    await flush()
    expect(frames.length).toBe(1)
    socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: connect.event_id, revision: 3, assets: [], effects: [], error: { code, message: 'rejected', operation_index: 0, target: '$runtime' } }) })
    captureBeacons()
    windowEvents.fire('pagehide', { persisted: false })
    frames.splice(0).forEach((frame) => frame(0))
    await saved
    await flush()

    expect(events.filter((event) => event.type === 'livecell:expired' || event.type === 'livecell:unauthorized').length).toBe(0)
    expect(assigned).toStrictEqual([])
    expect(httpRequests.length).toBe(1)
  })
}

it('根节点出现前页面就已失败关闭时，不再建立推送连接', async () => {
  const { httpRequests, events } = bootBrowser(makeRoot('{}', []))
  const findRoot = document.querySelector.bind(document)
  document.querySelector = () => null
  // 留住 alpine:init，等页面失败关闭之后再派发，模拟 Alpine 晚于根节点出现。
  const alpineInit: (() => void)[] = []
  const listen = document.addEventListener.bind(document)
  document.addEventListener = (name: string, handler: EventListenerOrEventListenerObject, options?: boolean | AddEventListenerOptions) => {
    if (name === 'alpine:init') return void alpineInit.push(() => listen(name, handler, options))
    return listen(name, handler, options)
  }
  const session = new PageSession(new KxedHooks())
  session.start()
  expect(FakeWebSocket.instances.length).toBe(0)

  document.querySelector = findRoot
  // capabilities 先读一次根节点上的凭据，命令才会带上当前 page。
  await session.capabilities()
  const failure = expect(session.send('save')).rejects.toThrow()
  nth(httpRequests, 0).resolve(httpError(404, { error: 'page_gone', message: 'gone', status: 404 }))
  await failure
  await flush()
  expect(events.filter((event) => event.type === 'livecell:expired').length).toBe(1)

  nth(alpineInit, -1)()
  await flush()
  expect(FakeWebSocket.instances.length, '已关闭的页面在 Alpine 启动后不能建连').toBe(0)
})

it('隐藏的标签页连续应用多个响应，不等绘制帧', async () => {
  const root = makeRoot('{}', [])
  const { httpRequests, events, morphs } = bootBrowser(root)
  const timers = manualTimers()
  const frames: FrameRequestCallback[] = []
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => frames.push(callback))
  Object.assign(document, { visibilityState: 'hidden' })
  new PageSession(new KxedHooks()).start()

  const first = window.$kxed.send('save')
  nth(httpRequests, 0).resolve(morphResponse(nth(httpRequests, 0).request, 4, '<main id="lc-page-a">saved</main>'))
  await flush()
  expect(frames.length, '隐藏的标签页不会绘制，morph 不能等帧').toBe(0)
  expect((await first).value).toBe('save')

  const second = window.$kxed.send('next')
  expect(httpRequests.length, '队列不需要帧就能前进').toBe(2)
  nth(httpRequests, 1).resolve(morphResponse(nth(httpRequests, 1).request, 5, '<main id="lc-page-a">next</main>'))
  expect((await second).value).toBe('next')
  timers.fire(8000)
  expect(httpRequests.length, '已完成的命令不重放').toBe(2)
  expect(morphs.map((morph) => morph.html)).toStrictEqual(['<main id="lc-page-a">saved</main>', '<main id="lc-page-a">next</main>'])
  expect(events.filter((event) => event.type === 'livecell:error').length).toBe(0)
})

it('标签页隐藏时，还在等帧的 morph 立即提交', async () => {
  const root = makeRoot('{}', [])
  const { httpRequests, morphs, documentEvents } = bootBrowser(root)
  manualTimers()
  const frames: FrameRequestCallback[] = []
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => frames.push(callback))
  new PageSession(new KxedHooks()).start()

  const pending = window.$kxed.send('save')
  nth(httpRequests, 0).resolve(morphResponse(nth(httpRequests, 0).request, 4, '<main id="lc-page-a">saved</main>'))
  await flush()
  expect(frames.length, '可见的标签页在下一次绘制时提交 morph').toBe(1)
  expect(morphs.length).toBe(0)

  Object.assign(document, { visibilityState: 'hidden' })
  documentEvents.fire('visibilitychange')
  expect((await pending).value).toBe('save')
  expect(morphs.map((morph) => morph.html)).toStrictEqual(['<main id="lc-page-a">saved</main>'])
})

it('capabilities 的 GET 一直不应答时，重挂载改用默认的恢复上限', async () => {
  let gets = 0
  const { socket, httpRequests, timers } = await connectedSession(() => {
    const timers = manualTimers()
    const post = globalThis.fetch
    vi.stubGlobal('fetch', (url: string, init?: RequestInit) => {
      if (init?.body) return post(url, init)
      gets += 1
      // 被 SIGSTOP 的节点完成了 TCP 握手却永不应答：只有 abort 能结束这次 GET。
      return new Promise((_resolve, reject) => init?.signal?.addEventListener('abort', () => reject(new DOMException('aborted', 'AbortError'))))
    })
    return { timers }
  })
  expect(gets, '首屏只请求一次 capabilities').toBe(1)

  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', revision: 3, assets: [], effects: [{ kind: 'remount', reason: 'gone' }] }) })
  await flush()
  expect(gets).toBe(1)
  expect(httpRequests.some((entry) => entry.request.kind === 'remount')).toBe(false)

  timers.fire()
  await flush()
  const remount = httpRequests.find((entry) => entry.request.kind === 'remount')
  expect(remount, 'capabilities 到期限后重挂载的 POST 必须发出').toBeTruthy()
  expect(remount?.request.updates).toStrictEqual([{ path: 'field:name', value: 'alice' }])
})

it('宣告 websocket 不可用后命令超时，队列立即只走 HTTP 继续', async () => {
  const root = makeRoot('{}', [])
  const { httpRequests, events, documentEvents } = bootBrowser(root)
  const timers = manualTimers()
  new PageSession(new KxedHooks()).start()
  // 代理屏蔽 Upgrade：每次连接立即关闭，第 9 次失败时退避耗尽、宣告 HTTP-only。
  for (let attempt = 0; attempt < 8; attempt += 1) {
    nth(FakeWebSocket.instances, -1).emit('close')
    timers.fire()
  }
  nth(FakeWebSocket.instances, -1).emit('close')
  expect(events.filter((event) => event.type === 'livecell:offline').length).toBe(1)
  // 降级后的首次交互立即再探一次 WS，探测失败不能抹掉「WS 不可用」的结论。
  const sockets = FakeWebSocket.instances.length
  documentEvents.fire('pointerdown')
  expect(FakeWebSocket.instances.length).toBe(sockets + 1)
  nth(FakeWebSocket.instances, -1).emit('close')

  const first = window.$kxed.send('save')
  const firstFailure = expect(first).rejects.toThrow(/timed out/)
  timers.fire(8000)
  timers.fire(8000)
  await firstFailure
  expect(httpRequests.length).toBe(2)

  void window.$kxed.send('later').catch(() => undefined)
  expect(httpRequests.length, '队列必须直接经 HTTP 继续，不等下一轮退避').toBe(3)
  expect(httpRequests[2]?.request.calls[0]?.method).toBe('later')
})
