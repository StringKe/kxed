import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const STYLE = [
  'tokens',
  'tokens-components',
  'motion',
  'livecell',
  'input',
  'field-shell',
  'components',
  'layouts',
  'surface',
  'buttons',
  'pagination',
  'tables',
  'infolist',
  'widget',
  'widget-chrome',
  'layout',
  'table-tools',
  'fly-table-ux',
  'block',
  'table',
  'stat',
  'table-view',
  'filter-advanced',
  'admin',
  'resource',
]
  .map((name) => readFileSync(`${ASSETS}${name}.css`, 'utf8'))
  .join('\n')
const CLEAR = 'rgba(0, 0, 0, 0)'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const shell = (body: string) => `<div class="kxed-fly"><div class="kxed-resource-page-body">${body}</div></div>`

async function within(body: string, run: (page: Page) => Promise<void>, outside = '') {
  const opened = await openPage(browser, shell(body) + outside, { head: `<style>${STYLE}</style>`, viewport: { width: 1280, height: 900 }, runtime: false })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const search = '<div class="kxed-table-toolbar-search"><span class="kxed-table-search-wrap"><input class="kxed-input kxed-table-search"></span></div>'
const columns = '<div class="kxed-table-toolbar-options"><details class="kxed-table-column-toggle"><summary class="kxed-action-icon" aria-label="Columns"></summary></details></div>'
const heading = '<h2 class="kxed-table-heading">Orders</h2>'
// 与服务端输出同形：标题带、白面板、分页条都在 .kxed-table-block 里。
const table = (id: string, toolbar = '') => `<div class="kxed-table-wrap" id="${id}"><div class="kxed-table-block">
  ${toolbar && `<div class="kxed-table-toolbar">${toolbar}</div>`}
  <div class="kxed-table-panel"><div class="kxed-table-scroll"><table class="kxed-table" data-density="middle">
    <thead class="kxed-table-head"><tr><th class="kxed-table-header-cell">Name</th></tr></thead>
    <tbody class="kxed-table-body"><tr class="kxed-table-row"><td class="kxed-table-cell">A</td></tr></tbody>
    <tfoot><tr class="kxed-table-summary"><td class="kxed-table-summary-cell">Total</td></tr></tfoot>
  </table></div></div>
  <nav class="kxed-pagination kxed-table-pagination"><span class="kxed-pagination-total">1-1 of 1</span></nav>
</div></div>`
const section = (id: string, body: string) => `<section class="kxed-section" id="${id}" data-kxed-surface="auto"><div class="kxed-section-header"><h2>Details</h2></div><div class="kxed-section-body">${body}</div></section>`

const chart = (title: string, note = '') => `<section class="kxed-widget"><div class="kxed-widget-header"><h2 class="kxed-widget-heading">${title}</h2>${note && `<p class="kxed-widget-description">${note}</p>`}</div><div class="kxed-widget-body"><div style="height: 100px"></div></div></section>`
// 与 Section 放进 Widgets 的输出同形：外壳无框，灰底由分节画。
const trend = (id: string) => `<div class="kxed-widgets"><section class="kxed-widget" style="--kxed-widget-span:12" data-kxed-bare="true"><div class="kxed-widget-body"><section class="kxed-section" id="${id}" data-kxed-surface="auto">
  <div class="kxed-section-header"><div class="kxed-section-title"><span class="kxed-section-icon" aria-hidden="true"><svg></svg></span><h2>Daily trend</h2></div></div>
  <div class="kxed-section-body kxed-grid" style="--kxed-cols-md:2">${chart('People', 'Own scale')}${chart('Amount')}</div>
</section></div></section></div>`

it('外壳外的表格、指标卡与分节保持基础默认值，外壳内才用后台样式', async () => {
  const stat = (id: string) => `<div class="kxed-stat" id="${id}"><span class="kxed-stat-label">Orders</span><span class="kxed-stat-value">1</span></div>`
  const parts = (at: string) => table(`${at}-table`, heading) + stat(`${at}-stat`) + section(`${at}-section`, 'text')
  await within(
    parts('in'),
    async (page) => {
      const read = (at: string) =>
        page.evaluate((at) => {
          const style = (selector: string) => getComputedStyle(window.element(selector))
          const root = style(`#${at}-section`)
          return {
            cell: style(`#${at}-table td`).padding,
            head: style(`#${at}-table th`).backgroundColor,
            block: style(`#${at}-table .kxed-table-block`).backgroundColor,
            panel: style(`#${at}-table .kxed-table-panel`).borderTopWidth,
            stat: [style(`#${at}-stat`).display, style(`#${at}-stat`).borderTopLeftRadius],
            section: [root.backgroundColor, root.borderTopWidth, root.borderTopLeftRadius, root.padding],
            title: style(`#${at}-section h2`).fontSize,
            body: style(`#${at}-section .kxed-section-body`).borderTopWidth,
          }
        }, at)
      const white = 'rgb(255, 255, 255)'
      const gray = 'rgb(233, 236, 239)'
      expect(await read('out')).toStrictEqual({ cell: '7px 10px', head: 'rgb(248, 249, 250)', block: CLEAR, panel: '0px', stat: ['grid', '8px'], section: [white, '1px', '8px', '24px'], title: '16px', body: '0px' })
      expect(await read('in')).toStrictEqual({ cell: '8px 16px', head: white, block: gray, panel: '1px', stat: ['flex', '12px'], section: [gray, '0px', '12px', '0px 4px'], title: '14px', body: '1px' })
    },
    parts('out'),
  )
})

it('正文只有一张表且工具条只有末尾侧操作时，工具条并进标题带并居中；右侧已有内容或窄屏时另占一行', async () => {
  const actions = columns.replace('<details', '<button type="button" class="kxed-button">New</button><details')
  const note = '<p class="kxed-section-description">One line of help</p>'
  const widget = (id: string, body: string) => `<section class="kxed-widget" id="${id}"><div class="kxed-widget-header"><h2 class="kxed-widget-heading">Stats</h2><p class="kxed-widget-description">${'Range and time zone '.repeat(12)}</p></div><div class="kxed-widget-body">${body}</div></section>`
  const cases = {
    columns: section('columns', table('t1', columns)),
    actions: section('actions', table('t2', actions)),
    described: section('described', table('t3', columns)).replace('</h2>', `</h2>${note}`),
    widget: widget('widget', table('t4', columns)),
    search: section('search', table('t5', search + columns)),
    taken: section('taken', table('t6', columns)).replace('<h2>Details</h2>', '<div class="kxed-section-title"><h2>Details</h2><div class="kxed-section-suffix">On</div></div>'),
  }
  await within(Object.values(cases).join(''), async (page) => {
    const read = () =>
      page.evaluate(
        (ids) =>
          Object.fromEntries(
            ids.map((id) => {
              const root = window.element(`#${id}`)
              const box = (selector: string) => window.element(selector, root).getBoundingClientRect()
              const [outer, head, options, panel] = [root.getBoundingClientRect(), box(':scope > :first-child'), box('.kxed-table-toolbar-options'), box('.kxed-table-panel')]
              const text = window.element('h2', root).getBoundingClientRect()
              return [
                id,
                {
                  merged: options.top >= head.top && options.bottom <= head.bottom,
                  off: Math.round(Math.abs((options.top + options.bottom) / 2 - (head.top + head.bottom) / 2)),
                  end: Math.round(outer.right - options.right),
                  flush: Math.round(panel.top - head.bottom),
                  clear: text.right <= options.left,
                },
              ]
            }),
          ),
        Object.keys(cases),
      )
    const merged = { merged: true, off: 0, end: 16, flush: 0, clear: true }
    expect(await read()).toMatchObject({ columns: merged, actions: merged, described: merged, widget: merged, search: { merged: false }, taken: { merged: false } })
    await page.setViewportSize({ width: 500, height: 900 })
    expect(await read()).toMatchObject({ columns: { merged: false }, widget: { merged: false } })
  })
})

it('标题下还有说明时，右侧的链接与控件对着两行一起居中，放不下时换到下面', async () => {
  const link = '<a class="kxed-link end" href="#">View all</a>'
  const titles = '<div class="kxed-widget-titles"><h2 class="kxed-widget-heading">Recent changes</h2><p class="kxed-widget-description">Last 10 operations</p></div>'
  const widget = (id: string) => `<section class="kxed-widget" id="${id}"><div class="kxed-widget-header">${titles}<div class="kxed-widget-extra">${link}</div></div><div class="kxed-widget-body">text</div></section>`
  const icon = '<span class="kxed-section-icon" aria-hidden="true"><svg></svg></span>'
  const described = (id: string, lead = '') =>
    `<section class="kxed-section" id="${id}" data-kxed-surface="auto"><div class="kxed-section-header"><div class="kxed-section-title">${lead}<h2>Details</h2><div class="kxed-section-suffix">${link}</div></div><p class="kxed-section-description">One line of help</p></div><div class="kxed-section-body">text</div></section>`
  const ids = ['widget', 'nested', 'section', 'iconed', 'narrow']
  await within(`${widget('widget')}${section('host', widget('nested'))}${described('section')}${described('iconed', icon)}<div style="width: 180px">${widget('narrow')}</div>`, async (page) => {
    const measured = await page.evaluate(
      (ids) =>
        Object.fromEntries(
          ids.map((id) => {
            const root = window.element(`#${id}`)
            const box = (selector: string) => window.element(selector, root).getBoundingClientRect()
            const [title, note, end] = [box('h2'), box('p'), box('.end')]
            return [id, { off: Math.round(Math.abs((end.top + end.bottom) / 2 - (title.top + note.bottom) / 2)), stacked: note.top >= title.bottom, below: end.top >= note.bottom, right: end.left > title.left }]
          }),
        ),
      ids,
    )
    const centered = { off: 0, stacked: true, below: false, right: true }
    expect(measured).toMatchObject({ widget: centered, nested: centered, section: centered, iconed: centered, narrow: { stacked: true, below: true } })
  })
})

it('分节里并排的图表各是一张白面板：间距与灰边 4、圆角 8，窄屏上下排', async () => {
  await within(trend('trend'), async (page) => {
    const measure = () =>
      page.evaluate(() => {
        const outer = window.element('#trend').getBoundingClientRect()
        const panels = Array.from(document.querySelectorAll<HTMLElement>('#trend .kxed-widget'))
        const [first, second] = panels.map((panel) => panel.getBoundingClientRect())
        const style = getComputedStyle(panels[0])
        const title = window.element('.kxed-widget-heading', panels[0]).getBoundingClientRect()
        const note = window.element('.kxed-widget-description', panels[0]).getBoundingClientRect()
        return {
          band: Math.round(first.top - outer.top),
          edges: [first.left - outer.left, outer.right - second.right, outer.bottom - second.bottom].map(Math.round),
          across: Math.round(second.left - first.right),
          down: Math.round(second.top - first.bottom),
          frame: [style.borderTopLeftRadius, style.borderTopWidth, style.padding],
          noteAfterTitle: note.left >= title.right && Math.abs(note.bottom - title.bottom) < 6,
        }
      })
    const shared = { band: 44, edges: [4, 4, 4], frame: ['8px', '1px', '16px 20px 20px'], noteAfterTitle: true }
    expect(await measure()).toMatchObject({ ...shared, across: 4 })
    await page.setViewportSize({ width: 640, height: 900 })
    expect(await measure()).toMatchObject({ ...shared, down: 4 })
  })
})

it('独立表格的灰底容器：外圆角 12、灰边 4、标题带 44 或 52、表头 40、行 48、分页条 52', async () => {
  await within(table('titled', heading) + table('tools', heading + search + columns) + table('bare'), async (page) => {
    const measured = await page.evaluate(() =>
      ['titled', 'tools', 'bare'].map((id) => {
        const one = (selector: string) => window.element(`#${id} ${selector}`)
        const box = (selector: string) => one(selector).getBoundingClientRect()
        const block = box('.kxed-table-block')
        const panel = box('.kxed-table-panel')
        const frame = getComputedStyle(one('.kxed-table-panel'))
        return {
          band: Math.round(panel.top - block.top),
          inset: [panel.left - block.left, block.right - panel.right].map(Math.round),
          radius: [getComputedStyle(one('.kxed-table-block')).borderTopLeftRadius, frame.borderTopLeftRadius],
          line: frame.borderTopWidth,
          rows: ['thead tr', 'tbody tr', 'tfoot tr'].map((row) => Math.round(box(row).height)),
          pager: [box('.kxed-table-pagination').top - panel.bottom, box('.kxed-table-pagination').height].map(Math.round),
        }
      }),
    )
    const shared = { inset: [4, 4], radius: ['12px', '8px'], line: '1px', rows: [40, 48, 48], pager: [4, 52] }
    expect(measured).toStrictEqual([
      { band: 44, ...shared },
      { band: 52, ...shared },
      { band: 4, ...shared },
    ])
    const ends = await page.evaluate(() => {
      const box = (selector: string) => window.element(`#tools ${selector}`).getBoundingClientRect()
      return { title: box('.kxed-table-heading').right, search: box('.kxed-table-search-wrap'), options: box('.kxed-table-toolbar-options') }
    })
    expect(ends.title <= ends.search.left && ends.search.right <= ends.options.left, `标题在前，搜索与列设置靠末尾：${JSON.stringify(ends)}`).toBeTruthy()
  })
})

it('合计行与数据行同底同线，只加粗', async () => {
  await within(table('sum'), async (page) => {
    const [row, total] = await page.evaluate(() =>
      ['tbody td', 'tfoot td'].map((selector) => {
        const cell = getComputedStyle(window.element(selector))
        return { line: `${cell.borderTopWidth} ${cell.borderTopStyle}`, weight: Number(cell.fontWeight) }
      }),
    )
    expect(total.line).toBe(row.line)
    expect(total.weight).toBeGreaterThan(row.weight)
    // 数据行底色由相对颜色算出，写法与 token 不同，拿白面板的底色来比。
    const [panel, summary] = await page.evaluate(() => ['.kxed-table-panel', '.kxed-table-summary'].map((selector) => getComputedStyle(window.element(selector)).backgroundColor))
    expect(summary).toBe(panel)
  })
})

it('灰底只画一层，弹窗与抽屉里不画', async () => {
  const hosts = {
    table: table('t1', heading),
    section: section('s1', '<p>text</p>'),
    'section-table': section('s2', table('t2', heading)),
    'section-mixed': section('s3', `<p>text</p>${table('t3', heading)}`),
    'section-nested': section('s4', section('s5', 'a') + section('s6', table('t4'))),
    widget: `<section class="kxed-widget"><div class="kxed-widget-header"><h2 class="kxed-widget-heading">Top</h2></div><div class="kxed-widget-body">${table('t5')}</div></section>`,
    'widget-bare': `<section class="kxed-widget" data-kxed-bare="true"><div class="kxed-widget-body">${table('t6')}</div></section>`,
    'section-charts': trend('trend-host'),
    'section-chart-mixed': section('s10', `<p>text</p>${chart('People')}`),
    relation: `<div class="kxed-view-relation-block"><h2 class="kxed-view-relation-heading">Lines</h2>${table('t7', search)}</div>`,
    card: `<div class="kxed-card" data-kxed-surface="card">${section('s7', table('t8'))}</div>`,
    modal: `<div class="kxed-modal-body">${section('s8', 'a')}${table('t9', heading)}</div>`,
    drawer: `<div class="kxed-drawer-body">${section('s9', 'a')}${table('t10', heading)}</div>`,
  }
  await within(
    Object.entries(hosts)
      .map(([id, html]) => `<div data-host="${id}">${html}</div>`)
      .join(''),
    async (page) => {
      const grays = await page.evaluate(() => {
        const probe = document.createElement('i')
        probe.style.background = 'var(--kxed-block-bg)'
        document.body.append(probe)
        const gray = getComputedStyle(probe).backgroundColor
        return Object.fromEntries(Array.from(document.querySelectorAll<HTMLElement>('[data-host]'), (host) => [host.dataset.host, Array.from(host.querySelectorAll('*')).filter((el) => getComputedStyle(el).backgroundColor === gray).length]))
      })
      expect(grays).toStrictEqual(Object.fromEntries(Object.keys(hosts).map((id) => [id, ['card', 'modal', 'drawer'].includes(id) ? 0 : 1])))
    },
  )
})

it('浅色与深色下页面、灰底、白面板三层底色两两不同', async () => {
  await within(`<div id="canvas" style="background: var(--kxed-canvas)">${table('layers', heading)}${section('details', 'text')}</div>`, async (page) => {
    for (const theme of ['light', 'dark']) {
      const { layers, titles } = await page.evaluate((theme) => {
        document.documentElement.dataset.kxedTheme = theme
        const paint = (selector: string) => getComputedStyle(window.element(selector)).backgroundColor
        return {
          layers: [
            [paint('#canvas'), paint('#layers .kxed-table-block'), paint('#layers .kxed-table-panel')],
            [paint('#canvas'), paint('#details'), paint('#details > .kxed-section-body')],
          ],
          titles: ['#layers .kxed-table-heading', '#details h2'].map((selector) => getComputedStyle(window.element(selector)).color),
        }
      }, theme)
      expect(titles[1], `${theme} 下分节标题与表格标题同色`).toBe(titles[0])
      for (const colors of layers) expect(new Set([...colors, CLEAR]).size, `${theme}: ${colors.join(' / ')}`).toBe(4)
    }
  })
})
