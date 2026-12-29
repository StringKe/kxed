import { expect, it, vi } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { clearDirtyFields, isControlUnconfirmed, markControlDirty } from '#runtime/dom/form-dirty'
import { KxedHooks } from '#runtime/behavior/hooks'
import type { WireMessage } from '#runtime/protocol/index'
import { deferAlpine } from '#tests/alpine-boot'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { BrowserEvent, FakeWebSocket, flush, settleFrames } from '#tests/remount-harness'

function createFormHarness() {
  const httpRequests: { request: WireMessage; reply: (body: object) => void }[] = []
  const listeners = new Map<string, Set<(event: BrowserEvent) => void>>()
  const root = {
    isConnected: true,
    dataset: {
      livecellEndpoint: '/_livecell',
      livecellConnection: 'conn-a',
      livecellPage: 'page-a',
      livecellCommandTransport: 'post',
      livecellCsrf: 'csrf-a',
      livecellRevision: '0',
      livecellGuard: 'app',
    },
    querySelector: () => null,
    querySelectorAll: (_selector: string): object[] => [],
    addEventListener() {},
    removeEventListener() {},
    getAttribute: () => null,
    setAttribute() {},
  }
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
    getElementById: (id: string) => (id === 'lc-' + root.dataset.livecellPage ? root : null),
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
    Kxed: { patchDomTree: (target: unknown) => target },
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
  const session = new PageSession(hooks)
  session.start()
  return { root, hooks, httpRequests }
}

const wire = (page: string, revision: number, effects: object[], extra: object = {}) => ({ version: 1, page, revision, assets: [], effects, ...extra })

// 带正文控件的最小表单：控件的值由用例改写，表单只回答 closest 与 querySelectorAll。
function bodyForm(value: string) {
  const form: HTMLFormElement = fake<HTMLFormElement>({ tagName: 'FORM', closest: (sel: string) => (sel === 'form' ? form : null), querySelectorAll: () => [bodyEl] })
  const bodyEl = fake<HTMLTextAreaElement>({
    nodeType: 1,
    tagName: 'TEXTAREA',
    value,
    dataset: { livecellBind: 'field:body' },
    getAttribute: (name: string) => (name === 'data-livecell-bind' ? 'field:body' : null),
    closest: (sel: string) => (sel === 'form' ? form : null),
  })
  return { form, bodyEl }
}

it('#1.1 排队中的旧值更新或与控件不一致的显式更新，都不确认更新的草稿', async () => {
  const h = createFormHarness()
  clearDirtyFields()
  const { form, bodyEl } = bodyForm('one')
  h.root.querySelectorAll = (sel) => (sel.includes('form') ? [form] : [bodyEl])
  Object.assign(defined(window.Kxed, 'window.Kxed'), {
    patchDomTree: (target: unknown, html: string) => {
      if (target === h.root && !isControlUnconfirmed(bodyEl)) bodyEl.value = html
      return target
    },
  })

  markControlDirty(bodyEl)
  const pTitle = window.$kxed.request.update('field:title', 'Trial backlog', { transport: 'post' })
  const pBody = window.$kxed.request.update('field:body', 'one', { transport: 'post' })
  await flush()

  // 正文请求仍在队列中时用户继续输入 fresh。
  bodyEl.value = 'fresh'
  markControlDirty(bodyEl)

  const titleReq = defined(h.httpRequests.shift(), '标题请求')
  titleReq.reply(wire('page-a', 1, [{ kind: 'morph', target: 'page-a', html: 'one' }], { event_id: titleReq.request.event_id }))
  await pTitle
  await flush()

  const bodyReq = defined(h.httpRequests.shift(), '正文请求')
  expect(bodyReq.request.updates[0]?.value).toBe('one')
  bodyReq.reply(wire('page-a', 2, [{ kind: 'morph', target: 'page-a', html: 'one' }], { event_id: bodyReq.request.event_id }))
  await pBody
  await settleFrames()

  expect(bodyEl.value, '排队的旧载荷不能覆盖更新的草稿').toBe('fresh')
  expect(isControlUnconfirmed(bodyEl), '更新的草稿版本必须保持未确认').toBe(true)

  // 控件已为 fresh 时显式入队旧值 one，同样不得确认 fresh。
  const pExplicitOld = window.$kxed.request.update('field:body', 'one', { transport: 'post' })
  await flush()
  const oldReq = defined(h.httpRequests.shift(), '旧值请求')
  oldReq.reply(wire('page-a', 3, [{ kind: 'morph', target: 'page-a', html: 'one' }], { event_id: oldReq.request.event_id }))
  await pExplicitOld
  await settleFrames()

  expect(bodyEl.value).toBe('fresh')
  expect(isControlUnconfirmed(bodyEl)).toBe(true)

  // 发送与当前控件一致的 fresh 后才确认草稿。
  const pFresh = window.$kxed.request.update('field:body', 'fresh', { transport: 'post' })
  await flush()
  const freshReq = defined(h.httpRequests.shift(), '新值请求')
  freshReq.reply(wire('page-a', 4, [{ kind: 'morph', target: 'page-a', html: 'fresh' }], { event_id: freshReq.request.event_id }))
  await pFresh
  await settleFrames()

  expect(isControlUnconfirmed(bodyEl)).toBe(false)
  clearDirtyFields()
})

it('#1.1 DOM 补丁应用失败时不确认排队的脏字段快照', async () => {
  const h = createFormHarness()
  clearDirtyFields()
  const { form, bodyEl } = bodyForm('draft')
  h.root.querySelectorAll = (sel) => (sel.includes('form') ? [form] : [bodyEl])
  h.hooks.patchFrame = () => false

  markControlDirty(bodyEl)
  const pending = window.$kxed.request.update('field:body', 'draft', { transport: 'post' })
  const rejected = expect(pending).rejects.toThrow(/patch desynced/)
  await flush()
  const req = defined(h.httpRequests.shift(), '正文请求')
  req.reply(wire('page-a', 1, [{ kind: 'patch', target: 'page-a', frame: { base_seq: 9, next_seq: 10, templates: [], ops: [] } }], { event_id: req.request.event_id }))
  await rejected

  expect(isControlUnconfirmed(bodyEl), 'DOM 应用失败时草稿必须保持未确认').toBe(true)
  clearDirtyFields()
})
