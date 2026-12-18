import { readCustomSelectLabel, syncCustomSelectUi } from './form-draft-select'
import { showDraftRestoredToast, TOAST_DURATION_MS } from './form-draft-toast'

export { TOAST_DURATION_MS }

const DIRTY_ATTR = 'data-kxed-form-dirty'
const DRAFT_PREFIX = 'kxed:form-draft:'
const DRAFT_TTL_MS = 10 * 60 * 1000
const SKIP_INPUT_TYPES = new Set(['password', 'file', 'button', 'submit', 'reset', 'image'])
const SKIP_NAMES = new Set(['_token', 'csrf_token', '_method', '_csrf'])
// 验证码与卡号和密码一样不落进 sessionStorage。
const SKIP_AUTOCOMPLETE = /(^|\s)(one-time-code|cc-[a-z-]+)(\s|$)/
const SEARCH_CONTROL = '.kxed-options-search, .kxed-table-search, [data-kxed-column-search]'
const DIRTY_HOST = 'form, .kxed-modal, .kxed-drawer, [data-livecell-page]'
const CUSTOM_HIDDEN_HOST = '.kxed-select-panel, .kxed-tree-select, .kxed-picker-root, [data-livecell-slider], [data-livecell-date-range]'

export type DraftEntry = { kind: 'value'; value: string } | { kind: 'hidden'; value: string; label?: string } | { kind: 'checkbox'; checked: boolean } | { kind: 'checkbox-group'; values: string[] } | { kind: 'radio'; value: string } | { kind: 'select-multiple'; values: string[] }

interface DraftPayload {
  savedAt: number
  viewer: string
  entries: Record<string, DraftEntry>
}

function isInput(el: unknown): el is HTMLInputElement {
  return typeof HTMLInputElement !== 'undefined' && el instanceof HTMLInputElement
}

function isTextArea(el: unknown): el is HTMLTextAreaElement {
  return typeof HTMLTextAreaElement !== 'undefined' && el instanceof HTMLTextAreaElement
}

function isSelect(el: unknown): el is HTMLSelectElement {
  return typeof HTMLSelectElement !== 'undefined' && el instanceof HTMLSelectElement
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
  return `${DRAFT_PREFIX}${window.location.pathname ?? ''}${window.location.search ?? ''}`
}

// 服务端按登录身份渲染的不透明标识：同一标签页换人登录后标识不同，旧草稿整份丢弃，不回填进别人的表单。
function viewerScope(root: Document): string {
  return (typeof root.querySelector === 'function' ? root.querySelector<HTMLElement>('[data-livecell-page]')?.dataset.livecellViewer : undefined) || ''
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
  return control.id ? `id:${control.id}` : ''
}

// 值与服务端渲染的默认值不同才算用户改过。
function isChanged(control: HTMLElement): boolean {
  if (isSelect(control)) return Array.from(control.options).some((option) => option.selected !== option.defaultSelected)
  if (isInput(control) && (control.type === 'checkbox' || control.type === 'radio')) return control.checked !== control.defaultChecked
  return (control as HTMLInputElement | HTMLTextAreaElement).value !== (control as HTMLInputElement | HTMLTextAreaElement).defaultValue
}

export function saveFormDraft(root: Document = document): boolean {
  const key = draftStorageKey()
  const storage = getStorage()
  const body = root.body
  if (!key || !storage || !body || typeof body.querySelectorAll !== 'function') return false

  const controls = Array.from(body.querySelectorAll<HTMLElement>('input, textarea, select'))
  const checkboxCounts = new Map<string, number>()
  for (const el of controls) {
    if (isInput(el) && el.type === 'checkbox') {
      const k = controlKey(el)
      if (k) checkboxCounts.set(k, (checkboxCounts.get(k) || 0) + 1)
    }
  }

  // 只存用户改过的字段（同名的 checkbox/radio 组有一个改过就整组存）：重载后服务端渲染的值可能已被别人或超时却已执行的命令更新，回填没碰过的字段会把它改回旧值并触发 on-change。
  // shortcut: hidden 控件的 value 与 defaultValue 在浏览器里恒等，无法判脏，仍全部保存；等 hidden 载体能记录初始值时再收紧。
  const isHidden = (control: HTMLElement) => isInput(control) && control.type === 'hidden'
  const changedKeys = new Set(controls.filter((control) => !isHidden(control) && isChanged(control)).map(controlKey))

  const entries: Record<string, DraftEntry> = {}
  let count = 0

  for (const control of controls) {
    if (isSearchControl(control)) continue
    if (!isHidden(control) && !changedKeys.has(controlKey(control))) continue
    if (isInput(control)) {
      if (control.disabled || control.readOnly || SKIP_INPUT_TYPES.has(control.type) || SKIP_AUTOCOMPLETE.test(control.autocomplete)) continue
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
        } else {
          entries[k] = { kind: 'checkbox', checked: control.checked }
        }
        count += 1
      } else if (control.type === 'radio') {
        if (control.checked) {
          entries[k] = { kind: 'radio', value: control.value }
          count += 1
        }
      } else {
        entries[k] = { kind: 'value', value: control.value }
        count += 1
      }
    } else if (isTextArea(control)) {
      if (control.disabled || control.readOnly) continue
      const k = controlKey(control)
      if (!k) continue
      entries[k] = { kind: 'value', value: control.value }
      count += 1
    } else if (isSelect(control)) {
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
    const payload: DraftPayload = { savedAt: Date.now(), viewer: viewerScope(root), entries }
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

function isEditableValueControl(el: HTMLElement): el is HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement {
  return (isInput(el) && !el.disabled && !el.readOnly) || (isTextArea(el) && !el.disabled && !el.readOnly) || (isSelect(el) && !el.disabled)
}

function readDraftPayload(storage: Storage, key: string, viewer: string): DraftPayload | null {
  try {
    const raw = storage.getItem(key)
    if (raw !== null) storage.removeItem(key)
    if (!raw) return null
    const payload = JSON.parse(raw) as DraftPayload
    return payload && typeof payload.savedAt === 'number' && Date.now() - payload.savedAt <= DRAFT_TTL_MS && payload.viewer === viewer && payload.entries ? payload : null
  } catch {
    return null
  }
}

export function restoreFormDraft(root: Document = document): number {
  const key = draftStorageKey()
  const storage = getStorage()
  const body = root.body
  if (!key || !storage || !body || typeof body.querySelectorAll !== 'function') return 0
  const payload = readDraftPayload(storage, key, viewerScope(root))
  if (!payload) return 0

  const byKey = new Map<string, HTMLElement[]>()
  for (const control of Array.from(body.querySelectorAll<HTMLElement>('input, textarea, select'))) {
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

  const setChecked = (el: HTMLInputElement, next: boolean) => {
    const prev = el.checked
    el.checked = next
    dispatchControlEvents(el)
    undoSteps.push(() => {
      el.checked = prev
      dispatchControlEvents(el)
    })
    dirtySample ||= el
  }

  for (const [entryKey, entry] of Object.entries(payload.entries)) {
    const matched = byKey.get(entryKey)
    if (!matched || matched.length === 0) continue

    if (entry.kind === 'checkbox-group') {
      const wanted = new Set(entry.values)
      let changed = false
      for (const el of matched) {
        if (isInput(el) && el.type === 'checkbox' && !el.disabled && !el.readOnly) {
          const next = wanted.has(el.value)
          if (el.checked !== next) {
            setChecked(el, next)
            changed = true
          }
        }
      }
      if (changed) restored += 1
    } else if (entry.kind === 'checkbox') {
      const el = matched[0]
      if (isInput(el) && el.type === 'checkbox' && !el.disabled && !el.readOnly && el.checked !== entry.checked) {
        setChecked(el, entry.checked)
        restored += 1
      }
    } else if (entry.kind === 'radio') {
      const prevRadio = matched.find((item) => isInput(item) && item.type === 'radio' && item.checked) as HTMLInputElement | undefined
      for (const el of matched) {
        if (isInput(el) && el.type === 'radio' && !el.disabled && !el.readOnly && el.value === entry.value && !el.checked) {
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
      if (isSelect(el) && !el.disabled) {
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
      const el = matched.find((item) => isInput(item) && item.type === 'hidden') as HTMLInputElement | undefined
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
      if (isEditableValueControl(el) && el.value !== entry.value) {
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

  const dispatchDraftEvent = (name: string) => {
    if (typeof window !== 'undefined' && typeof window.dispatchEvent === 'function' && typeof CustomEvent === 'function') {
      window.dispatchEvent(new CustomEvent(name, { detail: { count: restored } }))
    }
  }
  if (restored > 0) {
    markFormDirty(dirtySample, root)
    showDraftRestoredToast(root, () => {
      for (const undo of undoSteps) undo()
      clearFormDirty(root)
      dispatchDraftEvent('kxed:draft-discarded')
    })
    dispatchDraftEvent('kxed:draft-restored')
  }
  return restored
}
