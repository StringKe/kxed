import { syncScrollLock } from '../components/alpine'
import { node } from '../dom/node'
import { noticeText } from '../dom/notice-text'
import { modalStack } from '../dom/stack-manager'
import { isTrackableHiddenInput, saveFormDraft } from './form-draft'

const NOTICE_ID = 'lc-livecell-expired'
const DIRTY_SELECTOR = '[data-livecell-dirty="true"], [data-kxed-form-dirty="true"]'
const NON_TEXT_INPUT_TYPES = new Set(['hidden', 'button', 'submit', 'reset', 'image'])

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
  if (proceed) showExpiredNotice()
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

export function showExpiredNotice() {
  const body = document.body
  if (!body || document.getElementById(NOTICE_ID)) return
  if (hasActiveOrDirtyForm(document)) {
    showExpiredBanner(body)
    return
  }
  const text = noticeText('expired')
  const reload = node('button', { type: 'button', className: 'kxed-button kxed-color-primary kxed-expired-reload', textContent: text.action })
  reload.addEventListener('click', () => {
    saveFormDraft(document)
    window.location.reload()
  })
  const notice = node(
    'div',
    { id: NOTICE_ID, className: 'kxed-expired' },
    { role: 'alertdialog', 'aria-modal': 'true', 'aria-labelledby': NOTICE_ID + '-title', 'aria-describedby': NOTICE_ID + '-message' },
    node('div', { className: 'kxed-expired-panel' }, {}, node('h2', { id: NOTICE_ID + '-title', className: 'kxed-expired-title', textContent: text.title }), node('p', { id: NOTICE_ID + '-message', className: 'kxed-expired-message', textContent: text.message }), reload),
  )
  // page 已不可操作，Esc 不关闭提示，Tab 始终回到唯一的出口按钮。
  notice.addEventListener('keydown', (event: KeyboardEvent) => {
    if (event.key === 'Escape') event.preventDefault()
    if (event.key !== 'Tab') return
    event.preventDefault()
    reload.focus()
  })
  body.append(notice)
  modalStack.push({ element: notice, modal: true, portal: false, manageZIndex: false })
  syncScrollLock()
  reload.focus()
}
