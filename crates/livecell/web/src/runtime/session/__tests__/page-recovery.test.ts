import { expect, it, vi } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import type { WireMessage } from '#runtime/protocol/index'
import { defined } from '#tests/defined'
import { FakeWebSocket, bootBrowser, flush, makeRoot, manualTimers, type BrowserEvent } from '#tests/remount-harness'

const nth = <T>(items: T[], index: number) => defined(items.at(index), `第 ${index} 项`)

function httpError(status: number, body: object = { error: 'app_error', message: 'rejected', status }) {
  return { ok: false, status, headers: new Headers(), json: async () => body }
}

function wireResponse(request: WireMessage, revision: number) {
  return { ok: true, json: async () => ({ version: 1, page: 'page-a', event_id: request.event_id, revision, returns: [request.calls[0]?.method], assets: [], effects: [] }) }
}

function startSession() {
  const browser = bootBrowser(makeRoot('{}', []))
  new PageSession(new KxedHooks()).start()
  return browser
}

const named = (events: BrowserEvent[], type: string) => events.filter((event) => event.type === type)

it('事件被 403 拒绝时失败关闭，并经 HTTP 管线重新加载页面', async () => {
  const { httpRequests, events, assigned } = startSession()
  const pending = window.$kxed.send('save')
  const failure = expect(pending).rejects.toThrow(/Livecell HTTP 403/)
  nth(httpRequests, 0).resolve(httpError(403))
  await failure
  await flush()

  expect(named(events, 'livecell:unauthorized').length).toBe(1)
  expect(assigned).toStrictEqual(['http://example.test/a'])
  expect(nth(FakeWebSocket.instances, 0).readyState, 'socket 已停止').toBe(FakeWebSocket.CLOSING)
  await expect(window.$kxed.send('later')).rejects.toThrow(/Livecell page closed/)
  expect(httpRequests.length, '访问者被拒绝后不再发送任何请求').toBe(1)
})

it('时间窗内重新加载后又被拒绝时，只上报，不循环重新加载', async () => {
  const { httpRequests, events, assigned } = startSession()
  const stored = new Map([['kxed:livecell:reauthenticate', String(Date.now())]])
  Object.assign(window, { sessionStorage: { getItem: (key: string) => stored.get(key) ?? null, setItem: (key: string, value: string) => stored.set(key, value) } })
  const failure = expect(window.$kxed.send('save')).rejects.toThrow()
  nth(httpRequests, 0).resolve(httpError(401))
  await failure
  await flush()

  expect(assigned).toStrictEqual([])
  expect(named(events, 'livecell:expired').map((event) => event.detail)).toStrictEqual([{ reason: 'unauthorized' }])
})

it('事件收到 page_gone 时页面过期，不重新加载', async () => {
  const { httpRequests, events, assigned } = startSession()
  const failure = expect(window.$kxed.send('save')).rejects.toThrow()
  nth(httpRequests, 0).resolve(httpError(404, { error: 'page_gone', message: 'the livecell page is no longer live on this process', status: 404 }))
  await failure
  await flush()

  expect(named(events, 'livecell:expired').map((event) => event.detail)).toStrictEqual([{ reason: 'gone' }])
  expect(assigned).toStrictEqual([])
  await expect(window.$kxed.send('later')).rejects.toThrow(/Livecell page closed/)
})

it('不带 page_gone 错误码的 404 只算普通的命令失败', async () => {
  const { httpRequests, events } = startSession()
  const failure = expect(window.$kxed.send('$notifications.close')).rejects.toThrow()
  nth(httpRequests, 0).resolve(httpError(404, { error: 'app_error', message: 'the livecell notification is unknown or has already been consumed', status: 404 }))
  await failure
  await flush()

  expect(named(events, 'livecell:expired').length).toBe(0)
  void window.$kxed.send('later').catch(() => undefined)
  expect(httpRequests.length, '页面照常可用').toBe(2)
})

it('切页收到 403 时停留在当前页面', async () => {
  const { httpRequests, events, assigned } = startSession()
  const failure = expect(window.$kxed.navigate('/forbidden')).rejects.toThrow()
  nth(httpRequests, 0).resolve(httpError(403))
  await failure
  await flush()

  expect(named(events, 'livecell:unauthorized').length).toBe(0)
  expect(assigned).toStrictEqual([])
})

it('revision 冲突时重挂载，与服务端页面重新对齐', async () => {
  const { httpRequests } = startSession()
  const failure = expect(window.$kxed.send('save')).rejects.toThrow()
  nth(httpRequests, 0).resolve(httpError(409))
  await failure
  await flush()
  await flush()

  const remount = httpRequests.find((entry) => entry.request.kind === 'remount')
  expect(remount, '分叉的页面通过重挂载替换').toBeTruthy()
})

it('websocket 的 connect 收到 page_gone 时停止重连，页面过期', async () => {
  const { events } = startSession()
  const socket = nth(FakeWebSocket.instances, 0)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  const connect = nth(socket.sent, 0)
  expect(connect.kind).toBe('connect')
  socket.emit('message', {
    data: JSON.stringify({ version: 1, page: 'page-a', event_id: connect.event_id, revision: 3, assets: [], effects: [], error: { code: 'page_gone', message: 'the livecell page is no longer live', operation_index: 0, target: '$runtime' } }),
  })
  await flush()

  expect(named(events, 'livecell:connected').length, '握手不能完成').toBe(0)
  expect(named(events, 'livecell:expired').map((event) => event.detail)).toStrictEqual([{ reason: 'gone' }])
  expect(socket.readyState).toBe(FakeWebSocket.CLOSING)
  expect(FakeWebSocket.instances.length, '已失效的页面不安排重连').toBe(1)
})

function commandError(page: string, eventId: string, revision: number, code: string) {
  return JSON.stringify({ version: 1, page, event_id: eventId, revision, assets: [], effects: [], error: { code, message: code, operation_index: 0, target: '$runtime' } })
}

function openSocket() {
  const socket = nth(FakeWebSocket.instances, 0)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  return socket
}

it('websocket 的 connect 收到 unauthorized 时经 HTTP 管线重新加载，不重连', async () => {
  const { events, assigned } = startSession()
  const socket = openSocket()
  socket.emit('message', { data: commandError('page-a', nth(socket.sent, 0).event_id, 3, 'unauthorized') })
  await flush()
  socket.emit('close')
  await flush()

  expect(named(events, 'livecell:connected').length, '握手不能完成').toBe(0)
  expect(named(events, 'livecell:unauthorized').length).toBe(1)
  expect(assigned).toStrictEqual(['http://example.test/a'])
  expect(FakeWebSocket.instances.length, '会话被吊销时不按网络故障重试').toBe(1)
})

it('已接入的 socket 收到 unauthorized 时关闭页面，即使它的 event_id 早已结束', async () => {
  const { events, assigned } = startSession()
  const socket = openSocket()
  const connect = nth(socket.sent, 0).event_id
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: connect, revision: 3, assets: [], effects: [] }) })
  await flush()
  socket.emit('message', { data: commandError('page-a', connect, 3, 'unauthorized') })
  await flush()

  expect(named(events, 'livecell:unauthorized').length).toBe(1)
  expect(assigned).toStrictEqual(['http://example.test/a'])
  expect(socket.readyState).toBe(FakeWebSocket.CLOSING)
  await expect(window.$kxed.send('later')).rejects.toThrow(/Livecell page closed/)
})

it('websocket 的 connect 收到 revision_conflict 时重挂载，不完成握手', async () => {
  const { events, httpRequests } = startSession()
  const socket = openSocket()
  socket.emit('message', { data: commandError('page-a', nth(socket.sent, 0).event_id, 3, 'revision_conflict') })
  await flush()
  await flush()

  expect(named(events, 'livecell:connected').length).toBe(0)
  expect(
    httpRequests.find((entry) => entry.request.kind === 'remount'),
    '分叉的页面通过重挂载替换',
  ).toBeTruthy()
})

it('websocket 命令没有应答时，用同一个 event_id 改走 POST', async () => {
  const root = makeRoot('{}', [])
  root.dataset.livecellCommandTransport = 'websocket'
  const browser = bootBrowser(root)
  const timers = manualTimers()
  new PageSession(new KxedHooks()).start()
  const socket = nth(FakeWebSocket.instances, 0)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: nth(socket.sent, 0).event_id, revision: 3, assets: [], effects: [] }) })
  await flush()

  const pending = window.$kxed.send('save')
  const sent = nth(socket.sent, -1)
  expect(sent.calls[0]?.method).toBe('save')
  expect(browser.httpRequests.length).toBe(0)
  // 网络切换留下的半开 socket 既不回包也不触发 close。
  timers.fire(8000)
  expect(browser.httpRequests.length).toBe(1)
  expect(browser.httpRequests[0]?.request.event_id).toBe(sent.event_id)
  expect(socket.readyState, '半开的 socket 被弃用').toBe(FakeWebSocket.CLOSING)
  expect(named(browser.events, 'livecell:disconnected').length).toBe(1)

  nth(browser.httpRequests, 0).resolve(wireResponse(nth(browser.httpRequests, 0).request, 4))
  expect((await pending).value).toBe('save')
  expect(named(browser.events, 'livecell:error').length).toBe(0)

  // 弃掉半开 socket 后按首档退避重连，握手回执里的整页 HTML 追平推送缺口。
  timers.fire(125)
  expect(FakeWebSocket.instances.length).toBe(2)
  const fresh = nth(FakeWebSocket.instances, 1)
  fresh.readyState = FakeWebSocket.OPEN
  fresh.emit('open')
  await flush()
  expect(fresh.sent[0]?.kind).toBe('connect')
  expect(fresh.sent[0]?.revision).toBe(4)
  fresh.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: nth(fresh.sent, 0).event_id, revision: 4, assets: [], effects: [] }) })
  await flush()
  expect(named(browser.events, 'livecell:connected').length).toBe(2)
  expect(named(browser.events, 'livecell:realtime-lagged').length).toBe(0)
})

it('websocket 握手应答迟迟不来时，到客户端期限后弃用', async () => {
  const browser = bootBrowser(makeRoot('{}', []))
  const timers = manualTimers()
  new PageSession(new KxedHooks()).start()
  const socket = nth(FakeWebSocket.instances, 0)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  expect(socket.sent[0]?.kind).toBe('connect')

  timers.fire(10000)
  expect(socket.readyState).toBe(FakeWebSocket.CLOSING)
  expect(named(browser.events, 'livecell:disconnected').length).toBe(1)
  timers.fire(125)
  expect(FakeWebSocket.instances.length).toBe(2)

  // 建连阶段同样有期限：黑洞网络上 open 永远不来。
  timers.fire(10000)
  expect(FakeWebSocket.instances[1]?.readyState).toBe(FakeWebSocket.CLOSING)
  expect(named(browser.events, 'livecell:disconnected').length).toBe(2)
})

it('401 或 403 触发重新认证时，先把有改动的表单草稿存进 sessionStorage 再重新加载', async () => {
  const { httpRequests, assigned } = startSession()
  const store = new Map<string, string>()
  Object.assign(window, {
    sessionStorage: {
      getItem: (key: string) => store.get(key) ?? null,
      setItem: (key: string, value: unknown) => store.set(key, String(value)),
      removeItem: (key: string) => store.delete(key),
    },
  })
  class FakeInput {
    type = 'text'
    name = 'title'
    value = 'Unsaved 401 draft'
    defaultValue = ''
    disabled = false
    readOnly = false
    dataset = {}
    matches() {
      return false
    }
  }
  const prevInput = globalThis.HTMLInputElement
  vi.stubGlobal('HTMLInputElement', FakeInput)
  const draftInput = new FakeInput()
  Object.assign(document, { body: { querySelectorAll: () => [draftInput] } })
  try {
    const failure = expect(window.$kxed.send('save')).rejects.toThrow(/Livecell HTTP 401/)
    nth(httpRequests, 0).resolve(httpError(401))
    await failure
    await flush()

    expect(assigned).toStrictEqual(['http://example.test/a'])
    const saved = store.get('kxed:form-draft:/a')
    expect(saved, '重新认证跳转前必须保存有改动的表单草稿').toBeTruthy()
    const draft = JSON.parse(defined(saved, '表单草稿')) as { entries: Record<string, { value: string }> }
    expect(draft.entries['name:title']?.value).toBe('Unsaved 401 draft')
  } finally {
    vi.stubGlobal('HTMLInputElement', prevInput)
  }
})
