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

// 额外操作区浮在标题行末端，标题行按它的实际宽度让位；量不到（所在页签隐藏）时沿用样式里的初始值。
function reserve(extra: HTMLElement) {
  if (extra.offsetWidth > 0) extra.parentElement?.style.setProperty('--kxed-collapse-extra-width', `${extra.offsetWidth}px`)
}

export const collapsePlugin: KxedPlugin = {
  name: 'kxed:collapse',
  setup(kxed) {
    const observer = typeof ResizeObserver === 'function' ? new ResizeObserver((entries) => entries.forEach((entry) => reserve(entry.target as HTMLElement))) : null
    // morph 会按服务端 HTML 抹掉条目上的变量，而宽度没变时观察器不再回调，所以每次都重写。
    const sync = () => {
      for (const extra of document.querySelectorAll<HTMLElement>('.kxed-collapse-extra')) {
        observer?.observe(extra)
        reserve(extra)
      }
    }
    const disposeMorph = kxed.hook('morph.updated', sync)
    const lifetime = new AbortController()
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', sync, { once: true, signal: lifetime.signal })
    else sync()
    document.addEventListener('keydown', keydown, { signal: lifetime.signal })
    return () => {
      disposeMorph()
      observer?.disconnect()
      lifetime.abort()
    }
  },
}
