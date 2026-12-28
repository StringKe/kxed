import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (name) => readFileSync(ASSETS + name + '.css', 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'color', 'button-variants', 'components', 'tag', 'choice', 'chip', 'data-display', 'select-dropdown', 'table-column']
let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const toggle = (id, attrs) => `<input type="checkbox" class="kxed-toggle" id="${id}" ${attrs}>`
const action = (id, checked) => `<button class="kxed-action-toggle-switch" id="${id}" role="switch" aria-checked="${checked}" disabled></button>`
const dot = (id, color) => `<span class="kxed-badge ${color}" data-variant="dot" data-kxed-size="md"><span class="kxed-badge-dot" id="${id}"></span>状态</span>`
const body = `
  <div id="surface" style="background: var(--kxed-surface)">
    ${toggle('off', 'disabled')}${toggle('on', 'disabled checked')}${action('action-off', false)}${action('action-on', true)}
    <label class="kxed-chip-field" id="chip"><input type="checkbox" disabled>甲</label>
    ${dot('gray', 'kxed-color-gray')}
    <div class="kxed-color-red">${dot('nested', 'kxed-color-success')}</div>
    <span class="kxed-select-lead kxed-color-gray" data-kxed-select-lead="dot" id="lead"></span>
  </div>`

test('暗色下禁用的按钮、图标按钮与分页键在页面底和卡片底上都看得出轮廓，亮色按钮仍无边框', async () => {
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
          const parse = (color) => color.match(/[\d.]+/g).map(Number)
          const [border, , , alpha = 1] = parse(style.borderTopColor)
          const [face] = parse(getComputedStyle(node.closest('.face')).backgroundColor)
          return Math.abs(border - face) * alpha * Number(style.opacity)
        }),
      )
    await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'dark' })
    for (const delta of await outlines()) assert.ok(delta >= 16 && delta <= 40, String(delta))
    await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'light' })
    assert.equal((await outlines())[0], 0)
  } finally {
    await opened.close()
  }
})

test('暗色的卡片面上，禁用开关、禁用药丸与灰色圆点都和所处底色分得开', async () => {
  const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>` })
  try {
    const { page } = opened
    await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'dark' })
    const paint = (selector, property = 'backgroundColor') => page.locator(selector).evaluate((el, name) => getComputedStyle(el)[name], property)
    const surface = await paint('#surface')
    for (const id of ['#off', '#on', '#action-off', '#action-on']) {
      assert.notEqual(await paint(id), surface, id)
      assert.notEqual(await paint(id, 'borderTopColor'), surface, id)
    }
    assert.notEqual(await paint('#off'), await paint('#on'), '禁用的开与关轨道不同色')
    assert.notEqual(await paint('#action-off'), await paint('#action-on'))
    assert.notEqual(await paint('#chip', 'borderTopColor'), surface)
    const pill = await paint('.kxed-badge.kxed-color-gray')
    assert.notEqual(pill, surface)
    assert.equal(await paint('#gray'), 'rgb(134, 142, 150)')
    assert.equal(await paint('#lead'), 'rgb(134, 142, 150)')
    assert.equal(await paint('#nested'), 'rgb(47, 158, 68)', '语义色圆点不吃祖先的色阶档')
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
