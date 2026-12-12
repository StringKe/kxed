import { isFormControl, isGlobalComposing } from './patch-guards'

export interface DirtyFieldSnapshot {
  readonly scope: Element | Document
  readonly path: string
  readonly version: number
}

interface CapturedControlState {
  readonly formIdentity: string
  readonly path: string
  readonly version: number
  readonly tagName: string
  readonly inputType: string
  readonly value: string
  readonly checked: boolean
  readonly selectedValues: string[] | null
}

let inputVersion = 0
let scopedEntries = new WeakMap<object, Map<string, number>>()
let anonymousEntries = new WeakMap<Element, number>()
const trackedDocuments = new WeakSet<object>()

const FORM_IDENTITY_ATTRS = ['action', 'data-livecell-record', 'data-livecell-params', 'data-livecell-metadata', 'data-livecell-submit']

export function ensureFormDirtyTracking() {
  if (typeof document === 'undefined' || typeof document.addEventListener !== 'function') return
  if (trackedDocuments.has(document)) return
  trackedDocuments.add(document)
  const onEdit = (event: Event) => {
    const target = event.target as Node | null
    if (isFormControl(target)) markControlDirty(target)
  }
  document.addEventListener('input', onEdit, true)
  document.addEventListener('change', onEdit, true)
  document.addEventListener('compositionend', onEdit, true)
  document.addEventListener(
    'reset',
    (event: Event) => {
      const target = event.target as Element | null
      if (target && target.tagName === 'FORM') clearDirtyFields(target)
    },
    true,
  )
}

export function resolveFormScope(control: Element): Element | Document {
  if (typeof control.closest === 'function') {
    const scope = control.closest('form') || control.closest('[data-livecell-validate-scope]') || control.closest('[data-livecell-page]')
    if (scope) return scope
  }
  return control.ownerDocument || (typeof document !== 'undefined' ? document : (control as unknown as Document))
}

export function resolveFieldPath(control: Element, explicitPath?: string): string | null {
  if (explicitPath) return explicitPath
  if (typeof control.getAttribute === 'function') {
    const attr = control.getAttribute('data-livecell-model') || control.getAttribute('data-livecell-bind') || control.getAttribute('data-livecell-restore') || control.getAttribute('name') || control.id
    if (attr) return attr
  }
  const ds = (control as HTMLElement).dataset
  return ds?.livecellModel || ds?.livecellBind || ds?.livecellRestore || (control as HTMLInputElement).name || control.id || null
}

export function markControlDirty(control: Element, explicitPath?: string): number {
  const version = ++inputVersion
  const path = resolveFieldPath(control, explicitPath)
  if (path) {
    const scope = resolveFormScope(control)
    let entries = scopedEntries.get(scope)
    if (!entries) {
      entries = new Map<string, number>()
      scopedEntries.set(scope, entries)
    }
    entries.set(path, version)
  } else {
    anonymousEntries.set(control, version)
  }
  return version
}

export function hasDirtyControlRecord(control: Element): boolean {
  const target = control.tagName === 'OPTION' && typeof control.closest === 'function' ? control.closest('select') : control
  if (!target || !isFormControl(target)) return false
  const path = resolveFieldPath(target)
  if (path) {
    const entries = scopedEntries.get(resolveFormScope(target))
    if (entries?.has(path)) return true
  }
  return anonymousEntries.has(target)
}

export function isControlUnconfirmed(control: Element): boolean {
  const target = control.tagName === 'OPTION' && typeof control.closest === 'function' ? control.closest('select') : control
  if (!target || !isFormControl(target)) return false
  if ((typeof document !== 'undefined' && document.activeElement === target) || isGlobalComposing(target)) return true
  return hasDirtyControlRecord(target)
}

export function clearControlDirty(control: Element) {
  const path = resolveFieldPath(control)
  if (path) {
    const scope = resolveFormScope(control)
    const entries = scopedEntries.get(scope)
    if (entries) {
      entries.delete(path)
      if (entries.size === 0) scopedEntries.delete(scope)
    }
  }
  anonymousEntries.delete(control)
}

function collectScopes(scope?: ParentNode | null): Array<Element | Document> {
  if (!scope) return typeof document !== 'undefined' ? [document] : []
  const scopes: Array<Element | Document> = []
  const add = (candidate: Element | Document | null) => {
    if (candidate && !scopes.includes(candidate)) scopes.push(candidate)
  }
  add(scope as Element | Document)
  if (typeof (scope as Element).querySelectorAll === 'function') {
    for (const form of (scope as Element).querySelectorAll('form, [data-livecell-validate-scope], [data-livecell-page]')) {
      add(form)
    }
  }
  return scopes
}

export function snapshotDirtyFields(scope?: ParentNode | null, paths?: readonly string[]): DirtyFieldSnapshot[] {
  const filter = paths ? new Set(paths) : null
  const snapshots: DirtyFieldSnapshot[] = []
  for (const candidate of collectScopes(scope)) {
    const entries = scopedEntries.get(candidate)
    if (!entries) continue
    for (const [path, version] of entries) {
      if (filter && !filter.has(path)) continue
      snapshots.push({ scope: candidate, path, version })
    }
  }
  return snapshots
}

export function confirmDirtyFields(snapshots: readonly DirtyFieldSnapshot[]) {
  for (const snapshot of snapshots) {
    const entries = scopedEntries.get(snapshot.scope)
    if (!entries) continue
    const current = entries.get(snapshot.path)
    if (current !== undefined && current <= snapshot.version) {
      entries.delete(snapshot.path)
      if (entries.size === 0) scopedEntries.delete(snapshot.scope)
    }
  }
}

export function confirmDirtyPaths(scope: ParentNode | null | undefined, paths: readonly string[], maxVersion?: number) {
  for (const candidate of collectScopes(scope)) {
    const entries = scopedEntries.get(candidate)
    if (!entries) continue
    for (const path of paths) {
      const current = entries.get(path)
      if (current !== undefined && (maxVersion === undefined || current <= maxVersion)) {
        entries.delete(path)
      }
    }
    if (entries.size === 0) scopedEntries.delete(candidate)
  }
}

export function clearDirtyFields(scope?: ParentNode | null) {
  if (!scope) {
    scopedEntries = new WeakMap()
    anonymousEntries = new WeakMap()
    return
  }
  for (const candidate of collectScopes(scope)) {
    scopedEntries.delete(candidate)
  }
  if (typeof (scope as Element).querySelectorAll === 'function') {
    for (const control of (scope as Element).querySelectorAll('input, textarea, select')) {
      anonymousEntries.delete(control)
    }
  }
}

export function formIdentityChanged(from: Element, to: Element): boolean {
  if (from.tagName !== 'FORM' || to.tagName !== 'FORM') return false
  for (const attr of FORM_IDENTITY_ATTRS) {
    if ((from.getAttribute(attr) ?? '') !== (to.getAttribute(attr) ?? '')) return true
  }
  return false
}

function formIdentityKey(control: Element): string {
  const form = typeof control.closest === 'function' ? control.closest('form') : null
  if (!form) return ''
  return FORM_IDENTITY_ATTRS.map((attr) => `${attr}=${form.getAttribute(attr) ?? ''}`).join('|')
}

export function captureUnconfirmedControls(root: ParentNode): CapturedControlState[] {
  if (typeof (root as Element).querySelectorAll !== 'function') return []
  const captured: CapturedControlState[] = []
  for (const el of (root as Element).querySelectorAll('input, textarea, select')) {
    if (!hasDirtyControlRecord(el)) continue
    const path = resolveFieldPath(el)
    if (!path) continue
    const scope = resolveFormScope(el)
    const version = scopedEntries.get(scope)?.get(path)
    if (version === undefined) continue
    const inputType = el.tagName === 'INPUT' ? (el as HTMLInputElement).type : ''
    let selectedValues: string[] | null = null
    if (el.tagName === 'SELECT') {
      selectedValues = []
      const select = el as HTMLSelectElement
      for (let i = 0; i < select.options.length; i += 1) {
        if (select.options[i].selected) selectedValues.push(select.options[i].value)
      }
    }
    captured.push({
      formIdentity: formIdentityKey(el),
      path,
      version,
      tagName: el.tagName,
      inputType,
      value: (el as HTMLInputElement).value ?? '',
      checked: el.tagName === 'INPUT' ? (el as HTMLInputElement).checked : false,
      selectedValues,
    })
  }
  return captured
}

function controlMatchKey(formIdentity: string, path: string, tagName: string, inputType: string, optionValue: string): string {
  const discriminator = inputType === 'radio' || inputType === 'checkbox' ? optionValue : ''
  return `${formIdentity}\0${path}\0${tagName}\0${inputType}\0${discriminator}`
}

export function restoreUnconfirmedControls(root: ParentNode, captured: readonly CapturedControlState[]) {
  if (captured.length === 0 || typeof (root as Element).querySelectorAll !== 'function') return
  const byKey = new Map<string, CapturedControlState>()
  for (const item of captured) byKey.set(controlMatchKey(item.formIdentity, item.path, item.tagName, item.inputType, item.value), item)
  for (const el of (root as Element).querySelectorAll('input, textarea, select')) {
    const path = resolveFieldPath(el)
    if (!path) continue
    const inputType = el.tagName === 'INPUT' ? (el as HTMLInputElement).type : ''
    const match = byKey.get(controlMatchKey(formIdentityKey(el), path, el.tagName, inputType, (el as HTMLInputElement).value ?? ''))
    if (!match) continue
    if (el.tagName === 'INPUT' && (inputType === 'checkbox' || inputType === 'radio')) {
      ;(el as HTMLInputElement).checked = match.checked
    } else if (el.tagName === 'SELECT' && match.selectedValues) {
      const wanted = new Set(match.selectedValues)
      const select = el as HTMLSelectElement
      for (let i = 0; i < select.options.length; i += 1) {
        select.options[i].selected = wanted.has(select.options[i].value)
      }
    } else if (inputType !== 'file') {
      ;(el as HTMLInputElement | HTMLTextAreaElement).value = match.value
    }
    const scope = resolveFormScope(el)
    let entries = scopedEntries.get(scope)
    if (!entries) {
      entries = new Map<string, number>()
      scopedEntries.set(scope, entries)
    }
    entries.set(match.path, match.version)
  }
}
