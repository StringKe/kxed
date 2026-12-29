import { expect, it, vi } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedInteractions, type KxedInteractionHost } from '../interactions'
import { KxedHooks } from '#runtime/behavior/hooks'
import { LivecellResponseFormatError } from '#runtime/transport/http'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { FakeWebSocket, bootBrowser, flush, makeRoot } from '#tests/remount-harness'

type Listeners = Map<string, (event: object) => void>

const at = <T>(list: readonly T[], index: number) => defined(list.at(index), `第 ${index} 项`)
const on = (listeners: Listeners, name: string) => defined(listeners.get(name), `${name} 监听`)

function startSession() {
  const root = makeRoot('{}', [])
  root.dataset.livecellCommandTransport = 'websocket'
  const browser = bootBrowser(root)
  new PageSession(new KxedHooks()).start()
  return browser
}

it('设了 data-livecell-base 时，面板前缀之外的链接走浏览器原生跳转', () => {
  const listeners: Listeners = new Map()
  const navigations: string[] = []
  const assigned: string[] = []
  installGlobals(listeners, assigned)
  const page = new FakeElement({ livecellPage: 'page-a', livecellBase: '/admin/' })
  Object.assign(document, { pageRoot: page })
  const link = new FakeElement({ livecellNavigate: '' }, page)
  link.download = ''
  link.target = ''

  new KxedInteractions(fake<KxedInteractionHost>({ navigate: (url: string) => (navigations.push(url), Promise.resolve()) })).start()

  link.href = 'http://example.test/admin'
  const rootMatch = clickEvent(link)
  on(listeners, 'click')(rootMatch)
  expect(rootMatch.prevented).toBe(1)

  link.href = 'http://example.test/admin/users?page=2'
  const inside = clickEvent(link)
  on(listeners, 'click')(inside)
  expect(inside.prevented).toBe(1)

  for (const outsideHref of ['http://example.test/sitemap.xml', 'http://example.test/', 'http://example.test/administrator']) {
    link.href = outsideHref
    const event = clickEvent(link)
    on(listeners, 'click')(event)
    expect(event.prevented, `${outsideHref} 不能被拦截`).toBe(0)
  }
  expect(navigations).toStrictEqual(['/admin', '/admin/users?page=2'])
  expect(assigned).toStrictEqual([])
})

it('点击后 host.navigate 因非 Livecell 响应而拒绝时，回退到 window.location.assign', async () => {
  const listeners: Listeners = new Map()
  const assigned: string[] = []
  installGlobals(listeners, assigned)
  const page = new FakeElement({ livecellPage: 'page-a' })
  Object.assign(document, { pageRoot: page })
  const link = new FakeElement({ livecellNavigate: '' }, page)
  link.href = 'http://example.test/docs?lang=zh'
  link.download = ''
  link.target = ''

  new KxedInteractions(
    fake<KxedInteractionHost>({
      navigate: () => Promise.reject(new LivecellResponseFormatError(200, 'text/html; charset=utf-8')),
    }),
  ).start()

  const event = clickEvent(link)
  on(listeners, 'click')(event)
  expect(event.prevented).toBe(1)
  await flush()
  expect(assigned).toStrictEqual(['http://example.test/docs?lang=zh'])
})

it('navigate 收到 HTML 或 XML 等非 Livecell 响应时回退为整页跳转', async () => {
  for (const [path, contentType, body] of [
    ['/docs', 'text/html; charset=utf-8', '<!doctype html><html><body>SSR</body></html>'],
    ['/sitemap.xml', 'application/xml; charset=utf-8', '<?xml version="1.0"?><urlset/>'],
  ] as const) {
    const { httpRequests, assigned } = startSession()
    const failure = expect(window.$kxed.navigate(path)).rejects.toThrow(/not JSON/)
    at(httpRequests, 0).resolve({
      ok: true,
      status: 200,
      headers: new Headers({ 'content-type': contentType }),
      json: async () => JSON.parse(body) as unknown,
    })
    await failure
    await flush()
    expect(assigned).toStrictEqual([`http://example.test${path}`])
  }
})

it('navigate 收到不带 Livecell 标记的 JSON 响应时回退为整页跳转', async () => {
  const { httpRequests, assigned } = startSession()
  const failure = expect(window.$kxed.navigate('/api/status')).rejects.toThrow()
  at(httpRequests, 0).resolve({
    ok: true,
    status: 200,
    headers: new Headers({ 'content-type': 'application/json' }),
    json: async () => ({ ok: true }),
  })
  await failure
  await flush()
  expect(assigned).toStrictEqual(['http://example.test/api/status'])
})

it('navigate 遇到 websocket 的 not_found 或 HTTP 404 时回退为整页跳转', async () => {
  const wsBrowser = startSession()
  const socket = at(FakeWebSocket.instances, 0)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', {
    data: JSON.stringify({ version: 1, page: 'page-a', event_id: at(socket.sent, 0).event_id, revision: 3, assets: [], effects: [] }),
  })
  await flush()

  const wsFailure = expect(window.$kxed.navigate('/outside')).rejects.toSatisfy((error: { name: string; code: string }) => {
    expect(error.name).toBe('KxedCommandError')
    expect(error.code).toBe('not_found')
    return true
  })
  const nav = at(socket.sent, -1)
  socket.emit('message', {
    data: JSON.stringify({
      version: 1,
      page: 'page-a',
      event_id: nav.event_id,
      revision: 3,
      assets: [],
      effects: [],
      error: { code: 'not_found', message: 'not found', operation_index: 0, target: '/outside' },
    }),
  })
  await wsFailure
  await flush()
  expect(wsBrowser.assigned).toStrictEqual(['http://example.test/outside'])

  const httpBrowser = startSession()
  const notFound = expect(window.$kxed.navigate('/legacy')).rejects.toThrow()
  at(httpBrowser.httpRequests, 0).resolve({
    ok: false,
    status: 404,
    headers: new Headers({ 'content-type': 'application/json' }),
    json: async () => ({ error: 'not_found', message: 'not found', status: 404 }),
  })
  await notFound
  await flush()
  expect(httpBrowser.assigned).toStrictEqual(['http://example.test/legacy'])
})

class FakeElement {
  dataset: Record<string, string>
  parentElement: FakeElement | null
  isConnected = true
  declare href?: string
  declare download?: string
  declare target?: string

  constructor(dataset: Record<string, string> = {}, parentElement: FakeElement | null = null) {
    this.dataset = dataset
    this.parentElement = parentElement
  }

  closest(selector: string) {
    let element: FakeElement | null = this
    while (element) {
      if (selector === '[data-livecell-page]' && Object.hasOwn(element.dataset, 'livecellPage')) return element
      if (selector === '[data-livecell-navigate]' && Object.hasOwn(element.dataset, 'livecellNavigate')) return element
      element = element.parentElement
    }
    return null
  }
}

function installGlobals(listeners: Listeners, assigned: string[]) {
  vi.stubGlobal('Element', FakeElement)
  vi.stubGlobal('HTMLElement', FakeElement)
  vi.stubGlobal('HTMLInputElement', class {})
  vi.stubGlobal('HTMLSelectElement', class {})
  vi.stubGlobal('HTMLTextAreaElement', class {})
  const doc = {
    pageRoot: null as FakeElement | null,
    addEventListener: (name: string, handler: (event: object) => void) => listeners.set(name, handler),
    querySelector: (selector: string): FakeElement | null => (selector === '[data-livecell-page]' ? doc.pageRoot : null),
  }
  vi.stubGlobal('document', doc)
  vi.stubGlobal('window', {
    matchMedia: () => new EventTarget(),
    location: {
      href: 'http://example.test/admin/dashboard',
      origin: 'http://example.test',
      pathname: '/admin/dashboard',
      assign: (url: string) => assigned.push(url),
    },
    dispatchEvent: () => true,
    setTimeout,
    clearTimeout,
  })
}

function clickEvent(target: FakeElement) {
  return {
    target,
    button: 0,
    metaKey: false,
    ctrlKey: false,
    shiftKey: false,
    altKey: false,
    defaultPrevented: false,
    prevented: 0,
    preventDefault() {
      this.defaultPrevented = true
      this.prevented += 1
    },
  }
}
