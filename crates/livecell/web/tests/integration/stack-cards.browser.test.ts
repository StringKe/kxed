import { expect, it } from 'vite-plus/test'
import { styles } from '#tests/real-browser'
import { useBrowser } from '#tests/within'

const within = useBrowser()
const options = {
  head: styles('layouts.css', 'tables.css', 'widget.css', 'layout.css', 'table-tools.css', 'fly-table-ux.css', 'table-stack.css', 'block.css', 'table.css', 'stat.css', 'table-view.css', 'admin.css', 'buttons.css', 'filter-advanced.css'),
  viewport: { width: 390, height: 900 },
  runtime: false,
}
const AMOUNTS = ['INR 1,262,167.89', 'USDT 402.750000', 'VND 4,500,000'].map((text) => `<span class="kxed-table-summary-part">${text}</span>`).join('<span class="kxed-table-summary-separator"> / </span>')
const NUMERIC = 'data-align="end" style="text-align:end;width:var(--kxed-col-n, 160px);min-width:160px;white-space:nowrap;overflow-wrap:normal"'
const sort = (label: string) => `<a class="kxed-table-sort" href="#sort">${label}</a>`

// 与 stacked_on_narrow() 的服务端输出同形。
const table = `<div class="kxed-table-wrap"><div class="kxed-table-block"><div class="kxed-table-panel"><div class="kxed-table-scroll" data-overflow="auto"><table class="kxed-table" data-density="middle" data-stack="narrow">
  <thead class="kxed-table-head"><tr class="kxed-table-row"><th class="kxed-table-header-cell">Channel</th><th class="kxed-table-header-cell">Market</th><th class="kxed-table-header-cell" ${NUMERIC} aria-sort="none">${sort('Visits')}</th><th class="kxed-table-header-cell" data-align="end" aria-sort="none">${sort('Deposits')}</th></tr></thead>
  <tbody class="kxed-table-body"><tr class="kxed-table-row"><th scope="row" class="kxed-table-cell" data-label="Channel" data-stack-title="">Alpha</th><td class="kxed-table-cell" data-label="Market">India</td><td class="kxed-table-cell" data-label="Visits" ${NUMERIC}>391</td><td class="kxed-table-cell" data-label="Deposits" ${NUMERIC}>INR 1.00</td></tr></tbody>
  <tfoot><tr class="kxed-table-summary" id="total"><td class="kxed-table-summary-cell" data-stack-title="">Total</td><td class="kxed-table-summary-cell"></td><td class="kxed-table-summary-cell" data-label="Visits" ${NUMERIC}>391</td><td class="kxed-table-summary-cell" data-label="Deposits" id="amounts" ${NUMERIC}>${AMOUNTS}</td></tr></tfoot>
</table></div></div></div></div>`

it('窄屏卡片的合计行与记录同一种排法：标题在上、列名在左、多币种一种一行', async () => {
  await within(
    `<div class="kxed-fly">${table}</div>`,
    async (page) => {
      const read = await page.evaluate(() => {
        const cells = (selector: string) =>
          Array.from(document.querySelectorAll<HTMLElement>(`${selector} > *`))
            .filter((cell) => cell.getClientRects().length > 0)
            .map((cell) => {
              const before = getComputedStyle(cell, '::before')
              const { textAlign, fontSize } = getComputedStyle(cell)
              return { label: before.display === 'none' || before.content === 'none' ? null : [before.content, before.float, before.color, before.fontSize], textAlign, fontSize }
            })
        const box = (selector: string) => {
          const { left, right, height } = window.element(selector).getBoundingClientRect()
          return { left, right, height }
        }
        const parts = Array.from(document.querySelectorAll('#amounts > .kxed-table-summary-part'), (part) => {
          const range = document.createRange()
          range.selectNodeContents(part)
          return range.getBoundingClientRect()
        })
        const scroll = window.element('.kxed-table-scroll')
        return { row: cells('tbody tr'), total: cells('#total'), rowBox: box('tbody tr'), totalBox: box('#total'), parts: parts.map(({ top, right }) => ({ top, right })), overflow: scroll.scrollWidth - scroll.clientWidth }
      })
      // 合计行没有「Market」的值，这一项不出现；其余与记录逐项相同。
      expect(read.total).toStrictEqual(read.row.filter((cell) => cell.label?.[0] !== '"Market"'))
      expect(read.total.map((cell) => cell.label?.[0])).toStrictEqual([undefined, '"Visits"', '"Deposits"'])
      expect([read.totalBox.left, read.totalBox.right]).toStrictEqual([read.rowBox.left, read.rowBox.right])
      expect(new Set(read.parts.map((part) => part.top)).size).toBe(3)
      for (const part of read.parts) expect(Math.abs(part.right - (read.totalBox.right - 17))).toBeLessThan(1)
      expect(read.overflow).toBe(0)
    },
    options,
  )
})

it('窄屏卡片上方只留排序入口，画成按钮并一直显示箭头', async () => {
  await within(
    `<div class="kxed-fly">${table}</div>`,
    async (page) => {
      const read = await page.evaluate(() => {
        const heads = Array.from(document.querySelectorAll<HTMLElement>('thead th')).filter((cell) => cell.getClientRects().length > 0)
        return {
          labels: heads.map((cell) => cell.textContent),
          hugged: heads.every((cell) => cell.getBoundingClientRect().width - window.element('.kxed-table-sort', cell).getBoundingClientRect().width < 1),
          sorts: Array.from(document.querySelectorAll<HTMLElement>('.kxed-table-sort'), (link) => {
            const style = getComputedStyle(link)
            return { border: style.borderTopWidth, height: link.getBoundingClientRect().height, arrow: getComputedStyle(link, '::after').opacity }
          }),
        }
      })
      expect(read.labels).toStrictEqual(['Visits', 'Deposits'])
      expect(read.hugged, '列宽不撑开排序键').toBe(true)
      for (const link of read.sorts) expect(link).toStrictEqual({ border: '1px', height: 36, arrow: '1' })
    },
    options,
  )
})

it('窄屏卡片的标题排在最上面，焦点顺序跟着画面；没有操作的行不留空行', async () => {
  const row = (id: string, actions: string) =>
    `<tr class="kxed-table-row" id="${id}"><td class="kxed-table-cell" data-label="Time"><a href="#time">10:00</a></td><th scope="row" class="kxed-table-cell" data-label="Event" data-stack-title=""><a href="#event">Login</a></th><td class="kxed-table-cell"><div class="kxed-table-row-actions">${actions}</div></td></tr>`
  await within(
    `<div class="kxed-fly"><table class="kxed-table" data-density="middle" data-stack="narrow"><tbody class="kxed-table-body">${row('bare', '<!--a--><!--/a-->')}${row('acted', '<button class="kxed-button">Edit</button>')}</tbody></table></div>`,
    async (page) => {
      const top = (selector: string) => page.locator(selector).evaluate((node) => node.getBoundingClientRect().top)
      expect(await top('#bare [data-stack-title]')).toBeLessThan(await top('#bare [data-label="Time"]'))
      await page.keyboard.press('Tab')
      expect(await page.evaluate(() => document.activeElement?.getAttribute('href'))).toBe('#event')
      expect(await page.locator('#bare > :last-child').isVisible()).toBe(false)
      expect(await page.locator('#acted > :last-child').isVisible()).toBe(true)
    },
    options,
  )
})

it('手机上搜索框与图标「筛选」键占满一行，其余操作另起一行，占位文字放得下', async () => {
  const button = (label: string) => `<button class="kxed-button">${label}</button>`
  const toolbar = `<div class="kxed-table-wrap"><div class="kxed-table-block"><div class="kxed-table-toolbar"><h2 class="kxed-table-heading">All logs</h2><div class="kxed-table-toolbar-search"><span class="kxed-table-search-wrap"><input class="kxed-table-search" type="search"></span></div><div class="kxed-table-toolbar-options">${button('Refresh')}</div><div class="kxed-table-toolbar-filters"><div class="kxed-bar-filter"><div class="kxed-bar-filter-actions"><button class="kxed-button kxed-button-default kxed-bar-filter-advanced-trigger"><svg width="16" height="16" viewBox="0 0 24 24"></svg><span class="kxed-bar-filter-narrow">Filter</span></button></div></div></div></div></div></div>`
  await within(
    `<div class="kxed-fly">${toolbar}</div>`,
    async (page) => {
      const box = (selector: string) =>
        page.locator(selector).evaluate((node) => {
          const { top, bottom, width, height } = node.getBoundingClientRect()
          return { top, bottom, width, height }
        })
      const [bar, heading, search, options, filters] = await Promise.all(['.kxed-table-toolbar', '.kxed-table-heading', '.kxed-table-search-wrap', '.kxed-table-toolbar-options', '.kxed-bar-filter'].map(box))
      expect(heading.height).toBe(28)
      expect(filters.width).toBe(36)
      expect(search.width).toBe(bar.width - 24 - 8 - filters.width)
      expect(await page.getByRole('button', { name: 'Filter' }).count()).toBe(1)
      expect(options.top).toBeGreaterThanOrEqual(search.bottom)
      expect(filters.top).toBeLessThan(search.bottom)
    },
    options,
  )
})

it('指标卡直接放进 Grid 时，手机上多币种卡占满整行', async () => {
  const stat = (id: string, wide = '') => `<div class="kxed-stat${wide}" id="${id}"><span class="kxed-stat-label">${id}</span><span class="kxed-stat-value">1</span></div>`
  await within(
    `<div class="kxed-fly"><div class="kxed-widgets"><section class="kxed-widget" data-kxed-bare="true"><div class="kxed-widget-body"><div class="kxed-grid" style="--kxed-cols-sm:3">${stat('a')}${stat('b')}${stat('c')}${stat('d')}${stat('money', ' kxed-stat-wide')}</div></div></section></div></div>`,
    async (page) => {
      const width = (selector: string) => page.locator(selector).evaluate((node) => Math.round(node.getBoundingClientRect().width))
      expect(await width('#money')).toBe(await width('.kxed-grid'))
      expect(await width('#a')).toBeLessThan((await width('.kxed-grid')) / 2)
    },
    options,
  )
})
