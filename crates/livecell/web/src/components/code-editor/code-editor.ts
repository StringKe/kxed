import { replaceTextRange } from '#runtime/dom/field-write'
import { component, type AlpineMagics } from '#runtime/behavior/alpine'

export interface CodeEditorOptions {
  tab: string
}

interface Prism {
  highlightElement(element: Element): void
}

// 滚动的是外壳，textarea、高亮层与行号列在里面一起移动；refs 是 input、code 与可选的 gutter。
// 写 textContent 而不是 innerHTML 是安全边界：代码里的标签永远是文本节点，Prism 只在转义好的文本上加 token。
export function codeEditor(options: CodeEditorOptions) {
  let self: ReturnType<typeof codeEditor> & AlpineMagics
  let root: HTMLElement
  // morph 把 <code> 里的 token 换回纯文本，Alpine 不会为此重跑 init，被 morph 覆盖到的编辑器要重新上色。
  const repaint = (event: Event) => {
    const scope = (event as CustomEvent<{ element?: Element }>).detail?.element
    if (!scope || scope.contains(root)) self.paint()
  }
  // Esc 之后的下一次 Tab 放行给浏览器，键盘用户才能离开编辑器；其他按键重新计数。
  let releaseTab = false
  const trackEscape = (event: KeyboardEvent) => {
    if (event.key === 'Escape') {
      // 第一次 Esc 只用来放行 Tab，不能连外层弹窗一起关。只读时 Tab 本来就不拦，Esc 照常交给外层。
      if (!releaseTab && !(self.$refs.input as HTMLTextAreaElement | undefined)?.readOnly) event.stopPropagation()
      releaseTab = true
      // Shift 单独按下不算别的按键，否则 Esc 之后的 Shift+Tab 走不掉。
    } else if (event.key !== 'Tab' && event.key !== 'Shift') releaseTab = false
  }
  // 浏览器按 textarea 自己的高度算一页，而 textarea 与全文同高：光标会不动或直接跳到末尾，外壳也不一定滚。这里改按外壳的可见高度翻页，光标与外壳一起走。
  const turnPage = (event: KeyboardEvent) => {
    if (event.key !== 'PageUp' && event.key !== 'PageDown') return
    if (event.isComposing || event.ctrlKey || event.altKey || event.metaKey) return
    const input = self.$refs.input as HTMLTextAreaElement | undefined
    if (!input || root.scrollHeight <= root.clientHeight) return
    event.preventDefault()
    const backward = input.selectionDirection === 'backward'
    const [anchor, caret] = backward ? [input.selectionEnd, input.selectionStart] : [input.selectionStart, input.selectionEnd]
    const lines = input.value.split('\n')
    const before = input.value.slice(0, caret).split('\n')
    const lineHeight = parseFloat(getComputedStyle(input).lineHeight)
    const page = Math.max(1, Math.floor(root.clientHeight / lineHeight) - 1) * (event.key === 'PageUp' ? -1 : 1)
    const row = Math.min(lines.length - 1, Math.max(0, before.length - 1 + page))
    const column = Math.min(before[before.length - 1].length, lines[row].length)
    const target = lines.slice(0, row).reduce((offset, line) => offset + line.length + 1, column)
    if (event.shiftKey) input.setSelectionRange(Math.min(anchor, target), Math.max(anchor, target), target < anchor ? 'backward' : 'forward')
    else input.setSelectionRange(target, target)
    // 鼠标滚开之后再翻页，光标可能还在视野外，上下限保证它所在的行整行可见。
    root.scrollTop = Math.min(row * lineHeight, Math.max(root.scrollTop + page * lineHeight, (row + 2) * lineHeight - root.clientHeight))
    // 落到更短的行时光标左移，横向滚动按同一比例收回，光标才留在视野里。等宽字体下成立，中英混排时是近似值。
    const from = before[before.length - 1].length
    if (column < from) root.scrollLeft *= column / from
  }
  // 用快捷键跳到全文首尾时，Firefox 只滚 textarea 自己，外壳留在原处，光标就看不见了。等浏览器移完光标再滚外壳。
  const followJump = (event: KeyboardEvent) => {
    const toStart = (event.metaKey && event.key === 'ArrowUp') || (event.ctrlKey && event.key === 'Home')
    const toEnd = (event.metaKey && event.key === 'ArrowDown') || (event.ctrlKey && event.key === 'End')
    if (toStart || toEnd) requestAnimationFrame(() => (root.scrollTop = toEnd ? root.scrollHeight : 0))
  }
  // 浏览器把光标滚进视野时要让开吸附的行号列，否则光标停在行号下面。offsetWidth 会舍掉不足 1px 的零头，补 1。
  const clearGutter = () => {
    const gutter = self.$refs.gutter
    if (gutter) root.style.scrollPaddingInlineStart = `${gutter.offsetWidth + 1}px`
  }
  let lifetime: AbortController | undefined
  return component({
    init() {
      self = this
      root = this.$el
      lifetime = new AbortController()
      const { signal } = lifetime
      window.addEventListener('kxed:morph.updated', repaint, { signal })
      self.$nextTick(() => self.paint())
      // Prism 是排在 Alpine 之后的 application 脚本，首屏初始化时还没执行；全部 defer 脚本跑完才派发 DOMContentLoaded。
      // 页面加载完后新建的编辑器不会再等到该事件，Prism 此时早已就绪。
      if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', () => self.paint(), { once: true, signal })
      root.addEventListener('keydown', trackEscape, { signal })
      root.addEventListener('focusout', () => (releaseTab = false), { signal })
      root.addEventListener('keydown', turnPage, { signal })
      root.addEventListener('keydown', followJump, { signal })
      // 外壳带 tabindex="-1"，点行号或滚动条时焦点会落到它身上，转给 textarea 才能接着输入。
      root.addEventListener('focus', () => self.$refs.input?.focus({ preventScroll: true }), { signal })
      // 在隐藏的页签或弹窗里上色时行号列量出来是 0，得到焦点时一定可见，再量一次。
      root.addEventListener('focusin', clearGutter, { signal })
    },
    destroy() {
      lifetime?.abort()
    },
    paint() {
      const input = self.$refs.input as HTMLTextAreaElement | undefined
      const code = self.$refs.code
      if (!input || !code) return
      // 粘贴或重做大段代码时，浏览器在派发 input 之前就把光标滚进视野，那时高亮层还没撑开外壳，滚的是 textarea 内部。记下这段距离，撑开之后挪给外壳。
      const { scrollLeft, scrollTop } = input
      code.textContent = input.value
      const prism = (window as unknown as { Prism?: Prism }).Prism
      if (prism) prism.highlightElement(code)
      const gutter = self.$refs.gutter
      if (gutter) {
        const lines = input.value.split('\n').length
        const numbers: number[] = []
        for (let line = 1; line <= lines; line += 1) numbers.push(line)
        gutter.textContent = numbers.join('\n')
        clearGutter()
      }
      root.scrollBy(scrollLeft, scrollTop)
    },
    // Tab 插入缩进，Shift+Tab 去掉行首一级缩进；行首没有缩进可去时不拦截，键盘用户仍能用 Shift+Tab 离开。
    // 经 replaceTextRange 写入，改动进入撤销栈，其 input 事件让上色与 livecell model 收到新值。
    indent(event: KeyboardEvent) {
      const input = self.$refs.input as HTMLTextAreaElement | undefined
      if (!input || input.readOnly) return
      if (releaseTab) {
        releaseTab = false
        return
      }
      const start = input.selectionStart
      const value = input.value
      const head = value.lastIndexOf('\n', start - 1) + 1
      if (event.shiftKey) {
        if (value.slice(head, head + options.tab.length) !== options.tab) return
        event.preventDefault()
        const end = input.selectionEnd
        const size = options.tab.length
        replaceTextRange(input, head, head + size, '')
        // 还原原选区：落在被删缩进之后的位置整体左移，落在其内的收到行首。
        input.setSelectionRange(Math.max(head, start - size), Math.max(head, end - size))
      } else {
        event.preventDefault()
        replaceTextRange(input, start, input.selectionEnd, options.tab)
      }
    },
  })
}
