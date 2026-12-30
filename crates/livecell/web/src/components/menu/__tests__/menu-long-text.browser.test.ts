import { expect, it } from 'vite-plus/test'
import { styles } from '#tests/real-browser'
import { useBrowser } from '#tests/within'

const within = useBrowser()

const HEAD = '<style>*{box-sizing:border-box}</style>' + styles('buttons.css', 'menu.css', 'tree.css', 'account-menus.css')
const TOKEN = 'averyverylong'.repeat(12)
const WORDS = 'Review pending approvals from every workspace '.repeat(4)
const badge = '<span class="kxed-action-badge kxed-color-danger">128</span>'
const anchor = (panel: string) => `<div style="position: relative; width: 800px; height: 400px">${panel}</div>`

it.each([
  ['菜单', (text: string) => `<div class="kxed-menu-panel" data-placement="bottom-start"><div class="kxed-menu-row"><button type="button" id="item" class="kxed-button kxed-menu-item" role="menuitem">${text}${badge}</button></div></div>`],
  ['账户菜单', (text: string) => `<div class="kxed-user-menu-panel"><div class="kxed-user-menu-items"><button type="button" id="item" class="kxed-button" role="menuitem">${text}${badge}</button></div></div>`],
])('%s里带计数徽章的项文字超长时折行，徽章完整可见', async (_name, panel) => {
  for (const text of [TOKEN, WORDS, 'Inbox']) {
    await within(
      anchor(panel(text)),
      async (page) => {
        const shown = await page.evaluate(() => {
          const item = window.element('#item')
          const count = window.element('.kxed-action-badge')
          const outer = item.getBoundingClientRect()
          const inside = (box: DOMRect) => box.left >= outer.left && box.right <= outer.right && box.top >= outer.top && box.bottom <= outer.bottom
          const range = document.createRange()
          range.selectNodeContents(window.defined(item.firstChild))
          const lines = Array.from(range.getClientRects())
          return { badge: inside(count.getBoundingClientRect()), badgeLines: count.getClientRects().length, cut: count.scrollWidth > count.clientWidth, text: lines.every(inside), wraps: lines.length > 1, overlaps: lines.some((line) => line.right > count.getBoundingClientRect().left) }
        })
        expect(shown, text).toStrictEqual({ badge: true, badgeLines: 1, cut: false, text: true, wraps: text !== 'Inbox', overlaps: false })
      },
      { head: HEAD, viewport: { width: 1000, height: 800 } },
    )
  }
})

it.each([
  ['没有空格', TOKEN],
  ['按词', WORDS],
])('树节点移动菜单里的禁用原因很长时在面板内折行，方向名仍按词折：%s', async (_name, reason) => {
  await within(
    anchor(`<div class="kxed-menu-panel" data-placement="bottom-start"><div class="kxed-menu-row"><button type="button" class="kxed-menu-item" role="menuitem" disabled><span class="kxed-menu-label">Move upwards</span> <span class="kxed-tree-move-reason">${reason}</span></button></div></div>`),
    async (page) => {
      const shown = await page.evaluate(() => {
        const panel = window.element('.kxed-menu-panel')
        const label = window.element('.kxed-menu-label')
        const text = window.element('.kxed-tree-move-reason')
        const range = document.createRange()
        range.selectNodeContents(label)
        const words = Array.from(range.getClientRects())
        const start = text.getBoundingClientRect().left
        return { overflows: panel.scrollWidth > panel.clientWidth, reasonInside: text.getBoundingClientRect().right <= panel.getBoundingClientRect().right, labelLines: words.length, overlaps: words.some((line) => line.right > start) }
      })
      expect(shown).toStrictEqual({ overflows: false, reasonInside: true, labelLines: 2, overlaps: false })
    },
    { head: HEAD, viewport: { width: 1000, height: 800 } },
  )
})
