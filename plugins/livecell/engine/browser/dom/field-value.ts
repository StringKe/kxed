// 从 DOM 控件读取 Livecell 绑定值，按 data-livecell-value 声明的形状（tags/array/默认）解析；
// 表单态恢复（restore-capture）复用同一形状约定与脏值判定，避免两套读取逻辑分叉。
export type BindableElement = HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement

export function fieldValue(input: BindableElement): unknown {
  if (input.dataset.livecellValue === 'tags') {
    const separator = input.dataset.livecellSeparator || ','
    const tags = input.value
      .split(separator)
      .map((value) => value.trim())
      .filter(Boolean)
    // TagsInput::unique：同名 tag 只保留第一次出现，服务端另有一条规则拒绝重复值。
    return input.dataset.livecellUnique === undefined ? tags : [...new Set(tags)]
  }
  if (input.dataset.livecellValue === 'array') {
    if (input instanceof HTMLSelectElement) {
      const values: string[] = []
      for (let index = 0; index < input.options.length; index += 1) if (input.options[index].selected) values.push(input.options[index].value)
      return values
    }
    // searchable Select 的 combobox hidden input 用逗号拼接承载多选值，必须拆分而不是整串写回。
    if (input instanceof HTMLInputElement && input.type === 'hidden') return splitValues(input.value, input.dataset.livecellSeparator || ',')
    const wrapper = input.closest<HTMLElement>('[data-livecell-field]')
    const candidates = wrapper?.querySelectorAll<HTMLInputElement>('input[type="checkbox"]') || []
    const values: string[] = []
    for (let index = 0; index < candidates.length; index += 1) {
      const candidate = candidates[index]
      if (sameControlGroup(candidate, input) && candidate.checked) values.push(candidate.value)
    }
    return values
  }
  if (input instanceof HTMLInputElement && input.type === 'radio') {
    const scope = input.closest<HTMLElement>('[data-livecell-field]') || input.form || document
    const radios = scope.querySelectorAll<HTMLInputElement>('input[type="radio"]')
    for (let index = 0; index < radios.length; index += 1) {
      const candidate = radios[index]
      if (sameControlGroup(candidate, input) && candidate.checked) return candidate.value
    }
    return undefined
  }
  if (input instanceof HTMLInputElement && input.type === 'checkbox') return input.checked
  return input.value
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

// 脏值判定：只有「当前值与服务端渲染的 default 不同」才值得覆盖 store 快照，
// 未被用户碰过的字段保留服务端权威值。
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

// 同一 restore 路径下的控件组：radio 组与单选 toggle 只取 checked 成员（无则跳过），
// 多选 checkbox 组按 array 形状收集全部 checked 值。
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
