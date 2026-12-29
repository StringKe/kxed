import { node } from '#runtime/dom/node'
import { closableNotice } from './notice'
import { noticeText } from './notice-text'
import { dismissNotification, notificationStack } from './leaving'

const TOAST_ID = 'lc-livecell-draft-restored'
export const TOAST_DURATION_MS = 8000

function isZhDocument(root: Document): boolean {
  return (root.documentElement?.lang || '').toLowerCase().startsWith('zh')
}

function restoredMessage(root: Document): string {
  const page = typeof root.querySelector === 'function' ? root.querySelector<HTMLElement>('[data-livecell-page]') : null
  const override = page?.dataset?.livecellDraftRestoredMessage
  if (override) return override
  return isZhDocument(root) ? '已恢复刷新前填写的草稿' : 'Restored your unsaved draft'
}

function discardLabel(root: Document): string {
  const page = typeof root.querySelector === 'function' ? root.querySelector<HTMLElement>('[data-livecell-page]') : null
  const override = page?.dataset?.livecellDraftDiscardLabel
  if (override) return override
  return isZhDocument(root) ? '撤销草稿' : 'Discard draft'
}

function dismissLabel(root: Document): string {
  const page = typeof root.querySelector === 'function' ? root.querySelector<HTMLElement>('[data-livecell-page]') : null
  const fromNotice = noticeText('copy').dismiss
  const hasExplicit = Boolean(page?.dataset?.livecellCopyDismiss || page?.dataset?.livecellCommandFailedDismiss)
  if (!hasExplicit && isZhDocument(root) && fromNotice === 'Dismiss') return '关闭'
  return fromNotice
}

export function showDraftRestoredToast(root: Document, onDiscard: () => void) {
  if (typeof root.getElementById === 'function' && root.getElementById(TOAST_ID)) return
  const stack = notificationStack(root)
  if (!stack) return
  const discard = node('button', { type: 'button', className: 'kxed-button', textContent: discardLabel(root) }, { 'data-kxed-size': 'sm', 'data-kxed-draft-discard': '' })
  const actions = node('div', { className: 'kxed-command-notice-actions' }, {}, discard)
  const { toast, close } = closableNotice({ id: TOAST_ID, className: 'kxed-draft-restored-toast', title: restoredMessage(root), extras: [actions], level: 'info', role: 'status', polite: true }, dismissLabel(root))
  let timer: ReturnType<typeof setTimeout> | null = null
  let dismissed = false
  let hovered = false
  let focused = false
  let remaining = TOAST_DURATION_MS
  let startedAt = 0

  const dismiss = () => {
    if (dismissed) return
    dismissed = true
    if (timer !== null) {
      clearTimeout(timer)
      timer = null
    }
    dismissNotification(toast)
  }

  const schedule = () => {
    if (dismissed || hovered || focused || typeof setTimeout !== 'function') return
    if (timer !== null) clearTimeout(timer)
    startedAt = Date.now()
    timer = setTimeout(
      () => {
        timer = null
        if (!dismissed && toast.isConnected !== false) dismiss()
      },
      Math.max(0, remaining),
    )
  }

  const pause = () => {
    if (timer === null) return
    clearTimeout(timer)
    timer = null
    remaining = Math.max(0, remaining - Math.max(0, Date.now() - startedAt))
  }

  toast.addEventListener('mouseenter', () => {
    hovered = true
    pause()
  })
  toast.addEventListener('mouseleave', () => {
    hovered = false
    schedule()
  })
  toast.addEventListener('focusin', () => {
    focused = true
    pause()
  })
  toast.addEventListener('focusout', (event) => {
    const next = (event as FocusEvent | undefined)?.relatedTarget
    if (next && typeof Node !== 'undefined' && next instanceof Node && typeof toast.contains === 'function' && toast.contains(next)) return
    focused = false
    schedule()
  })

  discard.addEventListener('click', () => {
    onDiscard()
    dismiss()
  })
  close.addEventListener('click', dismiss)
  stack.append(toast)
  schedule()
}
