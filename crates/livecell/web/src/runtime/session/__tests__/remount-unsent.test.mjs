import { expect, it } from 'vite-plus/test'
import { CommandPump } from '../command-pump'
import { LivecellRemountError } from '#runtime/protocol/errors'
import { KxedHooks } from '#runtime/behavior/hooks'

function harness() {
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  globalThis.HTMLElement = class {}
  globalThis.window = { location: { href: 'http://example.test/a' }, addEventListener() {}, dispatchEvent: () => true, setTimeout: () => 1, clearTimeout() {} }
  const sent = []
  const failed = []
  const transports = {
    websocketReady: () => false,
    post: (message) => sent.push(message),
    cancelPost() {},
    capabilities: async () => ({ protocol: 1, transport: [], limits: {} }),
  }
  const state = { page: 'page-a', revision: 0, commandTransport: 'http', read: () => true }
  const pump = new CommandPump(
    new KxedHooks(),
    transports,
    state,
    (item, id) => ({ ...item, event_id: id || 'e' + sent.length }),
    (command, error) => failed.push({ command, error }),
  )
  return { pump, sent, failed }
}

const save = (kind = 'event') => ({ scope: 'page-a', target: 'save', payload: {}, kind, loading: null, replace: false, operation: 'batch', preferredTransport: 'post' })

it('页面重挂载期间进队的命令按未发送拒绝，并上报给失败提示', async () => {
  const { pump, sent, failed } = harness()
  pump.pauseForRemount()
  const command = save()
  await expect(pump.enqueue(command)).rejects.toSatisfy((error) => error instanceof LivecellRemountError && error.sent === false)
  expect(sent.length, '没有任何请求到达服务端').toBe(0)
  expect(failed.length).toBe(1)
  expect(failed[0].command).toBe(command)
  expect(failed[0].error instanceof LivecellRemountError && failed[0].error.sent === false).toBeTruthy()
})

it('命令泵为重挂载暂停时，重挂载命令本身照常发出', () => {
  const { pump, sent, failed } = harness()
  pump.pauseForRemount()
  void pump.enqueue(save('remount')).catch(() => {})
  expect(sent.length).toBe(1)
  expect(failed).toStrictEqual([])
})
