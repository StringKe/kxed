import { stepIndex } from '#runtime/dom/roving'
import type { KxedPlugin } from '#runtime/behavior/contract'
import { MENU_PART } from './contract'

// Menu 的同层焦点漫游，按 WAI-ARIA menu pattern。开合、子菜单进出与 Escape 由 kxedMenu 与 kxedSubmenu 组件处理，这里只在已打开的一层菜单里移动焦点，不持有任何菜单状态。
const ITEM = '[role^="menuitem"]'
const MENU = '[role="menu"]'
export const ROOT = `[${MENU_PART.rootAttribute}]`
const NAVIGATION = ['ArrowDown', 'ArrowUp', 'Home', 'End']

function enabled(item: HTMLElement): boolean {
  return !(item as HTMLButtonElement).disabled && item.getAttribute('aria-disabled') !== 'true'
}

// 只取直属本层菜单的项：分组里的项属于本层，子菜单里的项属于子菜单。
export function menuItems(menu: Element): HTMLElement[] {
  return Array.from(menu.querySelectorAll<HTMLElement>(ITEM)).filter((item) => item.closest(MENU) === menu && enabled(item))
}

// 首字母跳转：从当前项之后开始找，找到末尾再绕回开头。
export function typeaheadIndex(labels: readonly string[], current: number, key: string): number {
  const needle = key.toLowerCase()
  for (let offset = 1; offset <= labels.length; offset += 1) {
    const index = (current + offset) % labels.length
    if (labels[index].trim().toLowerCase().startsWith(needle)) return index
  }
  return -1
}

function keydown(root: HTMLElement, event: KeyboardEvent) {
  if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return
  // 点击打开的菜单焦点在面板上：方向键进入首项或末项。
  if (event.target instanceof Element && event.target.matches(MENU) && event.target.closest(ROOT) === root && NAVIGATION.includes(event.key)) {
    const items = menuItems(event.target)
    const edge = event.key === 'ArrowDown' || event.key === 'Home' ? items[0] : items[items.length - 1]
    if (edge) {
      event.preventDefault()
      edge.focus()
    }
    return
  }
  const item = event.target instanceof Element ? event.target.closest<HTMLElement>(ITEM) : null
  // 焦点在菜单项里的确认弹窗或输入框上时，按键留给它们。
  if (!item || item !== event.target) return
  const menu = item.closest<HTMLElement>(MENU)
  if (!menu || menu.closest(ROOT) !== root) return
  const items = menuItems(menu)
  const current = items.indexOf(item)
  const key = event.key
  if (NAVIGATION.includes(key)) {
    const next = stepIndex(current, items.length, key)
    if (next < 0) return
    event.preventDefault()
    items[next].focus()
    return
  }
  // 按钮的 Space 由浏览器转成 click，链接没有这层转换。
  if (key === ' ') {
    if (item.tagName === 'BUTTON') return
    event.preventDefault()
    item.click()
    return
  }
  if (key.length !== 1) return
  const next = typeaheadIndex(
    items.map((entry) => entry.textContent || ''),
    current,
    key,
  )
  if (next < 0) return
  event.preventDefault()
  items[next].focus()
}

export const menuPlugin: KxedPlugin = {
  name: 'kxed:menu',
  setup(kxed) {
    return kxed.directive('menu', ['keydown'], (root, event) => keydown(root, event as KeyboardEvent))
  },
}
