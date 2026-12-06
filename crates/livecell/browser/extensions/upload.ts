import type { KxedPlugin } from './hooks'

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
export function matchesAccept(accept: string, file: Pick<File, 'name' | 'type'>): boolean {
  const rules = accept
    .split(',')
    .map((item) => item.trim().toLowerCase())
    .filter(Boolean)
  if (rules.length === 0) return true
  const mime = (file.type || '').split(';')[0].trim().toLowerCase()
  const name = (file.name || '').trim().toLowerCase()
  return rules.some((rule) => {
    if (rule === '*/*') return true
    if (rule.endsWith('/*')) {
      const prefix = rule.slice(0, -1)
      return mime.length > 0 && mime.startsWith(prefix)
    }
    if (rule.startsWith('.')) return name.endsWith(rule)
    return mime.length > 0 && mime === rule
  })
}

export function validateUploadFiles(files: readonly File[], rules: UploadValidationRules): UploadValidationError | null {
  if (rules.maxFiles && rules.maxFiles > 0) {
    const base = rules.append ? Math.max(0, rules.existingCount || 0) : 0
    if (base + files.length > rules.maxFiles) return { reason: 'too_many' }
  }
  for (const file of files) {
    if (rules.maxBytes && rules.maxBytes > 0 && file.size > rules.maxBytes) return { reason: 'too_large', file }
    if (rules.accept && !matchesAccept(rules.accept, file)) return { reason: 'unsupported', file }
  }
  return null
}

function parsePositiveInt(raw: string | undefined): number | undefined {
  if (!raw) return undefined
  const value = Number.parseInt(raw, 10)
  return Number.isFinite(value) && value > 0 ? value : undefined
}

function emitUploadEvent(name: string, detail: Record<string, unknown>) {
  if (typeof window !== 'undefined' && typeof CustomEvent === 'function') {
    window.dispatchEvent(new CustomEvent('kxed:' + name, { detail }))
  }
}

export const uploadPlugin: KxedPlugin = {
  name: 'kxed:upload',
  setup(kxed) {
    return kxed.directive('upload', ['change'], (element) => {
      if (!(element instanceof HTMLInputElement) || element.type !== 'file' || !element.files?.length) return
      const field = element.dataset.livecellUpload || ''
      const selected = Array.from(element.files)
      const append = element.dataset.livecellUploadMode === 'append'
      const failure = validateUploadFiles(selected, {
        accept: element.accept || undefined,
        maxBytes: parsePositiveInt(element.dataset.livecellUploadMaxBytes),
        maxFiles: parsePositiveInt(element.dataset.livecellUploadMaxFiles),
        existingCount: parsePositiveInt(element.dataset.livecellUploadExisting) || 0,
        append,
      })
      if (failure) {
        element.value = ''
        emitUploadEvent('upload.failed', { field, reason: failure.reason, file: failure.file, error: new Error(failure.reason), files: [], committed: false, commitError: null })
        return
      }
      if (element.dataset.livecellUploadPreview !== undefined) {
        const images = selected.filter((file) => file.type.startsWith('image/'))
        if (images.length > 0) emitUploadEvent('upload.preview', { field, files: images })
      }
      const direct = element.dataset.livecellUploadDirect !== undefined
      const uploadUrl = element.dataset.livecellUploadUrl || undefined
      const presignUrl = element.dataset.livecellUploadPresignUrl || undefined
      void kxed.request.upload(field, selected, { multiple: element.multiple, append, direct, uploadUrl, presignUrl }).catch(() => {})
    })
  },
}
