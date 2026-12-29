import { isTrackableHiddenInput, isTransientControl, markFormDirty } from '#runtime/session/form-draft'
import { dismissNotification, notificationStack, replaceNotification } from '#runtime/ui/leaving'
import { notice } from '#runtime/ui/notice'
import { countdown, NOTICE_MS } from '#runtime/ui/notice-countdown'
import { noticeText } from '#runtime/ui/notice-text'
import type { KxedPlugin } from '#runtime/behavior/contract'

const BACKDROP = '.kxed-modal-backdrop, .kxed-drawer-backdrop'
const OVERLAY = '.kxed-modal, .kxed-drawer'
const PANEL = '.kxed-modal-panel, .kxed-drawer-panel'
const CLOSE_TRIGGER = '.kxed-modal-close, .kxed-drawer-close'
const BACKDROP_CLOSE_ATTR = 'data-kxed-backdrop-close'
const DIRTY_ATTR = 'data-kxed-form-dirty'
const BLOCKED_ATTR = 'data-kxed-backdrop-blocked'
const SHAKE_MS = 320
// 由 runtime/dom/stack-manager 在弹窗与抽屉每次打开时、按 Escape 关闭前派发；守卫在另一个 bundle，只按事件名对接。
const OPENED_EVENT = 'kxed:overlay-opened'
const ESCAPE_EVENT = 'kxed:overlay-escape'
const ESCAPE_CLOSE_OFF = '[data-kxed-escape-close="false"]'
const ESCAPE_HINT_ID = 'lc-livecell-escape-blocked'

// 抖动只有看得见的人知道，这条提示说明 Escape 为什么没关掉弹层。
function escapeHint(overlay: Element, reason: 'unsaved' | 'locked') {
  const stack = notificationStack()
  if (!stack) return
  replaceNotification(ESCAPE_HINT_ID)
  const toast = notice({ id: ESCAPE_HINT_ID, title: noticeText('escape-blocked', overlay)[reason], level: 'info', role: 'status' })
  stack.append(toast)
  countdown(toast, NOTICE_MS, () => dismissNotification(toast))
}

function backdropCloseSetting(overlay: Element, backdrop: Element | null) {
  const panel = overlay.querySelector(PANEL)
  const raw = backdrop?.getAttribute(BACKDROP_CLOSE_ATTR) ?? overlay.getAttribute(BACKDROP_CLOSE_ATTR) ?? panel?.getAttribute(BACKDROP_CLOSE_ATTR) ?? null
  return raw ? raw.trim().toLowerCase() : null
}

function isDisabledSetting(value: string | null): boolean {
  return value === 'false' || value === '0' || value === 'no'
}

// 每个可编辑控件的 [当前值, HTML 初值]，跳过不可编辑与不追踪的隐藏控件。
// 内层弹层的控件归内层自己判断：它收起后面板还留在外层里。脚本接管的区域（富文本）在快照之后才建好，值看它的隐藏载体。
function controlStates(overlay: Element) {
  const panel = overlay.querySelector(PANEL) ?? overlay
  const states: Array<[string, string]> = []
  panel.querySelectorAll('input, textarea, select').forEach((control) => {
    if (isTransientControl(control) || control.closest(OVERLAY) !== overlay || control.closest('[data-livecell-ignore]')) return
    if (control instanceof HTMLInputElement) {
      if (control.type === 'hidden' ? !isTrackableHiddenInput(control) : control.disabled || control.readOnly) return
      if (control.type === 'checkbox' || control.type === 'radio') states.push([String(control.checked), String(control.defaultChecked)])
      else states.push([control.value, control.defaultValue])
    } else if (control instanceof HTMLTextAreaElement) {
      if (!control.disabled && !control.readOnly) states.push([control.value, control.defaultValue])
    } else if (control instanceof HTMLSelectElement && !control.disabled) {
      const bits = (pick: (option: HTMLOptionElement) => boolean) => Array.from(control.options, (option) => (pick(option) ? '1' : '0')).join('')
      states.push([bits((option) => option.selected), bits((option) => option.defaultSelected)])
    }
  })
  return states
}

const snapshotOf = (overlay: Element) => JSON.stringify(controlStates(overlay).map(([current]) => current))
const openSnapshots = new WeakMap<Element, string>()

// 打开时记过快照就只跟快照比：服务端回写会把 defaultValue 与脏标记一并同步成新值，不能再当「未修改」的依据。
export function hasDirtyFormControls(overlay: Element) {
  if (overlay.getAttribute(DIRTY_ATTR) === 'true') return true
  const snapshot = openSnapshots.get(overlay)
  if (snapshot !== undefined) return snapshotOf(overlay) !== snapshot
  return controlStates(overlay).some(([current, initial]) => current !== initial)
}

// 显式允许直接关闭的弹层不拦，其余有未保存改动时拦。
function losesEdits(overlay: Element, setting: string | null) {
  if (setting === 'true' || setting === '1' || setting === 'yes') return false
  return hasDirtyFormControls(overlay)
}

export function isOverlayBackdropBlocked(overlay: Element, backdrop: Element | null = null) {
  const setting = backdropCloseSetting(overlay, backdrop)
  return isDisabledSetting(setting) || losesEdits(overlay, setting)
}

// 含表单弹窗/抽屉防误触关闭守卫：显式 data-kxed-backdrop-close="false" 或存在脏表单控件时阻止点遮罩直接关闭，并触发微抖动提示；纯确认/只读弹窗保持可关闭。
export const backdropGuardPlugin: KxedPlugin = {
  name: 'kxed:backdrop-guard',
  setup() {
    const timers = new WeakMap<Element, number>()

    const pulseBlocked = (overlay: HTMLElement) => {
      const prev = timers.get(overlay)
      if (prev !== undefined) window.clearTimeout(prev)
      overlay.removeAttribute(BLOCKED_ATTR)
      void overlay.offsetWidth
      overlay.setAttribute(BLOCKED_ATTR, 'true')
      overlay.dispatchEvent(new CustomEvent('kxed:backdrop-blocked', { bubbles: true }))
      const timer = window.setTimeout(() => {
        overlay.removeAttribute(BLOCKED_ATTR)
        timers.delete(overlay)
      }, SHAKE_MS)
      timers.set(overlay, timer)
    }

    const markDirty = (event: Event) => {
      const target = event.target
      // 脚本接管区域里的事件有程序回填发出的（富文本切到源码模式），用户的改动由区域外的隐藏载体报上来。
      if (!(target instanceof Element) || isTransientControl(target) || target.closest('[data-livecell-ignore]')) return
      if (target instanceof HTMLInputElement && target.type === 'hidden' && !isTrackableHiddenInput(target)) return
      markFormDirty(target)
      const panel = target.closest(PANEL)
      if (!panel) return
      const overlay = panel.closest(OVERLAY)
      if (overlay) overlay.setAttribute(DIRTY_ATTR, 'true')
    }

    const onClickCapture = (event: Event) => {
      const target = event.target
      if (!(target instanceof Element)) return
      const closeBtn = target.closest(CLOSE_TRIGGER)
      if (closeBtn) {
        closeBtn.closest(OVERLAY)?.removeAttribute(DIRTY_ATTR)
        return
      }
      const backdrop = target.closest(BACKDROP)
      if (!backdrop) return
      const overlay = backdrop.closest<HTMLElement>(OVERLAY)
      if (!overlay) return
      if (!isOverlayBackdropBlocked(overlay, backdrop)) return
      event.preventDefault()
      event.stopImmediatePropagation()
      event.stopPropagation()
      pulseBlocked(overlay)
    }

    // 只问会不会丢改动：禁止点遮罩关闭的弹层照样能按 Escape 关。
    const onEscape = (event: Event) => {
      const overlay = event.target
      if (!(overlay instanceof HTMLElement) || !overlay.matches(OVERLAY)) return
      if (!losesEdits(overlay, backdropCloseSetting(overlay, null))) return
      event.preventDefault()
      pulseBlocked(overlay)
      escapeHint(overlay, 'unsaved')
    }

    // 不许按 Escape 关的弹层没挂按键监听，按键冒泡到这里；里面的浮层自己收起时已经停掉或取消了事件。
    const onLockedEscape = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.defaultPrevented || event.isComposing || !(event.target instanceof Element)) return
      const overlay = event.target.closest(ESCAPE_CLOSE_OFF)?.closest<HTMLElement>(OVERLAY)
      if (!overlay) return
      pulseBlocked(overlay)
      escapeHint(overlay, 'locked')
    }

    // 提交成功、取消都会收起弹窗，下次打开重新记快照，上一轮的改动不再算脏。
    const onOpened = (event: Event) => {
      const overlay = event.target
      if (!(overlay instanceof Element) || !overlay.matches(OVERLAY)) return
      overlay.removeAttribute(DIRTY_ATTR)
      openSnapshots.set(overlay, snapshotOf(overlay))
    }

    const lifetime = new AbortController()
    const capture = { capture: true, signal: lifetime.signal }
    document.addEventListener('input', markDirty, capture)
    document.addEventListener('change', markDirty, capture)
    document.addEventListener('click', onClickCapture, capture)
    document.addEventListener(OPENED_EVENT, onOpened, capture)
    document.addEventListener(ESCAPE_EVENT, onEscape, capture)
    document.addEventListener('keydown', onLockedEscape, { signal: lifetime.signal })

    return () => lifetime.abort()
  },
}
