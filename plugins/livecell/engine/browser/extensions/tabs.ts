import type { KxedPlugin } from './hooks'

const STEPS: Record<string, [number, number]> = { ArrowRight: [1, 0], ArrowLeft: [-1, 0], ArrowDown: [0, 1], ArrowUp: [0, -1] }
const LIST = '[data-livecell-tabs]'
const TAB = '[role=tab]'
const INK = '.kxed-tab-ink'

function vertical(list: Element): boolean {
  return list.getAttribute('aria-orientation') === 'vertical'
}

function tabsOf(list: Element): HTMLElement[] {
  return Array.from(list.querySelectorAll<HTMLElement>(TAB))
}

export function selectedTab(list: Element): HTMLElement | null {
  return tabsOf(list).find((tab) => tab.getAttribute('aria-selected') === 'true') ?? null
}

// 偏移相对 tablist 的滚动原点，页签条横向滚动时 ink 随内容一起滚动。
export function inkMetrics(list: Element, tab: Element): { offset: number; length: number } {
  const listBox = list.getBoundingClientRect()
  const tabBox = tab.getBoundingClientRect()
  if (vertical(list)) return { offset: tabBox.top - listBox.top + list.scrollTop, length: tabBox.height }
  return { offset: tabBox.left - listBox.left + list.scrollLeft, length: tabBox.width }
}

// ink 是 1px 宽的线段，长度写成 scale 倍数，滑动因此只过渡 transform。data-kxed-ink 出现后
// CSS 才隐藏逐个页签的底线，没有脚本时页签仍有选中线。
export function placeInk(list: HTMLElement, tab: Element | null) {
  if (!tab || !list.querySelector(INK)) return
  const { offset, length } = inkMetrics(list, tab)
  const [offsetName, lengthName] = vertical(list) ? ['--kxed-ink-top', '--kxed-ink-height'] : ['--kxed-ink-left', '--kxed-ink-width']
  list.style.setProperty(offsetName, offset + 'px')
  list.style.setProperty(lengthName, String(length))
  list.setAttribute('data-kxed-ink', '')
}

function keydown(list: HTMLElement, event: KeyboardEvent) {
  const key = event.key
  const tab = event.target instanceof Element ? event.target.closest<HTMLElement>(TAB) : null
  if (key === 'Delete') {
    if (!tab || tab.getAttribute('aria-keyshortcuts') !== 'Delete') return
    event.preventDefault()
    ;(tab.nextElementSibling as HTMLElement | null)?.click()
    return
  }
  const tabs = tabsOf(list).filter((candidate) => !candidate.hasAttribute('disabled'))
  const index = tabs.indexOf(document.activeElement as HTMLElement)
  if (index < 0) return
  const step = STEPS[key] ? STEPS[key][vertical(list) ? 1 : 0] : 0
  const target = key === 'Home' ? tabs[0] : key === 'End' ? tabs[tabs.length - 1] : step ? tabs[(index + step + tabs.length) % tabs.length] : null
  if (!target) return
  event.preventDefault()
  target.focus()
}

// Alpine 局部模式下 aria-selected 在点击之后才异步更新，点击路径因此直接量被点的页签。
function click(list: HTMLElement, event: Event) {
  const tab = event.target instanceof Element ? event.target.closest<HTMLElement>(TAB) : null
  if (tab && !tab.hasAttribute('disabled')) placeInk(list, tab)
}

// 页签列表 `data-livecell-tabs` 的键盘行为按 WAI-ARIA tabs 的手动激活：方向键与 Home/End 只移动焦点，
// Enter 与 Space 经原生 click 切换；声明了 aria-keyshortcuts="Delete" 的页签按 Delete 点击紧随其后的关闭按钮。
export const tabsPlugin: KxedPlugin = {
  name: 'kxed:tabs',
  setup(kxed) {
    let observer: ResizeObserver | null = null
    const sync = () => {
      observer?.disconnect()
      const lists = Array.from(document.querySelectorAll<HTMLElement>(LIST))
      for (const list of lists) placeInk(list, selectedTab(list))
      if (typeof ResizeObserver !== 'function') return
      // 字体加载与视口变化会改页签宽度而不改 tablist 尺寸，因此观察每个页签。
      observer = new ResizeObserver(() => {
        for (const list of lists) placeInk(list, selectedTab(list))
      })
      for (const list of lists) for (const tab of tabsOf(list)) observer.observe(tab)
    }
    const disposeDirective = kxed.directive('tabs', ['keydown', 'click'], (list, event) => {
      if (event.type === 'click') click(list, event)
      else keydown(list, event as KeyboardEvent)
    })
    // morph 按服务端 HTML 改回 tablist 的属性，写在上面的 ink 变量要重算。
    const disposeMorph = kxed.hook('morph.updated', sync)
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', sync, { once: true })
    else sync()
    return () => {
      disposeDirective()
      disposeMorph()
      document.removeEventListener('DOMContentLoaded', sync)
      observer?.disconnect()
    }
  },
}
