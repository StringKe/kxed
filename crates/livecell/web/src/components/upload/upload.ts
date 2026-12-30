import type { KxedPlugin } from '#runtime/behavior/contract'

export interface UploadValidationRules {
  accept?: string
  maxBytes?: number
  maxFiles?: number
  existingCount?: number
  append?: boolean
}

export interface UploadValidationError {
  reason: 'too_many' | 'too_large' | 'unsupported'
  file?: File
}

// 校验文件的 MIME 或扩展名是否命中 accept 白名单（大小写不敏感，支持 */*、type/*、精确 MIME 与 .ext）。
export function matchesAccept(accept: string, file: Pick<File, 'name' | 'type'>) {
  const rules = accept
    .split(',')
    .map((item) => item.trim().toLowerCase())
    .filter(Boolean)
  if (rules.length === 0) return true
  const mime = (file.type || '').split(';')[0].trim().toLowerCase()
  const name = (file.name || '').trim().toLowerCase()
  return rules.some((rule) => {
    const [type, subtype] = rule.split('/')
    if (subtype === '*') return type === '*' || mime.startsWith(type + '/')
    if (rule.startsWith('.')) return name.endsWith(rule)
    return mime.length > 0 && mime === rule
  })
}

export function validateUploadFiles(files: readonly File[], rules: UploadValidationRules): UploadValidationError | null {
  if (rules.maxFiles && rules.maxFiles > 0) {
    const base = rules.append ? Math.max(0, rules.existingCount ?? 0) : 0
    if (base + files.length > rules.maxFiles) return { reason: 'too_many' }
  }
  for (const file of files) {
    if (rules.maxBytes && rules.maxBytes > 0 && file.size > rules.maxBytes) return { reason: 'too_large', file }
    if (rules.accept && !matchesAccept(rules.accept, file)) return { reason: 'unsupported', file }
  }
  return null
}

function parsePositiveInt(raw?: string) {
  if (!raw) return undefined
  const value = Number.parseInt(raw, 10)
  return Number.isFinite(value) && value > 0 ? value : undefined
}

function emitUploadEvent(name: string, detail: Record<string, unknown>) {
  if (typeof window !== 'undefined' && typeof CustomEvent === 'function') {
    window.dispatchEvent(new CustomEvent('kxed:' + name, { detail }))
  }
}

// 拖拽经过时只读得到 MIME，读不到文件名：accept 里有扩展名规则时无法预判，当作可接受，落下后由 change 的校验把关。
export function dragFailure(input: Pick<HTMLInputElement, 'accept' | 'multiple'>, items: readonly Pick<DataTransferItem, 'kind' | 'type'>[]): UploadValidationError['reason'] | null {
  const files = items.filter((item) => item.kind === 'file')
  if (!input.multiple && files.length > 1) return 'too_many'
  const accept = input.accept || ''
  if (!accept || accept.split(',').some((rule) => rule.trim().startsWith('.'))) return null
  return files.every((file) => !file.type || matchesAccept(accept, { name: '', type: file.type })) ? null : 'unsupported'
}

interface DropTarget {
  zone: HTMLElement
  input: HTMLInputElement
  transfer: DataTransfer
}

const UPLOAD_ROOT = '.kxed-file-upload'

// 整个上传字段都接拖进来的文件，按钮、拖放区、图片墙三种入口一样；禁用和上传中的字段不接。
function dropTarget(event: DragEvent): DropTarget | null {
  const zone = event.target instanceof Element ? event.target.closest<HTMLElement>(UPLOAD_ROOT) : null
  const input = zone?.querySelector<HTMLInputElement>('input[type="file"]')
  const transfer = event.dataTransfer
  if (!zone || !input || input.disabled || !transfer || !Array.from(transfer.types).includes('Files')) return null
  if (zone.hasAttribute('data-uploading')) return null
  return { zone, input, transfer }
}

function markDrag(zone: HTMLElement, state: 'accept' | 'reject' | null) {
  zone.toggleAttribute('data-accept', state === 'accept')
  zone.toggleAttribute('data-reject', state === 'reject')
}

function onDragOver(event: DragEvent) {
  const target = dropTarget(event)
  if (!target) return
  event.preventDefault()
  markDrag(target.zone, dragFailure(target.input, Array.from(target.transfer.items)) ? 'reject' : 'accept')
}

function onDragLeave(event: DragEvent) {
  const zone = event.target instanceof Element ? event.target.closest<HTMLElement>(UPLOAD_ROOT) : null
  if (zone && !(event.relatedTarget instanceof Node && zone.contains(event.relatedTarget))) markDrag(zone, null)
}

// 落下的文件交给 file input，再走与点选相同的 change 流程；拖拽时已判定被拒的直接报失败，不上传。
function onDrop(event: DragEvent) {
  const target = dropTarget(event)
  if (!target) return
  event.preventDefault()
  markDrag(target.zone, null)
  const reason = dragFailure(target.input, Array.from(target.transfer.items))
  if (reason) {
    emitUploadEvent('upload.failed', { field: target.input.dataset.livecellUpload ?? '', reason, error: new Error(reason), files: [], committed: false, commitError: null })
    return
  }
  target.input.files = target.transfer.files
  target.input.dispatchEvent(new Event('change', { bubbles: true }))
}

const DRAG_LISTENERS: [string, (event: DragEvent) => void][] = [
  ['dragenter', onDragOver],
  ['dragover', onDragOver],
  ['dragleave', onDragLeave],
  ['drop', onDrop],
]

export const uploadPlugin: KxedPlugin = {
  name: 'kxed:upload',
  setup(kxed) {
    const drag = new AbortController()
    for (const [name, listener] of DRAG_LISTENERS) document.addEventListener(name, listener as EventListener, { signal: drag.signal })
    const stopDirective = kxed.directive('upload', ['change'], (element) => {
      if (!(element instanceof HTMLInputElement) || element.type !== 'file' || !element.files?.length) return
      // 拖放区的 input 上传中仍能用键盘再选：两批重叠时先完成的那批会放开提交。清掉选择，免得重试传到没开始的这批。
      if (element.closest(UPLOAD_ROOT)?.hasAttribute('data-uploading')) {
        element.value = ''
        return
      }
      const field = element.dataset.livecellUpload ?? ''
      const selected = Array.from(element.files)
      const append = element.dataset.livecellUploadMode === 'append'
      const failure = validateUploadFiles(selected, {
        accept: element.accept || undefined,
        maxBytes: parsePositiveInt(element.dataset.livecellUploadMaxBytes),
        maxFiles: parsePositiveInt(element.dataset.livecellUploadMaxFiles),
        existingCount: parsePositiveInt(element.dataset.livecellUploadExisting) ?? 0,
        append,
      })
      if (failure) {
        element.value = ''
        emitUploadEvent('upload.failed', { field, reason: failure.reason, file: failure.file, error: new Error(failure.reason), files: [], committed: false, commitError: null })
        return
      }
      // 上传状态组件据此列出本次选中的文件；要不要给图片生成预览由组件自己定。
      emitUploadEvent('upload.selected', { field, files: selected })
      const direct = element.dataset.livecellUploadDirect !== undefined
      const uploadUrl = element.dataset.livecellUploadUrl || undefined
      const presignUrl = element.dataset.livecellUploadPresignUrl || undefined
      void kxed.request.upload(field, selected, { multiple: element.multiple, append, direct, uploadUrl, presignUrl }).catch(() => {})
    })
    return () => {
      drag.abort()
      stopDirective()
    }
  },
}
