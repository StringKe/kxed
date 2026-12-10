import { node } from '../dom/node'
import { noticeText } from '../dom/notice-text'
import { dismissNotification, notificationStack } from '../extensions/leaving'

const DIRTY_ATTR = 'data-kxed-form-dirty'
const DRAFT_PREFIX = 'kxed:form-draft:'
const DRAFT_TTL_MS = 10 * 60 * 1000
const TOAST_ID = 'lc-livecell-draft-restored'
export const TOAST_DURATION_MS = 8000
const SKIP_INPUT_TYPES = new Set(['password', 'file', 'button', 'submit', 'reset', 'image'])
const SKIP_NAMES = new Set(['_token', 'csrf_token', '_method', '_csrf'])
const SEARCH_CONTROL = '.kxed-options-search, .kxed-table-search, [data-kxed-column-search]'
const DIRTY_HOST = 'form, .kxed-modal, .kxed-drawer, [data-livecell-page]'
const CUSTOM_HIDDEN_HOST = '.kxed-select-panel, .kxed-tree-select, .kxed-picker-root, [data-livecell-slider], [data-livecell-date-range]'

export type DraftEntry = { kind: 'value'; value: string } | { kind: 'hidden'; value: string; label?: string } | { kind: 'checkbox'; checked: boolean } | { kind: 'checkbox-group'; values: string[] } | { kind: 'radio'; value: string } | { kind: 'select-multiple'; values: string[] }

interface DraftPayload {
  savedAt: number
  entries: Record<string, DraftEntry>
}

export function isSearchControl(element: Element): boolean {
  return typeof element.matches === 'function' && element.matches(SEARCH_CONTROL)
}

export function isTrackableHiddenInput(control: HTMLInputElement): boolean {
  if (control.type !== 'hidden' || control.disabled || control.readOnly) return false
  if (control.name && SKIP_NAMES.has(control.name)) return false
  if (control.hasAttribute('data-livecell-model') || control.hasAttribute('data-livecell-bind') || control.hasAttribute('data-kxed-select-input')) return true
  return typeof control.closest === 'function' && control.closest(CUSTOM_HIDDEN_HOST) !== null
}

export function markFormDirty(target: Element | null | undefined, root: Document = document) {
  if (target && isSearchControl(target)) return
  const host = (target && typeof target.closest === 'function' ? target.closest(DIRTY_HOST) : null) || (typeof root.querySelector === 'function' ? root.querySelector('[data-livecell-page]') : null)
  host?.setAttribute(DIRTY_ATTR, 'true')
}

export function clearFormDirty(root: Document = document) {
  if (typeof root.querySelectorAll !== 'function') return
  root.querySelectorAll(`[${DIRTY_ATTR}="true"]`).forEach((el) => el.removeAttribute(DIRTY_ATTR))
}

function draftStorageKey(): string | null {
  if (typeof window === 'undefined' || !window.location) return null
  const pathname = window.location.pathname ?? ''
  const search = window.location.search ?? ''
  return `${DRAFT_PREFIX}${pathname}${search}`
}

function getStorage(): Storage | null {
  try {
    return typeof window !== 'undefined' && window.sessionStorage ? window.sessionStorage : null
  } catch {
    return null
  }
}

function controlKey(control: HTMLElement): string {
  const named = (control as HTMLInputElement).name
  if (named) return `name:${named}`
  const model = control.dataset?.livecellModel || control.dataset?.livecellBind
  if (model) return `wire:${model}`
  if (control.id) return `id:${control.id}`
  return ''
}

function readCustomSelectLabel(hidden: HTMLInputElement): string | undefined {
  if (typeof hidden.closest !== 'function') return undefined
  const panel = hidden.closest('.kxed-select-panel')
  if (!panel) return undefined
  const labelEl = panel.querySelector<HTMLElement>('[data-livecell-selected-label], [data-kxed-select-label]')
  const text = labelEl?.textContent?.trim()
  return text || undefined
}

export function saveFormDraft(root: Document = document): boolean {
  const key = draftStorageKey()
  const storage = getStorage()
  const body = root.body
  if (!key || !storage || !body || typeof body.querySelectorAll !== 'function') return false

  const controls = Array.from(body.querySelectorAll<HTMLElement>('input, textarea, select'))
  const checkboxCounts = new Map<string, number>()
  for (const el of controls) {
    if (typeof HTMLInputElement !== 'undefined' && el instanceof HTMLInputElement && el.type === 'checkbox') {
      const k = controlKey(el)
      if (k) checkboxCounts.set(k, (checkboxCounts.get(k) || 0) + 1)
    }
  }

  const entries: Record<string, DraftEntry> = {}
  let count = 0

  for (const control of controls) {
    if (isSearchControl(control)) continue
    if (typeof HTMLInputElement !== 'undefined' && control instanceof HTMLInputElement) {
      if (control.disabled || control.readOnly || SKIP_INPUT_TYPES.has(control.type)) continue
      if (control.name && SKIP_NAMES.has(control.name)) continue
      const k = controlKey(control)
      if (!k) continue
      if (control.type === 'hidden') {
        if (!isTrackableHiddenInput(control)) continue
        const label = readCustomSelectLabel(control)
        entries[k] = label ? { kind: 'hidden', value: control.value, label } : { kind: 'hidden', value: control.value }
        count += 1
      } else if (control.type === 'checkbox') {
        const isGroup = control.dataset?.livecellValue === 'array' || (checkboxCounts.get(k) || 0) > 1
        if (isGroup) {
          const existing = entries[k]
          const values = existing && existing.kind === 'checkbox-group' ? existing.values : []
          if (control.checked) values.push(control.value)
          entries[k] = { kind: 'checkbox-group', values }
          count += 1
        } else {
          entries[k] = { kind: 'checkbox', checked: control.checked }
          count += 1
        }
      } else if (control.type === 'radio') {
        if (control.checked) {
          entries[k] = { kind: 'radio', value: control.value }
          count += 1
        }
      } else {
        entries[k] = { kind: 'value', value: control.value }
        count += 1
      }
    } else if (typeof HTMLTextAreaElement !== 'undefined' && control instanceof HTMLTextAreaElement) {
      if (control.disabled || control.readOnly) continue
      const k = controlKey(control)
      if (!k) continue
      entries[k] = { kind: 'value', value: control.value }
      count += 1
    } else if (typeof HTMLSelectElement !== 'undefined' && control instanceof HTMLSelectElement) {
      if (control.disabled) continue
      const k = controlKey(control)
      if (!k) continue
      if (control.multiple) {
        const values: string[] = []
        for (let i = 0; i < control.options.length; i += 1) {
          if (control.options[i].selected) values.push(control.options[i].value)
        }
        entries[k] = { kind: 'select-multiple', values }
      } else {
        entries[k] = { kind: 'value', value: control.value }
      }
      count += 1
    }
  }

  if (count === 0) return false
  try {
    const payload: DraftPayload = { savedAt: Date.now(), entries }
    storage.setItem(key, JSON.stringify(payload))
    return true
  } catch {
    return false
  }
}

function dispatchControlEvents(control: HTMLElement) {
  if (typeof Event !== 'function' || typeof control.dispatchEvent !== 'function') return
  control.dispatchEvent(new Event('input', { bubbles: true }))
  control.dispatchEvent(new Event('change', { bubbles: true }))
}

function syncCustomSelectUi(hidden: HTMLInputElement, value: string, savedLabel?: string) {
  if (typeof hidden.closest !== 'function') return
  const panel = hidden.closest('.kxed-select-panel')
  if (!panel) return
  const selectedValues = hidden.dataset?.livecellValue === 'array' ? value.split(',').filter(Boolean) : [value]
  let resolvedLabel = savedLabel
  const options = Array.from(panel.querySelectorAll<HTMLElement>('[role="option"]'))
  for (const option of options) {
    const optVal = option.dataset?.kxedValue ?? option.getAttribute('data-value')
    if (optVal !== null && optVal !== undefined) {
      const matched = selectedValues.includes(optVal)
      option.setAttribute('aria-selected', String(matched))
      if (matched && !resolvedLabel) resolvedLabel = option.dataset?.kxedLabel || option.textContent?.trim() || undefined
    }
  }
  if (resolvedLabel) {
    const labelEl = panel.querySelector<HTMLElement>('[data-livecell-selected-label], [data-kxed-select-label]')
    if (labelEl) labelEl.textContent = resolvedLabel
  }
}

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

function showDraftRestoredToast(root: Document, onDiscard: () => void) {
  if (typeof root.getElementById === 'function' && root.getElementById(TOAST_ID)) return
  const stack = notificationStack(root)
  if (!stack) return
  const text = restoredMessage(root)
  const discard = node('button', { type: 'button', className: 'kxed-button', textContent: discardLabel(root) }, { 'data-kxed-size': 'sm', 'data-kxed-draft-discard': '' })
  const close = node('button', { type: 'button', className: 'kxed-close-button' }, { 'aria-label': dismissLabel(root) }, node('span', { className: 'kxed-close-icon' }, { 'aria-hidden': 'true' }))
  const content = node('div', { className: 'kxed-command-notice-content' }, {}, node('p', { className: 'kxed-command-notice-title', textContent: text }), node('div', { className: 'kxed-command-notice-actions' }, {}, discard))
  const toast = node('div', { id: TOAST_ID, className: 'kxed-notification kxed-draft-restored-toast' }, { 'data-level': 'info', 'data-livecell-runtime': '', role: 'status', 'aria-live': 'polite' }, content, close)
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

export function restoreFormDraft(root: Document = document): number {
  const key = draftStorageKey()
  const storage = getStorage()
  const body = root.body
  if (!key || !storage || !body || typeof body.querySelectorAll !== 'function') return 0

  let raw: string | null = null
  try {
    raw = storage.getItem(key)
    if (raw !== null) storage.removeItem(key)
  } catch {
    return 0
  }
  if (!raw) return 0

  let payload: DraftPayload
  try {
    payload = JSON.parse(raw) as DraftPayload
  } catch {
    return 0
  }
  if (!payload || typeof payload.savedAt !== 'number' || Date.now() - payload.savedAt > DRAFT_TTL_MS || !payload.entries) return 0

  const controls = Array.from(body.querySelectorAll<HTMLElement>('input, textarea, select'))
  const byKey = new Map<string, HTMLElement[]>()
  for (const control of controls) {
    if (isSearchControl(control)) continue
    const k = controlKey(control)
    if (!k) continue
    const list = byKey.get(k) || []
    list.push(control)
    byKey.set(k, list)
  }

  let restored = 0
  let dirtySample: Element | null = null
  const undoSteps: Array<() => void> = []

  for (const [entryKey, entry] of Object.entries(payload.entries)) {
    const matched = byKey.get(entryKey)
    if (!matched || matched.length === 0) continue

    if (entry.kind === 'checkbox-group') {
      const wanted = new Set(entry.values)
      let changed = false
      for (const el of matched) {
        if (typeof HTMLInputElement !== 'undefined' && el instanceof HTMLInputElement && el.type === 'checkbox' && !el.disabled && !el.readOnly) {
          const next = wanted.has(el.value)
          if (el.checked !== next) {
            const prevChecked = el.checked
            el.checked = next
            dispatchControlEvents(el)
            undoSteps.push(() => {
              el.checked = prevChecked
              dispatchControlEvents(el)
            })
            changed = true
            dirtySample ||= el
          }
        }
      }
      if (changed) restored += 1
    } else if (entry.kind === 'checkbox') {
      const el = matched[0]
      if (typeof HTMLInputElement !== 'undefined' && el instanceof HTMLInputElement && el.type === 'checkbox' && !el.disabled && !el.readOnly && el.checked !== entry.checked) {
        const prevChecked = el.checked
        el.checked = entry.checked
        dispatchControlEvents(el)
        undoSteps.push(() => {
          el.checked = prevChecked
          dispatchControlEvents(el)
        })
        restored += 1
        dirtySample ||= el
      }
    } else if (entry.kind === 'radio') {
      const prevRadio = matched.find((item) => typeof HTMLInputElement !== 'undefined' && item instanceof HTMLInputElement && item.type === 'radio' && item.checked) as HTMLInputElement | undefined
      for (const el of matched) {
        if (typeof HTMLInputElement !== 'undefined' && el instanceof HTMLInputElement && el.type === 'radio' && !el.disabled && !el.readOnly && el.value === entry.value && !el.checked) {
          el.checked = true
          dispatchControlEvents(el)
          undoSteps.push(() => {
            if (prevRadio) {
              prevRadio.checked = true
              dispatchControlEvents(prevRadio)
            } else {
              el.checked = false
              dispatchControlEvents(el)
            }
          })
          restored += 1
          dirtySample ||= el
        }
      }
    } else if (entry.kind === 'select-multiple') {
      const el = matched[0]
      if (typeof HTMLSelectElement !== 'undefined' && el instanceof HTMLSelectElement && !el.disabled) {
        const wanted = new Set(entry.values)
        const prevSelected = Array.from(el.options, (option) => option.selected)
        let changed = false
        for (let i = 0; i < el.options.length; i += 1) {
          const next = wanted.has(el.options[i].value)
          if (el.options[i].selected !== next) {
            el.options[i].selected = next
            changed = true
          }
        }
        if (changed) {
          dispatchControlEvents(el)
          undoSteps.push(() => {
            for (let i = 0; i < el.options.length; i += 1) el.options[i].selected = prevSelected[i] ?? false
            dispatchControlEvents(el)
          })
          restored += 1
          dirtySample ||= el
        }
      }
    } else if (entry.kind === 'hidden') {
      const el = matched.find((item) => typeof HTMLInputElement !== 'undefined' && item instanceof HTMLInputElement && item.type === 'hidden') as HTMLInputElement | undefined
      if (el && !el.disabled && !el.readOnly && el.value !== entry.value) {
        const prevValue = el.value
        const prevLabel = readCustomSelectLabel(el)
        el.value = entry.value
        syncCustomSelectUi(el, entry.value, entry.label)
        dispatchControlEvents(el)
        undoSteps.push(() => {
          el.value = prevValue
          syncCustomSelectUi(el, prevValue, prevLabel)
          dispatchControlEvents(el)
        })
        restored += 1
        dirtySample ||= el
      }
    } else if (entry.kind === 'value') {
      const el = matched[0]
      if (
        (typeof HTMLInputElement !== 'undefined' && el instanceof HTMLInputElement && !el.disabled && !el.readOnly) ||
        (typeof HTMLTextAreaElement !== 'undefined' && el instanceof HTMLTextAreaElement && !el.disabled && !el.readOnly) ||
        (typeof HTMLSelectElement !== 'undefined' && el instanceof HTMLSelectElement && !el.disabled)
      ) {
        if (el.value !== entry.value) {
          const prevValue = el.value
          el.value = entry.value
          dispatchControlEvents(el)
          undoSteps.push(() => {
            el.value = prevValue
            dispatchControlEvents(el)
          })
          restored += 1
          dirtySample ||= el
        }
      }
    }
  }

  if (restored > 0) {
    markFormDirty(dirtySample, root)
    showDraftRestoredToast(root, () => {
      for (const undo of undoSteps) undo()
      clearFormDirty(root)
      if (typeof window !== 'undefined' && typeof window.dispatchEvent === 'function' && typeof CustomEvent === 'function') {
        window.dispatchEvent(new CustomEvent('kxed:draft-discarded', { detail: { count: restored } }))
      }
    })
    if (typeof window !== 'undefined' && typeof window.dispatchEvent === 'function' && typeof CustomEvent === 'function') {
      window.dispatchEvent(new CustomEvent('kxed:draft-restored', { detail: { count: restored } }))
    }
  }
  return restored
}
