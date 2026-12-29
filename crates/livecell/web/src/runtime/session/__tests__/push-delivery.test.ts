import { expect, it } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import { defined } from '#tests/defined'
import { FakeWebSocket, bootBrowser, flush, makeRoot, manualTimers, type BrowserEvent } from '#tests/remount-harness'

const nth = <T>(items: T[], index: number) => defined(items.at(index), `第 ${index} 项`)

const connectResponse = (socket: FakeWebSocket, revision: number) => ({ data: JSON.stringify({ version: 1, page: 'page-a', event_id: nth(socket.sent, 0).event_id, revision, assets: [], effects: [] }) })

async function connectedSession(commandTransport = 'websocket') {
  const root = makeRoot('{}', [])
  if (commandTransport === 'websocket') root.dataset.livecellCommandTransport = 'websocket'
  const browser = bootBrowser(root)
  new PageSession(new KxedHooks()).start()
  const socket = nth(FakeWebSocket.instances, 0)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', connectResponse(socket, 3))
  await flush()
  return { ...browser, root, socket }
}

const named = (events: BrowserEvent[], type: string) => events.filter((event) => event.type === type)

it('写在较新命令回复之后的推送照常应用，revision 不回退', async () => {
  const { socket, root, events } = await connectedSession()
  const pending = window.$kxed.send('save')
  const request = nth(socket.sent, -1)
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: request.event_id, revision: 4, returns: ['saved'], assets: [], effects: [] }) })
  expect((await pending).value).toBe('saved')

  // 跨节点代理先写出命令回程，再写出 owner 在命令执行前投递的推送。
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', revision: 3, assets: [], effects: [{ kind: 'event', name: 'room:moved', payload: { seat: 2 } }] }) })
  await flush()
  expect(named(events, 'room:moved').map((event) => event.detail)).toStrictEqual([{ seat: 2 }])
  expect(root.dataset.livecellRevision).toBe('4')

  void window.$kxed.send('again').catch(() => undefined)
  expect(socket.sent.at(-1)?.revision, '下一条命令仍带最新的 revision').toBe(4)
  expect(named(events, 'livecell:error').length).toBe(0)
})

it('websocket 重连完成握手时不上报推送缺口', async () => {
  const { events, windowEvents } = await connectedSession()

  const timers = manualTimers()
  nth(FakeWebSocket.instances, 0).emit('close')
  windowEvents.fire('online')
  timers.fire(500)
  const socket = nth(FakeWebSocket.instances, -1)
  expect(FakeWebSocket.instances.length).toBe(2)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', connectResponse(socket, 3))
  await flush()

  expect(named(events, 'livecell:connected').length).toBe(2)
  expect(named(events, 'livecell:realtime-lagged').length, '握手响应补上了错过的推送').toBe(0)
})

it('连接就绪时触发 online 会弃掉 socket 并重连，不发缺口事件', async () => {
  const { events, windowEvents } = await connectedSession()
  const timers = manualTimers()
  windowEvents.fire('online')
  expect(FakeWebSocket.instances[0]?.readyState, '网络恢复后，就绪的 socket 可能已经半开').toBe(FakeWebSocket.CLOSING)
  expect(named(events, 'livecell:disconnected').length).toBe(1)

  timers.fire(500)
  expect(FakeWebSocket.instances.length).toBe(2)
  const socket = nth(FakeWebSocket.instances, 1)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', connectResponse(socket, 3))
  await flush()
  expect(named(events, 'livecell:connected').length).toBe(2)
  expect(named(events, 'livecell:realtime-lagged').length).toBe(0)
})

it('页面可见时探测就绪的连接，探测没有应答就重连', async () => {
  const { events, documentEvents, socket } = await connectedSession()
  const timers = manualTimers()
  documentEvents.fire('visibilitychange')
  expect(socket.sent.at(-1)).toStrictEqual({ $kxed: 'ping', id: 'probe' })
  expect(named(events, 'livecell:disconnected').length).toBe(0)

  timers.fire(8000)
  expect(socket.readyState, '探测没有应答说明空闲 socket 已经半开').toBe(FakeWebSocket.CLOSING)
  expect(named(events, 'livecell:disconnected').length).toBe(1)
  timers.fire(500)
  const next = nth(FakeWebSocket.instances, 1)
  next.readyState = FakeWebSocket.OPEN
  next.emit('open')
  next.emit('message', connectResponse(next, 3))
  await flush()
  expect(named(events, 'livecell:connected').length).toBe(2)
  expect(named(events, 'livecell:realtime-lagged').length).toBe(0)
})

it('websocket 命令在途时，可见的页面不做探测', async () => {
  const { events, documentEvents, socket } = await connectedSession()
  manualTimers()
  void window.$kxed.send('save').catch(() => undefined)
  socket.emit('message', { data: JSON.stringify({ $kxed: 'ack', id: nth(socket.sent, -1).event_id }) })
  documentEvents.fire('visibilitychange')
  expect(!socket.sent.some((frame) => frame.$kxed === 'ping'), '服务端要等命令返回后才读下一帧').toBeTruthy()
  expect(socket.readyState).toBe(FakeWebSocket.OPEN)
  expect(named(events, 'livecell:disconnected').length).toBe(0)
})

it('POST 或 QUERY 命令持有页面锁时，可见的页面不做探测', async () => {
  for (const send of [() => window.$kxed.request.post({ calls: [{ method: 'save' }] }), () => window.$kxed.request.query({ calls: [{ method: 'lookup' }] })]) {
    const { events, documentEvents, socket, httpRequests } = await connectedSession()
    manualTimers()
    void send().catch(() => undefined)
    await flush()
    expect(httpRequests.length).toBe(1)
    documentEvents.fire('visibilitychange')
    expect(!socket.sent.some((frame) => frame.$kxed === 'ping'), '等页面锁的推送会让服务端停止读帧').toBeTruthy()
    expect(socket.readyState).toBe(FakeWebSocket.OPEN)
    expect(named(events, 'livecell:disconnected').length).toBe(0)
  }
})

it('探测收到确认后保留连接，不上报推送缺口', async () => {
  const { events, documentEvents, socket } = await connectedSession()
  const timers = manualTimers()
  documentEvents.fire('visibilitychange')
  expect(socket.sent.at(-1)?.$kxed).toBe('ping')
  socket.emit('message', { data: JSON.stringify({ $kxed: 'ack', id: 'probe' }) })
  timers.fire(8000)
  expect(socket.readyState).toBe(FakeWebSocket.OPEN)
  expect(FakeWebSocket.instances.length).toBe(1)
  expect(named(events, 'livecell:disconnected').length).toBe(0)
  expect(named(events, 'livecell:realtime-lagged').length).toBe(0)
})
