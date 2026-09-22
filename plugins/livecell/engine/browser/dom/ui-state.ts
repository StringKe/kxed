import { KxedHooks } from '../extensions'
import type { WireMessage } from '../protocol'

export class KxedUiState {
  private readonly pending = new Map<string, string>()
  private readonly dirty = new Set<string>()
  private connected = false

  constructor(private readonly hooks: KxedHooks) {}

  start() {
    this.hooks.core('message.sent', (detail) => this.sent(detail as WireMessage))
    this.hooks.core('message.received', (detail) => this.finished(detail as { event_id?: string }))
    this.hooks.core('message.failed', (detail) => this.finished({ event_id: (detail as { eventId: string }).eventId }))
    this.hooks.core('page.changed', () => this.resetPage())
    this.hooks.core('runtime.destroyed', () => this.resetPage())
    window.addEventListener('livecell:connected', () => this.connection(true))
    window.addEventListener('livecell:disconnected', () => this.connection(false))
    document.addEventListener('input', (event) => this.markDirty(event))
    this.render()
  }

  private sent(message: WireMessage) {
    this.pending.set(message.event_id, message.target)
    this.render()
  }

  private finished(response: { event_id?: string }) {
    if (!response.event_id) return
    const target = this.pending.get(response.event_id)
    this.pending.delete(response.event_id)
    if (target) this.dirty.delete(target)
    this.render()
  }

  private markDirty(event: Event) {
    if (!(event.target instanceof Element)) return
    const input = event.target.closest<HTMLElement>('[data-livecell-model]')
    if (!input) return
    this.dirty.add(input.dataset.livecellModel || '')
    this.render()
  }

  private connection(connected: boolean) {
    this.connected = connected
    this.render()
  }

  private resetPage() {
    this.pending.clear()
    this.dirty.clear()
    this.hooks.cancelFrame('ui')
    this.render()
  }

  private render() {
    this.hooks.frame('ui', () => this.flush())
  }

  private flush() {
    const pending = new Set(this.pending.values())
    this.toggle('[data-livecell-loading]', (element) => this.matches(element, pending))
    this.toggle('[data-livecell-dirty]', (element) => this.matches(element, this.dirty))
    this.toggle('[data-livecell-offline]', () => !this.connected)
  }

  private matches(element: HTMLElement, active: Set<string>) {
    const targets = (element.dataset.livecellTarget || '')
      .split(',')
      .map((target) => target.trim())
      .filter(Boolean)
    if (targets.length === 0) return active.size > 0
    return targets.some((target) => active.has(target) || active.has('field:' + target))
  }

  private toggle(selector: string, visible: (element: HTMLElement) => boolean) {
    const elements = document.querySelectorAll<HTMLElement>(selector)
    for (let index = 0; index < elements.length; index += 1) {
      const element = elements[index]
      const active = visible(element)
      element.hidden = !active
      element.setAttribute('aria-hidden', active ? 'false' : 'true')
      const className = element.dataset.livecellClass
      if (className) for (const token of className.split(/\s+/).filter(Boolean)) element.classList.toggle(token, active)
    }
  }
}
