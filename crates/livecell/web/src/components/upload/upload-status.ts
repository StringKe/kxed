import { component, type AlpineMagics } from '#runtime/behavior/alpine'
import { announce } from '#runtime/ui/announce'

export interface UploadStatusOptions {
  field: string
  failedLabel?: string
  tooLargeLabel?: string
  unsupportedLabel?: string
  tooManyLabel?: string
  startedLabel?: string
  completedLabel?: string
  // 把选中的图片读成 data: 地址：上传期间显示它，上传成功后盖在对应条目上。页面要求的最小 CSP 只放行 data:，blob: 会被拦掉。
  preview?: boolean
}

// 本次选中、还没写回字段的文件。size 是排好版的文字，url 只有开了预览的图片才有。
export interface PendingUpload {
  id: string
  name: string
  size: string
  url: string
}

interface UploadDetail {
  field?: unknown
  percent?: unknown
  reason?: unknown
  message?: unknown
  files?: unknown
  committed?: unknown
}

// 与服务端文件行的写法一致：保留一位小数。
function humanSize(bytes: number) {
  const units = ['B', 'KB', 'MB', 'GB']
  let value = bytes
  let unit = 0
  while (value >= 1024 && unit + 1 < units.length) {
    value /= 1024
    unit += 1
  }
  return unit === 0 ? bytes + ' B' : value.toFixed(1) + ' ' + units[unit]
}

// 挂在上传字段的根上，接 runtime 在 window 上派发的 kxed:upload.* 事件（模板里写 x-on:kxed:upload-started.dot.window），只认自己字段的那一份。
export function uploadStatus(options: UploadStatusOptions) {
  let self: ReturnType<typeof uploadStatus> & AlpineMagics
  let seq = 0
  const label = (key: 'failedLabel' | 'tooLargeLabel' | 'unsupportedLabel' | 'tooManyLabel' | 'startedLabel' | 'completedLabel') => options[key] || (self?.$el?.dataset?.[key] ?? '')
  const say = (key: 'startedLabel' | 'completedLabel', files: unknown) => {
    const names = Array.isArray(files) ? files.map((file: { name?: string } | null) => file?.name).filter(Boolean) : []
    announce([label(key), names.join(', ')].filter(Boolean).join(' '))
  }
  const resolveError = (detail: UploadDetail) => {
    if (detail.reason === 'too_large' && label('tooLargeLabel')) return label('tooLargeLabel')
    if (detail.reason === 'unsupported' && label('unsupportedLabel')) return label('unsupportedLabel')
    if (detail.reason === 'too_many' && label('tooManyLabel')) return label('tooManyLabel')
    if (typeof detail.message === 'string' && detail.message) return detail.message
    return label('failedLabel')
  }
  const input = () => self.$el?.querySelector<HTMLInputElement>('input[type="file"]') ?? null
  const drop = () => Object.assign(self, { items: [], hasItems: false })
  // 上传可能先于读取完成，这里记下条目换到的 token，读完再补给它。
  const stored = new Map<string, string>()
  const readPreview = (id: string, file: File) => {
    const reader = new FileReader()
    reader.onload = () => {
      const url = reader.result as string
      const item = self.items.find((candidate) => candidate.id === id)
      const token = stored.get(id)
      if (item) item.url = url
      else if (token) self.fresh = { ...self.fresh, [token]: url }
    }
    reader.readAsDataURL(file)
  }
  // 已上传文件的 token 到本地预览地址，条目被服务端换掉之后还要用它。
  const fresh: Record<string, string> = {}
  return component({
    uploading: false,
    failed: false,
    retryable: false,
    progress: 0,
    errorMessage: options.failedLabel ?? '',
    items: [] as PendingUpload[],
    hasItems: false,
    fresh,
    init() {
      self = this
      if (!self.errorMessage) self.errorMessage = label('failedLabel')
    },
    pick() {
      input()?.click()
    },
    fileNames() {
      return self.items.map((item) => item.name).join(', ')
    },
    // 那批文件还在 file input 里，重新走一遍 change 流程。
    retry() {
      const element = input()
      if (element?.files?.length) element.dispatchEvent(new Event('change', { bubbles: true }))
    },
    dismiss() {
      drop()
      Object.assign(self, { failed: false, retryable: false })
    },
    freshUrl(el: Element) {
      const token = el.closest<HTMLElement>('[data-upload-token]')?.dataset.uploadToken
      return token ? (self.fresh[token] ?? null) : null
    },
    receive(event: Event) {
      const detail = (event as CustomEvent<UploadDetail>).detail
      if (!detail || detail.field !== options.field) return
      if (event.type === 'kxed:upload.selected' && Array.isArray(detail.files)) {
        const items: PendingUpload[] = []
        for (const candidate of detail.files) {
          if (candidate && typeof candidate === 'object' && 'name' in candidate) {
            const file = candidate as File
            const id = String(++seq)
            items.push({ id, name: file.name, size: humanSize(file.size || 0), url: '' })
            if (options.preview && typeof file.type === 'string' && file.type.startsWith('image/')) readPreview(id, file)
          }
        }
        Object.assign(self, { items, hasItems: items.length > 0, failed: false, retryable: false })
      } else if (event.type === 'kxed:upload.started') {
        Object.assign(self, { uploading: true, failed: false, retryable: false, progress: 0, errorMessage: options.failedLabel ?? '' })
        say('startedLabel', detail.files)
      } else if (event.type === 'kxed:upload.progress' && typeof detail.percent === 'number') {
        self.progress = detail.percent
      } else if (event.type === 'kxed:upload.completed') {
        // 上传结果与选中的文件同序。存储地址不变或条目还没有访问地址时，服务端给的图不会变，所以把本地预览交给对应的 token 接着显示。
        const uploaded = Array.isArray(detail.files) ? detail.files : []
        const fresh = { ...self.fresh }
        self.items.forEach((item, index) => {
          const token = (uploaded[index] as { token?: unknown } | null | undefined)?.token
          if (typeof token !== 'string') return
          stored.set(item.id, token)
          if (item.url) fresh[token] = item.url
        })
        Object.assign(self, { fresh, items: [], hasItems: false, uploading: false, failed: false, progress: 100 })
        say('completedLabel', uploaded)
      } else if (event.type === 'kxed:upload.failed') {
        // 选中即被拒（带 reason）的那批没有开始传；已经写进字段的那部分由服务端条目显示。两种情况下留着的行都不再对应，重试也没有意义。
        const settled = Boolean(detail.reason) || Boolean(detail.committed)
        const names = self.fileNames()
        const reason = resolveError(detail)
        if (settled) drop()
        Object.assign(self, { uploading: false, failed: true, retryable: !settled && Boolean(input()?.files?.length), errorMessage: reason })
        announce([names, reason].filter(Boolean).join(' '), { assertive: true })
      }
    },
  })
}
