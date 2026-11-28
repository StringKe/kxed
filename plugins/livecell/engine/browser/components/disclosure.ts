import { completedFor, finishLeaveIfStalled, focusTarget, focusWhenShown, scheduleScrollLock, trapTab, type AlpineMagics, type Component } from './alpine'

export interface DisclosureOptions {
  open?: boolean
  trigger?: string
  panel?: string
}

interface DisclosureState {
  open: boolean
  init(): void
  destroy(): void
  toggle(focus?: string): void
  show(focus?: string): void
  close(): void
  dismiss(): void
  escape(event: Event): void
  release(): void
  focusOut(event: FocusEvent): void
  trap(event: KeyboardEvent): void
  completed(event: Event, target: string): void
}

// 弹出层的开合与焦点：Popover、Popconfirm、Modal、筛选浮层与动作组共用。
// trigger 与 panel 是 x-ref 名，嵌套浮层各用自己的 ref 名，焦点不会被送到外层。
export function disclosure(options: DisclosureOptions = {}): Component<DisclosureState> {
  const trigger = options.trigger || 'trigger'
  const panel = options.panel || 'panel'
  let self: DisclosureState & AlpineMagics
  return {
    open: options.open === true,
    init() {
      self = this
      if (self.open) queueMicrotask(scheduleScrollLock)
      self.$watch('open', (value) => {
        queueMicrotask(scheduleScrollLock)
        if (!value) finishLeaveIfStalled(self.$refs[panel])
      })
    },
    destroy() {
      scheduleScrollLock()
    },
    toggle(focus) {
      if (self.open) self.close()
      else self.show(focus)
    },
    show(focus) {
      self.open = true
      if (focus) {
        queueMicrotask(() => {
          focusWhenShown(() => focusTarget(self.$refs, panel, focus))
          finishLeaveIfStalled(self.$refs[panel], () => focusTarget(self.$refs, panel, focus)?.focus())
        })
      }
    },
    close() {
      self.open = false
    },
    dismiss() {
      self.open = false
      self.$refs[trigger]?.focus()
    },
    escape(event) {
      if (!self.open) return
      event.stopPropagation()
      self.dismiss()
    },
    // 点在外面时焦点可能已经落到被点的控件上，只有焦点丢到 body 或还留在收起的面板里才还给触发按钮。
    release() {
      if (!self.open) return
      self.open = false
      const active = document.activeElement
      if (!active || active === document.body || self.$refs[panel]?.contains(active)) self.$refs[trigger]?.focus()
    },
    focusOut(event) {
      const root = event.currentTarget as Element | null
      if (self.open && root && !root.contains(event.relatedTarget as Node | null)) self.open = false
    },
    trap(event) {
      trapTab(event, self.$refs[panel])
    },
    completed(event, target) {
      if (self.open && completedFor(event, target)) self.dismiss()
    },
  }
}
