import { composing } from '../../dom/event-action'
import { roveFocus, stepIndex } from '../../dom/roving'
import type { Flags } from './tools'

// 组字期间的回车与 Esc 归输入法，用来确认或取消候选词。
export function imeOwns(event?: Event): boolean {
  if (event && composing(event)) return true
  event?.preventDefault()
  return false
}

// 事件来自一个展开着的下拉。
export function menuOpen(event: Event): boolean {
  return !composing(event) && !!(event.target as Element).closest('[data-livecell-menu]')?.querySelector('[aria-expanded="true"]')
}

// 按钮与下拉触发键；下拉里的选项由菜单自己漫游。
const controls = (host: HTMLElement) => Array.from(host.querySelectorAll<HTMLButtonElement>('[data-kxed-richtext-tool]'))

// 整条工具栏只有一个 Tab 停靠点，停在禁用的控件上就进不了工具栏。
export function placeTabStop(host: HTMLElement, off: Flags) {
  const all = controls(host)
  const enabled = all.filter((control) => !off[control.dataset.kxedRichtextTool ?? ''])
  const stop = enabled.find((control) => control.tabIndex === 0) ?? enabled[0]
  for (const control of all) control.tabIndex = control === stop ? 0 : -1
}

export function roveToolbar(host: HTMLElement, event: KeyboardEvent) {
  const target = event.target as Element
  if (target.closest('[role="menu"]')) return
  // 下拉触发键上的上下键归菜单开合，不能再漫游到相邻控件。
  if ((event.key === 'ArrowDown' || event.key === 'ArrowUp') && target.closest('[aria-haspopup]')) return
  const rtl = getComputedStyle(host).direction === 'rtl'
  const keys: Partial<Record<string, string>> = { ArrowRight: rtl ? 'ArrowUp' : 'ArrowDown', ArrowLeft: rtl ? 'ArrowDown' : 'ArrowUp', Home: 'Home', End: 'End' }
  const key = keys[event.key]
  const enabled = controls(host).filter((control) => !control.disabled)
  if (!key || enabled.length === 0) return
  event.preventDefault()
  const current = enabled.indexOf(document.activeElement as HTMLButtonElement)
  roveFocus(controls(host), enabled[stepIndex(current, enabled.length, key)])
}

// 点中的工具与下拉取值；触发键只负责开合，返回 null。
export function picked(event: Event): { name: string; value: string } | null {
  const target = event.target as Element
  const option = target.closest<HTMLElement>('[data-kxed-richtext-option]')?.dataset.kxedRichtextOption
  if (option !== undefined) {
    const [name, value] = option.split(':')
    return { name, value }
  }
  const control = target.closest<HTMLElement>('[data-kxed-richtext-tool]')
  return control && !control.hasAttribute('aria-haspopup') ? { name: control.dataset.kxedRichtextTool ?? '', value: '' } : null
}
