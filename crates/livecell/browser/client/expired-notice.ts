import { node } from '../dom/node'
import { noticeText } from '../dom/notice-text'
import { isTrackableHiddenInput, saveFormDraft } from './form-draft'

const NOTICE_ID = 'lc-livecell-expired'
const DIRTY_SELECTOR = '[data-livecell-dirty="true"], [data-kxed-form-dirty="true"]'
const NON_TEXT_INPUT_TYPES = new Set(['hidden', 'button', 'submit', 'reset', 'image'])
const AUTO_RELOAD_KEY = 'kxed:livecell:auto-reload'
const AUTO_RELOAD_WINDOW_MS = 15_000

let autoReloadAttempted = false

function claimAutoReload(): boolean {
  if (autoReloadAttempted) return false
  autoReloadAttempted = true
  try {
    const storage = typeof window !== 'undefined' ? window.sessionStorage : undefined
    if (!storage) return true
    const now = Date.now()
    const last = Number(storage.getItem(AUTO_RELOAD_KEY) || 0)
    if (last > 0 && now - last < AUTO_RELOAD_WINDOW_MS) return false
    storage.setItem(AUTO_RELOAD_KEY, String(now))
    return true
  } catch {
    return true
  }
}

export function resetAutoReloadGuardForTest() {
  autoReloadAttempted = false
}

export function hasActiveOrDirtyForm(root: Document = document): boolean {
  if (typeof root.querySelector === 'function' && root.querySelector(DIRTY_SELECTOR)) return true
  const body = root.body
  if (body && typeof body.querySelectorAll === 'function') {
    const controls = body.querySelectorAll('input, textarea, select')
    for (let index = 0; index < controls.length; index += 1) {
      const control = controls[index]
      if (typeof HTMLInputElement !== 'undefined' && control instanceof HTMLInputElement) {
        if (control.disabled || control.readOnly) continue
        if (control.type === 'hidden') {
          if (isTrackableHiddenInput(control) && control.value !== control.defaultValue) return true
          continue
        }
        if (control.type === 'checkbox' || control.type === 'radio') {
          if (control.checked !== control.defaultChecked) return true
        } else if (control.value !== control.defaultValue) {
          return true
        }
      } else if (typeof HTMLTextAreaElement !== 'undefined' && control instanceof HTMLTextAreaElement) {
        if (!control.disabled && !control.readOnly && control.value !== control.defaultValue) return true
      } else if (typeof HTMLSelectElement !== 'undefined' && control instanceof HTMLSelectElement) {
        if (control.disabled) continue
        for (let opt = 0; opt < control.options.length; opt += 1) {
          if (control.options[opt].selected !== control.options[opt].defaultSelected) return true
        }
      }
    }
  }
  const active = root.activeElement
  if (!active) return false
  if (typeof HTMLTextAreaElement !== 'undefined' && active instanceof HTMLTextAreaElement) {
    return !active.disabled && !active.readOnly
  }
  if (typeof HTMLSelectElement !== 'undefined' && active instanceof HTMLSelectElement) {
    return !active.disabled
  }
  if (typeof HTMLInputElement !== 'undefined' && active instanceof HTMLInputElement) {
    return !active.disabled && !active.readOnly && !NON_TEXT_INPUT_TYPES.has(active.type)
  }
  return typeof HTMLElement !== 'undefined' && active instanceof HTMLElement && active.isContentEditable
}

export function announceExpired(reason: string) {
  const proceed = window.dispatchEvent(new CustomEvent('livecell:expired', { cancelable: true, detail: { reason } }))
  if (proceed) showExpiredNotice(reason)
}

function showExpiredBanner(body: HTMLElement) {
  const text = noticeText('expired')
  const dismissText = noticeText('command-failed').dismiss
  const reload = node('button', { type: 'button', className: 'kxed-button kxed-color-primary kxed-expired-reload', textContent: text.action })
  reload.addEventListener('click', () => {
    saveFormDraft(document)
    window.location.reload()
  })
  const dismiss = node('button', { type: 'button', className: 'kxed-button kxed-expired-dismiss', textContent: dismissText })
  const actions = node('div', { className: 'kxed-expired-actions' }, {}, reload, dismiss)
  const banner = node(
    'div',
    { id: NOTICE_ID, className: 'kxed-expired-banner' },
    { role: 'status', 'aria-live': 'polite', 'aria-labelledby': NOTICE_ID + '-title', 'aria-describedby': NOTICE_ID + '-message' },
    node('h2', { id: NOTICE_ID + '-title', className: 'kxed-expired-title', textContent: text.title }),
    node('p', { id: NOTICE_ID + '-message', className: 'kxed-expired-message', textContent: text.message }),
    actions,
  )
  if (banner.style) {
    banner.style.position = 'fixed'
    banner.style.right = '1rem'
    banner.style.bottom = '1rem'
    banner.style.zIndex = '9999'
    banner.style.maxWidth = '28rem'
  }
  dismiss.addEventListener('click', () => banner.remove())
  body.append(banner)
}

// 对齐 Phoenix LiveView 的自动恢复策略：
// 1）无未保存表单的页面（列表/概览/未编辑页）在防循环窗口内直接静默重载，绝不弹全屏阻塞弹窗；
// 2）存在脏表单、认证持续被拒或短时间内已自动重载过时，一律退回右下角非阻塞提示条（点击重新加载前自动暂存草稿并在刷新后恢复）。
export function showExpiredNotice(reason = 'gone') {
  const body = document.body
  if (!body || document.getElementById(NOTICE_ID)) return
  if (!hasActiveOrDirtyForm(document) && reason !== 'unauthorized' && typeof window.location?.reload === 'function' && claimAutoReload()) {
    window.location.reload()
    return
  }
  showExpiredBanner(body)
}
