import type { Jodit } from './loader'

// HTML 模式的代码框：Jodit 自带的 Ace，或它的纯文本框（配置成 area，或 Ace 还没加载完时）。
export type SourceView = { ace: any; area?: undefined } | { area: HTMLTextAreaElement; ace?: undefined }

export function sourceView(jodit: Jodit): SourceView | null {
  const ace = (jodit.workplace.querySelector('.ace_editor') as { env?: { editor?: unknown } } | null)?.env?.editor
  if (ace) return { ace }
  const area = jodit.workplace.querySelector('textarea.jodit-source__mirror') as HTMLTextAreaElement | null
  return area && { area }
}

export const readSource = (view: SourceView): string => (view.ace ? view.ace.getValue() : view.area!.value)

export function writeSource(view: SourceView, value: string) {
  if (view.ace) return view.ace.setValue(value, -1)
  view.area!.value = value
  view.area!.dispatchEvent(new Event('input', { bubbles: true }))
}

// 逐处替换而不是整篇重写，光标与滚动位置不动。edits 按位置升序且不重叠。
export function editSource(view: SourceView, edits: { from: number; to: number; text: string }[]) {
  if (view.ace) {
    const { session } = view.ace
    const Range = (window as unknown as { ace: any }).ace.require('ace/range').Range
    for (const { from, to, text } of [...edits].reverse()) {
      const start = session.doc.indexToPosition(from)
      const end = session.doc.indexToPosition(to)
      session.replace(new Range(start.row, start.column, end.row, end.column), text)
    }
    return
  }
  const area = view.area!
  for (const { from, to, text } of [...edits].reverse()) area.setRangeText(text, from, to)
  area.dispatchEvent(new Event('input', { bubbles: true }))
}
