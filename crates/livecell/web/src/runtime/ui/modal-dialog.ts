import { closeButton } from './close-button'
import { node } from '#runtime/dom/node'
import { noticeText } from './notice-text'
import { modalStack, type StackEntry } from '#runtime/dom/stack-manager'
import { trapTab } from '#runtime/dom/tab-trap'

/** 对话框的一个按钮；`run` 缺省时按钮只关闭对话框并把焦点还给触发元素。 */
export interface DialogButton {
  label: string
  className: string
  run?: () => void
}

// 外观沿用 SDUI Modal 的 class，进场起点由 actions.css 的 @starting-style 给出，离场换成 leave 加 hidden。
const SHOWN = 'kxed-modal kxed-modal-enter'
const LEAVING = 'kxed-modal kxed-modal-leave kxed-modal-hidden'

// 原生模态 dialog：顶层显示、背景停用与 Escape 由浏览器负责。挂在 body 上而不是 page 根里，服务端 morph 不会冲掉打开中的对话框。
// 仍登记到弹窗栈：下面还开着的弹窗靠它知道自己不在最上层，不跟着响应 Escape。
// 最后一个按钮是主按钮并获得焦点，Escape 与点遮罩等于点它。
export class ModalDialog {
  readonly #id: string
  #root: HTMLDialogElement | null = null
  #leaving: HTMLDialogElement | null = null
  #returnFocus: HTMLElement | null = null
  #stackEntry: StackEntry | null = null

  constructor(id: string) {
    this.#id = id
  }

  show(title: string, message: string, buttons: DialogButton[], returnFocus: HTMLElement | null) {
    const body = document.body
    if (this.#root || !body) return
    this.#returnFocus = returnFocus
    const elements = buttons.map(({ label, className, run }) => {
      const element = node('button', { type: 'button', className: 'kxed-button ' + className, textContent: label })
      element.addEventListener('click', () => {
        this.close(!run)
        run?.()
      })
      return element
    })
    const primary = elements[elements.length - 1]
    // 右上角关闭键与 Escape、点遮罩同义：只关闭并把焦点还给触发元素。
    // 只有一个按钮的提示框，那个按钮本身就是关闭，不再重复放关闭键。
    const dismiss = elements.length > 1 ? closeButton({ label: noticeText('copy').dismiss, className: 'kxed-modal-close' }) : null
    dismiss?.addEventListener('click', () => this.close(true))
    const focusable = dismiss ? [dismiss, ...elements] : elements
    const backdrop = node('div', { className: 'kxed-modal-backdrop' })
    backdrop.addEventListener('click', () => this.close(true))
    const panel = node(
      'div',
      { className: 'kxed-modal-panel', tabIndex: -1 },
      {},
      node('div', { className: 'kxed-modal-header' }, {}, node('h2', { id: this.#id + '-heading', className: 'kxed-modal-heading', textContent: title }), ...(dismiss ? [dismiss] : [])),
      node('p', { id: this.#id + '-description', className: 'kxed-modal-description', textContent: message }),
      node('div', { className: 'kxed-modal-footer' }, {}, ...elements),
    )
    const labels = { role: 'alertdialog', 'aria-labelledby': this.#id + '-heading', 'aria-describedby': this.#id + '-description' }
    const root = node('dialog', { id: this.#id, className: SHOWN }, { ...labels, 'data-kxed-overlay-size': 'sm', 'data-kxed-open': 'true' }, backdrop, panel)
    // 浏览器允许 Tab 从对话框走到地址栏，Safari 默认还跳过按钮，所以仍由脚本在按钮之间循环。
    root.addEventListener('keydown', (event) => {
      if (event.key === 'Tab') trapTab(event, focusable)
    })
    // 不让浏览器自己关：它会立刻撤掉顶层显示，离场动画没有机会播完。
    root.addEventListener('cancel', (event) => {
      event.preventDefault()
      this.close(true)
    })
    this.#leaving?.remove()
    this.#leaving = null
    this.#root = root
    body.append(root)
    root.showModal()
    this.#stackEntry = modalStack.push({ element: root, modal: true, manageZIndex: false })
    primary.focus()
  }

  /** `restore` 为真时播完离场再把焦点还给触发元素；为假时页面接着要用，立即移除。 */
  close(restore: boolean) {
    const root = this.#root
    if (!root) return
    const target = restore ? this.#returnFocus : null
    this.#root = null
    this.#returnFocus = null
    modalStack.remove(this.#stackEntry)
    this.#stackEntry = null
    root.inert = true
    root.className = LEAVING
    root.removeAttribute('data-kxed-open')
    // 进场过渡未起步就关闭时不会产生 transitionend，按实际在跑的动画收尾，被取消的也算结束；减少动态效果时没有动画，立即移除。
    const running = restore ? root.getAnimations({ subtree: true }) : []
    // 模态 dialog 在文档里时外面的元素都拿不到焦点，close() 又会自己挪一次焦点，所以直接移除，之后再还。
    const finish = () => {
      root.remove()
      if (this.#leaving === root) this.#leaving = null
      target?.focus()
    }
    if (running.length === 0) return finish()
    this.#leaving = root
    void Promise.allSettled(running.map((animation) => animation.finished)).then(() => {
      if (this.#leaving === root) finish()
    })
  }
}
