import { isTrackableHiddenInput, markFormDirty } from '../client/form-draft'
import type { KxedPlugin } from './hooks'

const BACKDROP = '.kxed-modal-backdrop, .kxed-drawer-backdrop'
const OVERLAY = '.kxed-modal, .kxed-drawer'
const PANEL = '.kxed-modal-panel, .kxed-drawer-panel'
const CLOSE_TRIGGER = '.kxed-modal-close, .kxed-drawer-close'
const BACKDROP_CLOSE_ATTR = 'data-kxed-backdrop-close'
const DIRTY_ATTR = 'data-kxed-form-dirty'
const BLOCKED_ATTR = 'data-kxed-backdrop-blocked'
const SHAKE_MS = 320

function backdropCloseSetting(overlay: Element, backdrop: Element | null): string | null {
  const panel = overlay.querySelector(PANEL)
  const raw = backdrop?.getAttribute(BACKDROP_CLOSE_ATTR) ?? overlay.getAttribute(BACKDROP_CLOSE_ATTR) ?? panel?.getAttribute(BACKDROP_CLOSE_ATTR) ?? null
  return raw ? raw.trim().toLowerCase() : null
}

function isDisabledSetting(value: string | null): boolean {
  return value === 'false' || value === '0' || value === 'no'
}

export function hasDirtyFormControls(overlay: Element): boolean {
  if (overlay.getAttribute(DIRTY_ATTR) === 'true') return true
  const panel = overlay.querySelector(PANEL) || overlay
  const controls = panel.querySelectorAll('input, textarea, select')
  for (let index = 0; index < controls.length; index += 1) {
    const control = controls[index]
    if (control instanceof HTMLInputElement) {
      if (control.type === 'hidden') {
        if (isTrackableHiddenInput(control) && control.value !== control.defaultValue) return true
        continue
      }
      if (control.disabled || control.readOnly) continue
      if (control.type === 'checkbox' || control.type === 'radio') {
        if (control.checked !== control.defaultChecked) return true
      } else if (control.value !== control.defaultValue) {
        return true
      }
    } else if (control instanceof HTMLTextAreaElement) {
      if (control.disabled || control.readOnly) continue
      if (control.value !== control.defaultValue) return true
    } else if (control instanceof HTMLSelectElement) {
      if (control.disabled) continue
      for (let opt = 0; opt < control.options.length; opt += 1) {
        const option = control.options[opt]
        if (option.selected !== option.defaultSelected) return true
      }
    }
  }
  return false
}

export function isOverlayBackdropBlocked(overlay: Element, backdrop: Element | null = null): boolean {
  const setting = backdropCloseSetting(overlay, backdrop)
  if (isDisabledSetting(setting)) return true
  if (setting === 'true' || setting === '1' || setting === 'yes') return false
  return hasDirtyFormControls(overlay)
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
      if (!(target instanceof Element)) return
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

    const onCompleted = () => {
      document.querySelectorAll(`${OVERLAY}[${DIRTY_ATTR}="true"]`).forEach((overlay) => overlay.removeAttribute(DIRTY_ATTR))
    }

    document.addEventListener('input', markDirty, true)
    document.addEventListener('change', markDirty, true)
    document.addEventListener('click', onClickCapture, true)
    window.addEventListener('kxed:message-completed', onCompleted)

    return () => {
      document.removeEventListener('input', markDirty, true)
      document.removeEventListener('change', markDirty, true)
      document.removeEventListener('click', onClickCapture, true)
      window.removeEventListener('kxed:message-completed', onCompleted)
    }
  },
}
