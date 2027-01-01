import { expect, it } from 'vite-plus/test'
import { styles } from '#tests/real-browser'
import { useBrowser } from '#tests/within'

const within = useBrowser()
const options = {
  head: styles('layouts.css', 'tables.css', 'table-column.css', 'table-tools.css', 'fly-table-ux.css', 'table-stack.css', 'block.css', 'table.css', 'table-view.css', 'admin.css', 'filter-advanced.css'),
  viewport: { width: 1280, height: 700 },
  runtime: false,
}
const shell = (body: string, inside: boolean) => `<div${inside ? ' class="kxed-fly"' : ''}><div class="kxed-table-wrap"><div class="kxed-table-block">${body}</div></div></div>`
const amounts = ['INR 1,262,167.89', 'USDT 402.750000', 'VND 4,500,000']
const cell = amounts.map((text) => `<span class="kxed-money-value">${text}</span>`).join(' ')
const total = amounts.map((text) => `<span class="kxed-table-summary-part">${text}</span>`).join('<span class="kxed-table-summary-separator"> / </span>')
const money = `<table class="kxed-table" data-density="middle"><tbody><tr class="kxed-table-row"><td class="kxed-table-cell" style="text-align:end"><span class="kxed-multi-money" id="cell">${cell}</span></td></tr></tbody><tfoot><tr class="kxed-table-summary"><td class="kxed-table-summary-cell" style="text-align:end" id="total">${total}</td></tr></tfoot></table>`

for (const inside of [true, false]) {
  it(`多币种金额与合计行${inside ? '在后台外壳里一种一行' : '在外壳外仍排在一行'}`, async () => {
    await within(
      shell(money, inside),
      async (page) => {
        const lines = (selector: string) => page.locator(selector).evaluateAll((parts) => new Set(parts.map((part) => part.getBoundingClientRect().top)).size)
        expect(await lines('#cell > *')).toBe(inside ? 3 : 1)
        expect(await lines('#total > .kxed-table-summary-part')).toBe(inside ? 3 : 1)
        expect((await page.locator('#total').innerText()).includes(' / ')).toBe(!inside)
      },
      options,
    )
  })
}

it('正在排序的列名与箭头同色，能排但没排的列一直显示双箭头', async () => {
  const head = (id: string, sort: string) => `<th class="kxed-table-header-cell" aria-sort="${sort}"><a class="kxed-table-sort" id="${id}" href="#x">${id}</a></th>`
  await within(
    shell(`<table class="kxed-table" data-density="middle"><thead class="kxed-table-head"><tr class="kxed-table-row">${head('idle', 'none')}${head('sorted', 'descending')}</tr></thead></table>`, true),
    async (page) => {
      const read = (id: string) =>
        page.locator(id).evaluate((link) => {
          const arrow = getComputedStyle(link, '::after')
          return { color: getComputedStyle(link).color, arrow: arrow.backgroundColor, opacity: arrow.opacity }
        })
      const [idle, sorted] = [await read('#idle'), await read('#sorted')]
      expect(sorted.color).toBe(sorted.arrow)
      expect(sorted.color).not.toBe(idle.color)
      expect([idle.opacity, sorted.opacity]).toStrictEqual(['1', '1'])
      expect(idle.arrow).not.toBe(sorted.arrow)
    },
    options,
  )
})

for (const density of ['middle', 'large', 'small']) {
  it(`${density} 密度的排序箭头不压字、不出表头格${density === 'small' ? '' : '，也不占列宽，右对齐的列名与数值对齐'}`, async () => {
    const table = (id: string, head: string) =>
      `<table class="kxed-table" id="${id}" data-density="${density}" style="width:auto"><thead class="kxed-table-head"><tr class="kxed-table-row"><th class="kxed-table-header-cell" data-align="end" style="text-align:end" aria-sort="none">${head}</th></tr></thead><tbody><tr class="kxed-table-row"><td class="kxed-table-cell" style="text-align:end"><span class="value">7</span></td></tr></tbody></table>`
    await within(
      shell(table('plain', '<span class="name">Registrations</span>') + table('sortable', '<a class="kxed-table-sort" href="#x"><span class="name">Registrations</span></a>'), true),
      async (page) => {
        const read = await page.evaluate(() => {
          const box = (selector: string) => window.element(selector).getBoundingClientRect()
          const arrow = getComputedStyle(window.element('#sortable .kxed-table-sort'), '::after')
          const gap = parseFloat(getComputedStyle(window.element('#sortable .kxed-table-sort')).columnGap)
          return {
            widths: [box('#plain').width, box('#sortable').width],
            name: box('#sortable .name').right,
            value: box('#sortable .value').right,
            cell: box('#sortable th').right,
            direction: getComputedStyle(window.element('#sortable .kxed-table-sort')).flexDirection,
            arrow: gap + parseFloat(arrow.width),
          }
        })
        expect(Math.abs(read.name - read.value)).toBeLessThan(1)
        if (density === 'small') {
          expect(read.direction).toBe('row-reverse')
          return
        }
        expect(Math.abs(read.widths[0] - read.widths[1])).toBeLessThan(0.1)
        expect(read.direction).toBe('row')
        expect(read.name + read.arrow).toBeLessThanOrEqual(read.cell)
        // 整个表头格仍是点击区，箭头所在的留白也算。
        const link = await page.evaluate((x) => document.elementFromPoint(x, window.element('#sortable th').getBoundingClientRect().top + 20)?.className, read.name + read.arrow / 2)
        expect(link).toBe('kxed-table-sort')
      },
      options,
    )
  })
}

it('并排图表的数据表入口贴到面板底部对齐；展开一张时各自跟在图下面', async () => {
  const chart = (id: string, height: number) =>
    `<section class="kxed-widget"><div class="kxed-widget-header"><h3 class="kxed-widget-heading">${id}</h3></div><div class="kxed-widget-body"><div class="kxed-chart" id="${id}" style="height:${height}px"></div><details class="kxed-chart-data" id="${id}-data"><summary>Data</summary><div style="height:200px"></div></details></div></section>`
  await within(
    `<div class="kxed-fly"><section class="kxed-section" data-kxed-surface="auto"><div class="kxed-section-body kxed-grid" style="grid-template-columns:1fr 1fr">${chart('short', 200)}${chart('tall', 221)}</div></section></div>`,
    async (page) => {
      const read = () =>
        page.evaluate(() => {
          const box = (id: string) => window.element(`#${id}`).getBoundingClientRect()
          return { data: [box('short-data').top, box('tall-data').top], gaps: [box('short-data').top - box('short').bottom, box('tall-data').top - box('tall').bottom], charts: [box('short').top, box('tall').top] }
        })
      const closed = await read()
      expect(closed.data[0]).toBe(closed.data[1])
      expect(closed.charts[0]).toBe(closed.charts[1])
      expect(closed.gaps).toStrictEqual([33, 12])
      await page.locator('#tall-data > summary').click()
      expect((await read()).gaps).toStrictEqual([12, 12])
    },
    { ...options, head: styles('layouts.css', 'layout.css', 'widget.css', 'chart.css', 'block.css') },
  )
})

it('空表的长列名折行，不截断', async () => {
  const names = ['Home sort weight column', 'Downstream game platform', 'Name', 'State', 'Created', 'Updated', 'Owner', 'Market', 'Currency', 'Channel']
  const heads = names.map((name) => `<th class="kxed-table-header-cell" style="white-space:nowrap;overflow-wrap:normal">${name}</th>`).join('')
  await within(
    shell(`<div style="width:900px"><table class="kxed-table" data-density="middle"><thead class="kxed-table-head"><tr class="kxed-table-row">${heads}</tr></thead><tbody><tr class="kxed-table-row" data-state="empty"><td class="kxed-table-cell" colspan="10">Empty</td></tr></tbody></table></div>`, true),
    async (page) => {
      const cut = await page.locator('th').evaluateAll((cells) => cells.filter((node) => node.scrollWidth > node.clientWidth).map((node) => node.textContent))
      expect(cut).toStrictEqual([])
    },
    options,
  )
})

it('标题下面接筛选行时，标题那一行与只有标题的标题带一样高', async () => {
  const heading = '<h2 class="kxed-table-heading">All reports</h2>'
  const filters = '<div class="kxed-table-toolbar-filters"><div class="kxed-bar-filter"><button class="kxed-button" id="filter">Filter</button></div></div>'
  await within(
    shell(`<div class="kxed-table-toolbar">${heading}${filters}</div><div class="kxed-table-panel"></div>`, true),
    async (page) => {
      const top = await page.locator('.kxed-table-block').evaluate((node) => node.getBoundingClientRect().top)
      expect((await page.locator('#filter').evaluate((node) => node.getBoundingClientRect().top)) - top).toBe(44)
    },
    options,
  )
})

it('没有标题与搜索时筛选和操作同一行；筛选多了在自己那边折行，操作留在右上角', async () => {
  const field = '<div class="kxed-field"><input class="kxed-input"></div>'
  const bar = (id: string, count: number) =>
    `<div class="kxed-table-toolbar" id="${id}"><div class="kxed-table-toolbar-filters"><div class="kxed-bar-filter"><div class="kxed-bar-filter-fields">${field.repeat(count)}</div></div></div><div class="kxed-table-toolbar-options"><button class="kxed-button">New</button></div></div>`
  await within(
    shell(bar('few', 2) + bar('many', 12), true),
    async (page) => {
      const read = (id: string) =>
        page.evaluate((id) => {
          const box = (selector: string) => window.element(`#${id} ${selector}`).getBoundingClientRect()
          const tops = Array.from(document.querySelectorAll(`#${id} .kxed-field`)).map((node) => node.getBoundingClientRect().top)
          const bar = window.element(`#${id}`)
          const end = bar.getBoundingClientRect().right - parseFloat(getComputedStyle(bar).paddingRight)
          return { rows: new Set(tops).size, offset: box('.kxed-button').top - tops[0], end: Math.round(end - box('.kxed-button').right), clear: box('.kxed-table-toolbar-filters').right <= box('.kxed-table-toolbar-options').left }
        }, id)
      const few = await read('few')
      const many = await read('many')
      expect(few).toMatchObject({ rows: 1, end: 0, clear: true })
      expect(Math.abs(few.offset)).toBeLessThanOrEqual(4)
      expect(many).toMatchObject({ end: 0, clear: true })
      expect(many.rows).toBeGreaterThan(1)
      expect(Math.abs(many.offset)).toBeLessThanOrEqual(4)
    },
    options,
  )
})

it('仪表盘筛选分几行栅格写时，行距与栅格里的字段相同', async () => {
  const row = (ids: string[]) => `<div class="kxed-grid" style="--kxed-cols:1">${ids.map((id) => `<div class="kxed-field" id="${id}"><input class="kxed-input"></div>`).join('')}</div>`
  await within(
    `<div class="kxed-fly"><section class="kxed-dashboard-filters"><div class="kxed-dashboard-filters-fields">${row(['a', 'b'])}${row(['c'])}</div></section></div>`,
    async (page) => {
      const gaps = await page.evaluate(() => {
        const box = (id: string) => window.element(`#${id}`).getBoundingClientRect()
        return [box('b').top - box('a').bottom, box('c').top - box('b').bottom]
      })
      expect(gaps[0]).toBeGreaterThan(0)
      expect(gaps[1]).toBe(gaps[0])
    },
    { ...options, head: styles('layouts.css', 'layout.css', 'widget.css') },
  )
})
