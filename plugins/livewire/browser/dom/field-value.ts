// 从 DOM 控件读取 Livewire 绑定值，按 data-livewire-value 声明的形状（tags/array/默认）解析；后续表单态回填复用同一形状约定。
export function fieldValue(input: HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement): unknown {
  if (input.dataset.livewireValue === 'tags') {
    const separator = input.dataset.livewireSeparator || ','
    return input.value
      .split(separator)
      .map((value) => value.trim())
      .filter(Boolean)
  }
  if (input.dataset.livewireValue === 'array') {
    if (input instanceof HTMLSelectElement) {
      const values: string[] = []
      for (let index = 0; index < input.options.length; index += 1) if (input.options[index].selected) values.push(input.options[index].value)
      return values
    }
    const wrapper = input.closest<HTMLElement>('[data-livewire-field]')
    const candidates = wrapper?.querySelectorAll<HTMLInputElement>('[data-livewire-model]') || []
    const values: string[] = []
    for (let index = 0; index < candidates.length; index += 1) {
      const candidate = candidates[index]
      if (candidate.dataset.livewireModel === input.dataset.livewireModel && candidate.checked) values.push(candidate.value)
    }
    return values
  }
  if (input instanceof HTMLInputElement && input.type === 'checkbox') return input.checked
  return input.value
}
