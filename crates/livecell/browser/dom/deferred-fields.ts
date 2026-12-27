import { FIELD_PREFIX } from './field-path'
import { fieldValue, isControlDirty, type BindableElement } from './field-value'
import { beginVersionRender, changedSince, clearDirtyFields, confirmDirtyFields, confirmDirtyPaths, ensureFormDirtyTracking, hasDirtyControlRecord, isControlUnconfirmed, markControlDirty, resolveFormScope, SELECTION_PATH, snapshotDirtyFields, type DirtyFieldSnapshot } from './form-dirty'
import { isFormControl } from './patch-guards'

export type { DirtyFieldSnapshot }
export { clearDirtyFields, confirmDirtyFields, confirmDirtyPaths, isControlUnconfirmed, markControlDirty, snapshotDirtyFields }

// 非 live 字段（data-livecell-bind）不逐键回传，当前值随下一次动作批次送达（docs/LIVECELL.md 第 6 节）。
// 只发用户改过或与渲染值不同的控件：没碰过的字段服务端已有同一取值。type="hidden" 的值载体判不出脏值，靠它冒泡的 input/change 记为改过。
let touched = new WeakSet<Element>()
let staged = new Set<string>()
const settling = new Set<Element>()

export function stageField(marker: string) {
  staged.add(marker)
}

export function unstageField(marker: string) {
  staged.delete(marker)
}

export function clearStagedFields() {
  staged.clear()
}

// 暂存的开合服务端还不知道，重绘仍按旧状态渲染 `open`：折叠层以浏览器侧为准。
export function keepsClientOpen(element: Element, name: string): boolean {
  return name === 'open' && staged.has(FIELD_PREFIX + element.getAttribute('data-kxed-fold'))
}

// 服务端不知道非 live 字段与尚未发出的 $set 暂存的当前值，morph 会把改过的 hidden 载体打回渲染值；hooks.morph 据此保留浏览器侧的值。
export function keepsClientValue(node: Node): node is HTMLInputElement {
  if (!(node instanceof HTMLInputElement) || node.type !== 'hidden') return false
  if (touched.has(node) && !settling.has(node)) return true
  const marker = node.dataset.livecellRestore || node.dataset.livecellBind || ''
  return marker !== '' && staged.has(marker)
}

// 回执渲染期间放开两类控件让服务端值落地：行选择，以及值已送达、之后没再变的非 live hidden 载体。
// 载体的改动记录等 DOM 更新成功才撤掉，失败时仍按未确认保留并重发。
export function beginConfirmedRender(snapshots: readonly DirtyFieldSnapshot[] = []) {
  const carriers = new Map<HTMLInputElement, DirtyFieldSnapshot>()
  const rendering = snapshots.filter((snapshot) => {
    if (SELECTION_PATH.test(snapshot.path)) return true
    if (changedSince(snapshot) || staged.has(snapshot.path)) return false
    const found = Array.from(snapshot.scope.querySelectorAll?.<HTMLInputElement>('input[type="hidden"][data-livecell-bind]') ?? []).filter((element) => element.dataset.livecellBind === snapshot.path && !element.dataset.livecellModel && resolveFormScope(element) === snapshot.scope)
    for (const element of found) carriers.set(element, snapshot)
    return found.length > 0
  })
  const finishVersions = beginVersionRender(rendering)
  for (const element of carriers.keys()) settling.add(element)
  return (applied: boolean) => {
    finishVersions()
    settling.clear()
    if (applied) for (const [element, snapshot] of carriers) if (!changedSince(snapshot)) touched.delete(element)
  }
}

export class DeferredFields {
  constructor() {
    ensureFormDirtyTracking()
  }

  note(target: EventTarget | null) {
    if (!bindable(target)) return
    markControlDirty(target)
    if (target.dataset.livecellBind && !target.dataset.livecellModel) touched.add(target)
  }

  // 分条发送时前面几条的回执会先渲染一遍页面：没有键入记录的改动（$set、程序写入）先登记，排在后面的值才不会被渲染值盖掉。
  protect(scope: ParentNode | null, updates: { path: string }[]) {
    const paths = new Set(updates.map((update) => update.path))
    for (const element of scope ? scope.querySelectorAll<HTMLElement>('[data-livecell-model],[data-livecell-bind]') : []) {
      if (paths.has(element.dataset.livecellModel || element.dataset.livecellBind || '') && !hasDirtyControlRecord(element)) this.note(element)
    }
  }

  clear() {
    touched = new WeakSet()
    staged = new Set()
    clearDirtyFields()
  }

  // scope 是触发元素所在的 form，没有 form 时是整个 page 根：field store 按 page 存，筛选、Modal 与 Wizard 各步都在其中。
  collect(scope: ParentNode | null): Map<string, unknown> {
    const groups = new Map<string, BindableElement[]>()
    for (const element of scope ? scope.querySelectorAll<HTMLElement>('[data-livecell-bind]') : []) {
      const marker = element.dataset.livecellBind || ''
      if (!bindable(element) || element.disabled || element.dataset.livecellModel || !marker.startsWith(FIELD_PREFIX)) continue
      groups.set(marker, [...(groups.get(marker) || []), element])
    }
    const values = new Map<string, unknown>()
    for (const [marker, elements] of groups) {
      // 同一路径可能摆了两份控件（基础筛选与高级搜索面板同键），要读改过的那一份；单选组与多选勾选框组由 fieldValue 收集整组。
      const edited = elements.find((element) => touched.has(element) || isControlDirty(element))
      if (!edited) continue
      const value = fieldValue(edited)
      if (value !== undefined) values.set(marker, value)
    }
    return values
  }

  // 成功回执后服务端已持有这些值，同页后续动作不再重发；回执前用户又改过的控件取值不同，仍记为改过。
  delivered(scope: ParentNode | null, updates: { path: string; value: unknown }[]) {
    const sent = new Map(updates.map((update) => [update.path, JSON.stringify(update.value)]))
    for (const element of scope ? scope.querySelectorAll<HTMLElement>('[data-livecell-bind]') : []) {
      const value = sent.get(element.dataset.livecellBind || '')
      if (value !== undefined && bindable(element) && JSON.stringify(fieldValue(element)) === value) touched.delete(element)
    }
  }
}

function bindable(target: EventTarget | null): target is BindableElement {
  return isFormControl(target as Node | null)
}
