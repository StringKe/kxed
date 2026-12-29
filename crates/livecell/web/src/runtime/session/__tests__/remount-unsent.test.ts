import { expect, it, vi } from 'vite-plus/test'
import { CommandPump } from '../command-pump'
import type { LivecellPageState } from '../page-state'
import { LivecellRemountError } from '#runtime/protocol/errors'
import { KxedHooks } from '#runtime/behavior/hooks'
import type { Command, CommandKind, WireMessage } from '#runtime/protocol/index'
import type { TransportManager } from '#runtime/transport/manager'
import { fake } from '#tests/fake'

function harness() {
  vi.stubGlobal(
    'CustomEvent',
    class {
      type: string
      detail: unknown
      constructor(type: string, options: { detail?: unknown } = {}) {
        this.type = type
        this.detail = options.detail
      }
    },
  )
  vi.stubGlobal('HTMLElement', class {})
  vi.stubGlobal('window', { location: { href: 'http://example.test/a' }, addEventListener() {}, dispatchEvent: () => true, setTimeout: () => 1, clearTimeout() {} })
  const sent: WireMessage[] = []
  const failed: { command: Command; error: unknown }[] = []
  const transports = fake<TransportManager>({
    websocketReady: () => false,
    post: (message: WireMessage) => sent.push(message),
    cancelPost() {},
    capabilities: async () => ({ protocol: 1, transport: [], limits: {} }),
  })
  const state = fake<LivecellPageState>({ page: 'page-a', revision: 0, commandTransport: 'http', read: () => true })
  const pump = new CommandPump(
    new KxedHooks(),
    transports,
    state,
    (item, id) => fake<WireMessage>({ ...item, event_id: id ?? 'e' + sent.length }),
    (command, error) => failed.push({ command, error }),
  )
  return { pump, sent, failed }
}

const save = (kind: CommandKind = 'event'): Command => ({ scope: 'page-a', target: 'save', payload: {}, kind, loading: null, replace: false, operation: 'batch', preferredTransport: 'post' })

it('页面重挂载期间进队的命令按未发送拒绝，并上报给失败提示', async () => {
  const { pump, sent, failed } = harness()
  pump.pauseForRemount()
  const command = save()
  await expect(pump.enqueue(command)).rejects.toSatisfy((error: unknown) => error instanceof LivecellRemountError && !error.sent)
  expect(sent.length, '没有任何请求到达服务端').toBe(0)
  expect(failed.length).toBe(1)
  expect(failed[0]?.command).toBe(command)
  const error = failed[0]?.error
  expect(error instanceof LivecellRemountError && !error.sent).toBeTruthy()
})

it('命令泵为重挂载暂停时，重挂载命令本身照常发出', () => {
  const { pump, sent, failed } = harness()
  pump.pauseForRemount()
  void pump.enqueue(save('remount')).catch(() => {})
  expect(sent.length).toBe(1)
  expect(failed).toStrictEqual([])
})
