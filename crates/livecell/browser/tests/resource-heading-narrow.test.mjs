import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const css = (name) => readFileSync(new URL(`../../assets/${name}.css`, import.meta.url), 'utf8')
const sheets = ['tokens', 'tokens-components', 'livecell', 'components', 'surface', 'resource']
const body = `<main style="padding:16px"><header class="kxed-resource-page-header"><div class="kxed-resource-page-headings">
  <h1 class="kxed-resource-page-heading">https://example.test/a-very-long-landing-path/that-keeps-going?ref=ABCDEFGH01</h1>
  <div class="kxed-resource-page-status"><span id="badge" style="white-space:nowrap;padding:0 8px">已启用状态</span></div>
  <p class="kxed-resource-page-subheading">副标题</p>
</div></header></main>`
let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

test('长标题把状态徽标挤到边上时，徽标仍完整留在视口内', async () => {
  const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport: { width: 390, height: 800 } })
  try {
    for (const width of [320, 390, 640, 1440]) {
      await opened.page.setViewportSize({ width, height: 800 })
      const state = await opened.page.evaluate(() => {
        const status = document.querySelector('.kxed-resource-page-status').getBoundingClientRect()
        const badge = document.querySelector('#badge').getBoundingClientRect()
        const heading = document.querySelector('h1').getBoundingClientRect()
        return { overflow: document.documentElement.scrollWidth - innerWidth, statusRight: status.right, badgeRight: badge.right, badgeLeft: badge.left, headingRight: heading.right }
      })
      assert.ok(state.overflow <= 0 && state.badgeRight <= state.statusRight + 1 && state.badgeLeft >= state.headingRight, JSON.stringify({ width, state }))
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
