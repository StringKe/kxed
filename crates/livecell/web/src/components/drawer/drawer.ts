import type { ComponentStack, StackEntry } from '#runtime/dom/stack-manager'
import type { KxedBrowser } from '#runtime/behavior/contract'
import { completedFor, emitInput, entryTarget, finishLeaveIfStalled, focusLost, focusWhenShown, ownsEvent, trapTab, component, type AlpineMagics } from '#runtime/behavior/alpine'
import { focusPlace, type FocusPlace } from '#runtime/behavior/focus-keeper'

export interface DrawerOptions {
  path: string
  open?: boolean
  live?: boolean
  media?: string
}

const PANEL = 'kxedDrawerPanel'
const BACKDROP = 'kxedDrawerBackdrop'
const TRIGGER = 'kxedDrawerTrigger'
const STATE = 'kxedDrawerState'
const SCOPE = '[x-data^="kxedDrawer("]'

// 开合存在 field store：隐藏 input 承载值，set 与服务端 morph 都改它，浏览器与服务端只有一个来源。
// 成员带 kxed 前缀，抽屉内容里的表达式不会误取到抽屉自己的状态。
export function drawer(kxed: KxedBrowser, modalStack: ComponentStack, options: DrawerOptions) {
  let self: ReturnType<typeof drawer> & AlpineMagics
  let overlayEl: HTMLElement | null = null
  let stackEntry: StackEntry | null = null
  let returnPlace: FocusPlace | null = null
  const lifetime = new AbortController()
  // init 时 Alpine 还没走到子元素，$refs 里只有外层抽屉的同名元素，所以先在自己根下按属性找，嵌套抽屉里的不算。面板移进 Portal 后不在根下，再用 $refs。
  const part = (ref: string) => Array.from(self.$el.querySelectorAll<HTMLElement>(`[x-ref="${ref}"]`)).find((item) => item.closest(SCOPE) === self.$el) ?? self.$refs[ref]
  const resolvePanel = () => part(PANEL)
  const resolveOverlay = () => {
    const found = resolvePanel()?.closest<HTMLElement>('.kxed-drawer')
    // 筛选面板不带 .kxed-drawer，往上找到的可能是包着整张表格的外层抽屉。
    if (found && self.$el.contains(found)) overlayEl = found
    return overlayEl
  }
  // 声明了 media 的面板只在该视口宽度时盖住页面，更宽时是页面里的普通表单，不拦 Tab 与 Escape，也不锁背景。
  const covers = () => !options.media || window.matchMedia(options.media).matches
  const modal = () => self.kxedOpen() && covers()
  const enterStack = () => {
    const panel = resolvePanel()
    if (!panel || !covers()) return
    const overlay = resolveOverlay()
    if (overlay) {
      const blocking = panel.getAttribute('aria-modal') === 'true' || overlay.querySelector(':scope > .kxed-drawer-backdrop') !== null
      stackEntry = modalStack.push({ element: overlay, modal: blocking, portal: true })
      return
    }
    // 筛选面板与遮罩是并列的两个元素，没有共同的根可以搬进 Portal，留在原处。
    stackEntry = modalStack.push({ element: panel, modal: true, manageZIndex: false, keep: part(BACKDROP) })
  }
  const leaveStack = (waitLeave: boolean) => {
    const entry = stackEntry
    stackEntry = null
    modalStack.remove(entry, waitLeave)
  }
  return component({
    // 以服务端开合初始化，页面载入与 morph 都不会被当成一次打开而抢走焦点。
    kxedShown: options.open === true,
    kxedReturn: null as Element | null,
    init() {
      self = this
      if (self.kxedShown) enterStack()
      // 打开着跨过断点时换形态：变窄盖住页面，变宽回到页面里的普通表单。
      if (options.media) window.matchMedia(options.media).addEventListener('change', () => (modal() ? enterStack() : leaveStack(false)), { signal: lifetime.signal })
    },
    destroy() {
      lifetime.abort()
      leaveStack(false)
    },
    kxedOpen() {
      const value = kxed.fields.get(options.path)
      return value === true || value === 'true'
    },
    kxedSet(value: boolean) {
      kxed.fields.set(options.path, value)
      if (options.live) emitInput(self.$refs[STATE])
    },
    // 挂在 x-effect 上：开合转变时打开聚焦面板并记下来源，关闭时把焦点还给来源，来源已被 morph 摘掉时还给触发按钮，没有触发按钮时交给接替来源的控件。
    kxedSync() {
      const now = self.kxedOpen()
      if (now === self.kxedShown) return
      self.kxedShown = now
      if (now) {
        // 进栈会停用背景里的触发按钮，焦点随后丢到 body，来源要在这之前记下。
        self.kxedReturn = document.activeElement === document.body ? null : document.activeElement
        returnPlace = self.kxedReturn instanceof HTMLElement ? focusPlace(self.kxedReturn) : null
        enterStack()
        queueMicrotask(() => focusWhenShown(() => entryTarget(resolvePanel())))
        return
      }
      const root = resolveOverlay()
      finishLeaveIfStalled(root)
      leaveStack(true)
      const back = self.kxedReturn?.isConnected ? (self.kxedReturn as HTMLElement) : (self.$refs[TRIGGER] ?? returnPlace?.())
      self.kxedReturn = null
      returnPlace = null
      back?.focus()
    },
    // 筛选弹窗与窄屏抽屉把 Escape 与 Tab 挂在 window 上：焦点丢到 body（点掉的控件被 morph 移除）后仍能关闭、仍被拉回面板。
    kxedEscape(event: KeyboardEvent) {
      if (!modalStack.isTop(stackEntry)) return
      if (!ownsEvent(event, resolvePanel()) && !focusLost(event)) return
      // 几层弹窗都在 window 上听 Escape：本层一退栈，排在后面的下一层就成了栈顶，会跟着一起关。
      event.stopImmediatePropagation()
      if (modalStack.allowsEscape(stackEntry)) self.kxedSet(false)
    },
    kxedTrap(event: KeyboardEvent) {
      if (modalStack.isTop(stackEntry)) trapTab(event, resolvePanel())
    },
    kxedCompleted(event: Event, target: string) {
      if (self.kxedOpen() && completedFor(event, target)) self.kxedSet(false)
    },
  })
}
