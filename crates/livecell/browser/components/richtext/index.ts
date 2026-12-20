import type { Editor } from '@tiptap/core'
import { NodeSelection } from '@tiptap/pm/state'
import type { EditorProps } from '@tiptap/pm/view'
import { composing } from '../../dom/event-action'
import { roveFocus, stepIndex } from '../../dom/roving'
import type { KxedBrowser } from '../../extensions/hooks'
import { emitInput, focusWhenShown, type AlpineMagics, type Component } from '../alpine'
import { fit, parse, reading } from './doc'
import { createEditor, editableAttributes, fieldPath, headingLevels, loadDocument, type RichTextConfig } from './editor'
import { clipAlt, imageUploads, pastedFiles, type ImageUploads } from './image'
import { safeHref } from './link'
import { activeTools, TOOLS, unusableTools, type Flags } from './tools'

const SENDS_ON_LEAVE = '[data-livecell-events*="change"],[data-livecell-events*="blur"],[data-livecell-on-change],[data-livecell-on-blur]'

// 组字期间的回车与 Esc 归输入法，用来确认或取消候选词。
function imeOwns(event?: Event): boolean {
  if (event && composing(event)) return true
  event?.preventDefault()
  return false
}

interface RichTextState {
  active: Flags
  off: Flags
  linkOpen: boolean
  altOpen: boolean
  usingTarget: boolean
  linkError: boolean
  unsupported: boolean
  init(): void
  destroy(): void
  adopt(): void
  clearContent(): void
  run(event: Event): void
  hold(event: Event): void
  rove(event: KeyboardEvent): void
  pickTarget(): void
  applyLink(event?: Event): void
  removeLink(): void
  applyAlt(event?: Event): void
  closePanel(event?: Event): void
  pick(): void
}

// 编辑器实例留在闭包里：被 Alpine 的响应式代理包住后，ProseMirror 会拒绝它应用的事务。
export function richtext(kxed: KxedBrowser): Component<RichTextState> {
  let self: RichTextState & AlpineMagics
  let field: HTMLElement
  let host: HTMLElement
  let carrier: HTMLInputElement
  let settings: string
  let config: RichTextConfig
  let editor: Editor
  let uploads: ImageUploads
  // 编辑器与载体最近一次对齐时的规范串；比它而不是比原文，键序不同的回显才不会冲掉光标与撤销记录。
  let lastSeen: string | null = null
  let tooLong = false
  let presented = ''
  // 上次补发 change 与 focusout 之后又写过载体。
  let unsent = false
  let following: unknown
  const busyLine = document.createElement('span')
  busyLine.setAttribute('role', 'status')
  const alertLine = document.createElement('span')
  alertLine.setAttribute('role', 'alert')

  // init 早于子元素的 x-ref 登记，$refs 此时是空的，所以直接按属性找。
  const part = <T extends HTMLElement>(name: string) => field.querySelector<T>(`[x-ref="${name}"]`)
  const buttons = () => Array.from(host.querySelectorAll<HTMLButtonElement>('[data-kxed-richtext-tool]'))
  const toolOf = (button: HTMLElement) => button.dataset.kxedRichtextTool ?? ''

  function showStatus() {
    const { text } = config
    const busy = uploads.busy ? text.uploading : ''
    const alert = self.unsupported ? text.unsupportedContent : uploads.error || (tooLong ? text.tooLong : '')
    if (busyLine.textContent !== busy) busyLine.textContent = busy
    if (alertLine.textContent !== alert) alertLine.textContent = alert
    part('status')?.toggleAttribute('data-kxed-pending', uploads.busy)
  }

  function measure(text: string) {
    tooLong = !self.unsupported && new TextEncoder().encode(text).length > config.maxWireBytes
    showStatus()
  }

  function refresh() {
    Object.assign(self.active, activeTools(editor, config.tools))
    Object.assign(self.off, unusableTools(editor, config.tools, config.maxDepth))
    // 整条工具栏只有一个 Tab 停靠点，停在禁用的按钮上就进不了工具栏。
    const all = buttons()
    const enabled = all.filter((button) => !self.off[toolOf(button)])
    const stop = enabled.find((button) => button.tabIndex === 0) ?? enabled[0]
    for (const button of all) button.tabIndex = button === stop ? 0 : -1
  }

  function hidePanels() {
    self.linkOpen = self.altOpen = false
  }

  // 锁定与 aria 由服务端写在根元素上，每次 morph 后重读；没变时不重建视图属性。
  function present() {
    const locked = host.dataset.kxedRichtextLocked || (self.unsupported ? 'readonly' : '')
    const aria = host.dataset.kxedRichtextAttrs || '{}'
    if (presented !== locked + aria) {
      presented = locked + aria
      const attributes = editableAttributes(config, JSON.parse(aria), locked)
      editor.setOptions({ editable: !locked, editorProps: { ...editor.options.editorProps, attributes } })
      if (locked) {
        uploads.abort()
        hidePanels()
      }
    }
    refresh()
  }

  // 失焦落在编辑区上，隐藏载体自己没有 change 与 blur，由这里补发。别的字段不发：多出来的改动记录会挡住服务端之后写回的值。
  function commit() {
    if (!unsent || !carrier.matches(SENDS_ON_LEAVE)) return
    unsent = false
    carrier.dispatchEvent(new Event('change', { bubbles: true }))
    // 真正的 focusout 已经冒泡过一次；relatedTarget 指回字段内，外层浮层不会把这一次当成焦点离开而收起。
    carrier.dispatchEvent(new FocusEvent('focusout', { bubbles: true, relatedTarget: carrier }))
  }

  const leave = (event: FocusEvent) => {
    if (!field.contains(event.relatedTarget as Node | null)) commit()
  }

  function save(text: string) {
    carrier.value = text
    unsent = true
    emitInput(carrier)
    // 图片可能在焦点离开之后才传完，那时不会再有失焦。
    if (!field.contains(document.activeElement)) commit()
  }

  function write() {
    const { text } = reading(editor.state.doc.toJSON())
    if (text === lastSeen) return
    lastSeen = text
    save(text)
    measure(text)
  }

  function upload(files: readonly File[], pos: number): boolean {
    if (files.length === 0 || !config.imageUrl) return false
    void uploads.insert(files, pos)
    return true
  }

  function selectedAlt(): string | null {
    const { selection } = editor.state
    return editor.isEditable && selection instanceof NodeSelection && selection.node.type.name === 'image' ? selection.node.attrs.alt : null
  }

  function openAlt(alt: string) {
    const input = part<HTMLInputElement>('imageAlt')
    if (!input) return
    input.value = alt
    self.altOpen = true
  }

  function openLink() {
    editor.commands.extendMarkRange('link')
    const link = editor.getAttributes('link')
    const select = part<HTMLSelectElement>('linkTarget')
    const input = part<HTMLInputElement>('linkUrl')
    if (!input) return
    if (select) select.value = link.target ?? ''
    input.value = link.href ?? ''
    self.pickTarget()
    self.linkOpen = true
    focusWhenShown(() => (self.usingTarget ? select : input))
  }

  // 选项随渲染变化，每次现读；不放进配置，配置一变就会重建编辑器。
  const offersTarget = (target: string) => Array.from(part<HTMLSelectElement>('linkTarget')?.options ?? []).some(({ value }) => value === target)

  // interrupted 是重建时还有图片没传完的字段：图片随旧实例取消，要说明，否则它无声消失；外壳换给了别的字段时不提示。
  function mount(interrupted = '') {
    host = part('root')!
    carrier = part<HTMLInputElement>('value')!
    settings = host.dataset.kxedRichtext!
    config = JSON.parse(settings)
    lastSeen = null
    presented = ''
    part('status')?.replaceChildren(busyLine, alertLine)
    const editorProps: EditorProps = {
      handlePaste: (view, event) => upload(pastedFiles(event.clipboardData), view.state.selection.from),
      handleDrop(view, event, _slice, moved) {
        const files = Array.from(event.dataTransfer?.files ?? [])
        if (moved || files.length === 0) return false
        upload(files, view.posAtCoords({ left: event.clientX, top: event.clientY })?.pos ?? view.state.selection.from)
        // 不接收图片时也要拦下，否则浏览器会离开页面去打开文件。
        return true
      },
      // 第一次点图片由选区变化打开面板；图片已选中时再点一次，选区不变，从这里打开。
      handleClickOn() {
        const alt = selectedAlt()
        if (alt !== null) openAlt(alt)
      },
    }
    editor = createEditor(part('mount')!, config, editorProps, offersTarget)
    uploads = imageUploads(kxed, editor, config, showStatus, interrupted === config.target ? config.text.uploadFailed : '')
    self.adopt()
    editor.on('update', write)
    editor.on('transaction', ({ transaction, appendedTransactions }) => {
      uploads.follow([transaction, ...appendedTransactions])
      refresh()
    })
    editor.on('selectionUpdate', ({ transaction }) => {
      // 上传完成插入图片只是把选区往后推，用户可能正在面板里输入。
      if (transaction.docChanged && !transaction.selectionSet && !editor.view.hasFocus()) return
      hidePanels()
      const alt = selectedAlt()
      if (alt !== null && editor.view.hasFocus()) openAlt(alt)
    })
  }

  function unmount() {
    uploads.abort()
    editor.destroy()
  }

  // 不看事件里的组件根：打开的弹窗已移到 body 末端的 Portal，不在它里面。没有变化时下面都是空操作。
  const sync = () => {
    // 字段外壳没有 key：前面的字段消失或所在行换了下标后，外壳连同本组件会被后一个字段沿用，里面的节点与配置已是另一个字段的。
    if (part('root') !== host || host.dataset.kxedRichtext !== settings) {
      const interrupted = uploads.busy ? config.target : ''
      unmount()
      mount(interrupted)
      return
    }
    self.adopt()
    present()
  }

  return {
    active: {},
    off: {},
    linkOpen: false,
    altOpen: false,
    usingTarget: false,
    linkError: false,
    unsupported: false,
    init() {
      self = this
      field = this.$el
      mount()
      window.addEventListener('kxed:morph.updated', sync)
      field.addEventListener('focusout', leave)
      // $set 与 FormEffect 只改载体的 value，不派发事件；读一次字段值，它们写入后这里重跑。
      following = window.Alpine.effect?.(() => {
        kxed.fields.get(fieldPath(config))
        self.adopt()
      })
      if (host.hasAttribute('data-kxed-richtext-autofocus') && editor.isEditable && document.activeElement === document.body) editor.commands.focus()
    },
    destroy() {
      window.Alpine.release?.(following)
      field.removeEventListener('focusout', leave)
      window.removeEventListener('kxed:morph.updated', sync)
      unmount()
    },
    // 载体被 morph、草稿恢复或程序改成另一份文档时载入它；自己写的值规范串相同，到这里是空操作。
    adopt() {
      if (carrier.value === lastSeen) return
      const source = parse(carrier.value)
      const text = source ? source.text : carrier.value
      if (text === lastSeen) return
      lastSeen = text
      const doc = source && fit(editor.schema, headingLevels(config.tools), source)
      self.unsupported = !doc
      loadDocument(editor, doc)
      hidePanels()
      present()
      measure(text)
    },
    clearContent() {
      save('')
      self.adopt()
      editor.commands.focus()
    },
    run(event) {
      const button = (event.target as Element).closest<HTMLElement>('[data-kxed-richtext-tool]')
      const name = button ? toolOf(button) : ''
      if (!name || self.off[name]) return
      if (name === 'image') part('file')?.click()
      else if (name === 'link') openLink()
      else TOOLS[name]?.run(editor.chain().focus()).run()
    },
    // 按钮拿走焦点会让编辑区丢掉可见选区。
    hold(event) {
      event.preventDefault()
    },
    rove(event) {
      const rtl = getComputedStyle(host).direction === 'rtl'
      const keys: Partial<Record<string, string>> = { ArrowRight: rtl ? 'ArrowUp' : 'ArrowDown', ArrowLeft: rtl ? 'ArrowDown' : 'ArrowUp', Home: 'Home', End: 'End' }
      const key = keys[event.key]
      const enabled = buttons().filter((button) => !button.disabled)
      if (!key || enabled.length === 0) return
      event.preventDefault()
      const current = enabled.indexOf(document.activeElement as HTMLButtonElement)
      roveFocus(buttons(), enabled[stepIndex(current, enabled.length, key)])
    },
    pickTarget() {
      self.usingTarget = !!part<HTMLSelectElement>('linkTarget')?.value
      self.linkError = false
    },
    applyLink(event) {
      if (imeOwns(event)) return
      const target = part<HTMLSelectElement>('linkTarget')?.value || null
      const href = target ? null : safeHref(part<HTMLInputElement>('linkUrl')?.value, config.protocols)
      self.linkError = !target && !href
      if (self.linkError) return
      hidePanels()
      // 两个属性都要写：setMark 会保留原链接上没提到的那个。
      editor.chain().focus().setMark('link', { href, target }).run()
    },
    removeLink() {
      hidePanels()
      editor.chain().focus().unsetMark('link').run()
    },
    applyAlt(event) {
      if (imeOwns(event)) return
      const alt = clipAlt(part<HTMLInputElement>('imageAlt')?.value ?? '')
      hidePanels()
      editor.chain().updateAttributes('image', { alt }).focus().run()
    },
    closePanel(event) {
      if (imeOwns(event)) return
      hidePanels()
      editor.commands.focus()
    },
    pick() {
      const input = part<HTMLInputElement>('file')
      const files = Array.from(input?.files ?? [])
      // 清空后再选同一个文件才会触发 change。
      if (input) input.value = ''
      upload(files, editor.state.selection.from)
    },
  }
}
