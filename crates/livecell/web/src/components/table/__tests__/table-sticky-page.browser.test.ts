import { readFileSync } from 'node:fs'
import type { Browser, Page, ViewportSize } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (name: string) => readFileSync(ASSETS + name + '.css', 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'components', 'surface', 'buttons', 'panel', 'tables', 'table-view', 'table-stack', 'fly-table-ux']
const DESKTOP = { width: 1440, height: 900 }
const PHONE = { width: 390, height: 844 }
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// Panel 顶栏下的宽表：横向滚动区，首列 fixed_start()，末列 fixed_actions()。首列在 DOM 最前，交汇格要靠层级压住滑过的表头格与表体固定格。
// panel: false 去掉 Panel 外壳；limit: 模拟 max_height，表头在自己的滚动区里吸顶（data-sticky-head）；groups: 双行表头，中间各列上方多一行列分组。
function panelPage({ sticky = true, offset = '', stack = false, panel = true, limit = false, groups = false } = {}) {
  const start = 'kxed-table-fixed-start kxed-table-fixed-start-edge" data-pin="start'
  const pin = 'kxed-table-fixed-end kxed-table-fixed-end-edge" data-pin="end'
  const head = Array.from({ length: 8 }, (_, i) => `<th class="kxed-table-header-cell" style="min-width:14rem"><button type="button" class="kxed-table-sort">Col ${i}</button></th>`).join('')
  const tall = groups ? ' rowspan="2"' : ''
  const middle = groups ? '<th class="kxed-table-header-cell kxed-table-column-group" id="group" colspan="8">Group</th>' : head
  const cells = (r: number) => Array.from({ length: 8 }, (_, i) => `<td class="kxed-table-cell">r${r} c${i}</td>`).join('')
  const rows = Array.from({ length: 80 }, (_, r) => `<tr class="kxed-table-row"><td class="kxed-table-cell ${start}">#${r}</td>${cells(r)}<td class="kxed-table-cell ${pin}">Edit</td></tr>`).join('')
  const flags = `${limit ? ' data-sticky-head' : sticky ? ' data-sticky-page' : ''}${stack ? ' data-stack="narrow"' : ''}${offset ? ` style="--kxed-table-sticky-top:${offset}"` : ''}`
  const table = `<table class="kxed-table"${flags}><thead class="kxed-table-head"><tr class="kxed-table-row"><th class="kxed-table-header-cell ${start}" id="key"${tall}>Key<span class="kxed-col-resize-handle" id="resize" data-kxed-col-resize="key"></span></th>${middle}<th class="kxed-table-header-cell ${pin}" id="ops"${tall}>Actions</th></tr>${groups ? `<tr class="kxed-table-row" id="second">${head}</tr>` : ''}</thead><tbody class="kxed-table-body">${rows}</tbody></table>`
  const wrap = `<div class="kxed-table-wrap"><div class="kxed-table-scroll" data-overflow="auto" tabindex="0"${limit ? ' style="max-height:400px"' : ''}>${table}</div></div>`
  if (!panel) return `<header id="topbar">Top</header>${wrap}`
  return `<div class="kxed-panel"><aside class="kxed-panel-sidebar"></aside><div class="kxed-panel-main"><header class="kxed-panel-topbar" id="topbar">Top</header>${wrap}</div></div>`
}

async function open(viewport: ViewportSize, options?: Parameters<typeof panelPage>[0]) {
  return openPage(browser, panelPage(options), { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport })
}

const firstHeadCell = (page: Page) => page.locator('.kxed-table-head th').first()

const VIEWPORTS: [string, ViewportSize][] = [['desktop', DESKTOP], ['phone', PHONE], ...[792, 855, 1024, 1240, 1440, 1700].map((width): [string, ViewportSize] => [`${width}px`, { width, height: 860 }])]
for (const [name, viewport] of VIEWPORTS) {
  it(`sticky_header 的表头在横向滚动区里也随页面滚动吸在顶栏下沿（${name}）`, async () => {
    const opened = await open(viewport)
    try {
      const { page } = opened
      expect(await page.locator('.kxed-table-scroll').evaluate((el) => el.scrollWidth > el.clientWidth), '表格应当横向溢出').toBeTruthy()
      await page.evaluate(() => window.scrollTo(0, 1200))
      const topbar = await page.locator('#topbar').evaluate((el) => el.getBoundingClientRect().bottom)
      const top = await firstHeadCell(page).evaluate((el) => el.getBoundingClientRect().top)
      expect(topbar > 0, `顶栏应当吸顶：${topbar}`).toBeTruthy()
      expect(Math.round(top)).toBe(Math.round(topbar))
      // 顶栏压在表头之上：顶栏中点命中顶栏而不是表头格。
      const hit = await page.evaluate(() => {
        const bar = window.element('#topbar').getBoundingClientRect()
        return document.elementFromPoint(bar.left + bar.width / 2, bar.top + bar.height / 2)?.closest('#topbar') !== null
      })
      expect(hit, '顶栏应当盖住表头').toBeTruthy()
    } finally {
      await opened.close()
    }
  })
}

it('sticky_header_offset 改写吸顶距离', async () => {
  const opened = await open(DESKTOP, { offset: '100px' })
  try {
    await opened.page.evaluate(() => window.scrollTo(0, 1200))
    expect(Math.round(await firstHeadCell(opened.page).evaluate((el) => el.getBoundingClientRect().top))).toBe(100)
  } finally {
    await opened.close()
  }
})

it('吸顶后横向滚动，表头与表体逐列对齐，固定操作列表头格压在交汇处', async () => {
  const opened = await open(DESKTOP)
  try {
    const { page } = opened
    await page.evaluate(() => window.scrollTo(0, 1200))
    await page.locator('.kxed-table-scroll').evaluate((el) => {
      el.scrollLeft = 500
    })
    const columns = await page.evaluate(() => {
      const head = [...document.querySelectorAll('.kxed-table-head th')]
      const body = [...window.element('.kxed-table-body tr').children]
      return head.map((th, i) => [th.getBoundingClientRect(), window.defined(body[i]).getBoundingClientRect()].map((r) => [Math.round(r.left), Math.round(r.width)]))
    })
    for (const [i, [head, body]] of columns.entries()) expect(head, `第 ${i} 列表头与表体错位`).toStrictEqual(body)
    const intersection = await page.evaluate(() => {
      const scroll = window.element('.kxed-table-scroll').getBoundingClientRect()
      const visible = (cell: Element) => {
        const box = cell.getBoundingClientRect()
        return [0.1, 0.5, 0.9].every((x) => document.elementFromPoint(box.left + box.width * x, box.top + box.height / 2)?.closest('th') === cell)
      }
      const key = window.element('#key')
      const ops = window.element('#ops')
      return {
        stuckLeft: Math.round(key.getBoundingClientRect().left - scroll.left),
        stuckRight: Math.round(scroll.right - ops.getBoundingClientRect().right),
        tops: [key, ops].map((cell) => Math.round(cell.getBoundingClientRect().top)),
        bar: Math.round(window.element('#topbar').getBoundingClientRect().bottom),
        visible: [visible(key), visible(ops)],
      }
    })
    expect(intersection.stuckLeft >= 0 && intersection.stuckLeft < 4, `首列应贴滚动区左缘：${intersection.stuckLeft}`).toBeTruthy()
    expect(intersection.stuckRight >= 0 && intersection.stuckRight < 24, `操作列应贴滚动区右缘：${intersection.stuckRight}`).toBeTruthy()
    expect(intersection.tops).toStrictEqual([intersection.bar, intersection.bar])
    expect(intersection.visible, '交汇处的固定列表头格被滑过的表头格或固定列单元格压住').toStrictEqual([true, true])
  } finally {
    await opened.close()
  }
})

it('Panel 外未开启 sticky_header 时横向滚动表格的表头随页面滚走', async () => {
  const opened = await open(DESKTOP, { sticky: false, panel: false })
  try {
    await opened.page.evaluate(() => window.scrollTo(0, 1200))
    expect((await firstHeadCell(opened.page).evaluate((el) => el.getBoundingClientRect().bottom)) < 0).toBeTruthy()
  } finally {
    await opened.close()
  }
})

it('Panel 里没调 sticky_header 的横向滚动加固定列表格，48rem 以上表头默认贴顶栏下沿，窄屏不吸顶', async () => {
  const opened = await open(DESKTOP, { sticky: false })
  try {
    const { page } = opened
    for (const width of [1440, 390, 767, 768, 769, 1024, 640]) {
      await page.setViewportSize({ width, height: 850 })
      for (const y of [240, 720, 1200]) {
        const { bar, top, bottom } = await page.evaluate((y) => {
          window.scrollTo(0, y)
          const cell = window.element('.kxed-table-head th').getBoundingClientRect()
          return { bar: window.element('#topbar').getBoundingClientRect().bottom, top: cell.top, bottom: cell.bottom }
        }, y)
        if (width >= 768) expect(Math.round(top), JSON.stringify({ width, y })).toBe(Math.round(bar))
        else expect(bottom < 0, JSON.stringify({ width, y, bottom })).toBeTruthy()
      }
    }
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('max_height 表格横向滚动后，固定列表头格在交汇处不被滑过的表头格盖住', async () => {
  const opened = await open(DESKTOP, { limit: true })
  try {
    const { page } = opened
    await page.locator('.kxed-table-scroll').evaluate((el) => {
      el.scrollLeft = 500
    })
    const visible = await page.evaluate(() =>
      ['key', 'ops'].map((id) => {
        const cell = window.element(`#${id}`)
        const box = cell.getBoundingClientRect()
        return [0.1, 0.5, 0.9].every((x) => document.elementFromPoint(box.left + box.width * x, box.top + box.height / 2)?.closest('th') === cell)
      }),
    )
    expect(visible).toStrictEqual([true, true])
  } finally {
    await opened.close()
  }
})

it('max_height 表格的双行表头整块吸顶：第二行接在第一行下面，固定列表头格仍压在交汇处', async () => {
  const opened = await open(DESKTOP, { limit: true, groups: true })
  try {
    const m = await opened.page.evaluate(() => {
      const scroll = window.element('.kxed-table-scroll')
      scroll.scrollTo(500, 600)
      const box = (el: Element) => el.getBoundingClientRect()
      const shows = (cell: Element, x: number, y: number) => document.elementFromPoint(box(cell).left + box(cell).width * x, box(cell).top + box(cell).height * y)?.closest('th, td') === cell
      const points = [0.1, 0.5, 0.9].flatMap((x) => [0.1, 0.5, 0.9].map((y) => [x, y] as const))
      const [key, ops, group] = [window.element('#key'), window.element('#ops'), window.element('#group')]
      const second = window.defined(window.element('#second').children[4])
      return {
        scrolled: scroll.scrollTop,
        group: Math.round(box(group).top - box(scroll).top),
        gap: Math.round(box(second).top - box(group).bottom),
        pinned: [key, ops].map((cell) => Math.round(box(cell).top - box(scroll).top)),
        covered: [key, ops].flatMap((cell) => points.filter(([x, y]) => !shows(cell, x, y)).map((point) => [cell.id, ...point])),
        second: shows(second, 0.5, 0.5),
        fills: [key, group, second].map((cell) => getComputedStyle(cell).backgroundColor),
      }
    })
    for (const fill of m.fills) expect(fill, '表头底色半透明，会透出滚过去的行').not.toMatch(/\/|rgba|transparent/)
    expect(m.scrolled).toBe(600)
    expect({ group: m.group, gap: m.gap, pinned: m.pinned }).toStrictEqual({ group: 0, gap: 0, pinned: [0, 0] })
    expect(m.covered, '固定列表头格被滑过的表头格或表体盖住').toStrictEqual([])
    expect(m.second, '第二行表头格被表体盖住').toBeTruthy()
  } finally {
    await opened.close()
  }
})

it('手机上 max_height 表格的固定列表头格随列滚动，与表体同列对齐，列宽手柄仍贴在自己的格边', async () => {
  const opened = await open(PHONE, { limit: true })
  try {
    const m = await opened.page.evaluate(() => {
      const scroll = window.element('.kxed-table-scroll')
      scroll.scrollTo(40, 600)
      const box = (el: Element) => el.getBoundingClientRect()
      const key = window.element('#key')
      return {
        top: Math.round(box(key).top - box(scroll).top),
        column: Math.round(box(key).left - box(window.element('tbody td')).left),
        handle: Math.round(box(window.element('#resize')).right - box(key).right),
      }
    })
    expect(m).toStrictEqual({ top: 0, column: 0, handle: 0 })
  } finally {
    await opened.close()
  }
})

const STACKED_CASES: [string, boolean][] = [
  ['页面里', false],
  ['max_height 滚动区里', true],
]
for (const [name, limit] of STACKED_CASES) {
  it(`窄屏堆叠成卡片时排序链接条在${name}不吸顶，宽屏照常吸顶`, async () => {
    for (const [viewport, stuck] of [
      [PHONE, false],
      [DESKTOP, true],
    ] as const) {
      const opened = await open(viewport, { stack: true, limit })
      try {
        const [head, edge] = await opened.page.evaluate((limit) => {
          const scroll = window.element('.kxed-table-scroll')
          if (limit) scroll.scrollTop = 600
          else window.scrollTo(0, 1200)
          return [window.element('.kxed-table-head').getBoundingClientRect().bottom, limit ? scroll.getBoundingClientRect().top : 0] as const
        }, limit)
        expect(head > edge, `${viewport.width}px 下表头底边 ${head}，滚动区上缘 ${edge}`).toBe(stuck)
      } finally {
        await opened.close()
      }
    }
  })
}
