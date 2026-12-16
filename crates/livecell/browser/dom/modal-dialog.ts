import { syncScrollLock } from './scroll-lock'
import { closeButton } from './close-button'
import { node } from './node'
import { noticeText } from './notice-text'
import { modalStack, type StackEntry } from './stack-manager'

/** 对话框的一个按钮；`run` 缺省时按钮只关闭对话框并把焦点还给触发元素。 */
export interface DialogButton {
  label: string
  className: string
  run?: () => void
}

// 开合阶段与 SDUI Modal 的 x-transition 相同：带 hidden 挂上再去掉，离开换 leave 加 hidden，过渡结束后移除。
const ENTERING = 'kxed-modal kxed-modal-enter kxed-modal-hidden'
const SHOWN = 'kxed-modal kxed-modal-enter'
const LEAVING = 'kxed-modal kxed-modal-leave kxed-modal-hidden'

// 外观沿用 SDUI Modal 的 class；挂在 body 上而不是 page 根里，服务端 morph 不会冲掉打开中的对话框。
// 最后一个按钮是主按钮并获得焦点，Esc 与点遮罩等于点它。
export class ModalDialog {
  private root: HTMLElement | null = null
  private leaving: HTMLElement | null = null
  private returnFocus: HTMLElement | null = null
  private stackEntry: StackEntry | null = null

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
    // 右上角关闭键与 Esc、点遮罩同义：只关闭并把焦点还给触发元素。
    // 只有一个按钮的提示框，那个按钮本身就是关闭，不再重复放关闭键。
    const dismiss = elements.length > 1 ? closeButton({ label: noticeText('copy').dismiss, className: 'kxed-modal-close' }) : null
    dismiss?.addEventListener('click', () => this.close(true))
    const focusable = dismiss ? [dismiss, ...elements] : elements
    const backdrop = node('div', { className: 'kxed-modal-backdrop' })
    backdrop.addEventListener('click', () => this.close(true))
    const panel = node(
      'div',
      { className: 'kxed-modal-panel', tabIndex: -1 },
      { role: 'alertdialog', 'aria-modal': 'true', 'aria-labelledby': this.id + '-heading', 'aria-describedby': this.id + '-description' },
      node('div', { className: 'kxed-modal-header' }, {}, node('h2', { id: this.id + '-heading', className: 'kxed-modal-heading', textContent: title }), ...(dismiss ? [dismiss] : [])),
      node('p', { id: this.id + '-description', className: 'kxed-modal-description', textContent: message }),
      node('div', { className: 'kxed-modal-footer' }, {}, ...elements),
    )
    const root = node('div', { id: this.id, className: ENTERING }, { 'data-kxed-overlay-size': 'sm' }, backdrop, panel)
    // Tab 在按钮之间循环，焦点不落到被遮住的页面上。
    root.addEventListener('keydown', (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        if (this.stackEntry && !modalStack.isTop(this.stackEntry)) return
        event.preventDefault()
        this.close(true)
        return
      }
      if (event.key !== 'Tab') return
      event.preventDefault()
      const index = focusable.indexOf(document.activeElement as HTMLButtonElement)
      const next = event.shiftKey ? (index <= 0 ? focusable.length - 1 : index - 1) : index < 0 || index === focusable.length - 1 ? 0 : index + 1
      focusable[next].focus()
    })
    this.leaving?.remove()
    this.leaving = null
    this.root = root
    body.append(root)
    this.stackEntry = modalStack.push({ element: root, modal: true, portal: false })
    // 读一次布局让隐藏阶段生效，去掉 hidden 后进入过渡才有起点。
    void root.offsetHeight
    root.className = SHOWN
    syncScrollLock()
    primary.focus()
  }

  /** `restore` 为真时把焦点还给触发元素。离场期间节点已 inert，没有在跑的过渡（减少动态效果）时立即移除。 */
  close(restore: boolean) {
    const root = this.root
    if (!root) return
    this.root = null
    const entry = this.stackEntry
    this.stackEntry = null
    modalStack.remove(entry, false)
    root.inert = true
    root.className = LEAVING
    syncScrollLock()
    // 进场过渡未起步就关闭时不会产生 transitionend，按实际在跑的动画收尾，被取消的也算结束。
    const running = root.getAnimations({ subtree: true })
    if (running.length > 0) {
      this.leaving = root
      void Promise.allSettled(running.map((animation) => animation.finished)).then(() => {
        root.remove()
        if (this.leaving === root) this.leaving = null
      })
    } else {
      root.remove()
    }
    const target = this.returnFocus
    this.returnFocus = null
    if (restore) target?.focus()
  }
}
