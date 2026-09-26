export class LivecellPageState {
  private element: HTMLElement | null = null
  endpoint = ''
  connection = ''
  page = ''
  guard = ''
  csrf = ''
  revision = 0

  root() {
    if (!this.element || !this.element.isConnected) this.element = document.querySelector<HTMLElement>('[data-livecell-page]')
    return this.element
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
    return Boolean(this.endpoint && this.connection && this.page && this.csrf)
  }
}
