import { clearDirtyFields, confirmDirtyFields, resolveFieldPath, resolveFormScope, snapshotDirtyFields, type DirtyFieldSnapshot } from '../dom/form-dirty'
import type { Command, WireUpdate } from '../protocol'

const snapshotsByCommand = new WeakMap<Command, DirtyFieldSnapshot[]>()

function resolveCommandScope(command: Command, root: HTMLElement | null): ParentNode | null {
  const loading = command.loading
  if (loading && loading !== root && typeof loading.closest === 'function') {
    const scope = loading.closest('form') || loading.closest('[data-livecell-validate-scope]')
    if (scope) return scope
  }
  return root
}

function sameValue(left: unknown, right: unknown): boolean {
  if (Object.is(left, right)) return true
  if (Array.isArray(left) && Array.isArray(right)) {
    return left.length === right.length && left.every((item, index) => Object.is(item, right[index]))
  }
  return false
}

function readControlGroupValue(controls: Element[]): unknown {
  const first = controls[0] as HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement
  const tag = first.tagName
  const ds = (first as HTMLElement).dataset
  const type = tag === 'INPUT' ? (first as HTMLInputElement).type : ''
  if (ds?.livecellValue === 'tags') {
    const separator = ds.livecellSeparator || ','
    const tags = String(first.value ?? '')
      .split(separator)
      .map((item) => item.trim())
      .filter(Boolean)
    return ds.livecellUnique === undefined ? tags : [...new Set(tags)]
  }
  if (ds?.livecellValue === 'array') {
    if (tag === 'SELECT') {
      const options = (first as HTMLSelectElement).options || []
      const values: string[] = []
      for (let i = 0; i < options.length; i += 1) if (options[i].selected) values.push(options[i].value)
      return values
    }
    if (tag === 'INPUT' && type === 'hidden') {
      return String(first.value ?? '')
        .split(ds.livecellSeparator || ',')
        .map((item) => item.trim())
        .filter(Boolean)
    }
    return controls.filter((el) => (el as HTMLInputElement).checked).map((el) => (el as HTMLInputElement).value)
  }
  if (tag === 'SELECT' && (first as HTMLSelectElement).multiple) {
    const options = (first as HTMLSelectElement).options || []
    const values: string[] = []
    for (let i = 0; i < options.length; i += 1) if (options[i].selected) values.push(options[i].value)
    return values
  }
  if (tag === 'INPUT' && type === 'radio') {
    const checked = controls.find((el) => (el as HTMLInputElement).checked)
    return checked ? (checked as HTMLInputElement).value : undefined
  }
  if (tag === 'INPUT' && type === 'checkbox') return Boolean((first as HTMLInputElement).checked)
  return first.value
}

function matchesScopeControl(snapshot: DirtyFieldSnapshot, expected: unknown): boolean {
  const scope = snapshot.scope as ParentNode
  if (!scope || typeof (scope as Element).querySelectorAll !== 'function') return true
  const matched: Element[] = []
  for (const el of (scope as Element).querySelectorAll('input, textarea, select')) {
    if (resolveFieldPath(el) !== snapshot.path) continue
    if (resolveFormScope(el) !== snapshot.scope) continue
    matched.push(el)
  }
  if (matched.length === 0) return true
  return sameValue(readControlGroupValue(matched), expected)
}

// 在命令入队收集值时捕获对应草稿版本；显式携带旧值与控件当前值不一致时不绑定更高版本。
export function captureCommandDirtySnapshots(command: Command, root: HTMLElement | null) {
  if (command.kind === 'remount') return
  const updates: readonly WireUpdate[] | undefined = command.dispatch?.updates
  if (!updates || updates.length === 0) return
  const latestByPath = new Map<string, unknown>()
  for (const update of updates) latestByPath.set(update.path, update.value)
  const raw = snapshotDirtyFields(resolveCommandScope(command, root), [...latestByPath.keys()])
  const captured = raw.filter((snapshot) => matchesScopeControl(snapshot, latestByPath.get(snapshot.path)))
  setCommandDirtySnapshots(command, captured)
}

export function setCommandDirtySnapshots(command: Command, snapshots: DirtyFieldSnapshot[] | undefined) {
  if (snapshots && snapshots.length > 0) snapshotsByCommand.set(command, snapshots)
  else snapshotsByCommand.delete(command)
}

export function getCommandDirtySnapshots(command: Command): DirtyFieldSnapshot[] | undefined {
  return snapshotsByCommand.get(command)
}

export function transferCommandDirtySnapshots(from: Command, to: Command) {
  setCommandDirtySnapshots(to, snapshotsByCommand.get(from))
}

export function takeCommandDirtySnapshots(command: Command): DirtyFieldSnapshot[] | undefined {
  const snapshots = snapshotsByCommand.get(command)
  snapshotsByCommand.delete(command)
  return snapshots
}

export { clearDirtyFields, confirmDirtyFields }
