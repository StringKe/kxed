import type { Jodit } from './loader'

const BUTTON = 'button.jodit-toolbar-button__button'

// 工具栏只占一个 Tab 停靠点。方向键与 Home、End 由 Jodit 移动焦点，这里只维护哪个按钮在 Tab 顺序里。
export function roveToolbar(jodit: Jodit) {
  // 应用要求每个按钮都进 Tab 顺序时照它的。
  if (jodit.o.allowTabNavigation) return
  const container: HTMLElement = jodit.toolbar.container
  let current: HTMLButtonElement | null = null
  const apply = () => {
    const buttons = Array.from(container.querySelectorAll<HTMLButtonElement>(BUTTON))
    if (!current || current.disabled || !buttons.includes(current)) current = buttons.find((button) => !button.disabled) ?? null
    for (const button of buttons) {
      const index = button === current ? '0' : '-1'
      if (button.getAttribute('tabindex') !== index) button.setAttribute('tabindex', index)
    }
  }
  // Jodit 随选区与历史启停按钮、重建工具栏，停靠点跟着挪。
  const observer = new MutationObserver(apply)
  observer.observe(container, { subtree: true, childList: true, attributeFilter: ['disabled', 'tabindex'] })
  container.addEventListener('focusin', (event) => {
    const button = (event.target as Element).closest<HTMLButtonElement>(BUTTON)
    if (!button) return
    current = button
    apply()
  })
  jodit.e.on('beforeDestruct', () => observer.disconnect())
  apply()
}
