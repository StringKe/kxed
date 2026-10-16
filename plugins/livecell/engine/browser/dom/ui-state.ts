import { KxedHooks } from '../extensions'
import type { WireMessage } from '../protocol'

const GUARD = '[data-livecell-guard-leave]'

export class KxedUiState {
  private readonly pending = new Map<string, string>()
  private readonly dirty = new Set<string>()
  // 守卫表单里尚未回执的输入；回执之后由服务端的 data-livecell-guard-active 接着表达未保存。
  private readonly guarded = new Set<string>()
  private connected = false
  private leaveGuarded = false
  private leaveConfirmed = false
  private readonly beforeUnload = (event: BeforeUnloadEvent) => {
    event.preventDefault()
    event.returnValue = ''
  }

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
    document.addEventListener('click', (event) => this.confirmLeave(event), true)
    this.render()
  }

  /** 页面声明了离开守卫，且有未保存的输入。 */
  private unsaved() {
    const guard = document.querySelector<HTMLElement>(GUARD)
    if (!guard || this.leaveConfirmed) return false
    return this.guarded.size > 0 || guard.hasAttribute('data-livecell-guard-active')
  }

  // 捕获阶段先于站内导航与默认跳转：取消时整个点击作废，确认后本页不再拦截卸载。
  private confirmLeave(event: Event) {
    if (!(event.target instanceof Element) || event.defaultPrevented) return
    const link = event.target.closest<HTMLAnchorElement>('a[href]')
    if (!link || !this.leaves(link, event as MouseEvent) || !this.unsaved()) return
    const prompt = document.querySelector<HTMLElement>(GUARD)?.dataset.livecellGuardLeave || ''
    if (window.confirm(prompt)) {
      this.leaveConfirmed = true
      this.syncLeaveGuard(false)
      return
    }
    event.preventDefault()
    event.stopImmediatePropagation()
  }

  private leaves(link: HTMLAnchorElement, event: MouseEvent) {
    if (link.download || (link.target && link.target.toLowerCase() !== '_self')) return false
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.button !== 0) return false
    const url = new URL(link.href, window.location.href)
    return !(url.pathname === window.location.pathname && url.search === window.location.search && url.hash)
  }

  private syncLeaveGuard(active: boolean) {
    if (active === this.leaveGuarded) return
    this.leaveGuarded = active
    if (active) window.addEventListener('beforeunload', this.beforeUnload)
    else window.removeEventListener('beforeunload', this.beforeUnload)
  }

  private sent(message: WireMessage) {
    this.pending.set(message.event_id, message.target)
    this.render()
  }

  private finished(response: { event_id?: string }) {
    if (!response.event_id) return
    const target = this.pending.get(response.event_id)
    this.pending.delete(response.event_id)
    if (target) {
      this.dirty.delete(target)
      this.guarded.delete(target)
    }
    this.render()
  }

  private markDirty(event: Event) {
    if (!(event.target instanceof Element)) return
    const input = event.target.closest<HTMLElement>('[data-livecell-model]')
    if (!input) return
    const model = input.dataset.livecellModel || ''
    this.dirty.add(model)
    if (input.closest(GUARD)) {
      this.guarded.add(model)
      this.leaveConfirmed = false
    }
    this.render()
  }

  private connection(connected: boolean) {
    this.connected = connected
    this.render()
  }

  private resetPage() {
    this.pending.clear()
    this.dirty.clear()
    this.guarded.clear()
    this.leaveConfirmed = false
    this.syncLeaveGuard(false)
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
    this.syncLeaveGuard(this.unsaved())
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
