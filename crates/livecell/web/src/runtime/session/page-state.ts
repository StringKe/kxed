import type { PushTransportMode } from '#runtime/transport/index'

function parsePushTransport(value: string | undefined): PushTransportMode {
  if (value === 'none' || value === 'sse' || value === 'websocket' || value === 'webtransport') return value
  return 'websocket'
}

// open -> failed（服务端 page 已不可用，页面停在原处）-> dropped（pagehide 离开）；open 也可直接 dropped，dropped 是终态。
type PageLifecycle = 'open' | 'failed' | 'dropped'

export class LivecellPageState {
  private element: HTMLElement | null = null
  private lifecycle: PageLifecycle = 'open'
  endpoint = ''
  connection = ''
  page = ''
  guard = ''
  csrf = ''
  revision = 0
  commandTransport: 'http' | 'websocket' = 'http'
  pushTransport: PushTransportMode = 'websocket'
  wtUrl = ''

  // failed 与 dropped 都不再发送命令、建立推送、重挂、提示过期或重载；两者都不可逆。
  get closed() {
    return this.lifecycle !== 'open'
  }

  get dropped() {
    return this.lifecycle === 'dropped'
  }

  // drop 之后服务端 page 不可用的结论不能把终态退回 failed，否则 bfcache 恢复时不会重新加载。
  fail() {
    if (this.lifecycle === 'open') this.lifecycle = 'failed'
  }

  // 返回 false 表示已经 drop 过，drop 的副作用（beacon、销毁 hooks）只执行一次。
  drop() {
    if (this.lifecycle === 'dropped') return false
    this.lifecycle = 'dropped'
    return true
  }

  root() {
    if (!this.element || !this.element.isConnected) this.element = document.querySelector<HTMLElement>('[data-livecell-page]')
    return this.element
  }

  // 可缓存首屏没有服务端 page，凭据是占位值：第一条命令之前要先经 remount 挂载，挂载响应写入真实凭据时清除标记。
  get detached() {
    return this.root()?.dataset.livecellDetached !== undefined
  }

  readPushConfig() {
    const element = this.root()
    if (!element) return
    this.commandTransport = element.dataset.livecellCommandTransport === 'websocket' ? 'websocket' : 'http'
    const region = document.getElementById?.('lc-' + this.page)
    const override = region?.parentElement === element && region.dataset.livecellId === this.page ? region.dataset.livecellPushOverride : undefined
    this.pushTransport = parsePushTransport(override ?? element.dataset.livecellPushDefault ?? element.dataset.livecellPush)
    this.wtUrl = element.dataset.livecellWtUrl || ''
  }

  read() {
    const element = this.root()
    if (!element) return false
    this.endpoint = element.dataset.livecellEndpoint || ''
    this.connection = element.dataset.livecellConnection || ''
    this.page = element.dataset.livecellPage || ''
    this.guard = element.dataset.livecellGuard || ''
    this.csrf = element.dataset.livecellCsrf || ''
    this.revision = Number(element.dataset.livecellRevision || 0)
    this.readPushConfig()
    return Boolean(this.endpoint && this.connection && this.page && this.csrf)
  }
}
