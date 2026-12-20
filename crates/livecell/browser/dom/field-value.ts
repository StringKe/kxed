// 从 DOM 控件读取 Livecell 绑定值，按 data-livecell-value 声明的形状（tags/array/json/默认）解析；
// 表单态恢复（restore-capture）复用同一形状约定与脏值判定，避免两套读取逻辑分叉。
export type BindableElement = HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement

function selectedValues(select: HTMLSelectElement): string[] {
  const values: string[] = []
  for (let index = 0; index < select.options.length; index += 1) if (select.options[index].selected) values.push(select.options[index].value)
  return values
}

// 空串是空值；解析不了的文本当作没有值，不回传。
function jsonValue(text: string): unknown {
  if (text === '') return null
  try {
    return JSON.parse(text)
  } catch {
    return undefined
  }
}

// controls 是同一绑定下已分好组的控件（radio/checkbox 组含全部成员），取值约定只在这里维护。
export function controlGroupValue(controls: readonly BindableElement[]): unknown {
  const first = controls[0]
  if (first.dataset.livecellValue === 'json') return jsonValue(first.value)
  if (first.dataset.livecellValue === 'tags') {
    const tags = splitValues(first.value, first.dataset.livecellSeparator || ',')
    // TagsInput::unique：同名 tag 只保留第一次出现，服务端另有一条规则拒绝重复值。
    return first.dataset.livecellUnique === undefined ? tags : [...new Set(tags)]
  }
  if (first.dataset.livecellValue === 'array') {
    if (first instanceof HTMLSelectElement) return selectedValues(first)
    // searchable Select 的 combobox hidden input 用逗号拼接承载多选值，必须拆分而不是整串写回。
    if (first instanceof HTMLInputElement && first.type === 'hidden') return splitValues(first.value, first.dataset.livecellSeparator || ',')
    return controls.filter((control) => (control as HTMLInputElement).checked).map((control) => control.value)
  }
  if (first instanceof HTMLSelectElement && first.multiple) return selectedValues(first)
  if (first instanceof HTMLInputElement && first.type === 'radio') return controls.find((control) => (control as HTMLInputElement).checked)?.value
  if (first instanceof HTMLInputElement && first.type === 'checkbox') return first.checked
  return first.value
}

export function fieldValue(input: BindableElement): unknown {
  const checkbox = input instanceof HTMLInputElement && input.type === 'checkbox' && input.dataset.livecellValue === 'array'
  const radio = input instanceof HTMLInputElement && input.type === 'radio' && input.dataset.livecellValue !== 'tags' && input.dataset.livecellValue !== 'array'
  if (!checkbox && !radio) return controlGroupValue([input])
  const scope = checkbox ? input.closest<HTMLElement>('[data-livecell-field]') : input.closest<HTMLElement>('[data-livecell-field]') || (input as HTMLInputElement).form || document
  const candidates = scope?.querySelectorAll<HTMLInputElement>(`input[type="${checkbox ? 'checkbox' : 'radio'}"]`) || []
  const group = Array.from(candidates).filter((candidate) => sameControlGroup(candidate, input))
  return group.length === 0 ? (checkbox ? [] : undefined) : controlGroupValue(group)
}

function sameControlGroup(left: HTMLInputElement, right: BindableElement): boolean {
  const binding = right.dataset.livecellModel || right.dataset.livecellBind || right.dataset.livecellRestore
  if (binding) return (left.dataset.livecellModel || left.dataset.livecellBind || left.dataset.livecellRestore) === binding
  return Boolean(right.name) && left.name === right.name
}

function splitValues(value: string, separator: string): string[] {
  return value
    .split(separator)
    .map((item) => item.trim())
    .filter(Boolean)
}

// 脏值判定：只有「当前值与服务端渲染的 default 不同」才值得覆盖 store 快照，未被用户碰过的字段保留服务端权威值。
export function isControlDirty(element: BindableElement): boolean {
  if (element instanceof HTMLSelectElement) {
    for (let index = 0; index < element.options.length; index += 1) {
      if (element.options[index].selected !== element.options[index].defaultSelected) return true
    }
    return false
  }
  if (element instanceof HTMLInputElement && (element.type === 'checkbox' || element.type === 'radio')) return element.checked !== element.defaultChecked
  return element.value !== element.defaultValue
}

// 同一 restore 路径下的控件组：radio 组与单选 toggle 只取 checked 成员（无则跳过），多选 checkbox 组按 array 形状收集全部 checked 值。
export function restoreGroupValue(elements: BindableElement[]): { dirty: boolean; value: unknown } | undefined {
  const inputs = elements.filter((element): element is HTMLInputElement => element instanceof HTMLInputElement)
  if (elements.length === 0) return undefined
  const grouped = elements.length > 1 || inputs.some((input) => input.type === 'radio' || (input.type === 'checkbox' && input.dataset.livecellValue === 'array'))
  if (!grouped) return { dirty: isControlDirty(elements[0]), value: fieldValue(elements[0]) }
  if (inputs.length !== elements.length) return undefined
  let dirty = false
  const checked = inputs.filter((input) => {
    if (input.checked !== input.defaultChecked) dirty = true
    return input.checked
  })
  if (!dirty) return undefined
  if (inputs.some((input) => input.type === 'checkbox' && input.dataset.livecellValue === 'array')) return { dirty: true, value: checked.map((input) => input.value) }
  if (checked.length === 0) return undefined
  return { dirty: true, value: checked[0].value }
}
