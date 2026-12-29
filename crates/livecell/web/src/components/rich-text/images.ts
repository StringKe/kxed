import type { KxedBrowser } from '#runtime/behavior/contract'
import { validateUploadFiles } from '#components/upload'
import type { RichTextConfig } from './config'
import { KEY } from './media'
import { anchorAt, describeUrl, insertImage, removeUrl, replaceUrl, type Anchor } from './mutate'
import { imageRefs, type ImageRef } from './references'
import type { Surface } from './surface'

const CONCURRENT_IMPORTS = 3

export type ImageState = 'ready' | 'pending' | 'uploading' | 'importing' | 'failed'

export interface ImageRow {
  key: string
  name: string
  state: ImageState
  line: number
  error: string
  thumbnail: string
  alt: string | null
}

interface Job {
  name: string
  state: 'uploading' | 'importing' | 'failed'
  error: string
  abort: AbortController
  // 上传失败后重试用；导入与 data: 图片没有。
  file?: File
  anchor?: Anchor
  // 上传完成后替换掉的地址；没有则在 anchor 处插入。
  replaces?: string
}

// 从表格或文档复制文字时剪贴板会附带一张截图，有文字就按文字粘贴；只含图片的 HTML 来自「复制图片」，取文件。
export function pastedFiles(data: DataTransfer | null) {
  const files = Array.from(data?.files ?? [])
  if (files.length === 0) return files
  const html = new DOMParser().parseFromString(data?.getData('text/html') ?? '', 'text/html')
  return html.body.textContent?.trim() ? [] : files
}

function dataFile(url: string) {
  const match = /^data:(image\/[a-z0-9.+-]+)((?:;[^;,]*)*),(.*)$/is.exec(url)
  if (!match) return null
  try {
    const [, type, parameters, body] = match
    const binary = /;base64/i.test(parameters) ? atob(body.replace(/\s+/g, '')) : decodeURIComponent(body)
    return new File([Uint8Array.from(binary, (char) => char.charCodeAt(0))], 'image.' + type.split('/')[1].replace(/\+.*$/, ''), { type: type.toLowerCase() })
  } catch {
    return null
  }
}

// 正文里的图片：上传、按地址转存，以及清单上的状态。键是任务号或图片地址。
export class Images {
  readonly #jobs = new Map<string, Job>()
  // 已经换掉过的地址，撤销让它重新出现时直接换回，不再下载。
  readonly #moved = new Map<string, string>()
  // 轮到时才下载的外站地址。
  readonly #queue = new Set<string>()
  #refs: ImageRef[] = []
  #initial = new Set<string>()
  #serial = 0
  readonly #kxed: KxedBrowser
  readonly #config: RichTextConfig
  readonly #surface: Surface
  readonly #changed: () => void
  error = ''

  constructor(kxed: KxedBrowser, config: RichTextConfig, surface: Surface, changed: () => void) {
    this.#kxed = kxed
    this.#config = config
    this.#surface = surface
    this.#changed = changed
  }

  #unresolved(ref: ImageRef) {
    return !!this.#config.imageUrl && (ref.kind === 'data' || (ref.kind === 'external' && this.#config.importImages))
  }

  // 这个地址自己有任务，或正被另一个文件替换。
  #claimed(url: string) {
    return this.#jobs.has(url) || Array.from(this.#jobs.values()).some((job) => job.replaces === url)
  }

  #drain() {
    let importing = Array.from(this.#jobs.values()).filter((job) => job.state === 'importing').length
    for (const url of this.#queue) {
      if (importing >= CONCURRENT_IMPORTS) return
      this.#queue.delete(url)
      if (this.#claimed(url) || !this.#refs.some((ref) => ref.url === url)) continue
      importing += 1
      void this.#import(url)
    }
  }

  async #run(key: string, job: Job, file: File) {
    this.#jobs.set(key, job)
    this.#changed()
    try {
      const [{ token }] = await this.#kxed.request.uploadOnly(this.#config.target, [file], { signal: job.abort.signal })
      this.#finish(key, job, token)
    } catch (failure) {
      this.#fail(job, failure, this.#config.text.uploadFailed)
    }
  }

  async #import(url: string) {
    const job: Job = { name: url, state: 'importing', error: '', abort: new AbortController() }
    this.#jobs.set(url, job)
    try {
      const address = url.trim().replace(/^\/\//, 'https://')
      const { token } = await this.#kxed.request.importImage(this.#config.target, address, { signal: job.abort.signal })
      this.#finish(url, job, token)
    } catch (failure) {
      this.#fail(job, failure, this.#config.text.importFailed)
    }
    if (job.abort.signal.aborted) return
    this.#drain()
    this.#changed()
  }

  #finish(key: string, job: Job, token: string) {
    if (job.abort.signal.aborted) return
    if (!KEY.test(token)) return this.#fail(job, null, this.#config.text.badImageKey)
    const url = this.#surface.media.url(token)
    this.#surface.whenIdle(() => {
      if (job.abort.signal.aborted) return
      this.#jobs.delete(key)
      const from = job.replaces ?? (job.file ? undefined : key)
      if (from) {
        this.#moved.set(from, url)
        replaceUrl(this.#surface, from, url)
      } else insertImage(this.#surface, url, job.anchor!)
      this.refresh()
      this.#changed()
    })
  }

  // 服务端的拒绝文案优先；组件自己取消的不算失败。
  #fail(job: Job, failure: unknown, fallback: string) {
    if (job.abort.signal.aborted) return
    job.state = 'failed'
    job.error = (failure as { rejection?: string } | null)?.rejection ?? fallback
    this.#changed()
  }

  // 载入的内容里原有的外部地址不主动下载，只看不改时内容不动；保存时再处理。
  reset() {
    this.abort()
    this.refresh()
    this.#initial = new Set(this.#refs.map((ref) => ref.url))
  }

  refresh() {
    this.#refs = imageRefs(this.#surface.text(), this.#surface.media.local)
    for (const [key, job] of this.#jobs) if (job.state === 'failed' && !job.file && !this.#refs.some((ref) => ref.url === key)) this.#jobs.delete(key)
  }

  get busy(): ImageState | null {
    for (const job of this.#jobs.values()) if (job.state !== 'failed') return job.state
    return null
  }

  // 有图片没处理完或失败时不能保存。
  get blocked() {
    return this.#jobs.size > 0 || this.#refs.some((ref) => this.#unresolved(ref))
  }

  process(all: boolean) {
    this.refresh()
    if (this.#surface.jodit.o.readonly) return this.#changed()
    for (const ref of this.#refs) {
      if (!this.#unresolved(ref) || this.#claimed(ref.url) || (!all && this.#initial.has(ref.url))) continue
      const moved = this.#moved.get(ref.url)
      if (moved) this.#surface.whenIdle(() => replaceUrl(this.#surface, ref.url, moved))
      else if (ref.kind === 'external') this.#queue.add(ref.url)
      else {
        const file = dataFile(ref.url)
        if (file) void this.#run(ref.url, { name: file.name, state: 'uploading', error: '', abort: new AbortController(), replaces: ref.url }, file)
        else this.#jobs.set(ref.url, { name: 'data:', state: 'failed', error: this.#config.text.unsupported, abort: new AbortController() })
      }
    }
    this.#drain()
    this.#changed()
  }

  upload(files: readonly File[], anchor: Anchor, replaces?: string) {
    if (!this.#config.imageUrl || files.length === 0) return
    const invalid = validateUploadFiles(files, { accept: this.#config.accept, maxBytes: this.#config.imageMaxBytes })
    this.error = invalid ? (invalid.reason === 'too_large' ? this.#config.text.tooLarge : this.#config.text.unsupported) : ''
    if (invalid) return this.#changed()
    // 逐个上传、逐张插入，保持选择顺序。
    void files.reduce((previous, file) => {
      this.#serial += 1
      const key = `upload:${this.#serial}`
      const job: Job = { name: file.name, state: 'uploading', error: '', abort: new AbortController(), file, anchor, replaces }
      this.#jobs.set(key, job)
      return previous.then(() => (this.#jobs.has(key) ? this.#run(key, job, file) : undefined))
    }, Promise.resolve() as Promise<unknown>)
    this.#changed()
  }

  retry(key: string) {
    const job = this.#jobs.get(key)
    if (job?.state !== 'failed') return
    this.#jobs.delete(key)
    if (job.file) void this.#run(key, { ...job, state: 'uploading', error: '', abort: new AbortController() }, job.file)
    else this.process(true)
  }

  replace(key: string, file: File) {
    const job = this.#jobs.get(key)
    job?.abort.abort()
    this.#jobs.delete(key)
    if (job?.file) return this.upload([file], job.anchor!, job.replaces)
    this.upload([file], anchorAt(this.#surface), key)
    // 换掉在途的下载会空出一个名额。
    this.#drain()
    this.#changed()
  }

  remove(key: string) {
    const job = this.#jobs.get(key)
    job?.abort.abort()
    this.#jobs.delete(key)
    if (!job?.file) removeUrl(this.#surface, job?.replaces ?? key)
    this.refresh()
    this.#drain()
    this.#changed()
  }

  describe(url: string, alt: string) {
    this.#surface.whenIdle(() => {
      describeUrl(this.#surface, url, alt)
      this.refresh()
      this.#changed()
    })
  }

  rows() {
    const listed = this.#refs.map((ref): ImageRow => {
      const job = this.#jobs.get(ref.url)
      const local = ref.kind === 'local'
      return { key: ref.url, name: ref.kind === 'data' ? 'data:' : ref.url, line: ref.line, state: job?.state ?? (this.#unresolved(ref) ? 'pending' : 'ready'), error: job?.error ?? '', thumbnail: local ? ref.url : '', alt: ref.alt }
    })
    const extra = Array.from(this.#jobs).filter(([key]) => !this.#refs.some((ref) => ref.url === key))
    return [...listed, ...extra.map(([key, job]) => ({ key, name: job.name, line: 0, state: job.state, error: job.error, thumbnail: '', alt: null }))]
  }

  abort() {
    for (const job of this.#jobs.values()) job.abort.abort()
    this.#jobs.clear()
    this.#queue.clear()
    this.error = ''
  }
}
