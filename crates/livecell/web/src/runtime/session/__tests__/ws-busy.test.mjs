import { expect, it } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import { FakeWebSocket, bootBrowser, flush, makeRoot, manualTimers } from '#tests/remount-harness'

const named = (events, type) => events.filter((event) => event.type === type)

function frame(body) {
  return { data: JSON.stringify(body) }
}

function busy(eventId) {
  return frame({ version: 1, page: 'page-a', event_id: eventId, revision: 3, assets: [], effects: [], error: { code: 'busy', message: 'livecell busy', operation_index: 0, target: '$runtime' } })
}

// runtime 在首屏取 capability：要改下发的 limits，必须在 session 启动之前换掉 GET 的应答。
async function attached(limits) {
  const root = makeRoot('{}', [])
  root.dataset.livecellCommandTransport = 'websocket'
  const browser = bootBrowser(root)
  const timers = manualTimers()
  if (limits) {
    const base = globalThis.fetch
    globalThis.fetch = (url, init) => (init?.body ? base(url, init) : Promise.resolve({ ok: true, json: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'], limits }) }))
  }
  new PageSession(new KxedHooks()).start()
  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', frame({ version: 1, page: 'page-a', event_id: socket.sent[0].event_id, revision: 3, assets: [], effects: [] }))
  await flush()
  return { browser, timers, socket }
}

function expectConnectionKept(browser, socket) {
  expect(socket.readyState).toBe(FakeWebSocket.OPEN)
  expect(FakeWebSocket.instances.length).toBe(1)
  expect(browser.httpRequests.length, '忙碌的命令不改走 POST').toBe(0)
  expect(named(browser.events, 'livecell:disconnected').length).toBe(0)
}

it('websocket 命令收到 busy 应答时，退避后在同一 socket 上重发', async () => {
  const { browser, timers, socket } = await attached()
  const pending = window.$kxed.send('save')
  const sent = socket.sent.at(-1)
  expect(sent.calls[0].method).toBe('save')

  socket.emit('message', busy(sent.event_id))
  await flush()
  expect(socket.sent.length, '重发要等退避到期').toBe(2)
  // harness 把 Math.random 固定为 0.5，首档退避恰为 250 ms。
  timers.fire(250)
  expect(socket.sent.length).toBe(3)
  expect(socket.sent[2]).toStrictEqual(sent)

  socket.emit('message', frame({ version: 1, page: 'page-a', event_id: sent.event_id, revision: 4, returns: ['save'], assets: [], effects: [] }))
  expect((await pending).value).toBe('save')
  expectConnectionKept(browser, socket)
  expect(named(browser.events, 'livecell:error').length).toBe(0)
})

it('有限次重试后仍忙碌时，websocket 命令按命令错误失败，socket 保留', async () => {
  const { browser, timers, socket } = await attached()
  const pending = window.$kxed.send('save')
  const failure = expect(pending).rejects.toSatisfy((error) => error.name === 'KxedCommandError' && error.code === 'busy')
  const sent = socket.sent.at(-1)

  for (const [resends, backoff] of [
    [3, 250],
    [4, 750],
  ]) {
    socket.emit('message', busy(sent.event_id))
    await flush()
    timers.fire(backoff)
    expect(socket.sent.length).toBe(resends)
  }
  socket.emit('message', busy(sent.event_id))
  await failure
  expect(socket.sent.length, '重试次数和 POST 的 503 重试一样有上限').toBe(4)
  expectConnectionKept(browser, socket)
})

it('剩余预算不够再等一次页锁时，再次忙碌的 websocket 命令按 busy 命令错误失败，不改走 POST', async () => {
  const { browser, timers, socket } = await attached({ operations: 128, request_bytes: 65536, store_bytes: 262144, command_timeout_ms: 20000 })
  const now = performance.now.bind(performance)
  let clock = 1_000_000
  performance.now = () => clock
  try {
    const pending = window.$kxed.send('save')
    const failure = expect(pending).rejects.toSatisfy((error) => error.name === 'KxedCommandError' && error.code === 'busy')
    await flush()
    const sent = socket.sent.at(-1)
    socket.emit('message', frame({ $kxed: 'ack', id: sent.event_id }))

    // 服务端每回一次 busy 都先等满 20s 页锁：第一次时剩余预算还容得下再等一轮，第二次已容不下。
    clock += 20000
    socket.emit('message', busy(sent.event_id))
    await flush()
    clock += 250
    timers.fire(250)
    expect(socket.sent.length).toBe(3)

    clock += 20000
    socket.emit('message', busy(sent.event_id))
    await flush()
    timers.fire()
    expect(socket.sent.length, '预算不够再等一次页锁时不再重发').toBe(3)
    expectConnectionKept(browser, socket)
    await failure
  } finally {
    performance.now = now
  }
})

it('命令回退到 POST 后才应用到的 busy 应答被丢弃，以 POST 结果结束命令', async () => {
  const { browser, socket } = await attached()
  const pending = window.$kxed.send('save')
  const sent = socket.sent.at(-1)

  // 前一条推送等 morph 帧时 busy 回执排在响应链上，随后 socket 断开、命令以同一 event_id 改走 POST。
  socket.emit('message', frame({ version: 1, page: 'page-a', revision: 3, assets: [], effects: [{ kind: 'morph', target: 'page-a', html: '<main id="lc-page-a">push</main>' }] }))
  socket.emit('message', busy(sent.event_id))
  socket.emit('close')
  await flush()
  expect(browser.httpRequests.length).toBe(1)
  expect(browser.httpRequests[0].request.event_id).toBe(sent.event_id)

  const { request, resolve } = browser.httpRequests[0]
  resolve({ ok: true, status: 200, headers: { get: () => 'application/json' }, json: async () => ({ version: 1, page: 'page-a', event_id: request.event_id, revision: 4, returns: ['save'], assets: [], effects: [] }) })
  const result = await pending
  expect(result.revision).toBe(4)
  expect(result.value).toBe('save')
})

it('busy 退避期间 socket 断开时命令交给 POST，定时器不再重发', async () => {
  const { browser, timers, socket } = await attached()
  const pending = window.$kxed.send('save')
  const sent = socket.sent.at(-1)
  socket.emit('message', busy(sent.event_id))
  await flush()
  socket.emit('close')
  timers.fire(250)
  expect(socket.sent.length, '被唤醒的退避不在任何 socket 上重发').toBe(2)
  expect(browser.httpRequests.length).toBe(1)

  const { request, resolve } = browser.httpRequests[0]
  expect(request.event_id).toBe(sent.event_id)
  resolve({ ok: true, status: 200, headers: { get: () => 'application/json' }, json: async () => ({ version: 1, page: 'page-a', event_id: request.event_id, revision: 4, returns: ['save'], assets: [], effects: [] }) })
  expect((await pending).revision).toBe(4)
})

it('busy 退避期间页面隐藏时拒绝命令，定时器不再重发', async () => {
  const { browser, timers, socket } = await attached()
  Object.defineProperty(globalThis, 'navigator', { value: { sendBeacon: () => true }, configurable: true })
  const pending = window.$kxed.send('save')
  const closed = expect(pending).rejects.toThrow(/Livecell page closed/)
  socket.emit('message', busy(socket.sent.at(-1).event_id))
  await flush()
  browser.windowEvents.fire('pagehide', { persisted: false })
  await closed
  timers.fire(250)
  expect(socket.sent.length).toBe(2)
  expect(browser.httpRequests.length).toBe(0)
})
