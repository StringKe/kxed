import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (name: string) => readFileSync(ASSETS + name + '.css', 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'components', 'surface', 'buttons', 'panel', 'tables', 'table-view', 'overlay', 'menu', 'action-bar']
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 只有一行数据，向上弹出的浮层必然伸进表头。flags 选表头的两种吸顶写法，末列固定列的表头格层级最高。
function bulkPage(flags: string, popup: string) {
  const pin = 'kxed-table-fixed-end" data-pin="end'
  const table = `<table class="kxed-table" ${flags}><thead class="kxed-table-head"><tr class="kxed-table-row"><th class="kxed-table-header-cell">Name</th><th class="kxed-table-header-cell ${pin}">Actions</th></tr></thead><tbody class="kxed-table-body"><tr class="kxed-table-row"><td class="kxed-table-cell">a</td><td class="kxed-table-cell ${pin}">Edit</td></tr></tbody></table>`
  return `<div class="kxed-panel"><aside class="kxed-panel-sidebar"></aside><div class="kxed-panel-main"><header class="kxed-panel-topbar">Top</header>
    <div style="height: 8rem"></div>
    <div class="kxed-table-wrap"><div class="kxed-table-scroll" data-overflow="auto">${table}</div></div>
    <div class="kxed-action-bar kxed-action-bar-bottom" role="group"><div class="kxed-action-bar-actions" style="margin-inline-end: 12rem">${popup}</div></div>
  </div></div>`
}

const confirm = `<div class="kxed-overlay-anchor kxed-popconfirm"><button type="button" class="kxed-button">Stop</button>
  <div id="popup" class="kxed-overlay-panel kxed-popconfirm-panel" data-placement="top" role="alertdialog"><p class="kxed-popconfirm-title">Stop 1 item?</p><p class="kxed-popconfirm-description">Traffic no longer reaches these links.</p><div class="kxed-popconfirm-actions"><button type="button" class="kxed-button">Cancel</button></div></div></div>`
const menu = `<div class="kxed-menu"><button type="button" class="kxed-button">More</button>
  <div id="popup" class="kxed-menu-panel" role="menu" data-placement="top-end">${'<button type="button" class="kxed-menu-item" role="menuitem">Item</button>'.repeat(4)}</div></div>`

const HEADS: [string, string][] = [
  ['随页面吸顶', 'data-sticky-page'],
  ['在滚动区里吸顶', 'data-sticky-head'],
]
const POPUPS: [string, string][] = [
  ['气泡确认', confirm],
  ['更多菜单', menu],
]
for (const [head, flags] of HEADS) {
  for (const [name, popup] of POPUPS) {
    it(`批量条向上弹出的${name}盖过${head}的表头`, async () => {
      const opened = await openPage(browser, bulkPage(flags, popup), {
        runtime: false,
        head: `<style>${sheets.map(css).join('\n')}</style>`,
        // 浮动条固定在视口底部，视口要矮到向上弹出的浮层能伸进表头。
        viewport: { width: 1280, height: 340 },
      })
      try {
        const m = await opened.page.evaluate(() => {
          const panel = window.element('#popup')
          const box = panel.getBoundingClientRect()
          const headBottom = window.element('.kxed-table-head th').getBoundingClientRect().bottom
          const covered: unknown[] = []
          for (const x of [0.05, 0.25, 0.5, 0.75, 0.95]) {
            for (const y of [0.05, 0.25, 0.5, 0.75, 0.95]) {
              const hit = document.elementFromPoint(box.left + box.width * x, box.top + box.height * y)
              if (!panel.contains(hit)) covered.push([x, y, hit?.className])
            }
          }
          return { top: box.top, headBottom, covered }
        })
        expect(m.top < m.headBottom, `浮层应伸进表头区域 ${JSON.stringify(m)}`).toBeTruthy()
        expect(m.covered, '浮层被别的元素盖住').toStrictEqual([])
      } finally {
        await opened.close()
      }
    })
  }
}
