export class LivecellPageState {
  private element: HTMLElement | null = null
  endpoint = ''
  connection = ''
  page = ''
  guard = ''
  csrf = ''
  revision = 0
  commandTransport: 'http' | 'websocket' = 'http'

  root() {
    if (!this.element || !this.element.isConnected) this.element = document.querySelector<HTMLElement>('[data-livecell-page]')
    return this.element
  }

  // 可缓存首屏没有服务端 page，凭据是占位值：第一条命令之前要先经 remount 挂载，挂载响应写入真实凭据时清除标记。
  get detached() {
    return this.root()?.dataset.livecellDetached !== undefined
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
    this.commandTransport = element.dataset.livecellCommandTransport === 'websocket' ? 'websocket' : 'http'
    return Boolean(this.endpoint && this.connection && this.page && this.csrf)
  }
}
