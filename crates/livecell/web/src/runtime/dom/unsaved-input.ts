import type { WireCall } from '#runtime/protocol/index'

const FIELD = '[data-livecell-model],[data-livecell-bind]'

// 与服务端转发成字段更新的动作同一集合：它们改字段取值却不派发 input 与 change。步进（next/prev）与 loadMore 只动视图位置或选项页码。
const VALUE_ACTIONS = new Set(['$field.add', '$field.append', '$field.remove', '$field.reorder', '$field.select', '$field.toggle', '$field.duplicate', '$field.date'])

const modelOf = (element: HTMLElement) => element.dataset.livecellModel || element.dataset.livecellBind || ''

// 控件取值与服务端最近一次渲染的一致。hidden input 的 defaultValue 随 value 一起变，判断不了，按已改动算。
function atDefault(control: HTMLElement): boolean {
  const field = control as Partial<HTMLInputElement> & { options?: ArrayLike<HTMLOptionElement>; tagName?: string }
  if (field.type === 'hidden') return false
  if (field.type === 'checkbox' || field.type === 'radio') return field.checked === field.defaultChecked
  if (field.tagName === 'SELECT' && field.options) return Array.from(field.options).every((option) => option.selected === option.defaultSelected)
  return typeof field.value === 'string' && field.value === field.defaultValue
}

/** 同一字段的全部控件（如一组 CheckboxList 勾选框）都回到了渲染时的取值。 */
export function atRenderedValue(input: HTMLElement): boolean {
  const model = modelOf(input)
  const peers = typeof document.querySelectorAll === 'function' ? Array.from(document.querySelectorAll<HTMLElement>(FIELD)).filter((peer) => modelOf(peer) === model) : []
  return [input, ...peers].every(atDefault)
}

/** 一批调用里改字段取值的 `$field.*` 动作落在哪些表单字段上，形如 `field:<path>`；框架命名空间与 `<name>:search` 这类控件状态不算。 */
export function valueActionPaths(calls: readonly WireCall[] | undefined): string[] {
  const paths: string[] = []
  for (const call of calls ?? []) {
    const path = call.params?.[0]
    if (!VALUE_ACTIONS.has(call.method) || typeof path !== 'string' || !path || path.startsWith('$') || path.includes(':')) continue
    paths.push('field:' + path)
  }
  return paths
}
