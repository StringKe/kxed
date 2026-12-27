import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const css = (name) => readFileSync(new URL(`../../assets/${name}.css`, import.meta.url), 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'color', 'components', 'choice', 'chip', 'data-display', 'select-dropdown', 'table-column']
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
