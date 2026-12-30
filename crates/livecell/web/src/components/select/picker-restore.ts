import { dispatchFieldEvents } from '#runtime/dom/field-write'

const VALUES = 'input[data-kxed-range-part],input[data-kxed-carrier]'

// 日期区间打开浮层时记下两端的值与按钮文字，返回的函数把它们写回，用于只选了起点就收起。选取途中没有提交过，不用发请求。
export function rememberRange(root: HTMLElement) {
  const inputs = Array.from(root.querySelectorAll<HTMLInputElement>(VALUES), (input) => [input, input.value] as const)
  const text = root.querySelector<HTMLElement>('.kxed-date-input-text')
  const shown = Array.from(text?.childNodes ?? [], (node) => node.cloneNode(true))
  return () => {
    const changed = inputs.filter(([input, value]) => input.value !== value)
    for (const [input, value] of changed) input.value = value
    if (changed.length > 0) text?.replaceChildren(...shown)
    // 区间两端由 date-range 指令按 input 重画；从终点发起，月历停在起点那个月。
    for (const [input] of [...inputs].reverse()) {
      if (input.dataset.kxedRangePart !== undefined) dispatchFieldEvents(input, false)
    }
    for (const [input] of changed) {
      if (input.dataset.kxedRangePart === undefined) dispatchFieldEvents(input)
    }
  }
}
