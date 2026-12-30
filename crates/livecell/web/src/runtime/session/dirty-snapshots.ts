import { beginConfirmedRender } from '#runtime/dom/deferred-fields'
import { confirmDirtyFields, resolveFieldPath, resolveFormScope, SELECTION_PATH, snapshotDirtyFields, type DirtyFieldSnapshot } from '#runtime/dom/form-dirty'
import { controlGroupValue, type BindableElement } from '#runtime/dom/field-value'
import type { Command, WireUpdate } from '#runtime/protocol/index'

// 表格筛选区的提交与重置动作，重置的参数是 ["reset"]（src/sdui/table/state/drafts.rs）。
const FILTERS_ACTION = /^\$table\..+\.\$filters$/
const snapshotsByCommand = new WeakMap<Command, DirtyFieldSnapshot[]>()

function resolveCommandScope(command: Command, root: HTMLElement | null): ParentNode | null {
  const loading = command.loading
  if (loading && loading !== root && typeof loading.closest === 'function') {
    const scope = loading.closest('form') ?? loading.closest('[data-livecell-validate-scope]')
    if (scope) return scope
  }
  return root
}

function sameValue(left: unknown, right: unknown) {
  if (Object.is(left, right)) return true
  if (Array.isArray(left) && Array.isArray(right)) {
    return left.length === right.length && left.every((item, index) => Object.is(item, right[index]))
  }
  return false
}

function matchesScopeControl(snapshot: DirtyFieldSnapshot, expected: unknown) {
  const scope = snapshot.scope as ParentNode
  if (!scope || typeof (scope as Element).querySelectorAll !== 'function') return true
  const matched: Element[] = []
  for (const el of (scope as Element).querySelectorAll('input, textarea, select')) {
    if (resolveFieldPath(el) !== snapshot.path) continue
    if (resolveFormScope(el) !== snapshot.scope) continue
    matched.push(el)
  }
  if (matched.length === 0) return true
  return sameValue(controlGroupValue(matched as BindableElement[]), expected)
}

// 在命令入队收集值时捕获对应草稿版本；显式携带旧值与控件当前值不一致时不绑定更高版本。
// 分条发送的动作，后一条的快照含前面各条送达的字段：动作里清空或改写它们时，要在动作自己的回执里落地。
export function captureCommandDirtySnapshots(command: Command, root: HTMLElement | null) {
  if (command.kind === 'remount') return
  const latestByPath = new Map<string, unknown>()
  for (let link: Command | undefined = command; link; link = link.next) {
    const updates: readonly WireUpdate[] = link.dispatch?.updates ?? []
    // 分片按序拼回整值，才能和控件当前值比对。
    for (const update of updates) latestByPath.set(update.path, update.part?.index ? String(latestByPath.get(update.path)) + String(update.value) : update.value)
    if (latestByPath.size === 0) continue
    const raw = snapshotDirtyFields(resolveCommandScope(link, root), [...latestByPath.keys()])
    const intent = link.loading?.dataset?.livecellUpdate
    const captured = raw.filter((snapshot) => (intent === snapshot.path && SELECTION_PATH.test(intent)) || matchesScopeControl(snapshot, latestByPath.get(snapshot.path)))
    const yields = link.dispatch?.calls.some(({ method, params }) => FILTERS_ACTION.test(method) && params[0] === 'reset') === true
    setCommandDirtySnapshots(link, yields ? captured.map((snapshot) => ({ ...snapshot, yields })) : captured)
  }
}

export function setCommandDirtySnapshots(command: Command, snapshots?: DirtyFieldSnapshot[]) {
  if (snapshots && snapshots.length > 0) snapshotsByCommand.set(command, snapshots)
  else snapshotsByCommand.delete(command)
}

export function transferCommandDirtySnapshots(from: Command, to: Command) {
  setCommandDirtySnapshots(to, snapshotsByCommand.get(from))
}

export function takeCommandDirtySnapshots(command: Command) {
  const snapshots = snapshotsByCommand.get(command)
  snapshotsByCommand.delete(command)
  return snapshots
}

// 拆开发送的动作被前置消息的校验错误拦下时，等待方收到失败，不会再去确认已送达的值，由这里补上。
export function confirmDelivered(command: Command) {
  const snapshots = takeCommandDirtySnapshots(command) ?? []
  beginConfirmedRender(snapshots)(true)
  confirmDirtyFields(snapshots)
}
