import { readFileSync } from 'node:fs'
import type { Browser, Page, ViewportSize } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (name: string) => readFileSync(ASSETS + name + '.css', 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'components', 'layouts', 'surface', 'tables', 'widget', 'widget-chrome', 'display']
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body: string, viewport: ViewportSize, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport, runtime: false })
  try {
    await run(opened.page)
  } finally {
    await opened.close()
  }
}

const stat = (id: string, label: string, linked: boolean) =>
  `<div class="kxed-stat" id="${id}"><span class="kxed-stat-label">${linked ? `<a class="kxed-stat-link" href="#${id}-hit">${label}</a><span class="kxed-stat-link-icon" aria-hidden="true"><svg viewBox="0 0 24 24" width="24" height="24"></svg></span>` : label}</span><div class="kxed-stat-value">42</div></div>`
const grid = `<div class="kxed-stat-grid">${stat('plain', 'Plain', false)}${stat('linked', 'Linked', true)}</div>`

it('带链接的统计卡点卡片角落也能跳转，箭头不占用热区', async () => {
  await within(grid, { width: 1200, height: 800 }, async (page) => {
    const card = await page.locator('#linked').evaluate((el) => el.getBoundingClientRect().toJSON() as DOMRect)
    await page.mouse.click(card.right - 4, card.bottom - 4)
    expect(await page.evaluate(() => location.hash)).toBe('#linked-hit')
    // 箭头跟在标签文字右侧同一行，不脱离文档流去盖住卡片热区。
    const arrow = await page.evaluate(() => {
      const icon = window.element('#linked .kxed-stat-link-icon')
      const link = window.element('#linked .kxed-stat-link').getBoundingClientRect()
      const box = icon.getBoundingClientRect()
      return { position: getComputedStyle(icon).position, after: box.left >= link.right - 0.5, sameLine: box.top < link.bottom && box.bottom > link.top, width: box.width }
    })
    expect(arrow.position).not.toBe('absolute')
    expect(arrow.after && arrow.sameLine && arrow.width > 0, JSON.stringify(arrow)).toBeTruthy()
    const hotspot = await page.locator('#linked .kxed-stat-link').evaluate((el) => getComputedStyle(el, '::after').position)
    expect(hotspot).toBe('absolute')
  })
})

it('390 宽时带链接与不带链接的统计卡等高', async () => {
  await within(grid, { width: 390, height: 800 }, async (page) => {
    const heights = await page.evaluate(() => ['#plain', '#linked'].map((selector) => window.element(selector).getBoundingClientRect().height))
    expect(heights[0]).toBe(heights[1])
  })
})

it('375 宽时统计卡里的长网址折行，不撑出横向滚动', async () => {
  const long = `https://example.com/${'a'.repeat(120)}`
  const part = (name: string) => `<span class="kxed-stat-${name}">${long}</span>`
  const card = (body: string) => `<div class="kxed-stat">${body}</div>`
  const body = `<div class="kxed-stat-grid">${card(`${part('label')}${part('value')}${part('description')}<div class="kxed-stat-foot">${part('footer')}</div>`)}${card(`<div class="kxed-stat-value-row">${part('prefix')}${part('value')}${part('suffix')}</div><span class="kxed-stat-compare">${long}</span>`)}</div>`
  await within(body, { width: 375, height: 800 }, async (page) => {
    const widths = await page.evaluate(() => [document.documentElement, ...document.querySelectorAll('.kxed-stat')].map((el) => el.scrollWidth - el.clientWidth))
    expect(widths).toStrictEqual([0, 0, 0])
  })
})

it('4 张统计卡在宽内容区均分整行，右侧不留空轨道', async () => {
  const four = `<div class="kxed-stat-grid" style="width:1200px">${['a', 'b', 'c', 'd'].map((id) => stat(id, id, false)).join('')}</div>`
  await within(four, { width: 1280, height: 800 }, async (page) => {
    const m = await page.evaluate(() => ({
      grid: window.element('.kxed-stat-grid').getBoundingClientRect().right,
      last: window.element('#d').getBoundingClientRect().right,
    }))
    expect(Math.abs(m.grid - m.last) <= 1, `末卡右缘与栅格右缘相差 ${m.grid - m.last}px`).toBeTruthy()
  })
})

it('bare 外壳不画边框与背景；两种外壳的标题下都没有分隔线，表格都自带圆角外框', async () => {
  const widget = (bare: boolean) =>
    `<section class="kxed-widget"${bare ? ' data-kxed-bare="true"' : ''}><div class="kxed-widget-header"><h2 class="kxed-widget-heading">矩阵</h2></div><div class="kxed-widget-body"><div class="kxed-table-wrap"><div class="kxed-table-scroll"><table class="kxed-table"><tbody><tr><td>x</td></tr></tbody></table></div></div></div></section>`
  await within(`${widget(true)}${widget(false)}`, { width: 1200, height: 800 }, async (page) => {
    const [bare, framed] = await page.evaluate(() =>
      [...document.querySelectorAll('.kxed-widget')].map((el) => {
        const shell = getComputedStyle(el)
        const header = getComputedStyle(window.element('.kxed-widget-header', el))
        const scroll = getComputedStyle(window.element('.kxed-table-scroll', el))
        return { border: shell.borderTopWidth, padding: shell.paddingTop, background: shell.backgroundColor, divider: header.borderBottomWidth, table: scroll.borderTopWidth, radius: scroll.borderTopLeftRadius !== '0px' }
      }),
    )
    expect(bare).toStrictEqual({ border: '0px', padding: '0px', background: 'rgba(0, 0, 0, 0)', divider: '0px', table: '1px', radius: true })
    expect(framed.border).not.toBe('0px')
    expect(framed.divider).toBe('0px')
    expect(framed.table).toBe('1px')
    expect(framed.radius).toBeTruthy()
  })
})

it('折叠分区的箭头与标题起点到卡片边缘的留白对称', async () => {
  const body = `<details class="kxed-section kxed-section-collapsible" data-kxed-surface="card" style="width:600px"><summary class="kxed-section-header kxed-section-toggle"><h2 id="t">Title</h2></summary><div class="kxed-section-body">x</div></details>`
  await within(body, { width: 1200, height: 800 }, async (page) => {
    for (const width of [600, 360, 960]) {
      const m = await page.evaluate((width) => {
        window.element('.kxed-section').style.width = width + 'px'
        const toggle = window.element('.kxed-section-toggle').getBoundingClientRect()
        const card = window.element('.kxed-section').getBoundingClientRect()
        const bodyRight = window.element('.kxed-section-body').getBoundingClientRect().right
        const chevron = getComputedStyle(window.element('.kxed-section-toggle'), '::after')
        return { toggleOver: toggle.right - card.right, chevronGap: bodyRight - (toggle.right - parseFloat(chevron.right)) }
      }, width)
      expect(m.toggleOver <= 0, `summary 超出分区 ${m.toggleOver}px`).toBeTruthy()
      expect(Math.abs(m.chevronGap) <= 1, `箭头右缘与正文右缘相差 ${m.chevronGap}px`).toBeTruthy()
    }
  })
})
