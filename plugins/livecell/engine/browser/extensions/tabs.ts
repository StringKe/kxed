import type { KxedPlugin } from './hooks'

const STEPS: Record<string, [number, number]> = { ArrowRight: [1, 0], ArrowLeft: [-1, 0], ArrowDown: [0, 1], ArrowUp: [0, -1] }

// 页签列表 `data-livecell-tabs` 的键盘行为，按 WAI-ARIA tabs 的手动激活：方向键与 Home/End 只移动焦点，
// Enter 与 Space 经原生 click 切换；声明了 aria-keyshortcuts="Delete" 的页签按 Delete 点击紧随其后的关闭按钮。
export const tabsPlugin: KxedPlugin = {
  name: 'kxed:tabs',
  setup(kxed) {
    return kxed.directive('tabs', ['keydown'], (list, event) => {
      const key = (event as KeyboardEvent).key
      const tab = event.target instanceof Element ? event.target.closest<HTMLElement>('[role=tab]') : null
      if (key === 'Delete') {
        if (!tab || tab.getAttribute('aria-keyshortcuts') !== 'Delete') return
        event.preventDefault()
        ;(tab.nextElementSibling as HTMLElement | null)?.click()
        return
      }
      const tabs = Array.from(list.querySelectorAll<HTMLElement>('[role=tab]:not([disabled])'))
      const index = tabs.indexOf(document.activeElement as HTMLElement)
      if (index < 0) return
      const vertical = list.getAttribute('aria-orientation') === 'vertical'
      const step = STEPS[key] ? STEPS[key][vertical ? 1 : 0] : 0
      const target = key === 'Home' ? tabs[0] : key === 'End' ? tabs[tabs.length - 1] : step ? tabs[(index + step + tabs.length) % tabs.length] : null
      if (!target) return
      event.preventDefault()
      target.focus()
    })
  },
}
