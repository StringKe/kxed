import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { launchBrowser } from '#tests/real-browser'
import { afterAll, beforeAll, test } from 'vite-plus/test'

const css = ['tokens', 'tokens-components', 'infolist', 'descriptions'].map((name) => readFileSync(ASSETS + name + '.css', 'utf8')).join('\n')
let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

test('an inline entry stays on one row inside a horizontal card infolist', async () => {
  const page = await browser.newPage({ viewport: { width: 900, height: 400 } })
  try {
    await page.setContent(`<style>${css}</style><dl class="kxed-infolist kxed-infolist-horizontal" data-kxed-surface="card"><div class="kxed-infolist-entry kxed-infolist-entry-inline"><dt class="kxed-infolist-entry-label">Team</dt><dd class="kxed-infolist-entry-value">core</dd></div></dl>`)
    const layout = await page.evaluate(() => {
      const { display, flexWrap, alignItems, columnGap } = getComputedStyle(document.querySelector('.kxed-infolist-entry'))
      return { display, flexWrap, alignItems, columnGap }
    })
    assert.deepEqual(layout, { display: 'flex', flexWrap: 'wrap', alignItems: 'baseline', columnGap: '8px' })
    // x-show 写的是行内 display:none。
    const hidden = await page.evaluate(() => {
      const entry = document.querySelector('.kxed-infolist-entry')
      entry.style.display = 'none'
      return getComputedStyle(entry).display
    })
    assert.equal(hidden, 'none')
  } finally {
    await page.close()
  }
})
