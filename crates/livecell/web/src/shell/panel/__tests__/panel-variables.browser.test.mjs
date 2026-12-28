import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (...names) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const panel = (layout, state) => `<div class="kxed-panel" data-kxed-layout="${layout}" data-kxed-sidebar="${state}"><aside class="kxed-panel-sidebar">a</aside><div class="kxed-panel-main"><main class="kxed-panel-content"><div class="kxed-panel-content-inner">b</div></main></div></div>`

async function within(html, width, run) {
  const opened = await openPage(browser, html, {
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'panel.css', 'panel-layouts.css') } },
  })
  try {
    await opened.page.setViewportSize({ width, height: 800 })
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

test('sidebar widths set on an outer container replace each layout default', async () => {
  const shells = panel('side', 'open') + panel('mix', 'open') + panel('side', 'collapsed')
  await within(`<div>${shells}</div><div style="--kxed-sidebar-width: 300px; --kxed-sidebar-collapsed: 80px">${shells}</div>`, 1200, async (page) => {
    const widths = await page.evaluate(() => [...document.querySelectorAll('.kxed-panel-sidebar')].map((el) => el.getBoundingClientRect().width))
    assert.deepEqual(widths, [256, 220, 64, 300, 300, 80])
  })
})

for (const [width, normal] of [
  [1200, '24px'],
  [390, '16px'],
]) {
  test(`content gap set on an outer container replaces the ${width}px default`, async () => {
    const shell = panel('side', 'open')
    await within(`${shell}<div style="--kxed-panel-gap: 40px">${shell}</div>`, width, async (page) => {
      const gaps = await page.evaluate(() => [...document.querySelectorAll('.kxed-panel-content')].map((el) => [getComputedStyle(el).paddingTop, getComputedStyle(el.firstElementChild).rowGap]))
      assert.deepEqual(gaps, [
        [normal, normal],
        ['40px', '40px'],
      ])
    })
  })
}
