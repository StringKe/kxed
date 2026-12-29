import { dispatchFieldEvents } from '#runtime/dom/field-write'
import type { KxedBrowser } from '#runtime/behavior/contract'

const VALUES = 'input[data-kxed-range-part],input[data-kxed-carrier]'

// 日期一族打开浮层时记下各端的值与按钮文字，返回的函数把它们写回，用于取消。
export function rememberPicker(root: HTMLElement, kxed?: KxedBrowser) {
  const inputs = Array.from(root.querySelectorAll<HTMLInputElement>(VALUES), (input) => [input, input.value] as const)
  const text = root.querySelector<HTMLElement>('.kxed-date-input-text')
  const shown = Array.from(text?.childNodes ?? [], (node) => node.cloneNode(true))
  return () => {
    const picking = root.dataset.kxedRangePhase === 'picking'
    const changed = inputs.filter(([input, value]) => input.value !== value)
    if (!picking && changed.length === 0) return
    for (const [input, value] of changed) input.value = value
    if (changed.length > 0) text?.replaceChildren(...shown)
    // 区间两端由 date-range 指令按 input 重画；从终点发起，月历停在起点那个月。
    for (const [input] of [...inputs].reverse()) {
      if (input.dataset.kxedRangePart !== undefined) dispatchFieldEvents(input, false)
    }
    for (const [input] of changed) {
      if (input.dataset.kxedRangePart === undefined) dispatchFieldEvents(input)
    }
    // 两端各绑一个键的区间在选取途中没有提交过；已经提交过的要整批写回，逐端提交会在第一端换页。
    const updates = picking ? [] : changed.flatMap(([input, value]) => (input.dataset.kxedRangePart !== undefined && input.dataset.livecellModel ? [{ path: input.dataset.livecellModel, value }] : []))
    if (updates.length > 0) void kxed?.request.batch({ updates, calls: [] }).catch(() => {})
  }
}
