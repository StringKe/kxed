import { breakInCell, flowCell, startParagraph } from './enter'
import { pastedFiles, type Images } from './images'
import { anchorAt } from './mutate'
import type { Surface } from './surface'

export interface InputContext {
  surface: Surface
  images: Images
  // 应用换了自己的上传方式时，粘贴与拖入的文件交给 Jodit。
  ownUploader: boolean
  pasted(): void
}

const hasFiles = (data: DataTransfer | null) => Array.from(data?.types ?? []).includes('Files')

function takeFiles(context: InputContext, event: Event, data: DataTransfer | null, range?: Range): boolean {
  const files = event.type === 'paste' ? pastedFiles(data) : Array.from(data?.files ?? [])
  if (files.length === 0 || !context.ownUploader) return false
  // 不收图片时也要拦下：Jodit 会把文件转成 base64 塞进正文，浏览器会离开页面去打开拖进来的文件。
  event.preventDefault()
  event.stopImmediatePropagation()
  if (!context.surface.jodit.o.readonly) context.images.upload(files, anchorAt(context.surface, range))
  return true
}

export function bindInput(context: InputContext) {
  const { surface } = context
  const { jodit } = surface
  const doc: Document = jodit.editor.ownerDocument
  const rich = () => surface.mode === 'rich' && !jodit.o.readonly

  const paste = (event: ClipboardEvent) => {
    takeFiles(context, event, event.clipboardData)
    setTimeout(() => context.pasted())
  }
  const drop = (event: DragEvent) => {
    if (!hasFiles(event.dataTransfer)) return
    const range = surface.mode === 'rich' ? (doc.caretRangeFromPoint?.(event.clientX, event.clientY) ?? undefined) : undefined
    takeFiles(context, event, event.dataTransfer, range)
  }
  // iframe 里的事件不冒泡到外层文档，两处都要挂；捕获阶段先于 Jodit。
  const targets: EventTarget[] = doc === document ? [jodit.workplace] : [doc, jodit.workplace]
  for (const target of targets) {
    target.addEventListener('paste', paste as EventListener, true)
    target.addEventListener('drop', drop as EventListener, true)
  }

  const enter = String(jodit.o.enter).toLowerCase()
  if (enter !== 'br') {
    for (const type of ['mousedown', 'focus', 'keydown']) jodit.editor.addEventListener(type, () => rich() && startParagraph(jodit.editor, enter), true)
  }
  jodit.editor.addEventListener(
    'keydown',
    (event: KeyboardEvent) => {
      if (event.key !== 'Enter' || event.shiftKey || event.ctrlKey || event.metaKey || event.isComposing || event.keyCode === 229) return
      if (!rich() || jodit.o.kxedCellBreak === false) return
      const selection = doc.defaultView!.getSelection()
      if (!selection?.rangeCount) return
      const range = selection.getRangeAt(0)
      const cell = flowCell(range, jodit.editor)
      if (!cell) return
      event.preventDefault()
      event.stopImmediatePropagation()
      breakInCell(range, cell)
      jodit.setEditorValue()
    },
    true,
  )
}
