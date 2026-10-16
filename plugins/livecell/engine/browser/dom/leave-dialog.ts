import { node } from './node'

const DIALOG_ID = 'lc-livecell-leave'
const DEFAULT_TEXT = {
  title: '有未保存的修改',
  message: '离开此页后，这些修改将丢失。',
  stay: '留在此页',
  discard: '离开',
}

/** 守卫元素上的 `data-livecell-guard-*` 文案，缺项用中文缺省。 */
export interface LeaveText {
  livecellGuardTitle?: string | undefined
  livecellGuardLeave?: string | undefined
  livecellGuardStay?: string | undefined
  livecellGuardDiscard?: string | undefined
}

// 外观沿用 SDUI Modal 的 class；挂在 body 上而不是 page 根里，服务端 morph 不会冲掉打开中的对话框。
export class LeaveDialog {
  private root: HTMLElement | null = null
  private returnFocus: HTMLElement | null = null

  show(text: LeaveText, returnFocus: HTMLElement | null, onLeave: () => void) {
    const body = document.body
    if (this.root || !body) return
    this.returnFocus = returnFocus
    const button = (className: string, textContent: string, onClick: () => void) => {
      const element = node('button', { type: 'button', className: 'kxed-button ' + className, textContent })
      element.addEventListener('click', onClick)
      return element
    }
    const discard = button('kxed-color-default kxed-button-outlined', text.livecellGuardDiscard || DEFAULT_TEXT.discard, () => {
      this.close(false)
      onLeave()
    })
    const stay = button('kxed-color-primary', text.livecellGuardStay || DEFAULT_TEXT.stay, () => this.close(true))
    const backdrop = node('div', { className: 'kxed-modal-backdrop' })
    backdrop.addEventListener('click', () => this.close(true))
    const panel = node(
      'div',
      { className: 'kxed-modal-panel', tabIndex: -1 },
      { role: 'alertdialog', 'aria-modal': 'true', 'aria-labelledby': DIALOG_ID + '-heading', 'aria-describedby': DIALOG_ID + '-description' },
      node('div', { className: 'kxed-modal-header' }, {}, node('h2', { id: DIALOG_ID + '-heading', className: 'kxed-modal-heading', textContent: text.livecellGuardTitle || DEFAULT_TEXT.title })),
      node('p', { id: DIALOG_ID + '-description', className: 'kxed-modal-description', textContent: text.livecellGuardLeave || DEFAULT_TEXT.message }),
      node('div', { className: 'kxed-modal-footer' }, {}, discard, stay),
    )
    const root = node('div', { id: DIALOG_ID, className: 'kxed-modal' }, { 'data-kxed-size': 'sm' }, backdrop, panel)
    // Esc 等于留下；两个按钮之间循环 Tab，焦点不落到被遮住的页面上。
    root.addEventListener('keydown', (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault()
        this.close(true)
        return
      }
      if (event.key !== 'Tab') return
      event.preventDefault()
      const next = document.activeElement === stay ? discard : stay
      next.focus()
    })
    document.querySelector<HTMLElement>('[data-livecell-page]')?.setAttribute('inert', '')
    this.root = root
    body.append(root)
    stay.focus()
  }

  /** `restore` 为真时把焦点还给触发离开的链接，选择离开时不还。 */
  close(restore: boolean) {
    if (!this.root) return
    this.root.remove()
    this.root = null
    document.querySelector<HTMLElement>('[data-livecell-page]')?.removeAttribute('inert')
    const target = this.returnFocus
    this.returnFocus = null
    if (restore) target?.focus()
  }
}
