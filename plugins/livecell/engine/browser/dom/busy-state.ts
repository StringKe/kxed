// 忙碌不设原生 disabled：disabled 会让按钮立即换成禁用灰并丢掉焦点。点击由派发层按 data-kxed-busy 拦截，
// 外观由 CSS 在 --kxed-delay-busy 之后才变化，短往返看不到任何闪烁。
export class BusyState {
  private readonly ariaDisabled = new WeakMap<HTMLElement, string | null>()

  set(target: HTMLElement | null, busy: boolean) {
    if (!target) return
    // morph 按服务端 HTML 同步属性会抹掉 data-kxed-busy，此时 aria-disabled 已是服务端的新值，不能写回旧值。
    const morphed = !busy && target.dataset.kxedBusy !== 'true'
    // aria-busy 是 true/false 枚举：空值按默认 false 处理，必须写字面 token。
    target.setAttribute('aria-busy', busy ? 'true' : 'false')
    target.dataset.kxedBusy = busy ? 'true' : 'false'
    if (typeof HTMLButtonElement === 'undefined' || !(target instanceof HTMLButtonElement)) return
    if (busy) {
      if (!this.ariaDisabled.has(target)) this.ariaDisabled.set(target, target.getAttribute('aria-disabled'))
      target.setAttribute('aria-disabled', 'true')
      return
    }
    if (!this.ariaDisabled.has(target)) return
    const original = this.ariaDisabled.get(target)
    this.ariaDisabled.delete(target)
    if (morphed) return
    if (original === null || original === undefined) target.removeAttribute('aria-disabled')
    else target.setAttribute('aria-disabled', original)
  }
}
