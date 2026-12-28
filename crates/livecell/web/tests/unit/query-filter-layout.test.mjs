import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const ASSETS = fileURLToPath(new URL('../../../assets/', import.meta.url))
const css = (...names) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const cell = (label) => `
  <div class="kxed-query-filter-cell">
    <span class="kxed-query-filter-label">${label}</span>
    <div class="kxed-query-filter-control"><div class="kxed-input-wrap"><input class="kxed-input"></div></div>
  </div>`

const form = (attrs, labels) => `
  <div style="width: 70rem">
    <div id="form" class="kxed-query-filter" ${attrs}>
      <div class="kxed-query-filter-main">
        <div class="kxed-query-filter-fields">${labels.map(cell).join('')}</div>
        <div id="actions" class="kxed-query-filter-actions"><button class="kxed-button">Query</button><button class="kxed-button">Reset</button></div>
      </div>
      <div class="kxed-query-filter-toggle-wrap"><button id="toggle" class="kxed-query-filter-toggle">Expand</button></div>
    </div>
  </div>`

async function within(body, run) {
  const opened = await openPage(browser, body, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'components.css', 'filter-layout.css') } },
    viewport: { width: 1280, height: 800 },
  })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

test('long filter labels wrap instead of being cut off', async () => {
  await within(form('data-kxed-expanded="false"', ['Telegram 用户 ID', 'Name', 'Status']), async (page) => {
    const clipped = await page.evaluate(() => [...document.querySelectorAll('.kxed-query-filter-label')].filter((el) => el.scrollWidth > el.clientWidth).length)
    assert.equal(clipped, 0)
  })
})

test('the action buttons keep one row and one size when the form expands', async () => {
  await within(form('data-kxed-expanded="false"', ['A', 'B', 'C']), async (page) => {
    const measure = () =>
      page.evaluate(() => {
        const actions = document.getElementById('actions')
        const first = actions.firstElementChild.getBoundingClientRect()
        const second = actions.lastElementChild.getBoundingClientRect()
        return { sameRow: Math.abs(first.top - second.top) < 2, width: first.width }
      })
    const collapsed = await measure()
    await page.evaluate(() => document.getElementById('form').setAttribute('data-kxed-expanded', 'true'))
    const expanded = await measure()
    assert.equal(collapsed.sameRow, true)
    assert.equal(expanded.sameRow, true)
    assert.equal(expanded.width, collapsed.width)
  })
})

test('few filters keep fixed-width fields on the left and the action buttons on the right edge', async () => {
  await within(form('data-columns="2" data-fit="" data-kxed-expanded="false"', ['A', 'B']), async (page) => {
    const m = await page.evaluate(() => {
      const main = document.querySelector('.kxed-query-filter-main')
      const pad = parseFloat(getComputedStyle(main).paddingRight)
      const cells = [...document.querySelectorAll('.kxed-query-filter-cell')].map((el) => el.getBoundingClientRect().width)
      const actions = document.getElementById('actions').getBoundingClientRect()
      return { cells, rightGap: main.getBoundingClientRect().right - pad - actions.right, rem: parseFloat(getComputedStyle(document.documentElement).fontSize) }
    })
    for (const width of m.cells) assert.ok(width <= 20 * m.rem + 0.5, `field stretched to ${width}px`)
    assert.ok(Math.abs(m.rightGap) <= 1, `actions sit ${m.rightGap}px away from the right edge`)
  })
})
