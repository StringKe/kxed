import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const styles = ['tokens', 'tokens-components', 'livecell', 'components', 'layouts', 'surface', 'buttons', 'tables', 'table-view', 'widget', 'app-switcher', 'block', 'table', 'stat'].map((name) => readFileSync(ASSETS + name + '.css', 'utf8')).join('\n')
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

async function measure(body: string, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, body, { runtime: false, head: `<style>${styles}</style>` })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

it('固定列数仪表盘跨断点缩放时，卡片实际跨度不超过当前列数', async () => {
  const grids: string[] = []
  for (const columns of [
    [1, 2, 3, 4],
    [2, 2, 3, 3],
    [4, 3, 2, 1],
  ]) {
    const style = columns.map((count, tier) => `--kxed-widgets-cols${['', '-sm', '-md', '-lg'][tier]}:${count}`).join(';')
    for (const span of [1, 2, 3, 4, 5]) {
      grids.push(`<div class="kxed-widgets" data-kxed-columns="true" data-cols="${columns.join(',')}" style="${style}">
        <section class="kxed-widget" data-span="${span}" style="--kxed-widget-span:${span}">A</section></div>`)
    }
  }
  await measure(grids.join(''), async (page) => {
    for (const width of [1280, 1200, 1199, 1024, 992, 991, 768, 767, 390, 1200]) {
      await page.setViewportSize({ width, height: 800 })
      const boxes = await page.$$eval('.kxed-widgets', (grids) =>
        grids.map((grid) => {
          const item = window.element(':scope > *', grid)
          const style = getComputedStyle(grid)
          return { columns: window.defined(grid.dataset.cols).split(',').map(Number), tracks: style.gridTemplateColumns.split(' ').length, gap: parseFloat(style.columnGap), width: grid.getBoundingClientRect().width, span: Number(item.dataset.span), item: item.getBoundingClientRect().width }
        }),
      )
      const tier = [768, 992, 1200].filter((min) => width >= min).length
      for (const box of boxes) {
        const count = box.columns[tier]
        const expected = ((box.width + box.gap) * Math.min(box.span, count)) / count - box.gap
        const label = JSON.stringify({ width, count, expected, box })
        expect(box.tracks, label).toBe(count)
        expect(Math.abs(box.item - expected) < 1, label).toBeTruthy()
      }
    }
  })
})

it('应用切换面板和仪表盘在同一宽度结束窄屏布局', async () => {
  const body = `<div class="kxed-fly"><div class="kxed-fly-app-switcher-panel"></div>
    <div class="kxed-widgets" data-kxed-columns="true"
      style="--kxed-widgets-cols:1;--kxed-widgets-cols-sm:2;--kxed-widgets-cols-md:3;--kxed-widgets-cols-lg:4"></div></div>`
  await measure(body, async (page) => {
    const actual = []
    for (const width of [767, 768, 769, 768, 767]) {
      await page.setViewportSize({ width, height: 800 })
      actual.push(await page.evaluate(() => [getComputedStyle(window.element('.kxed-fly-app-switcher-panel')).position, getComputedStyle(window.element('.kxed-widgets')).gridTemplateColumns.split(' ').length]))
    }
    expect(actual).toStrictEqual([
      ['static', 1],
      ['fixed', 2],
      ['fixed', 2],
      ['fixed', 2],
      ['static', 1],
    ])
  })
})

it('操作列随按钮增减而变宽，表格多出的宽度留给数据列', async () => {
  const cases: string[] = []
  for (const dir of ['ltr', 'rtl']) {
    for (const density of ['compact', 'default']) {
      for (const count of [1, 2, 3]) {
        const actions = '<button type="button" class="kxed-button">Open</button>'.repeat(count)
        cases.push(`<div dir="${dir}" class="kxed-table-scroll"><table data-density="${density}" class="kxed-table">
          <thead class="kxed-table-head"><tr><th class="kxed-table-header-cell">A</th><th class="kxed-table-header-cell">B</th><th class="kxed-table-header-cell kxed-table-fixed-end" data-pin="end">C</th></tr></thead>
          <tbody class="kxed-table-body"><tr class="kxed-table-row"><td class="kxed-table-cell">A</td><td class="kxed-table-cell">B</td>
          <td class="kxed-table-cell kxed-table-fixed-end" data-pin="end"><div class="kxed-table-row-actions">${actions}</div></td></tr></tbody></table></div>`)
      }
    }
  }
  await measure(cases.join(''), async (page) => {
    const initial = new Map<string, number>()
    for (const width of [520, 930, 1220]) {
      await page.setViewportSize({ width, height: 800 })
      const boxes = await page.$$eval('.kxed-table-row-actions', (items) =>
        items.map((actions) => {
          const table = window.defined(actions.closest('table'))
          const direction = window.defined(table.parentElement).dir
          const end = direction === 'rtl' ? 'left' : 'right'
          const last = window.defined(actions.lastElementChild).getBoundingClientRect()
          const cell = window.defined(actions.parentElement)
          const gap = Math.abs(table.getBoundingClientRect()[end] - last[end])
          return { direction, density: table.dataset.density, count: actions.children.length, width: cell.getBoundingClientRect().width, gap, padding: parseFloat(getComputedStyle(cell).paddingInlineEnd) }
        }),
      )
      for (const box of boxes) {
        const key = [box.direction, box.density, box.count].join('/')
        const label = JSON.stringify({ width, box })
        if (!initial.has(key)) initial.set(key, box.width)
        expect(Math.abs(box.gap - box.padding) <= 1, label).toBeTruthy()
        expect(Math.abs(box.width - defined(initial.get(key), key)) <= 1, label).toBeTruthy()
        if (box.count > 1) expect(box.width > defined(initial.get([box.direction, box.density, box.count - 1].join('/')), '少一个按钮时的列宽'), label).toBeTruthy()
      }
    }
  })
})

it('部件外壳画不画灰底，表格都保留自己的圆角外框，灰底只有一层', async () => {
  const widgets: string[] = []
  for (const bare of [true, false]) {
    for (const rows of [1, 2, 5]) {
      const row = '<tr class="kxed-table-row"><td class="kxed-table-cell">A</td><td class="kxed-table-cell">B</td></tr>'
      widgets.push(`<section class="kxed-widget" ${bare ? 'data-kxed-bare="true"' : ''}>
        <div class="kxed-widget-body"><div class="kxed-table-wrap"><div class="kxed-table-block"><div class="kxed-table-panel"><div class="kxed-table-scroll">
        <table class="kxed-table"><thead class="kxed-table-head"><tr><th class="kxed-table-header-cell">A</th><th class="kxed-table-header-cell">B</th></tr></thead><tbody class="kxed-table-body">${row.repeat(rows)}</tbody></table>
        </div></div></div></div></div></section>`)
    }
  }
  await measure(`<div class="kxed-fly">${widgets.join('')}</div>`, async (page) => {
    for (const theme of ['light', 'dark']) {
      await page.evaluate((value) => {
        document.documentElement.dataset.kxedTheme = value
      }, theme)
      const metrics = await page.$$eval('.kxed-widget', (widgets) =>
        widgets.map((widget) => {
          const style = getComputedStyle(window.element('.kxed-table-panel', widget))
          const grays = [widget, window.element('.kxed-table-block', widget)].filter((el) => getComputedStyle(el).backgroundColor !== 'rgba(0, 0, 0, 0)').map((el) => el.classList[0])
          return { bare: widget.hasAttribute('data-kxed-bare'), grays, inner: parseFloat(style.borderTopWidth), radius: parseFloat(style.borderTopLeftRadius), background: style.backgroundColor }
        }),
      )
      for (const box of metrics) {
        expect(box.grays, JSON.stringify({ theme, box })).toStrictEqual([box.bare ? 'kxed-table-block' : 'kxed-widget'])
        expect(box.inner > 0 && box.radius > 0 && box.background !== 'rgba(0, 0, 0, 0)', JSON.stringify({ theme, box })).toBeTruthy()
      }
    }
  })
})
