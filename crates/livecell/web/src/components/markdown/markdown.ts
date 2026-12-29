import { replaceTextRange } from '#runtime/dom/field-write'
import type { Component } from '#runtime/behavior/alpine'

interface MarkdownState {
  insert(event: Event): void
}

// Markdown 工具栏：标记与插入方式写在被点按钮的 data-kxed-md-* 上。经 replaceTextRange 写入，改动进入撤销栈，input 事件由它派发。
export function markdown(): Component<MarkdownState> {
  return {
    insert(event) {
      const editor = this.$refs.mdEditor as HTMLTextAreaElement | undefined
      if (!editor || editor.disabled || editor.readOnly) return
      const { kxedMdBefore: before = '', kxedMdAfter: after = '', kxedMdMode: mode } = (event.currentTarget as HTMLElement).dataset
      const text = editor.value
      const to = editor.selectionEnd
      const from = mode === 'wrap' ? editor.selectionStart : text.lastIndexOf('\n', editor.selectionStart - 1) + 1
      const picked = text.slice(from, to)
      let inserted = before + picked + after
      if (mode === 'line')
        inserted = picked
          .split('\n')
          .map((line) => before + line)
          .join('\n')
      if (mode === 'block') inserted = before + '\n' + picked + '\n' + after
      replaceTextRange(editor, from, to, inserted)
      const caret = mode === 'wrap' && picked === '' ? from + before.length : from + inserted.length
      editor.setSelectionRange(caret, caret)
    },
  }
}
