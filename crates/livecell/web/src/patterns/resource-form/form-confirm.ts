import { entryTarget, focusWhenShown, trapTab, component, type AlpineMagics } from '#runtime/behavior/alpine'
import { attachFloating, type FloatingHandle } from '#runtime/behavior/floating'
import type { ComponentStack, StackEntry } from '#runtime/dom/stack-manager'

// 保存前的确认由服务端随表单渲染：出现即打开，关闭要等服务端撤掉它，所以取消、Escape、点遮罩与点气泡外都是点「取消」按钮。
// 面板是 .kxed-modal-panel 时按弹窗锁住背景；是 .kxed-popconfirm-panel 时贴着前一个元素（提交按钮）定位，背景照常可用。
export function formConfirm(modalStack: ComponentStack) {
  let self: ReturnType<typeof formConfirm> & AlpineMagics
  let stackEntry: StackEntry | null = null
  let anchor: HTMLElement | null = null
  let floating: FloatingHandle | null = null
  let returnFocus: HTMLElement | null = null
  const panel = () => self.$el.querySelector<HTMLElement>(':scope > :is(.kxed-modal-panel, .kxed-popconfirm-panel)') ?? undefined
  const isTop = () => !stackEntry || modalStack.isTop(stackEntry)
  return component({
    open: true,
    init() {
      self = this
      const target = panel()
      if (target?.classList.contains('kxed-popconfirm-panel')) {
        anchor = self.$el.previousElementSibling as HTMLElement | null
        floating = attachFloating(anchor, target)
      } else stackEntry = modalStack.push({ element: self.$el, modal: true, manageZIndex: false })
      // 提交后按钮可能正停用，焦点已丢到 body；气泡知道该还给谁。
      returnFocus = anchor ?? (document.activeElement as HTMLElement | null)
      queueMicrotask(() => focusWhenShown(() => entryTarget(panel())))
    },
    destroy() {
      floating?.stop(true)
      modalStack.remove(stackEntry)
      const active = document.activeElement
      if (returnFocus?.isConnected && (!active || active === document.body)) returnFocus.focus()
    },
    cancel() {
      self.$refs.formConfirmCancel?.click()
    },
    // 再点一次提交按钮由服务端重新核对，不先取消。
    outside(event: Event) {
      if (!anchor?.contains(event.target as Node | null)) self.cancel()
    },
    escape(event: Event) {
      if (!isTop()) return
      event.stopImmediatePropagation()
      self.cancel()
    },
    trap(event: KeyboardEvent) {
      if (isTop()) trapTab(event, panel())
    },
  })
}
