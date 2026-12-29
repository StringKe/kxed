import { expect, it, vi } from 'vite-plus/test'
import { CommandPump } from '../command-pump'
import { PageSession } from '../page-session'
import type { LivecellPageState } from '../page-state'
import { KxedHooks } from '#runtime/behavior/hooks'
import type { Command, CommandKind, WireMessage } from '#runtime/protocol/index'
import type { TransportManager } from '#runtime/transport/manager'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'

function bootWindow() {
  vi.stubGlobal('CustomEvent', class {})
  vi.stubGlobal('window', { addEventListener() {}, dispatchEvent: () => true, setTimeout: () => 1, clearTimeout() {} })
}

function command(kind: CommandKind, scope = 'detached'): Command {
  return { scope, target: kind === 'remount' ? '/docs' : 'save', payload: {}, kind, loading: null, replace: false, operation: 'batch', preferredTransport: 'post' }
}

interface PageStateStub {
  page: string
  detached: boolean
  read: () => boolean
}

function harness(attach: (state: PageStateStub) => Promise<boolean>) {
  bootWindow()
  const sent: (WireMessage & Pick<Command, 'scope'>)[] = []
  const transports = fake<TransportManager>({
    websocketReady: () => false,
    websocketSend() {},
    post: (message: (typeof sent)[number]) => sent.push(message),
    query() {},
    replayPost() {},
    cancelPost() {},
    start() {},
    stop() {},
    websocketDegraded: () => false,
  })
  const state = { page: 'detached', detached: true, read: () => true }
  const pump = new CommandPump(
    new KxedHooks(),
    transports,
    fake<LivecellPageState>(state),
    (item, id) => fake<WireMessage>({ ...item, event_id: id ?? 'e' + sent.length }),
    undefined,
    () => attach(state),
  )
  return { pump, sent, state }
}

it('可缓存页面的首条命令等挂载完成，以新页面的标识发出', async () => {
  let mounts = 0
  const { pump, sent } = harness(async (state) => {
    mounts += 1
    state.page = 'live-page'
    state.detached = false
    return true
  })
  void pump.enqueue(command('event')).catch(() => undefined)
  await new Promise((resolve) => setTimeout(resolve))
  expect(mounts).toBe(1)
  expect(sent.length).toBe(1)
  expect(defined(sent[0]).target).toBe('save')
  expect(defined(sent[0]).scope).toBe('live-page')
})

it('可缓存页面挂载失败时命令被拒绝，且从不发出', async () => {
  const { pump, sent } = harness(async () => false)
  await expect(pump.enqueue(command('event'))).rejects.toThrow(/could not be mounted/)
  expect(sent.length).toBe(0)
})

it('挂载请求本身立即发出，不等它自己执行的挂载', () => {
  let mounts = 0
  const { pump, sent } = harness(async () => {
    mounts += 1
    return true
  })
  void pump.enqueue(command('remount')).catch(() => undefined)
  expect(mounts).toBe(0)
  expect(sent.length).toBe(1)
})

it('detached 页面导航时只赋值同源的 http 或 https 地址，其余地址报错', async () => {
  const assigned: string[] = []
  const root = {
    isConnected: true,
    dataset: {
      livecellEndpoint: '/_livecell',
      livecellConnection: 'detached',
      livecellPage: 'detached',
      livecellCsrf: 'detached',
      livecellRevision: '0',
      livecellDetached: '',
    },
  }
  vi.stubGlobal('CustomEvent', class {})
  vi.stubGlobal('document', {
    querySelector: (selector: string) => (selector === '[data-livecell-page]' ? root : null),
    getElementById: () => root,
    addEventListener() {},
  })
  vi.stubGlobal('window', {
    location: {
      href: 'https://app.example.test/docs/intro',
      origin: 'https://app.example.test',
      assign: (url: string) => assigned.push(url),
    },
    addEventListener() {},
    dispatchEvent: () => true,
    setTimeout: () => 1,
    clearTimeout() {},
  })
  const session = new PageSession(new KxedHooks())
  expect(root.dataset.livecellDetached).toBe('')
  for (const unsafe of ['javascript:alert(1)', 'data:text/html,<script>alert(1)</script>', 'https://evil.example.test/phish', '//evil.example.test/phish', 'http://app.example.test/downgrade', 'http://[::1']) {
    await expect(session.navigate(unsafe), unsafe).rejects.toThrow(/Unsafe Livecell navigation URL/)
  }
  expect(assigned).toStrictEqual([])

  void session.navigate('/docs/next?tab=api')
  void session.navigate('https://app.example.test/pricing')
  expect(assigned).toStrictEqual(['https://app.example.test/docs/next?tab=api', 'https://app.example.test/pricing'])
})
