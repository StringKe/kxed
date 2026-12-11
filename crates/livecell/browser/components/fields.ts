import { attachFloating, type FloatingHandle } from '../extensions/floating'
import { emitInput, finishLeaveIfStalled, type AlpineMagics, type Component } from './alpine'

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

export interface UploadStatusOptions {
  field: string
  failedLabel?: string
  tooLargeLabel?: string
  unsupportedLabel?: string
  tooManyLabel?: string
}

export interface LocalUploadPreview {
  id: string
  name: string
  url: string
}

interface UploadStatusState {
  uploading: boolean
  failed: boolean
  progress: number
  errorMessage: string
  previews: LocalUploadPreview[]
  hasPreviews: boolean
  init(): void
  destroy(): void
  receive(event: Event): void
  removePreview(id: string): void
  clearPreviews(): void
}

interface UploadDetail {
  field?: unknown
  percent?: unknown
  reason?: unknown
  message?: unknown
  files?: unknown
}

function createPreviewUrl(file: File): string {
  return typeof URL !== 'undefined' && typeof URL.createObjectURL === 'function' ? URL.createObjectURL(file) : ''
}

function revokePreviewUrl(url: string) {
  if (url && typeof URL !== 'undefined' && typeof URL.revokeObjectURL === 'function') URL.revokeObjectURL(url)
}

// 接 runtime 在 window 上派发的 kxed:upload.* 事件（模板里写 x-on:kxed:upload-started.dot.window），只认自己字段的那一份。
export function uploadStatus(options: UploadStatusOptions): Component<UploadStatusState> {
  let self: UploadStatusState & AlpineMagics
  let seq = 0
  const label = (key: 'failedLabel' | 'tooLargeLabel' | 'unsupportedLabel' | 'tooManyLabel'): string => options[key] || self?.$el?.dataset?.[key] || ''
  const resolveError = (detail: UploadDetail): string => {
    if (detail.reason === 'too_large' && label('tooLargeLabel')) return label('tooLargeLabel')
    if (detail.reason === 'unsupported' && label('unsupportedLabel')) return label('unsupportedLabel')
    if (detail.reason === 'too_many' && label('tooManyLabel')) return label('tooManyLabel')
    if (typeof detail.message === 'string' && detail.message) return detail.message
    return label('failedLabel')
  }
  return {
    uploading: false,
    failed: false,
    progress: 0,
    errorMessage: options.failedLabel || '',
    previews: [],
    hasPreviews: false,
    init() {
      self = this
      if (!self.errorMessage) self.errorMessage = label('failedLabel')
    },
    destroy() {
      self.clearPreviews()
    },
    clearPreviews() {
      for (const item of self.previews) revokePreviewUrl(item.url)
      self.previews = []
      self.hasPreviews = false
    },
    removePreview(id) {
      const next: LocalUploadPreview[] = []
      for (const item of self.previews) {
        if (item.id === id) revokePreviewUrl(item.url)
        else next.push(item)
      }
      self.previews = next
      self.hasPreviews = next.length > 0
    },
    receive(event) {
      const detail = (event as CustomEvent<UploadDetail>).detail
      if (!detail || detail.field !== options.field) return
      if (event.type === 'kxed:upload.preview' && Array.isArray(detail.files)) {
        self.clearPreviews()
        const items: LocalUploadPreview[] = []
        for (const candidate of detail.files) {
          if (candidate && typeof candidate === 'object' && 'name' in candidate) {
            const file = candidate as File
            const url = createPreviewUrl(file)
            if (url) items.push({ id: String(++seq), name: file.name, url })
          }
        }
        self.previews = items
        self.hasPreviews = items.length > 0
      } else if (event.type === 'kxed:upload.started') {
        Object.assign(self, { uploading: true, failed: false, progress: 0, errorMessage: options.failedLabel || '' })
      } else if (event.type === 'kxed:upload.progress' && typeof detail.percent === 'number') {
        self.progress = detail.percent
      } else if (event.type === 'kxed:upload.completed') {
        self.clearPreviews()
        Object.assign(self, { uploading: false, failed: false, progress: 100 })
      } else if (event.type === 'kxed:upload.failed') {
        self.clearPreviews()
        Object.assign(self, { uploading: false, failed: true, errorMessage: resolveError(detail) })
      }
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
}

// 按下分隔键时补一个分隔符把草稿收成 tag；unique 时草稿与已有 tag 重名就删掉草稿，上限到顶时什么也不做。
export function tagsInput(options: TagsInputOptions): Component<TagsInputState> {
  const separator = options.separator
  return {
    keydown(event) {
      const input = event.target as HTMLInputElement
      if (options.keys.indexOf(event.key) < 0) return
      const parts = input.value.split(separator)
      const draft = parts[parts.length - 1].trim()
      const kept = parts.slice(0, -1).map((tag) => tag.trim())
      event.preventDefault()
      if (options.unique && draft && kept.indexOf(draft) >= 0) {
        input.value = input.value.slice(0, input.value.lastIndexOf(separator) + separator.length)
        return emitInput(input)
      }
      const below = typeof options.max !== 'number' || parts.filter(Boolean).length < options.max
      if (!input.value.trim() || input.value.endsWith(separator) || !below) return
      input.value = input.value.trim() + separator
      emitInput(input)
    },
  }
}

interface MarkdownState {
  insert(editor: HTMLTextAreaElement | undefined, before: string, after: string, mode: string): void
}

// Markdown 工具栏。改完 value 手动派发冒泡的 input：脚本赋值不产生原生事件，live 绑定会收不到新值。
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
      editor.value = text.slice(0, from) + inserted + text.slice(to)
      const caret = mode === 'wrap' && picked === '' ? from + before.length : from + inserted.length
      editor.focus()
      editor.setSelectionRange(caret, caret)
      emitInput(editor)
    },
  }
}

interface RichtextState {
  sync(): void
}

// trix-change 到不了 document 上的 model 监听，让承载值的隐藏 input 自己冒泡一个 input 事件。
export function richtext(): Component<RichtextState> {
  return {
    sync() {
      emitInput((this as RichtextState & AlpineMagics).$refs.richTextValue)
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
