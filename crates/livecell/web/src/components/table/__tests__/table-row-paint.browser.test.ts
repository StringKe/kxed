import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (name: string) => readFileSync(ASSETS + name + '.css', 'utf8')
const STYLE = ['tokens', 'tokens-components', 'motion', 'tables', 'table-view', 'fly-table-ux'].map(css).join('\n')
// 默认主题的选中底色不透明，FLY-GUIDE 示例主题的半透明；两种在列边上的叠色方式不同，都要一整行同色。
const THEMES: Record<string, string> = {
  opaque: '',
  translucent: ':root{--kxed-primary-light:color-mix(in srgb,var(--kxed-teal-6) 10%,transparent);--kxed-primary-light-hover:color-mix(in srgb,var(--kxed-teal-6) 20%,transparent)}',
}
const CLEAR = 'rgba(0, 0, 0, 0)'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const cell = (width: number, extra = '', style = '') => `<td class="kxed-table-cell ${extra}" style="height:40px;width:${width}px;${style}"></td>`
const row = (attrs: string) => `<tr class="kxed-table-row" ${attrs}>${cell(61.3, 'kxed-table-fixed-start', 'inset-inline-start:0')}${cell(97.7)}${cell(83.1)}${cell(83.1)}${cell(71.9, 'kxed-table-fixed-end', 'inset-inline-end:0')}</tr>`
const BODY = `<div class="kxed-table-scroll" style="width:333.3px"><table class="kxed-table"><tbody class="kxed-table-body">
  ${row('id="plain"')}${row('id="selected" aria-selected="true"')}${row('id="lit" data-kxed-highlighted="true"')}${row('id="next"')}
  <tr class="kxed-table-row" id="empty" data-state="empty"><td class="kxed-table-empty" colspan="5">No records</td></tr>
</tbody></table></div>`

async function within(theme: string, run: (page: Page) => Promise<void>) {
  const head = `<style>body{margin:0;padding:7px}${STYLE}:root{--kxed-duration-fast:0s;transform-origin:0 0}${THEMES[theme]}</style>`
  const { page, close } = await openPage(browser, BODY, { head, runtime: false, viewport: { width: 600, height: 700 } })
  try {
    await run(page)
  } finally {
    await close()
  }
}

// 截下这一行正中的一条横线，返回每个颜色通道在整条线上的最大差值。
async function spread(page: Page, id: string) {
  const line = await page.evaluate((id) => {
    const view = window.element('.kxed-table-scroll').getBoundingClientRect()
    const row = window.element(`#${id}`).getBoundingClientRect()
    const x = Math.ceil(view.left) + 1
    return { x, y: Math.round(row.top + row.height / 2), width: Math.floor(view.right) - 1 - x, height: 1 }
  }, id)
  const shot = await page.screenshot({ clip: line })
  return page.evaluate(async (data) => {
    const image = new Image()
    image.src = `data:image/png;base64,${data}`
    await image.decode()
    const canvas = window.defined(new OffscreenCanvas(image.width, 1).getContext('2d'), '2d 画布')
    canvas.drawImage(image, 0, 0)
    const { data: pixels } = canvas.getImageData(0, 0, image.width, 1)
    const ranges = [0, 1, 2].map((channel) => {
      const values = pixels.filter((_, index) => index % 4 === channel)
      return Math.max(...values) - Math.min(...values)
    })
    return Math.max(...ranges)
  }, shot.toString('base64'))
}

it('着色行跨列边与固定列都是同一种颜色，分数缩放下也一样', async () => {
  const uneven: string[] = []
  for (const theme of Object.keys(THEMES)) {
    await within(theme, async (page) => {
      for (const scheme of ['light', 'dark']) {
        for (const scale of ['none', 'scale(1.1)', 'scale(0.9)']) {
          await page.evaluate(([scheme, scale]) => Object.assign(document.documentElement.style, { colorScheme: scheme, transform: scale }), [scheme, scale] as const)
          for (const hovered of ['selected', 'lit', 'next']) {
            await page.hover(`#${hovered}`)
            for (const id of new Set(['plain', 'selected', hovered])) {
              const difference = await spread(page, id)
              if (difference > 1) uneven.push([theme, scheme, scale, `hover ${hovered}`, id, difference].join(' '))
            }
          }
        }
      }
    })
  }
  expect(uneven).toStrictEqual([])
}, 60_000)

it('底色画在行上、单元格保持透明，只有聚焦格与记录行会变色', async () => {
  await within('translucent', async (page) => {
    const paint = (selector: string) => page.locator(selector).evaluate((el) => getComputedStyle(el).backgroundColor)
    const tint = await paint('#selected')
    expect(await paint('#selected > :nth-child(2)')).toBe(CLEAR)
    expect(await paint('#selected > .kxed-table-fixed-start')).toBe(tint)
    expect(tint).not.toBe(await paint('#plain'))

    await page.hover('#selected')
    expect(await paint('#selected'), '悬停加深选中底色').not.toBe(tint)
    const idle = await paint('#empty')
    await page.hover('#empty')
    expect(await paint('#empty'), '空状态行不是记录').toBe(idle)

    for (const position of [1, 2]) {
      const target = `#selected > :nth-child(${position})`
      await page.locator(target).evaluate((el) => {
        Object.assign(el, { tabIndex: -1 }).dataset.kxedCellFocused = 'true'
        el.focus()
      })
      expect(![CLEAR, await paint('#selected')].includes(await paint(target)), '聚焦的单元格保持自己的颜色').toBeTruthy()
    }
  })
})
