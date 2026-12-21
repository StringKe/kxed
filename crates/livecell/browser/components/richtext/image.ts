import type { Editor } from '@tiptap/core'
import { Image } from '@tiptap/extension-image'
import type { EditorState, Transaction } from '@tiptap/pm/state'
import type { KxedBrowser } from '../../extensions/hooks'
import { validateUploadFiles } from '../../extensions/upload'
import type { RichTextConfig } from './editor'

const MAX_ALT_UNITS = 512

// 按 UTF-16 单元截断；落在代理对中间时连前半个一起去掉，单个代理写成 JSON 后服务端解析不了。
export function clipAlt(text: string): string {
  return text.slice(0, MAX_ALT_UNITS).replace(/[\uD800-\uDBFF]$/, '')
}

function imageUrl(template: string, token: string): string {
  return template.replace('{token}', () => token.split('/').map(encodeURIComponent).join('/'))
}

// 与服务端接受的 token 一致：不合规的 token 会让编辑器向图片目录以外的同源地址发请求，整份文档也提交不了。
const UNSAFE_TOKEN = /^~|^[^/]*:|[\p{Cc}\p{Cs}\\]|%(?:2e|2f|5c|00)|(?:^|\/)\.{0,2}(?:\/|$)/iu
const MAX_SIDE = 65_535

function storedImage(element: HTMLElement): boolean {
  const sides = ['width', 'height'].map((name) => Number(element.getAttribute(name)))
  return !UNSAFE_TOKEN.test(element.dataset.kxedToken ?? '') && sides.every((side) => Number.isInteger(side) && side >= 1 && side <= MAX_SIDE)
}

// 只认本框架签发的 token：外部图片粘贴进来没有 data-kxed-token 或不合规，整张丢弃。
export function imageNode(template: string) {
  return Image.extend({
    addAttributes() {
      return {
        token: { validate: 'string', parseHTML: (element: HTMLElement) => element.dataset.kxedToken },
        alt: { default: '', validate: 'string', parseHTML: (element: HTMLElement) => clipAlt(element.getAttribute('alt') ?? '') },
        width: { validate: 'number', parseHTML: (element: HTMLElement) => Number(element.getAttribute('width')) },
        height: { validate: 'number', parseHTML: (element: HTMLElement) => Number(element.getAttribute('height')) },
      }
    },
    parseHTML() {
      return [{ tag: 'img[data-kxed-token]', getAttrs: (element) => (storedImage(element) ? null : false) }]
    },
    renderHTML({ node }) {
      const { token, alt, width, height } = node.attrs
      return ['img', { src: imageUrl(template, token), alt, width, height, 'data-kxed-token': token }]
    },
    addInputRules() {
      return []
    },
  })
}

// 从表格或文档复制文字时剪贴板会附带一张截图，有文字就按文字粘贴；只含图片的 HTML 来自「复制图片」，取文件。
export function pastedFiles(data: DataTransfer | null): File[] {
  const files = Array.from(data?.files ?? [])
  if (files.length === 0) return files
  const html = new DOMParser().parseFromString(data?.getData('text/html') ?? '', 'text/html')
  return html.body.textContent?.trim() ? [] : files
}

async function sizeOf(file: File): Promise<{ width: number; height: number } | null> {
  const bitmap = await createImageBitmap(file).catch(() => null)
  if (!bitmap) return null
  const { width, height } = bitmap
  bitmap.close()
  return { width, height }
}

export interface ImageUploads {
  readonly busy: boolean
  readonly error: string
  insert(files: readonly File[], pos: number): Promise<void>
  follow(transactions: readonly Transaction[]): void
  abort(): void
}

// insertContentAt 会拿图片替换掉空文字块，光标随之选中图片，接着打字就把图片冲掉；所以插到空文字块前面，列表项首块前放不下图片时插到它后面。格子里不放图片，插到表格后面，否则表格会被拆成两张。
function insertionPoint({ doc, schema }: EditorState, pos: number): number {
  const $pos = doc.resolve(pos)
  if ($pos.depth > 1 && $pos.node(1).type.name === 'table') return $pos.after(1)
  if (!$pos.parent.isTextblock || $pos.parent.childCount > 0) return pos
  const index = $pos.index(-1)
  return $pos.node(-1).canReplaceWith(index, index, schema.nodes.image) ? $pos.before() : $pos.after()
}

// 每批文件逐个上传、逐张插入；插入位置在上传期间随文档事务移动。changed 在忙碌或错误变化后调用，error 是创建时就要显示的错误。
export function imageUploads(kxed: KxedBrowser, editor: Editor, config: RichTextConfig, changed: () => void, error = ''): ImageUploads {
  const batches = new Set<{ pos: number; abort: AbortController }>()
  const { text } = config

  async function place(file: File, batch: { pos: number; abort: AbortController }): Promise<string> {
    const size = await sizeOf(file)
    if (!size) return text.unsupported
    const { signal } = batch.abort
    if (signal.aborted) return ''
    const [{ token }] = await kxed.request.uploadOnly(config.target, [file], { signal })
    if (signal.aborted) return ''
    const image = { type: 'image', attrs: { token, alt: '', ...size } }
    // 写回 batch，follow 才会把它推到这张图之后，多张图按选择顺序排列。
    batch.pos = insertionPoint(editor.state, batch.pos)
    return editor.commands.insertContentAt(batch.pos, image, { updateSelection: false }) ? '' : text.uploadFailed
  }

  return {
    get busy() {
      return batches.size > 0
    },
    get error() {
      return error
    },
    async insert(files, pos) {
      const invalid = validateUploadFiles(files, { accept: config.accept, maxBytes: config.maxBytes })
      error = invalid ? (invalid.reason === 'too_large' ? text.tooLarge : text.unsupported) : ''
      if (invalid) return changed()
      const batch = { pos, abort: new AbortController() }
      batches.add(batch)
      changed()
      try {
        for (const file of files) {
          if (batch.abort.signal.aborted) break
          error = (await place(file, batch)) || error
        }
      } catch (failure) {
        // 服务端的拒绝文案优先，没有就用通用文案；组件自己取消的上传不算失败。
        if (!batch.abort.signal.aborted) error = (failure as { rejection?: string } | null)?.rejection || text.uploadFailed
      }
      batches.delete(batch)
      changed()
    },
    follow(transactions) {
      for (const batch of batches) batch.pos = transactions.reduce((pos, transaction) => transaction.mapping.map(pos), batch.pos)
    },
    abort() {
      for (const batch of batches) batch.abort.abort()
      batches.clear()
      changed()
    },
  }
}
