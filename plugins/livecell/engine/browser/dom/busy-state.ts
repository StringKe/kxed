export class BusyState {
  private readonly disabled = new WeakMap<HTMLElement, boolean>()

  set(target: HTMLElement | null, busy: boolean) {
    if (!target) return
    // aria-busy 是 true/false 枚举：空值按默认 false 处理，必须写字面 token。
    target.setAttribute('aria-busy', busy ? 'true' : 'false')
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
