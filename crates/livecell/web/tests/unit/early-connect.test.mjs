import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../../src/client/page-session.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { FakeWebSocket, bootBrowser, flush, makeRoot, settleFrames } from './support/remount-harness.mjs'

function setupDeferredAlpine(root) {
  const env = bootBrowser(root)
  const alpine = {
    data() {},
    magic() {},
    morph(target, html) {
      env.morphs.push({ target, html })
    },
  }
  let triggerAlpineInit = null
  delete globalThis.window.Alpine
  const origAdd = globalThis.document.addEventListener
  globalThis.document.addEventListener = (name, handler, options) => {
    if (name === 'alpine:init') {
      triggerAlpineInit = () => {
        globalThis.window.Alpine = alpine
        handler()
      }
      return
    }
    return origAdd(name, handler, options)
  }
  return { ...env, triggerAlpineInit: () => triggerAlpineInit?.() }
}

test('PageSession starts WebSocket connection immediately when page root is present before alpine:init without duplicating sockets', async () => {
  const root = makeRoot('{}', [])
  const env = setupDeferredAlpine(root)

  new PageSession(new KxedHooks()).start()
  assert.equal(FakeWebSocket.instances.length, 1, 'WebSocket opens during runtime boot before alpine:init')

  // 即便在 alpine:init 之前就收到带 morph 的 connect 响应，morph 也会缓冲到 Alpine 就绪后才提交。
  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  assert.equal(socket.sent.length, 1)
  assert.equal(socket.sent[0].kind, 'connect')
  socket.emit('message', {
    data: JSON.stringify({
      version: 1,
      page: 'page-a',
      event_id: socket.sent[0].event_id,
      revision: 3,
      returns: [],
      assets: [],
      effects: [{ kind: 'morph', target: 'page-a', html: '<main id="lc-page-a">fresh</main>' }],
    }),
  })
  await settleFrames()
  assert.equal(env.morphs.length, 0, 'morph waits until alpine:init marks Alpine ready')

  env.triggerAlpineInit()
  assert.equal(FakeWebSocket.instances.length, 1, 'alpine:init does not create a second WebSocket')
  await settleFrames()
  assert.equal(env.morphs.length, 1, 'buffered morph commits once Alpine is ready')
  await flush()
  assert.ok(env.events.some((event) => event.type === 'livecell:connected'))
})

test('PageSession defers transport start until alpine:init when page root is not yet parsed at start time', () => {
  let root = null
  const env = setupDeferredAlpine(null)
  globalThis.document.querySelector = (selector) => (selector === '[data-livecell-page]' ? root : null)

  new PageSession(new KxedHooks()).start()
  assert.equal(FakeWebSocket.instances.length, 0, 'no socket before page root exists')

  root = makeRoot('{}', [])
  env.triggerAlpineInit()
  assert.equal(FakeWebSocket.instances.length, 1, 'socket starts once alpine:init sees page root')
})

test('detached cacheable page never opens a WebSocket eagerly on start or alpine:init', () => {
  const root = makeRoot('{}', [])
  root.dataset.livecellDetached = ''
  const env = setupDeferredAlpine(root)

  new PageSession(new KxedHooks()).start()
  assert.equal(FakeWebSocket.instances.length, 0)
  env.triggerAlpineInit()
  assert.equal(FakeWebSocket.instances.length, 0)
})
