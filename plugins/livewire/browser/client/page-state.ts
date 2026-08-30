export class LivewirePageState {
  private element: HTMLElement | null = null
  endpoint = ''
  connection = ''
  page = ''
  csrf = ''
  revision = 0

  root() {
    if (!this.element || !this.element.isConnected) this.element = document.querySelector<HTMLElement>('[data-livewire-page]')
    return this.element
  }

  read() {
    const element = this.root()
    if (!element) return false
    this.endpoint = element.dataset.livewireEndpoint || ''
    this.connection = element.dataset.livewireConnection || ''
    this.page = element.dataset.livewirePage || ''
    this.csrf = element.dataset.livewireCsrf || ''
    this.revision = Number(element.dataset.livewireRevision || 0)
    return Boolean(this.endpoint && this.connection && this.page && this.csrf)
  }
}
