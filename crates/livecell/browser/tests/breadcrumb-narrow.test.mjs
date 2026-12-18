import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const css = (name) => readFileSync(new URL(`../../assets/${name}.css`, import.meta.url), 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'components', 'surface', 'panel', 'panel-page-nav']
const long = 'Audit entry with a very long identifier that keeps going '.repeat(4)
const body = `<div class="kxed-panel-topbar"><div class="kxed-panel-topbar-start"><nav><ol class="kxed-breadcrumbs">
  <li class="kxed-breadcrumb-item" id="root"><a class="kxed-breadcrumb-link" href="/">Home</a><span class="kxed-breadcrumb-separator">/</span></li>
  <li class="kxed-breadcrumb-item" id="mid"><a class="kxed-breadcrumb-link" href="/a">Middle</a><span class="kxed-breadcrumb-separator">/</span></li>
  <li class="kxed-breadcrumb-item" id="parent"><a class="kxed-breadcrumb-link" href="/b">Audit</a><span class="kxed-breadcrumb-separator">/</span></li>
  <li class="kxed-breadcrumb-item" id="cur"><span class="kxed-breadcrumb-current" aria-current="page">${long}</span></li>
</ol></nav></div></div>`
let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(viewport, run) {
  const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

const rect = (page, selector) => page.locator(selector).evaluate((el) => el.getBoundingClientRect().toJSON())

test('390 宽保留上级与当前项，隐藏中间层级，当前项省略号收缩且不溢出视口', async () => {
  await within({ width: 390, height: 800 }, async (page) => {
    assert.equal(await page.locator('#root').isVisible(), false)
    assert.equal(await page.locator('#mid').isVisible(), false)
    assert.equal(await page.locator('#parent').isVisible(), true)
    const current = await rect(page, '#cur .kxed-breadcrumb-current')
    assert.ok(current.width > 0, '当前项不可见')
    assert.ok(current.right <= 390, `当前项溢出视口 ${current.right}px`)
    const clipped = await page.locator('#cur .kxed-breadcrumb-current').evaluate((el) => el.scrollWidth > el.clientWidth)
    assert.ok(clipped, '当前项应被省略号截断')
  })
})

test('宽屏下过长的当前项不超过最大宽度', async () => {
  await within({ width: 1600, height: 800 }, async (page) => {
    const current = await rect(page, '#cur .kxed-breadcrumb-current')
    const max = await page.evaluate(() => parseFloat(getComputedStyle(document.documentElement).fontSize) * 24)
    assert.ok(current.width <= max + 1, `当前项宽 ${current.width} 超过 ${max}`)
  })
})
