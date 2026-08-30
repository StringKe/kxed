export class BusyState {
  private readonly disabled = new WeakMap<HTMLElement, boolean>()

  set(target: HTMLElement | null, busy: boolean) {
    if (!target) return
    target.toggleAttribute('aria-busy', busy)
    target.dataset.kxedBusy = busy ? 'true' : 'false'
    if (typeof HTMLButtonElement === 'undefined' || !(target instanceof HTMLButtonElement)) return
    if (busy) {
      if (!this.disabled.has(target)) this.disabled.set(target, target.disabled)
      target.disabled = true
      return
    }
    const original = this.disabled.get(target)
    if (original !== undefined) target.disabled = original
    this.disabled.delete(target)
  }
}
