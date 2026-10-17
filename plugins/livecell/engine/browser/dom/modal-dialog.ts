import { node } from './node'

/** 对话框的一个按钮；`run` 缺省时按钮只关闭对话框并把焦点还给触发元素。 */
export interface DialogButton {
  label: string
  className: string
  run?: () => void
}

// 外观沿用 SDUI Modal 的 class；挂在 body 上而不是 page 根里，服务端 morph 不会冲掉打开中的对话框。
// 最后一个按钮是主按钮并获得焦点，Esc 与点遮罩等于点它。
export class ModalDialog {
  private root: HTMLElement | null = null
  private returnFocus: HTMLElement | null = null

  constructor(private readonly id: string) {}

  show(title: string, message: string, buttons: DialogButton[], returnFocus: HTMLElement | null) {
    const body = document.body
    if (this.root || !body) return
    this.returnFocus = returnFocus
    const elements = buttons.map(({ label, className, run }) => {
      const element = node('button', { type: 'button', className: 'kxed-button ' + className, textContent: label })
      element.addEventListener('click', () => {
        this.close(!run)
        run?.()
      })
      return element
    })
    const primary = elements[elements.length - 1]
    const backdrop = node('div', { className: 'kxed-modal-backdrop' })
    backdrop.addEventListener('click', () => this.close(true))
    const panel = node(
      'div',
      { className: 'kxed-modal-panel', tabIndex: -1 },
      { role: 'alertdialog', 'aria-modal': 'true', 'aria-labelledby': this.id + '-heading', 'aria-describedby': this.id + '-description' },
      node('div', { className: 'kxed-modal-header' }, {}, node('h2', { id: this.id + '-heading', className: 'kxed-modal-heading', textContent: title })),
      node('p', { id: this.id + '-description', className: 'kxed-modal-description', textContent: message }),
      node('div', { className: 'kxed-modal-footer' }, {}, ...elements),
    )
    const root = node('div', { id: this.id, className: 'kxed-modal' }, { 'data-kxed-size': 'sm' }, backdrop, panel)
    // Tab 在按钮之间循环，焦点不落到被遮住的页面上。
    root.addEventListener('keydown', (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault()
        this.close(true)
        return
      }
      if (event.key !== 'Tab') return
      event.preventDefault()
      elements[(elements.indexOf(document.activeElement as HTMLButtonElement) + 1) % elements.length].focus()
    })
    document.querySelector<HTMLElement>('[data-livecell-page]')?.setAttribute('inert', '')
    this.root = root
    body.append(root)
    primary.focus()
  }

  /** `restore` 为真时把焦点还给触发元素。 */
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
