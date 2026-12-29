import { stepIndex } from '#runtime/dom/roving'
import type { KxedPlugin } from '#runtime/behavior/contract'

const HEADER = '.kxed-collapse-header'
const KEYS = ['ArrowDown', 'ArrowUp', 'Home', 'End']

// 对齐 Mantine AccordionControl：上下方向键在同一折叠组的标题之间移动并循环，Home 与 End 跳首尾，跳过禁用项；嵌套组的标题各归各组。
function keydown(event: KeyboardEvent) {
  const header = event.target
  if (!KEYS.includes(event.key) || !(header instanceof HTMLElement) || !header.matches(HEADER)) return
  const group = header.closest('.kxed-collapse')
  if (!group) return
  const headers = Array.from(group.querySelectorAll<HTMLElement>(HEADER)).filter((candidate) => candidate.closest('.kxed-collapse') === group && candidate.getAttribute('aria-disabled') !== 'true')
  event.preventDefault()
  event.stopPropagation()
  headers[stepIndex(headers.indexOf(header), headers.length, event.key)]?.focus()
}

export const collapsePlugin: KxedPlugin = {
  name: 'kxed:collapse',
  setup() {
    const lifetime = new AbortController()
    document.addEventListener('keydown', keydown, { signal: lifetime.signal })
    return () => lifetime.abort()
  },
}
