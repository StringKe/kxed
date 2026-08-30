import type { KxedResult } from '../protocol'

export interface KxedInteractionHost {
  currentPage(): string
  navigate(url: string): Promise<KxedResult>
  call(target: string, loading: HTMLElement, params: unknown[], metadata: Record<string, unknown>, updates?: { path: string; value: unknown }[]): Promise<KxedResult>
  update(scope: string, target: string, value: unknown, loading: HTMLElement): Promise<KxedResult>
}

export class KxedInteractions {
  private readonly debounce = new WeakMap<Element, number>()
  private readonly timers = new Map<number, Element>()

  constructor(private readonly host: KxedInteractionHost) {}

  start() {
    document.addEventListener('click', (event) => this.click(event))
    document.addEventListener('submit', (event) => this.submit(event))
    document.addEventListener('input', (event) => this.model(event, 'input'))
    document.addEventListener('change', (event) => this.model(event, 'change'))
    document.addEventListener('focusin', (event) => this.model(event, 'focus'))
    document.addEventListener('focusout', (event) => this.model(event, 'blur'))
  }

  clear() {
    for (const [timer, element] of this.timers) {
      window.clearTimeout(timer)
      if (this.debounce.get(element) === timer) this.debounce.delete(element)
    }
    this.timers.clear()
  }

  private submit(event: Event) {
    if (!(event.target instanceof Element)) return
    const form = event.target.closest<HTMLFormElement>('form[data-livewire-submit]')
    if (!form || event.defaultPrevented) return
    event.preventDefault()
    if (form.dataset.kxedBusy === 'true') return
    try {
      const target = form.dataset.livewireSubmit || ''
      if (!target) throw new Error('Missing Livewire submit target')
      const params = this.json(form.dataset.livewireParams, [])
      const metadata = this.json(form.dataset.livewireMetadata, {})
      if (!Array.isArray(params) || !metadata || Array.isArray(metadata) || typeof metadata !== 'object') throw new Error('Invalid Livewire submit arguments')
      void this.host.call(target, form, params, metadata as Record<string, unknown>, this.takePendingUpdates()).catch(() => {})
    } catch (error) {
      window.dispatchEvent(new CustomEvent('livewire:error', { detail: error }))
    }
  }

  private click(event: Event) {
    if (!(event.target instanceof Element)) return
    const link = event.target.closest<HTMLAnchorElement>('[data-livewire-navigate]')
    if (link && this.canNavigate(link, event as MouseEvent)) {
      const url = new URL(link.href)
      if (url.origin !== window.location.origin || url.hash) return
      event.preventDefault()
      if (link.closest<HTMLElement>('[data-livewire-page]')?.dataset.kxedBusy === 'true') return
      void this.host.navigate(url.pathname + url.search).catch(() => {})
      return
    }
    const action = event.target.closest<HTMLElement>('[data-livewire-click]')
    if (!action || event.defaultPrevented) return
    event.preventDefault()
    if (action.dataset.kxedBusy === 'true') return
    try {
      const target = action.dataset.livewireClick || ''
      if (!target) throw new Error('Missing Livewire action target')
      const params = this.json(action.dataset.livewireParams, [])
      const metadata = this.json(action.dataset.livewireMetadata, {})
      if (!Array.isArray(params) || !metadata || Array.isArray(metadata) || typeof metadata !== 'object') throw new Error('Invalid Livewire action arguments')
      void this.host.call(target, action, params, metadata as Record<string, unknown>, this.takePendingUpdates()).catch(() => {})
    } catch (error) {
      window.dispatchEvent(new CustomEvent('livewire:error', { detail: error }))
    }
  }

  private takePendingUpdates() {
    const pending = new Map<string, unknown>()
    for (const [timer, element] of this.timers) {
      window.clearTimeout(timer)
      if (this.debounce.get(element) === timer) this.debounce.delete(element)
      if (!element.isConnected || !(element instanceof HTMLInputElement || element instanceof HTMLSelectElement || element instanceof HTMLTextAreaElement)) continue
      const path = element.dataset.livewireModel || ''
      if (path) pending.set(path, this.value(element))
    }
    this.timers.clear()
    return [...pending].map(([path, value]) => ({ path, value }))
  }

  private canNavigate(link: HTMLAnchorElement, event: MouseEvent) {
    return !event.defaultPrevented && !link.download && (!link.target || link.target.toLowerCase() === '_self') && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey && event.button === 0
  }

  private model(event: Event, trigger: string) {
    if (!(event.target instanceof Element)) return
    const input = event.target.closest<HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement>('[data-livewire-model]')
    if (!input || !(input.dataset.livewireEvents || 'input').split(',').some((eventName) => eventName.trim() === trigger)) return
    const previous = this.debounce.get(input)
    if (previous !== undefined) {
      window.clearTimeout(previous)
      this.timers.delete(previous)
    }
    const value = this.value(input)
    const scope = this.host.currentPage()
    const timer = window.setTimeout(
      () => {
        this.timers.delete(timer)
        if (this.debounce.get(input) === timer) this.debounce.delete(input)
        if (!input.isConnected || scope !== this.host.currentPage()) return
        void this.host.update(scope, input.dataset.livewireModel || '', value, input).catch(() => {})
      },
      Number(input.dataset.livewireDebounce || 150),
    )
    this.debounce.set(input, timer)
    this.timers.set(timer, input)
  }

  private value(input: HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement): unknown {
    if (input.dataset.livewireValue === 'tags') {
      const separator = input.dataset.livewireSeparator || ','
      return input.value
        .split(separator)
        .map((value) => value.trim())
        .filter(Boolean)
    }
    if (input.dataset.livewireValue === 'array') {
      if (input instanceof HTMLSelectElement) {
        const values: string[] = []
        for (let index = 0; index < input.options.length; index += 1) if (input.options[index].selected) values.push(input.options[index].value)
        return values
      }
      const wrapper = input.closest<HTMLElement>('[data-livewire-field]')
      const candidates = wrapper?.querySelectorAll<HTMLInputElement>('[data-livewire-model]') || []
      const values: string[] = []
      for (let index = 0; index < candidates.length; index += 1) {
        const candidate = candidates[index]
        if (candidate.dataset.livewireModel === input.dataset.livewireModel && candidate.checked) values.push(candidate.value)
      }
      return values
    }
    if (input instanceof HTMLInputElement && input.type === 'checkbox') return input.checked
    return input.value
  }

  private json(value: string | undefined, fallback: unknown) {
    return value ? JSON.parse(value) : fallback
  }
}
