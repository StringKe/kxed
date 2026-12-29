import { expect, it } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import { defined } from '#tests/defined'
import { FakeWebSocket, type FakeRoot, bootBrowser, flush, makeRoot, settleFrames } from '#tests/remount-harness'

function setupDeferredAlpine(root: FakeRoot | null) {
  // null 表示页面根节点还没解析出来；bootBrowser 只把它原样交给 querySelector 与 getElementById。
  const env = bootBrowser(root as FakeRoot)
  const alpine = {
    data() {},
    magic() {},
    morph(target: unknown, html: string) {
      env.morphs.push({ target, html })
    },
  }
  let triggerAlpineInit: (() => void) | undefined
  Reflect.deleteProperty(globalThis.window, 'Alpine')
  const origAdd = globalThis.document.addEventListener.bind(globalThis.document)
  Object.assign(globalThis.document, {
    addEventListener: (name: string, handler: () => void, options?: AddEventListenerOptions) => {
      if (name === 'alpine:init') {
        triggerAlpineInit = () => {
          Object.assign(globalThis.window, { Alpine: alpine })
          handler()
        }
        return
      }
      origAdd(name, handler, options)
    },
  })
  return { ...env, triggerAlpineInit: () => triggerAlpineInit?.() }
}

it('alpine:init 之前页面根节点已存在时，PageSession 立即建立 WebSocket 且不重复建连', async () => {
  const root = makeRoot('{}', [])
  const env = setupDeferredAlpine(root)

  new PageSession(new KxedHooks()).start()
  expect(FakeWebSocket.instances.length, 'runtime 启动时就建连，早于 alpine:init').toBe(1)

  // 即便在 alpine:init 之前就收到带 morph 的 connect 响应，morph 也会缓冲到 Alpine 就绪后才提交。
  const socket = defined(FakeWebSocket.instances[0], 'WebSocket')
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  expect(socket.sent.length).toBe(1)
  const handshake = defined(socket.sent[0], '握手帧')
  expect(handshake.kind).toBe('connect')
  socket.emit('message', {
    data: JSON.stringify({
      version: 1,
      page: 'page-a',
      event_id: handshake.event_id,
      revision: 3,
      returns: [],
      assets: [],
      effects: [{ kind: 'morph', target: 'page-a', html: '<main id="lc-page-a">fresh</main>' }],
    }),
  })
  await settleFrames()
  expect(env.morphs.length, 'morph 等到 alpine:init 标记 Alpine 就绪').toBe(0)

  env.triggerAlpineInit()
  expect(FakeWebSocket.instances.length, 'alpine:init 不再建第二条 WebSocket').toBe(1)
  await settleFrames()
  expect(env.morphs.length, 'Alpine 就绪后提交缓冲的 morph').toBe(1)
  await flush()
  expect(env.events.some((event) => event.type === 'livecell:connected')).toBeTruthy()
})

it('启动时页面根节点还没解析出来时，PageSession 等到 alpine:init 才启动传输', () => {
  let root: FakeRoot | null = null
  const env = setupDeferredAlpine(null)
  Object.assign(globalThis.document, { querySelector: (selector: string) => (selector === '[data-livecell-page]' ? root : null) })

  new PageSession(new KxedHooks()).start()
  expect(FakeWebSocket.instances.length, '页面根节点出现前不建连').toBe(0)

  root = makeRoot('{}', [])
  env.triggerAlpineInit()
  expect(FakeWebSocket.instances.length, 'alpine:init 时看到页面根节点才建连').toBe(1)
})

it('detached 的可缓存页面在启动与 alpine:init 时都不提前建 WebSocket', () => {
  const root = makeRoot('{}', [])
  root.dataset.livecellDetached = ''
  const env = setupDeferredAlpine(root)

  new PageSession(new KxedHooks()).start()
  expect(FakeWebSocket.instances.length).toBe(0)
  env.triggerAlpineInit()
  expect(FakeWebSocket.instances.length).toBe(0)
})
