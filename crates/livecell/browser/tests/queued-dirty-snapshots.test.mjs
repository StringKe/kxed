import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { captureCommandDirtySnapshots, getCommandDirtySnapshots } from '../client/dirty-snapshots.ts'
import { PageSession } from '../client/page-session.ts'
import { clearDirtyFields, isControlUnconfirmed, markControlDirty } from '../dom/form-dirty.ts'
import { KxedHooks } from '../extensions/hooks.ts'
import { deferAlpine } from './support/alpine-boot.mjs'
import { BrowserEvent, FakeWebSocket, flush, settleFrames } from './support/remount-harness.mjs'

function createFormHarness() {
  const httpRequests = []
  const listeners = new Map()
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
    querySelectorAll: () => [],
    addEventListener() {},
    removeEventListener() {},
    getAttribute: () => null,
    setAttribute() {},
  }
  FakeWebSocket.instances.length = 0
  globalThis.CustomEvent = BrowserEvent
  globalThis.WebSocket = FakeWebSocket
  globalThis.HTMLElement = class {}
  globalThis.HTMLInputElement = class {}
  globalThis.HTMLSelectElement = class {}
  globalThis.HTMLTextAreaElement = class {}
  globalThis.document = {
    readyState: 'complete',
    visibilityState: 'visible',
    activeElement: null,
    head: { querySelectorAll: () => [] },
    addEventListener() {},
    querySelector: (sel) => (sel === '[data-livecell-page]' ? root : null),
    getElementById: (id) => (id === 'lc-' + root.dataset.livecellPage ? root : null),
  }
  globalThis.requestAnimationFrame = (cb) => setTimeout(() => cb(0), 0)
  globalThis.cancelAnimationFrame = () => {}
  globalThis.fetch = (_url, init) => {
    if (!init?.body) {
      return Promise.resolve({ ok: true, json: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'], limits: { operations: 128, request_bytes: 65536, store_bytes: 262144 } }) })
    }
    const request = JSON.parse(init.body)
    return new Promise((resolve) => {
      httpRequests.push({ request, reply: (body) => resolve({ ok: true, status: 200, headers: { get: () => null }, json: async () => body }) })
    })
  }
  globalThis.window = {
    Alpine: { magic() {} },
    Kxed: { patchDomTree: (target) => target },
    location: { href: 'http://example.test/', origin: 'http://example.test', pathname: '/', search: '', assign() {} },
    history: { pushState() {} },
    addEventListener(type, fn) {
      const set = listeners.get(type) || new Set()
      set.add(fn)
      listeners.set(type, set)
    },
    removeEventListener(type, fn) {
      listeners.get(type)?.delete(fn)
    },
    dispatchEvent(event) {
      for (const fn of listeners.get(event.type) || []) fn(event)
      return true
    },
    setTimeout,
    clearTimeout,
    scrollX: 0,
    scrollY: 0,
    scrollTo() {},
  }
  globalThis.history = globalThis.window.history
  Object.defineProperty(globalThis, 'navigator', { value: { sendBeacon: () => true }, configurable: true })
  deferAlpine(globalThis.window, globalThis.document)

  const hooks = new KxedHooks()
  const session = new PageSession(hooks)
  session.start()
  return { root, hooks, httpRequests }
}

const wire = (page, revision, effects, extra = {}) => ({ version: 1, page, revision, assets: [], effects, ...extra })

test('#1.1 queued stale update does not confirm newer draft typed while queued or explicitly mismatched', async () => {
  const h = createFormHarness()
  clearDirtyFields()
  const form = { tagName: 'FORM', closest: (sel) => (sel === 'form' ? form : null), querySelectorAll: () => [bodyEl] }
  const bodyEl = {
    nodeType: 1,
    tagName: 'TEXTAREA',
    value: 'one',
    dataset: { livecellBind: 'field:body' },
    getAttribute: (name) => (name === 'data-livecell-bind' ? 'field:body' : null),
    closest: (sel) => (sel === 'form' ? form : null),
  }
  h.root.querySelectorAll = (sel) => (sel.includes('form') ? [form] : [bodyEl])
  window.Kxed.patchDomTree = (target, html) => {
    if (target === h.root && !isControlUnconfirmed(bodyEl)) bodyEl.value = html
    return target
  }

  markControlDirty(bodyEl)
  const pTitle = window.$kxed.request.update('field:title', 'Trial backlog', { transport: 'post' })
  const pBody = window.$kxed.request.update('field:body', 'one', { transport: 'post' })
  await flush()

  // 正文请求仍在队列中时用户继续输入 fresh。
  bodyEl.value = 'fresh'
  markControlDirty(bodyEl)

  const titleReq = h.httpRequests.shift()
  titleReq.reply(wire('page-a', 1, [{ kind: 'morph', target: 'page-a', html: 'one' }], { event_id: titleReq.request.event_id }))
  await pTitle
  await flush()

  const bodyReq = h.httpRequests.shift()
  assert.equal(bodyReq.request.updates[0].value, 'one')
  bodyReq.reply(wire('page-a', 2, [{ kind: 'morph', target: 'page-a', html: 'one' }], { event_id: bodyReq.request.event_id }))
  await pBody
  await settleFrames()

  assert.equal(bodyEl.value, 'fresh', 'old queued payload must not overwrite newer draft')
  assert.equal(isControlUnconfirmed(bodyEl), true, 'newer draft version must remain unconfirmed')

  // 控件已为 fresh 时显式入队旧值 one，同样不得确认 fresh。
  const pExplicitOld = window.$kxed.request.update('field:body', 'one', { transport: 'post' })
  await flush()
  const oldReq = h.httpRequests.shift()
  oldReq.reply(wire('page-a', 3, [{ kind: 'morph', target: 'page-a', html: 'one' }], { event_id: oldReq.request.event_id }))
  await pExplicitOld
  await settleFrames()

  assert.equal(bodyEl.value, 'fresh')
  assert.equal(isControlUnconfirmed(bodyEl), true)

  // 发送与当前控件一致的 fresh 后才确认草稿。
  const pFresh = window.$kxed.request.update('field:body', 'fresh', { transport: 'post' })
  await flush()
  const freshReq = h.httpRequests.shift()
  freshReq.reply(wire('page-a', 4, [{ kind: 'morph', target: 'page-a', html: 'fresh' }], { event_id: freshReq.request.event_id }))
  await pFresh
  await settleFrames()

  assert.equal(isControlUnconfirmed(bodyEl), false)
  clearDirtyFields()
})

test('a json carrier holding rows binds its draft only to the command that sends the same rows', () => {
  clearDirtyFields()
  const form = { tagName: 'FORM', querySelectorAll: () => [carrier] }
  const carrier = {
    tagName: 'INPUT',
    type: 'hidden',
    value: '[{"a":1},[2]]',
    dataset: { livecellBind: 'field:rows', livecellValue: 'json' },
    getAttribute: (name) => (name === 'data-livecell-bind' ? 'field:rows' : null),
    closest: (sel) => (sel === 'form' ? form : null),
  }
  const root = { querySelectorAll: () => [form] }
  markControlDirty(carrier)
  const bound = (value) => {
    const command = { kind: 'event', loading: null, dispatch: { updates: [{ path: 'field:rows', value }] } }
    captureCommandDirtySnapshots(command, root)
    return (getCommandDirtySnapshots(command) ?? []).map((snapshot) => snapshot.path)
  }
  assert.deepEqual(bound([{ a: 1 }, [2]]), ['field:rows'])
  assert.deepEqual(bound([{ a: 1 }, [3]]), [])
  assert.deepEqual(bound([{ a: 2 }, [2]]), [])
  clearDirtyFields()
})

test('#1.1 failed DOM patch does not confirm queued dirty field snapshot', async () => {
  const h = createFormHarness()
  clearDirtyFields()
  const form = { tagName: 'FORM', closest: (sel) => (sel === 'form' ? form : null), querySelectorAll: () => [bodyEl] }
  const bodyEl = {
    nodeType: 1,
    tagName: 'TEXTAREA',
    value: 'draft',
    dataset: { livecellBind: 'field:body' },
    getAttribute: (name) => (name === 'data-livecell-bind' ? 'field:body' : null),
    closest: (sel) => (sel === 'form' ? form : null),
  }
  h.root.querySelectorAll = (sel) => (sel.includes('form') ? [form] : [bodyEl])
  h.hooks.patchFrame = () => false

  markControlDirty(bodyEl)
  const pending = window.$kxed.request.update('field:body', 'draft', { transport: 'post' })
  const rejected = assert.rejects(pending, /patch desynced/)
  await flush()
  const req = h.httpRequests.shift()
  req.reply(wire('page-a', 1, [{ kind: 'patch', target: 'page-a', frame: { base_seq: 9, next_seq: 10, templates: [], ops: [] } }], { event_id: req.request.event_id }))
  await rejected

  assert.equal(isControlUnconfirmed(bodyEl), true, 'failed DOM apply must keep draft unconfirmed')
  clearDirtyFields()
})
