import type { Jodit } from './loader'
import type { Media } from './media'
import { readSource, sourceView, writeSource, type SourceView } from './source'

export type Mode = 'rich' | 'html'

const WYSIWYG = 1
const SOURCE = 2
const EMPTY = /^(?:<(p|div)><br><\/\1>|<br>)$/

export interface SurfaceEvents {
  // 用户改出了新的存储值。
  changed(): void
  // 焦点离开了编辑区或代码框。
  blurred(): void
  // 代码框换成了另一个实例，标注要重画。
  sourceReady(): void
}

// 一个 Jodit 实例与它对应的存储值。存储串归这里：编辑器只是它的视图，没改过就原样交回去。
export class Surface {
  mode: Mode = 'rich'
  stored = ''
  private muted = 0
  private composing = false
  private readonly waiting: (() => void)[] = []
  // Jodit 序列化出来的内容 -> 它载入时的原文；撤销回到同一内容时逐字节还原。
  private readonly known = new Map<string, string>()
  private readonly bound = new WeakSet<object>()

  constructor(
    readonly jodit: Jodit,
    readonly media: Media,
    private readonly events: SurfaceEvents,
  ) {
    jodit.e.on('change', () => this.richChanged())
    jodit.e.on('sourceEditorReady', () => this.sourceReady())
    jodit.e.on('blur', () => events.blurred())
    // 不挂在 document 上：关掉 iframe 时那是整个页面的 document，实例销毁后监听还在。
    for (const target of [jodit.editor, jodit.workplace] as EventTarget[]) {
      target.addEventListener('compositionstart', () => (this.composing = true), true)
      target.addEventListener('compositionend', () => this.composed(), true)
    }
    jodit.workplace.addEventListener('input', (event: Event) => {
      if ((event.target as Element).matches('textarea.jodit-source__mirror')) this.sourceChanged()
    })
    jodit.workplace.addEventListener('keydown', (event: KeyboardEvent) => this.history(event), true)
  }

  source(): SourceView | null {
    return sourceView(this.jodit)
  }

  // 输入法组字时改动文档会打断候选词，留到组字结束。
  whenIdle(run: () => void) {
    if (this.composing) this.waiting.push(run)
    else run()
  }

  load(stored: string) {
    this.stored = stored
    this.quietly(() => {
      if (this.mode === 'html') this.fill()
      else this.show(stored)
    })
    this.jodit.history.clear()
  }

  setMode(mode: Mode) {
    if (mode === this.mode) return
    this.quietly(() => {
      if (mode === 'html') {
        this.jodit.setMode(SOURCE)
        this.mode = mode
        this.fill()
        return
      }
      // Jodit 切回时按光标位置往源码里插标记；光标放在开头，标记不会落进标签或样式中间。
      this.source()?.ace?.moveCursorTo(0, 0)
      this.jodit.setMode(WYSIWYG)
      this.mode = mode
      this.show(this.stored)
    })
  }

  // 代码框里显示的原文与存储值逐字对应。
  text(): string {
    const view = this.mode === 'html' ? this.source() : null
    return view ? readSource(view) : this.media.toDisplay(this.stored)
  }

  // 代码框内容被程序改过之后同步存储值。
  sourceChanged() {
    const view = this.mode === 'html' && !this.composing ? this.source() : null
    if (!view) return
    const value = readSource(view)
    this.commit(value === this.media.toDisplay(this.stored) ? this.stored : this.media.toStored(value))
  }

  // Jodit 对连续输入节流，最后几个字晚约 300 毫秒才报出来；提交前让它立即报。
  flush() {
    if (this.mode === 'rich') this.jodit.setEditorValue()
  }

  richChanged() {
    // 组字中的文字还没定下来，组字结束再写回。
    if (this.muted || this.composing || this.mode !== 'rich') return
    const value: string = this.jodit.value
    this.commit(this.known.get(value) ?? this.media.toStored(EMPTY.test(value) ? '' : value))
  }

  private commit(stored: string) {
    if (stored === this.stored) return
    this.stored = stored
    this.events.changed()
  }

  private show(stored: string) {
    this.jodit.value = this.media.toDisplay(stored)
    this.known.set(this.jodit.value, stored)
  }

  private fill() {
    const view = this.source()
    // Ace 把整篇写入报成「清空」与「插入」两次改动，记进撤销栈会让一次撤销回到空文档。
    if (view) this.quietly(() => this.jodit.history.snapshot.transaction(() => writeSource(view, this.media.toDisplay(this.stored))))
  }

  private sourceReady() {
    const view = this.source()
    if (!view) return
    if (view.ace && !this.bound.has(view.ace)) {
      this.bound.add(view.ace)
      // Ace 的 setValue 分删除与插入两次通知，等这一轮改完再读。
      view.ace.on('change', () => {
        if (!this.muted) queueMicrotask(() => this.sourceChanged())
      })
      view.ace.on('blur', () => this.events.blurred())
    }
    if (this.mode === 'html') this.fill()
    this.events.sourceReady()
  }

  // 代码框里的撤销走 Jodit 的历史，撤销记录因此跨模式保留。
  private history(event: KeyboardEvent) {
    const key = event.key.toLowerCase()
    if (this.mode !== 'html' || !(event.metaKey || event.ctrlKey) || (key !== 'z' && key !== 'y')) return
    event.preventDefault()
    event.stopPropagation()
    if (this.jodit.o.readonly) return
    if (key === 'y' || event.shiftKey) this.jodit.history.redo()
    else this.jodit.history.undo()
    const original = this.known.get(this.jodit.value)
    if (original === undefined) return this.sourceChanged()
    this.commit(original)
    this.fill()
  }

  private composed() {
    this.composing = false
    setTimeout(() => {
      if (this.composing) return
      if (this.mode === 'html') this.sourceChanged()
      else this.richChanged()
      while (!this.composing && this.waiting.length > 0) this.waiting.shift()!()
    })
  }

  private quietly(run: () => void) {
    this.muted += 1
    try {
      run()
    } finally {
      this.muted -= 1
    }
  }
}
