import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const STYLE = ['tokens', 'tokens-components', 'livecell', 'panel', 'panel-page-nav'].map((name) => readFileSync(`${ASSETS}${name}.css`, 'utf8')).join('\n')
const button = '<button type="button" style="width:36px;height:36px;flex:none"></button>'
const topbar = (tools: string) => `<header class="kxed-panel-topbar"><div class="kxed-panel-topbar-start">${button}<nav aria-label="breadcrumb"><ol class="kxed-breadcrumbs">
  <li class="kxed-breadcrumb-item"><a class="kxed-breadcrumb-link" href="/a">Authorization server clients</a><span class="kxed-breadcrumb-separator" aria-hidden="true">/</span></li>
  <li class="kxed-breadcrumb-item"><span class="kxed-breadcrumb-current" aria-current="page">Create a very long client record</span></li>
</ol></nav></div><div class="kxed-panel-topbar-end">${tools}</div></header>`
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function measure(tools: string, width: number) {
  const opened = await openPage(browser, topbar(tools), { runtime: false, head: `<style>${STYLE}</style>`, viewport: { width, height: 800 } })
  try {
    const got = await opened.page.evaluate(() => {
      const one = (selector: string) => window.element(selector)
      const box = (selector: string) => (({ left, right, top, bottom, width, height }: DOMRect) => ({ left, right, top, bottom, width, height }))(one(selector).getBoundingClientRect())
      const clipped = (selector: string) => one(selector).scrollWidth > one(selector).clientWidth
      return {
        header: box('.kxed-panel-topbar'),
        start: box('.kxed-panel-topbar-start'),
        end: box('.kxed-panel-topbar-end'),
        parent: { ...box('.kxed-breadcrumb-link'), clipped: clipped('.kxed-breadcrumb-link') },
        current: { ...box('.kxed-breadcrumb-current'), clipped: clipped('.kxed-breadcrumb-current') },
      }
    })
    expect(await opened.failures()).toStrictEqual([])
    return got
  } finally {
    await opened.close()
  }
}

it('窄屏顶栏的长面包屑省略，不把右侧按钮挤到第二行', async () => {
  for (const width of [390, 375, 360]) {
    const got = await measure(button.repeat(3), width)
    const message = JSON.stringify({ width, ...got })
    expect(got.header.height < 60, message).toBeTruthy()
    expect(got.parent.clipped && got.current.clipped, message).toBeTruthy()
    expect(got.current.width > 20 && got.current.right <= got.end.left + 0.5, message).toBeTruthy()
  }
})

it('窄屏顶栏的右侧工具放不下时整组换行，不与面包屑重叠', async () => {
  const got = await measure('<div style="width:280px;height:36px"></div>', 390)
  expect(got.end.top >= got.start.bottom, JSON.stringify(got)).toBeTruthy()
})
