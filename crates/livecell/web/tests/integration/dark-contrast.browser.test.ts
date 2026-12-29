import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (name: string) => readFileSync(ASSETS + name + '.css', 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'color', 'button-variants', 'components', 'tag', 'choice', 'chip', 'data-display', 'select-dropdown', 'table-column']
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const toggle = (id: string, attrs: string) => `<input type="checkbox" class="kxed-toggle" id="${id}" ${attrs}>`
const action = (id: string, checked: boolean) => `<button class="kxed-action-toggle-switch" id="${id}" role="switch" aria-checked="${checked}" disabled></button>`
const dot = (id: string, color: string) => `<span class="kxed-badge ${color}" data-variant="dot" data-kxed-size="md"><span class="kxed-badge-dot" id="${id}"></span>状态</span>`
const body = `
  <div id="surface" style="background: var(--kxed-surface)">
    ${toggle('off', 'disabled')}${toggle('on', 'disabled checked')}${action('action-off', false)}${action('action-on', true)}
    <label class="kxed-chip-field" id="chip"><input type="checkbox" disabled>甲</label>
    ${dot('gray', 'kxed-color-gray')}
    <div class="kxed-color-red">${dot('nested', 'kxed-color-success')}</div>
    <span class="kxed-select-lead kxed-color-gray" data-kxed-select-lead="dot" id="lead"></span>
  </div>`

it('暗色下禁用的按钮、图标按钮与分页键在页面底和卡片底上都看得出轮廓，亮色按钮仍无边框', async () => {
  const controls = '<button class="kxed-button" disabled>保存</button><button class="kxed-action-icon" disabled></button><button class="kxed-pagination-item" disabled>1</button>'
  const pager = '<nav class="kxed-pagination" data-disabled><button class="kxed-pagination-item" aria-current="page" disabled>2</button></nav>'
  const html = ['surface', 'canvas'].map((name) => `<div class="face" style="background: var(--kxed-${name})">${controls}${pager}</div>`).join('')
  const opened = await openPage(browser, html, { runtime: false, head: `<style>${[...sheets, 'buttons', 'pagination'].map(css).join('\n')}</style>` })
  try {
    const { page } = opened
    // 描边连同不透明度混到所处底色上，取与底色的亮度差。
    const outlines = () =>
      page.evaluate(() =>
        Array.from(document.querySelectorAll('.face button'), (node) => {
          const style = getComputedStyle(node)
          const parse = (color: string) => window.defined(color.match(/[\d.]+/g), color).map(Number)
          const [border, , , alpha = 1] = parse(style.borderTopColor)
          const [face] = parse(getComputedStyle(window.defined(node.closest('.face'))).backgroundColor)
          return Math.abs(border - face) * alpha * Number(style.opacity)
        }),
      )
    await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'dark' })
    for (const delta of await outlines()) expect(delta >= 16 && delta <= 40, String(delta)).toBeTruthy()
    await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'light' })
    expect((await outlines())[0]).toBe(0)
  } finally {
    await opened.close()
  }
})

it('暗色的卡片面上，禁用开关、禁用药丸与灰色圆点都和所处底色分得开', async () => {
  const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>` })
  try {
    const { page } = opened
    await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'dark' })
    const paint = (selector: string, property: 'backgroundColor' | 'borderTopColor' = 'backgroundColor') => page.locator(selector).evaluate((el, name) => getComputedStyle(el)[name], property)
    const surface = await paint('#surface')
    for (const id of ['#off', '#on', '#action-off', '#action-on']) {
      expect(await paint(id), id).not.toBe(surface)
      expect(await paint(id, 'borderTopColor'), id).not.toBe(surface)
    }
    expect(await paint('#off'), '禁用的开与关轨道不同色').not.toBe(await paint('#on'))
    expect(await paint('#action-off')).not.toBe(await paint('#action-on'))
    expect(await paint('#chip', 'borderTopColor')).not.toBe(surface)
    const pill = await paint('.kxed-badge.kxed-color-gray')
    expect(pill).not.toBe(surface)
    expect(await paint('#gray')).toBe('rgb(134, 142, 150)')
    expect(await paint('#lead')).toBe('rgb(134, 142, 150)')
    expect(await paint('#nested'), '语义色圆点不吃祖先的色阶档').toBe('rgb(47, 158, 68)')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
