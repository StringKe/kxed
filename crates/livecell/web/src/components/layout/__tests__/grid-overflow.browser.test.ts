import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const STYLES = ['tokens.css', 'tokens-components.css', 'livecell.css', 'layouts.css', 'tables.css', 'layout.css']
const STYLED = {
  runtime: false,
  viewport: { width: 1000, height: 700 },
  head: '<link rel="stylesheet" href="/ux.css">',
  files: { '/ux.css': { type: 'text/css', body: STYLES.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n') } },
}

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const table = '<div class="kxed-table-scroll"><table class="kxed-table" style="min-width: 3000px"><tbody><tr><td>a</td></tr></tbody></table></div>'
const stack = `<div class="kxed-stack">${table}</div>`
const grid = `<div class="kxed-grid"><div class="kxed-stack">${stack}</div></div>`

it('网格里的纵向容器放很宽的表格时整页不横向溢出，表格在自己的滚动容器里滚动', async () => {
  // kxed-grid 的轨道是 minmax(0, 1fr)，单靠它撑不开；纵向容器直接放进自动轨道与横排弹性容器才考到它自己的最小宽度。
  const direct = `<section class="kxed-section"><div class="kxed-section-body">${stack}</div></section><div class="kxed-group">${stack}</div>`
  const opened = await openPage(browser, `${grid}<section class="kxed-section"><div class="kxed-section-body">${grid}</div></section><div class="kxed-group">${grid}</div>${direct}`, STYLED)
  try {
    const got = await opened.page.evaluate(() => ({
      page: document.documentElement.scrollWidth - document.documentElement.clientWidth,
      scrollers: Array.from(document.querySelectorAll('.kxed-table-scroll'), (node) => node.clientWidth <= 1000 && node.scrollWidth >= 3000),
    }))
    expect(got).toStrictEqual({ page: 0, scrollers: [true, true, true, true, true] })
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
