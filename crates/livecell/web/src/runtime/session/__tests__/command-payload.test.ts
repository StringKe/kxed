import { expect, it } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import { defined } from '#tests/defined'
import { FakeWebSocket, bootBrowser, flush, makeRoot } from '#tests/remount-harness'

it('无法序列化的 payload 只让它自己的命令失败，WebSocket 与队列继续工作', async () => {
  const root = makeRoot('{}', [])
  root.dataset.livecellCommandTransport = 'websocket'
  const { events, httpRequests } = bootBrowser(root)
  const session = new PageSession(new KxedHooks())
  session.start()

  const socket = defined(FakeWebSocket.instances[0], 'WebSocket')
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: defined(socket.sent[0], '握手帧').event_id, revision: 3, assets: [], effects: [] }) })
  await flush()

  await expect(window.$kxed.send('save', { id: 1n })).rejects.toThrow(/not JSON serializable/)
  expect(socket.readyState, 'payload 出错不能关掉正常的连接').toBe(FakeWebSocket.OPEN)
  expect(events.some((event) => event.type === 'livecell:error' && /not JSON serializable/.test((event.detail as { message: string }).message))).toBeTruthy()

  const next = window.$kxed.send('save', { id: 1 })
  await flush()
  const sent = defined(socket.sent.at(-1), '发出的帧')
  expect(sent.kind).toBe('event')
  expect(httpRequests.length).toBe(0)
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: sent.event_id, revision: 4, returns: [true], assets: [], effects: [] }) })
  expect((await next).value).toBe(true)
})
