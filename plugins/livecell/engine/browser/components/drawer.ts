import type { KxedBrowser } from '../extensions/hooks'
import { completedFor, emitInput, finishLeaveIfStalled, focusWhenShown, ownsEvent, scheduleScrollLock, trapTab, type AlpineMagics, type Component } from './alpine'

export interface DrawerOptions {
  path: string
  open?: boolean
  live?: boolean
}

interface DrawerState {
  kxedShown: boolean
  kxedReturn: Element | null
  init(): void
  destroy(): void
  kxedOpen(): boolean
  kxedSet(value: boolean): void
  kxedSync(): void
  kxedEscape(event: KeyboardEvent): void
  kxedTrap(event: KeyboardEvent): void
  kxedCompleted(event: Event, target: string): void
}

const PANEL = 'kxedDrawerPanel'
const TRIGGER = 'kxedDrawerTrigger'
const STATE = 'kxedDrawerState'

// 开合存在 field store：隐藏 input 承载值，set 与服务端 morph 都改它，浏览器与服务端只有一个来源。
// 成员带 kxed 前缀，抽屉内容里的表达式不会误取到抽屉自己的状态。
export function drawer(kxed: KxedBrowser, options: DrawerOptions): Component<DrawerState> {
  let self: DrawerState & AlpineMagics
  return {
    // 以服务端开合初始化，页面载入与 morph 都不会被当成一次打开而抢走焦点。
    kxedShown: options.open === true,
    kxedReturn: null,
    init() {
      self = this
      if (self.kxedShown) queueMicrotask(scheduleScrollLock)
    },
    destroy() {
      scheduleScrollLock()
    },
    kxedOpen() {
      const value = kxed.fields.get(options.path)
      return value === true || value === 'true'
    },
    kxedSet(value) {
      kxed.fields.set(options.path, value)
      if (options.live) emitInput(self.$refs[STATE])
    },
    // 挂在 x-effect 上：开合转变时打开聚焦面板并记下来源，关闭时把焦点还给来源，来源已被 morph 摘掉时还给触发按钮。
    kxedSync() {
      const now = self.kxedOpen()
      if (now === self.kxedShown) return
      self.kxedShown = now
      queueMicrotask(scheduleScrollLock)
      if (now) {
        self.kxedReturn = document.activeElement
        queueMicrotask(() => focusWhenShown(() => self.$refs[PANEL]))
        return
      }
      finishLeaveIfStalled(self.$el.querySelector('.kxed-drawer'))
      const back = self.kxedReturn?.isConnected ? (self.kxedReturn as HTMLElement) : self.$refs[TRIGGER]
      self.kxedReturn = null
      back?.focus()
    },
    kxedEscape(event) {
      if (!ownsEvent(event, self.$refs[PANEL])) return
      event.stopPropagation()
      self.kxedSet(false)
    },
    kxedTrap(event) {
      trapTab(event, self.$refs[PANEL])
    },
    kxedCompleted(event, target) {
      if (self.kxedOpen() && completedFor(event, target)) self.kxedSet(false)
    },
  }
}
