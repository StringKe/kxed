import { replaceTextRange } from '#runtime/dom/field-write'
import type { AlpineMagics, Component } from '#runtime/behavior/alpine'

export interface CodeEditorOptions {
  tab: string
}

interface CodeEditorState {
  init(): void
  destroy(): void
  paint(): void
  follow(): void
  indent(event: KeyboardEvent): void
}

interface Prism {
  highlightElement(element: Element): void
}

// textarea 是唯一能滚动的层，高亮层与行号列跟着它；refs 是 input、code、highlight 与可选的 gutter。
// 写 textContent 而不是 innerHTML 是安全边界：代码里的标签永远是文本节点，Prism 只在转义好的文本上加 token。
export function codeEditor(options: CodeEditorOptions): Component<CodeEditorState> {
  let self: CodeEditorState & AlpineMagics
  let root: HTMLElement
  // morph 把 <code> 里的 token 换回纯文本，Alpine 不会为此重跑 init，被 morph 覆盖到的编辑器要重新上色。
  const repaint = (event: Event) => {
    const scope = (event as CustomEvent<{ element?: Element }>).detail?.element
    if (!scope || scope.contains(root)) self.paint()
  }
  // Esc 之后的下一次 Tab 放行给浏览器，键盘用户才能离开编辑器；其他按键重新计数。
  let releaseTab = false
  const trackEscape = (event: KeyboardEvent) => {
    if (event.key === 'Escape') releaseTab = true
    else if (event.key !== 'Tab') releaseTab = false
  }
  let lifetime: AbortController | undefined
  return {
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
    },
    destroy() {
      lifetime?.abort()
    },
    paint() {
      const input = self.$refs.input as HTMLTextAreaElement | undefined
      const code = self.$refs.code
      if (!input || !code) return
      code.textContent = input.value
      const prism = (window as unknown as { Prism?: Prism }).Prism
      if (prism) prism.highlightElement(code)
      const gutter = self.$refs.gutter
      if (gutter) {
        const lines = input.value.split('\n').length
        const numbers: number[] = []
        for (let line = 1; line <= lines; line += 1) numbers.push(line)
        gutter.textContent = numbers.join('\n')
      }
      self.follow()
    },
    follow() {
      const input = self.$refs.input
      const highlight = self.$refs.highlight
      if (!input || !highlight) return
      highlight.scrollTop = input.scrollTop
      highlight.scrollLeft = input.scrollLeft
      const gutter = self.$refs.gutter
      if (gutter) gutter.scrollTop = input.scrollTop
    },
    // Tab 插入缩进，Shift+Tab 去掉行首一级缩进；行首没有缩进可去时不拦截，键盘用户仍能用 Shift+Tab 离开。
    // 经 replaceTextRange 写入，改动进入撤销栈，其 input 事件让上色与 livecell model 收到新值。
    indent(event) {
      const input = self.$refs.input as HTMLTextAreaElement | undefined
      if (!input) return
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
  }
}
