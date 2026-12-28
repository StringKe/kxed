import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (name) => readFileSync(ASSETS + name + '.css', 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'components', 'surface', 'buttons', 'panel', 'tables', 'table-view', 'table-stack']
const DESKTOP = { width: 1440, height: 900 }
const PHONE = { width: 390, height: 844 }
let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// Panel 顶栏下的宽表：横向滚动区，首列 fixed_start()，末列 fixed_actions()。首列在 DOM 最前，交汇格要靠层级压住滑过的表头格与表体固定格。
// panel: false 去掉 Panel 外壳；limit: 模拟 max_height，表头格在自己的滚动区里吸顶（data-sticky-head）。
function panelPage({ sticky = true, offset = '', stack = false, panel = true, limit = false } = {}) {
  const start = 'kxed-table-fixed-start kxed-table-fixed-start-edge" data-pin="start'
  const pin = 'kxed-table-fixed-end kxed-table-fixed-end-edge" data-pin="end'
  const head = Array.from({ length: 8 }, (_, i) => `<th class="kxed-table-header-cell" style="min-width:14rem">Col ${i}</th>`).join('')
  const cells = (r) => Array.from({ length: 8 }, (_, i) => `<td class="kxed-table-cell">r${r} c${i}</td>`).join('')
  const rows = Array.from({ length: 80 }, (_, r) => `<tr class="kxed-table-row"><td class="kxed-table-cell ${start}">#${r}</td>${cells(r)}<td class="kxed-table-cell ${pin}">Edit</td></tr>`).join('')
  const flags = `${limit ? ' data-sticky-head' : sticky ? ' data-sticky-page' : ''}${stack ? ' data-stack="narrow"' : ''}${offset ? ` style="--kxed-table-sticky-top:${offset}"` : ''}`
  const table = `<table class="kxed-table"${flags}><thead class="kxed-table-head"><tr class="kxed-table-row"><th class="kxed-table-header-cell ${start}" id="key">Key</th>${head}<th class="kxed-table-header-cell ${pin}" id="ops">Actions</th></tr></thead><tbody class="kxed-table-body">${rows}</tbody></table>`
  const wrap = `<div class="kxed-table-wrap"><div class="kxed-table-scroll" data-overflow="auto" tabindex="0"${limit ? ' style="max-height:400px"' : ''}>${table}</div></div>`
  if (!panel) return `<header id="topbar">Top</header>${wrap}`
  return `<div class="kxed-panel"><aside class="kxed-panel-sidebar"></aside><div class="kxed-panel-main"><header class="kxed-panel-topbar" id="topbar">Top</header>${wrap}</div></div>`
}

async function open(viewport, options) {
  return openPage(browser, panelPage(options), { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport })
}

const firstHeadCell = (page) => page.locator('.kxed-table-head th').first()

for (const [name, viewport] of /** @type {Array<[string, object]>} */ ([['desktop', DESKTOP], ['phone', PHONE], ...[792, 855, 1024, 1240, 1440, 1700].map((width) => [`${width}px`, { width, height: 860 }])])) {
  test(`sticky_header 的表头在横向滚动区里也随页面滚动吸在顶栏下沿（${name}）`, async () => {
    const opened = await open(viewport)
    try {
      const { page } = opened
      assert.ok(await page.locator('.kxed-table-scroll').evaluate((el) => el.scrollWidth > el.clientWidth), '表格应当横向溢出')
      await page.evaluate(() => window.scrollTo(0, 1200))
      const topbar = await page.locator('#topbar').evaluate((el) => el.getBoundingClientRect().bottom)
      const top = await firstHeadCell(page).evaluate((el) => el.getBoundingClientRect().top)
      assert.ok(topbar > 0, `顶栏应当吸顶：${topbar}`)
      assert.equal(Math.round(top), Math.round(topbar))
      // 顶栏压在表头之上：顶栏中点命中顶栏而不是表头格。
      const hit = await page.evaluate(() => {
        const bar = document.getElementById('topbar').getBoundingClientRect()
        return document.elementFromPoint(bar.left + bar.width / 2, bar.top + bar.height / 2)?.closest('#topbar') !== null
      })
      assert.ok(hit, '顶栏应当盖住表头')
    } finally {
      await opened.close()
    }
  })
}

test('sticky_header_offset 改写吸顶距离', async () => {
  const opened = await open(DESKTOP, { offset: '100px' })
  try {
    await opened.page.evaluate(() => window.scrollTo(0, 1200))
    assert.equal(Math.round(await firstHeadCell(opened.page).evaluate((el) => el.getBoundingClientRect().top)), 100)
  } finally {
    await opened.close()
  }
})

test('吸顶后横向滚动，表头与表体逐列对齐，固定操作列表头格压在交汇处', async () => {
  const opened = await open(DESKTOP)
  try {
    const { page } = opened
    await page.evaluate(() => window.scrollTo(0, 1200))
    await page.locator('.kxed-table-scroll').evaluate((el) => {
      el.scrollLeft = 500
    })
    const columns = await page.evaluate(() => {
      const head = [...document.querySelectorAll('.kxed-table-head th')]
      const body = [...document.querySelector('.kxed-table-body tr').children]
      return head.map((th, i) => [th.getBoundingClientRect(), body[i].getBoundingClientRect()].map((r) => [Math.round(r.left), Math.round(r.width)]))
    })
    for (const [i, [head, body]] of columns.entries()) assert.deepEqual(head, body, `第 ${i} 列表头与表体错位`)
    const intersection = await page.evaluate(() => {
      const scroll = document.querySelector('.kxed-table-scroll').getBoundingClientRect()
      const visible = (cell) => {
        const box = cell.getBoundingClientRect()
        return [0.1, 0.5, 0.9].every((x) => document.elementFromPoint(box.left + box.width * x, box.top + box.height / 2)?.closest('th') === cell)
      }
      const key = document.getElementById('key')
      const ops = document.getElementById('ops')
      return {
        stuckLeft: Math.round(key.getBoundingClientRect().left - scroll.left),
        stuckRight: Math.round(scroll.right - ops.getBoundingClientRect().right),
        tops: [key, ops].map((cell) => Math.round(cell.getBoundingClientRect().top)),
        bar: Math.round(document.getElementById('topbar').getBoundingClientRect().bottom),
        visible: [visible(key), visible(ops)],
      }
    })
    assert.ok(intersection.stuckLeft >= 0 && intersection.stuckLeft < 4, `首列应贴滚动区左缘：${intersection.stuckLeft}`)
    assert.ok(intersection.stuckRight >= 0 && intersection.stuckRight < 24, `操作列应贴滚动区右缘：${intersection.stuckRight}`)
    assert.deepEqual(intersection.tops, [intersection.bar, intersection.bar])
    assert.deepEqual(intersection.visible, [true, true], '交汇处的固定列表头格被滑过的表头格或固定列单元格压住')
  } finally {
    await opened.close()
  }
})

test('Panel 外未开启 sticky_header 时横向滚动表格的表头随页面滚走', async () => {
  const opened = await open(DESKTOP, { sticky: false, panel: false })
  try {
    await opened.page.evaluate(() => window.scrollTo(0, 1200))
    assert.ok((await firstHeadCell(opened.page).evaluate((el) => el.getBoundingClientRect().bottom)) < 0)
  } finally {
    await opened.close()
  }
})

test('Panel 里没调 sticky_header 的横向滚动加固定列表格，48rem 以上表头默认贴顶栏下沿，窄屏不吸顶', async () => {
  const opened = await open(DESKTOP, { sticky: false })
  try {
    const { page } = opened
    for (const width of [1440, 390, 767, 768, 769, 1024, 640]) {
      await page.setViewportSize({ width, height: 850 })
      for (const y of [240, 720, 1200]) {
        const { bar, top, bottom } = await page.evaluate((y) => {
          window.scrollTo(0, y)
          const cell = document.querySelector('.kxed-table-head th').getBoundingClientRect()
          return { bar: document.getElementById('topbar').getBoundingClientRect().bottom, top: cell.top, bottom: cell.bottom }
        }, y)
        if (width >= 768) assert.equal(Math.round(top), Math.round(bar), JSON.stringify({ width, y }))
        else assert.ok(bottom < 0, JSON.stringify({ width, y, bottom }))
      }
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('max_height 表格横向滚动后，固定列表头格在交汇处不被滑过的表头格盖住', async () => {
  const opened = await open(DESKTOP, { limit: true })
  try {
    const { page } = opened
    await page.locator('.kxed-table-scroll').evaluate((el) => {
      el.scrollLeft = 500
    })
    const visible = await page.evaluate(() =>
      ['key', 'ops'].map((id) => {
        const cell = document.getElementById(id)
        const box = cell.getBoundingClientRect()
        return [0.1, 0.5, 0.9].every((x) => document.elementFromPoint(box.left + box.width * x, box.top + box.height / 2)?.closest('th') === cell)
      }),
    )
    assert.deepEqual(visible, [true, true])
  } finally {
    await opened.close()
  }
})

test('窄屏堆叠成卡片时排序链接条不吸顶，宽屏照常吸顶', async () => {
  for (const [viewport, stuck] of [
    [PHONE, false],
    [DESKTOP, true],
  ]) {
    const opened = await open(viewport, { stack: true })
    try {
      await opened.page.evaluate(() => window.scrollTo(0, 1200))
      const head = await opened.page.locator('.kxed-table-head').evaluate((el) => el.getBoundingClientRect().bottom)
      assert.equal(head > 0, stuck, `${viewport.width}px 下表头底边 ${head}`)
    } finally {
      await opened.close()
    }
  }
})
