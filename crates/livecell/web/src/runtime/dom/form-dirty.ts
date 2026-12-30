import { controlMatchKey, formIdentityKey, rowIdentityKey } from './form-identity'
import { ELEMENT_NODE, isFormControl, isGlobalComposing } from './patch-guards'

export interface DirtyFieldSnapshot {
  readonly scope: Element | Document
  readonly path: string
  readonly version: number
  /** 随「重置」一类动作送达：回执渲染时可见控件也服从服务端的值。 */
  readonly yields?: boolean
}

export interface CapturedControlState {
  readonly formIdentity: string
  readonly rowIdentity: string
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
let dirtyControls = new WeakMap<Element, number>()
let anonymousEntries = new WeakMap<Element, number>()
const typedText = new WeakMap<Element, string>()
const repeatedChanges = new WeakSet<Event>()
const NOT_TEXT = new Set(['checkbox', 'radio', 'file', 'hidden'])
const trackedDocuments = new WeakSet()
const renderingVersions = new Set<number>()
export const SELECTION_PATH = /^field:\$(?:table|list)\..+\.selected$/

function rowSelection(control: Element) {
  const input = control as HTMLInputElement
  if (input.type !== 'checkbox') return
  const path = input.dataset?.livecellModel || input.dataset?.livecellUpdate
  return path && SELECTION_PATH.test(path) ? path : undefined
}

// 只让本次回执写回对应版本的控件。DOM 更新失败时仍须保留未确认的输入记录。
export function beginVersionRender(snapshots: readonly DirtyFieldSnapshot[]) {
  for (const { version } of snapshots) renderingVersions.add(version)
  return () => {
    for (const { version } of snapshots) renderingVersions.delete(version)
  }
}

export function changedSince({ scope, path, version }: DirtyFieldSnapshot) {
  return (scopedEntries.get(scope)?.get(path) ?? 0) > version
}

function takeTypedText(control: Element) {
  const text = typedText.get(control)
  typedText.delete(control)
  const isText = control.tagName === 'TEXTAREA' || (control.tagName === 'INPUT' && !NOT_TEXT.has((control as HTMLInputElement).type))
  return isText ? text : undefined
}

/** 文本框失焦时补发的 change，值与上次键入时相同：那次键入可能早已送达确认，再记一次就没有回执来撤，服务端之后的值会一直写不进去。 */
export const repeatsTyping = (event: Event) => repeatedChanges.has(event)

export function ensureFormDirtyTracking() {
  if (typeof document === 'undefined' || typeof document.addEventListener !== 'function') return
  if (trackedDocuments.has(document)) return
  trackedDocuments.add(document)
  const onEdit = (event: Event) => {
    const target = event.target as Node | null
    if (!isFormControl(target)) return
    if (event.type !== 'change') typedText.set(target, target.value)
    else if (takeTypedText(target) === target.value) {
      repeatedChanges.add(event)
      return
    }
    markControlDirty(target)
  }
  document.addEventListener('input', onEdit, true)
  document.addEventListener('change', onEdit, true)
  document.addEventListener('compositionend', onEdit, true)
  document.addEventListener(
    'reset',
    (event) => {
      const target = event.target as Element | null
      if (target?.tagName === 'FORM') clearDirtyFields(target)
    },
    true,
  )
}

export function resolveFormScope(control: Element): Element | Document {
  if (typeof control.closest === 'function') {
    const scope = control.closest('form') ?? control.closest('[data-livecell-validate-scope]') ?? control.closest('[data-livecell-page]')
    if (scope) return scope
  }
  return control.ownerDocument || (typeof document !== 'undefined' ? document : control)
}

export function resolveFieldPath(control: Element, explicitPath?: string) {
  if (explicitPath) return explicitPath
  const selection = rowSelection(control)
  if (selection) return selection
  if (typeof control.getAttribute === 'function') {
    const attr = control.getAttribute('data-livecell-model') || control.getAttribute('data-livecell-bind') || control.getAttribute('data-livecell-restore') || control.getAttribute('name') || control.id
    if (attr) return attr
  }
  const ds = (control as HTMLElement).dataset
  return ds?.livecellModel || ds?.livecellBind || ds?.livecellRestore || (control as HTMLInputElement).name || control.id || null
}

export function markControlDirty(control: Element, explicitPath?: string) {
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
    dirtyControls.set(control, version)
    // 同组单选项各自带键。回写原选项的 checked 也会取消用户刚选的值，整组要一起保护。
    const input = control as HTMLInputElement
    if (input.type === 'radio' && input.name) {
      const group = input.closest('[data-livecell-field]') ?? scope
      for (const option of group.querySelectorAll<HTMLInputElement>('input[type="radio"]')) {
        if (option.name === input.name && resolveFormScope(option) === scope && resolveFieldPath(option) === path) dirtyControls.set(option, version)
      }
    }
  } else {
    anonymousEntries.set(control, version)
  }
  return version
}

export function hasDirtyControlRecord(control: Element) {
  const target = control.tagName === 'OPTION' && typeof control.closest === 'function' ? control.closest('select') : control
  if (!target || !isFormControl(target)) return false
  const path = resolveFieldPath(target)
  if (path) {
    const entries = scopedEntries.get(resolveFormScope(target))
    const version = entries?.get(path)
    if (version !== undefined) {
      if (renderingVersions.has(version)) return false
      if (rowSelection(target)) return true
      if (rowIdentityKey(target) && !dirtyControls.has(target)) return false
      return true
    }
  }
  return anonymousEntries.has(target)
}

export function isControlUnconfirmed(control: Element) {
  const target = control.tagName === 'OPTION' && typeof control.closest === 'function' ? control.closest('select') : control
  if (!target || !isFormControl(target)) return false
  if ((globalThis.document?.activeElement === target && !rowSelection(target)) || isGlobalComposing(target)) return true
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
  dirtyControls.delete(control)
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

export function snapshotDirtyFields(scope?: ParentNode | null, paths?: readonly string[]) {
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
    dirtyControls = new WeakMap()
    anonymousEntries = new WeakMap()
    return
  }
  for (const candidate of collectScopes(scope)) {
    scopedEntries.delete(candidate)
  }
  if (typeof (scope as Element).querySelectorAll === 'function') {
    for (const control of (scope as Element).querySelectorAll('input, textarea, select')) {
      dirtyControls.delete(control)
      anonymousEntries.delete(control)
    }
  }
}

function collectControlsInNodes(nodes: Iterable<Node>) {
  const controls: Element[] = []
  for (const node of nodes) {
    if (!node || node.nodeType !== ELEMENT_NODE) continue
    const el = node as Element
    if (isFormControl(el)) controls.push(el)
    if (typeof el.querySelectorAll === 'function') {
      for (const child of el.querySelectorAll('input, textarea, select')) controls.push(child)
    }
  }
  return controls
}

export function captureUnconfirmedControlsInNodes(nodes: Iterable<Node>, contextRoot?: ParentNode) {
  const captured: CapturedControlState[] = []
  for (const el of collectControlsInNodes(nodes)) {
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
      formIdentity: formIdentityKey(el, contextRoot),
      rowIdentity: rowIdentityKey(el, contextRoot),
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

export function captureUnconfirmedControls(root: ParentNode) {
  if (typeof (root as Element).querySelectorAll !== 'function') return []
  return captureUnconfirmedControlsInNodes((root as Element).querySelectorAll('input, textarea, select'), root)
}

export function restoreUnconfirmedControlsInNodes(nodes: Iterable<Node>, captured: readonly CapturedControlState[], contextRoot?: ParentNode) {
  if (captured.length === 0) return
  const byKey = new Map<string, CapturedControlState | null>()
  for (const item of captured) {
    const key = controlMatchKey(item.formIdentity, item.rowIdentity, item.path, item.tagName, item.inputType, item.value)
    byKey.set(key, byKey.has(key) ? null : item)
  }
  const targetsByKey = new Map<string, Element[]>()
  for (const el of collectControlsInNodes(nodes)) {
    const path = resolveFieldPath(el)
    if (!path) continue
    const inputType = el.tagName === 'INPUT' ? (el as HTMLInputElement).type : ''
    const key = controlMatchKey(formIdentityKey(el, contextRoot), rowIdentityKey(el, contextRoot), path, el.tagName, inputType, (el as HTMLInputElement).value ?? '')
    const list = targetsByKey.get(key)
    if (list) list.push(el)
    else targetsByKey.set(key, [el])
  }
  for (const [key, targets] of targetsByKey) {
    if (targets.length !== 1) continue
    const match = byKey.get(key)
    if (!match) continue
    const el = targets[0]
    const inputType = el.tagName === 'INPUT' ? (el as HTMLInputElement).type : ''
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
    dirtyControls.set(el, match.version)
  }
}

export function restoreUnconfirmedControls(root: ParentNode, captured: readonly CapturedControlState[]) {
  if (captured.length === 0 || typeof (root as Element).querySelectorAll !== 'function') return
  restoreUnconfirmedControlsInNodes((root as Element).querySelectorAll('input, textarea, select'), captured, root)
}
