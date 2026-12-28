import { entryTarget, focusWhenShown, trapTab, type AlpineMagics, type Component } from '#runtime/behavior/alpine'
import type { ComponentStack, StackEntry } from '#runtime/dom/stack-manager'

interface FormConfirmState {
  init(): void
  destroy(): void
  cancel(): void
  escape(event: Event): void
  trap(event: KeyboardEvent): void
}

// 保存前的确认框由服务端随表单渲染：出现即打开，关闭要等服务端撤掉它，所以取消、Escape 与点遮罩都是点「取消」按钮。
export function formConfirm(modalStack: ComponentStack): Component<FormConfirmState> {
  let self: FormConfirmState & AlpineMagics
  let stackEntry: StackEntry | null = null
  let returnFocus: HTMLElement | null = null
  const panel = () => self.$el.querySelector<HTMLElement>(':scope > .kxed-modal-panel') ?? undefined
  return {
    init() {
      self = this
      returnFocus = document.activeElement as HTMLElement | null
      stackEntry = modalStack.push({ element: self.$el, modal: true, manageZIndex: false })
      queueMicrotask(() => focusWhenShown(() => entryTarget(panel())))
    },
    destroy() {
      modalStack.remove(stackEntry)
      const active = document.activeElement
      if (returnFocus?.isConnected && (!active || active === document.body)) returnFocus.focus()
    },
    cancel() {
      self.$refs.formConfirmCancel?.click()
    },
    escape(event) {
      if (!modalStack.isTop(stackEntry)) return
      event.stopImmediatePropagation()
      self.cancel()
    },
    trap(event) {
      if (modalStack.isTop(stackEntry)) trapTab(event, panel())
    },
  }
}
