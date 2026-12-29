import { readFileSync } from 'node:fs'
import type { Browser, Page, ViewportSize } from 'playwright-core'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (...names: string[]) => names.map((name) => readFileSync(`${ASSETS}${name}.css`, 'utf8')).join('\n')
const STYLES = css('tokens', 'tokens-components', 'motion', 'livecell', 'components', 'layout', 'timeline')
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const SIDES = { left: () => 'end', right: () => 'start', alternate: (index: number) => (index % 2 ? 'start' : 'end') }
const LABELS = ['09:00', '昨天 09:00', '二零二六年十二月二十八日 09:00', '']
const item = (label: string, side: string) => `<li class="kxed-timeline-item kxed-timeline-item-${side}">
  ${label && `<div class="kxed-timeline-label"><time>${label}</time></div>`}
  <div class="kxed-timeline-rail"><span class="kxed-timeline-dot"></span></div>
  <div class="kxed-timeline-content">正文</div></li>`
const timeline = (mode: keyof typeof SIDES, labels = LABELS) => `<ol class="kxed-timeline kxed-timeline-${mode}">${labels.map((label, index) => item(label, SIDES[mode](index))).join('')}</ol>`

async function within(body: string, viewport: ViewportSize, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, body, { runtime: false, head: `<style>${STYLES}</style>`, viewport })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

// 各条目圆点、标签与正文相对条目起始边的位置；从右到左时起始边在右。
const rows = (page: Page) =>
  page.evaluate(() =>
    [...document.querySelectorAll('.kxed-timeline-item')].map((row) => {
      const outer = row.getBoundingClientRect()
      const rtl = getComputedStyle(row).direction === 'rtl'
      const box = (selector: string) => {
        const rect = row.querySelector(selector)?.getBoundingClientRect()
        return rect && { start: rtl ? outer.right - rect.right : rect.left - outer.left, end: rtl ? outer.right - rect.left : rect.right - outer.left }
      }
      return { dot: box('.kxed-timeline-dot'), label: box('.kxed-timeline-label'), content: box('.kxed-timeline-content') }
    }),
  )
const spread = (values: number[]) => Math.max(...values) - Math.min(...values)

for (const mode of ['left', 'right', 'alternate'] as const) {
  it(`${mode} 时间线：标签长短不一、末项没有标签时圆点仍在同一条竖线上`, async () => {
    for (const width of [900, 390])
      for (const dir of ['ltr', 'rtl']) {
        await within(`<div dir="${dir}">${timeline(mode)}</div>`, { width, height: 800 }, async (page) => {
          const got = await rows(page)
          expect(spread(got.map((row) => defined(row.dot, '圆点').start)) < 0.5, `${width} ${dir}: ${JSON.stringify(got)}`).toBeTruthy()
        })
      }
  })
}

it('交替时间线在宽屏左右交替，所在容器窄时全部排成标签在前、正文在后', async () => {
  await within(`<div id="box">${timeline('alternate')}</div>`, { width: 900, height: 800 }, async (page) => {
    const sides = async () => (await rows(page)).map((row) => (defined(row.content, '正文').start > defined(row.dot, '圆点').start ? 'end' : 'start'))
    expect(await sides()).toStrictEqual(['end', 'start', 'end', 'start'])
    await page.evaluate(() => (window.element('#box').className = 'kxed-drawer-body'))
    await page.evaluate(() => (window.element('#box').style.width = '480px'))
    expect(await sides()).toStrictEqual(['end', 'end', 'end', 'end'])
    const starts = await page.evaluate(() => [...document.querySelectorAll('.kxed-timeline-label')].map((label) => getComputedStyle(label).textAlign))
    expect(starts).toStrictEqual(['start', 'start', 'start'])
  })
})

it('很长的标签在 12rem 处折行，不把正文挤没', async () => {
  for (const label of ['二零二六年十二月二十八日星期一上午九点整发布', 'x'.repeat(60)])
    await within(timeline('left', ['09:00', label]), { width: 390, height: 800 }, async (page) => {
      const got = await rows(page)
      const label = defined(got[1].label, '标签')
      const content = defined(got[1].content, '正文')
      expect(label.end - label.start <= 192.5, JSON.stringify(got)).toBeTruthy()
      expect(content.end - content.start > 100, JSON.stringify(got)).toBeTruthy()
    })
})
