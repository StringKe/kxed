import { attachFloating, type FloatingHandle } from '#runtime/behavior/floating'
import { replaceTextRange } from '#runtime/dom/field-write'
import { emitInput, finishLeaveIfStalled, type AlpineMagics, type Component } from '#runtime/behavior/alpine'

export interface SearchOptions {
  open?: boolean
}

interface SearchState {
  open: boolean
  active: number
  init(): void
  destroy(): void
  reset(): void
  next(): void
  previous(): void
  first(): void
  last(): void
  activeId(): string | null
  activate(): void
  escape(event: KeyboardEvent): void
  shortcutLabel(apple?: string, other?: string): string
}

const APPLE_PLATFORM = /Mac|iPhone|iPad|iPod/i

// 本地收起记在元素上：结果到达时 morph 改写 x-data 会重建组件，服务端算出的 open 不能把用户刚关掉的面板再打开。
const dismissed = new WeakSet<Element>()

// 全局搜索框的候选高亮。候选数随服务端重渲染变化，每次按键都从 panel 里现数 role=option。
// 面板开着时 Escape 只收起面板：type=search 的默认行为会清空输入并派发 input，等于把面板重新打开。
export function search(options: SearchOptions = {}): Component<SearchState> {
  let self: SearchState & AlpineMagics
  let floating: FloatingHandle | null = null
  const optionsOf = () => Array.from(self.$refs.panel?.querySelectorAll<HTMLElement>('[role=option]') || [])
  const syncFloating = (open: boolean) => {
    const panel = self.$refs.panel
    if (open && panel?.classList?.contains('kxed-global-search-panel')) {
      floating?.stop(true)
      floating = attachFloating(self.$el, panel, { matchTriggerWidth: true })
      return
    }
    floating?.stop()
    floating = null
  }
  const reveal = () => {
    const item = optionsOf()[self.active]
    if (item && typeof item.scrollIntoView === 'function') item.scrollIntoView({ block: 'nearest' })
  }
  return {
    open: options.open === true,
    active: -1,
    init() {
      self = this
      const root = this.$el
      if (dismissed.has(root)) self.open = false
      if (self.open) syncFloating(true)
      self.$watch('open', (open) => {
        if (open) {
          dismissed.delete(root)
          syncFloating(true)
        } else {
          dismissed.add(root)
          syncFloating(false)
          finishLeaveIfStalled(self.$refs.panel)
        }
      })
    },
    destroy() {
      floating?.stop(true)
      floating = null
    },
    reset() {
      self.active = -1
      self.open = true
    },
    next() {
      self.active = Math.min(self.active + 1, optionsOf().length - 1)
      reveal()
    },
    previous() {
      self.active = Math.max(self.active - 1, -1)
      reveal()
    },
    first() {
      const items = optionsOf()
      if (!self.open || items.length === 0) return
      self.active = 0
      reveal()
    },
    last() {
      const items = optionsOf()
      if (!self.open || items.length === 0) return
      self.active = items.length - 1
      reveal()
    },
    activeId() {
      return self.open && self.active >= 0 ? optionsOf()[self.active]?.id || null : null
    },
    activate() {
      optionsOf()[self.active]?.click()
    },
    escape(event) {
      if (!self.open) return
      event.preventDefault()
      event.stopPropagation()
      self.open = false
      self.active = -1
    },
    shortcutLabel(apple = '⌘K', other = 'Ctrl K') {
      const view = (self ?? this).$el?.ownerDocument?.defaultView
      const nav = view?.navigator ?? (view as (Window & { clientInformation?: Navigator }) | null)?.clientInformation
      const platform = nav?.platform || nav?.userAgent || ''
      return APPLE_PLATFORM.test(platform) ? apple : other
    },
  }
}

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

interface MarkdownState {
  insert(editor: HTMLTextAreaElement | undefined, before: string, after: string, mode: string): void
}

// Markdown 工具栏。经 replaceTextRange 写入，改动进入撤销栈，input 事件由它派发。
export function markdown(): Component<MarkdownState> {
  return {
    insert(editor, before, after, mode) {
      if (!editor || editor.disabled || editor.readOnly) return
      const text = editor.value
      const to = editor.selectionEnd
      const from = mode === 'wrap' ? editor.selectionStart : text.lastIndexOf('\n', editor.selectionStart - 1) + 1
      const picked = text.slice(from, to)
      let inserted = before + picked + after
      if (mode === 'line')
        inserted = picked
          .split('\n')
          .map((line) => before + line)
          .join('\n')
      if (mode === 'block') inserted = before + '\n' + picked + '\n' + after
      replaceTextRange(editor, from, to, inserted)
      const caret = mode === 'wrap' && picked === '' ? from + before.length : from + inserted.length
      editor.setSelectionRange(caret, caret)
    },
  }
}

export interface CheckboxBulkOptions {
  field: string
  values: string[]
  selectAllLabel: string
  deselectAllLabel: string
}

interface CheckboxBulkState {
  allSelected(): boolean
  label(): string
  toggle(): void
}

// CheckboxList 全选/取消全选控制器，避免在模板里写 Alpine CSP 不支持的 IIFE 与箭头函数。
export function checkboxBulk(options: CheckboxBulkOptions): Component<CheckboxBulkState> {
  const current = (host: AlpineMagics): string[] => {
    const raw = host.$get?.(options.field)
    return Array.isArray(raw) ? raw.map(String) : []
  }
  return {
    allSelected() {
      const cur = current(this)
      return options.values.length > 0 && options.values.every((value) => cur.includes(value))
    },
    label() {
      return this.allSelected() ? options.deselectAllLabel : options.selectAllLabel
    },
    toggle() {
      const cur = current(this)
      const all = options.values.length > 0 && options.values.every((value) => cur.includes(value))
      const next = all ? cur.filter((value) => !options.values.includes(value)) : Array.from(new Set([...cur, ...options.values]))
      this.$set?.(options.field, next)
    },
  }
}
