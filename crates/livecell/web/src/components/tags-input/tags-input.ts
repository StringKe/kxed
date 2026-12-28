import { emitInput, type Component } from '#runtime/behavior/alpine'

export interface TagsInputOptions {
  keys: string[]
  separator: string
  max?: number | null
  unique?: boolean
}

interface TagsInputState {
  keydown(event: KeyboardEvent): void
  blur(event: FocusEvent): void
}

// 按下分隔键或失焦时补一个分隔符把草稿收成 tag；unique 时草稿与已有 tag 重名就删掉草稿，上限到顶时什么也不做。
export function tagsInput(options: TagsInputOptions): Component<TagsInputState> {
  const separator = options.separator
  const commit = (input: HTMLInputElement) => {
    const parts = input.value.split(separator)
    const draft = parts[parts.length - 1].trim()
    if (!draft) return
    if (options.unique && parts.slice(0, -1).some((tag) => tag.trim() === draft)) {
      input.value = input.value.slice(0, input.value.lastIndexOf(separator) + separator.length)
      return emitInput(input)
    }
    if (typeof options.max === 'number' && parts.filter(Boolean).length >= options.max) return
    input.value = input.value.trim() + separator
    emitInput(input)
  }
  return {
    keydown(event) {
      const input = event.target as HTMLInputElement
      // 输入法组字中的 Enter 是选词，不收 tag。
      if (options.keys.indexOf(event.key) < 0 || event.isComposing) return
      // 没有草稿时 Enter 照常提交表单。
      if (event.key === 'Enter' && !input.value.split(separator).pop()?.trim()) return
      event.preventDefault()
      commit(input)
    },
    blur(event) {
      commit(event.target as HTMLInputElement)
    },
  }
}
