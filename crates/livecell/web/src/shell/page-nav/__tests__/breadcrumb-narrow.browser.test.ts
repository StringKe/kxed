import { readFileSync } from 'node:fs'
import type { Browser, Page, ViewportSize } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (name: string) => readFileSync(ASSETS + name + '.css', 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'components', 'surface', 'panel', 'panel-page-nav']
const long = 'Audit entry with a very long identifier that keeps going '.repeat(4)
const body = `<div class="kxed-panel-topbar"><div class="kxed-panel-topbar-start"><nav><ol class="kxed-breadcrumbs">
  <li class="kxed-breadcrumb-item" id="root"><a class="kxed-breadcrumb-link" href="/">Home</a><span class="kxed-breadcrumb-separator">/</span></li>
  <li class="kxed-breadcrumb-item" id="mid"><a class="kxed-breadcrumb-link" href="/a">Middle</a><span class="kxed-breadcrumb-separator">/</span></li>
  <li class="kxed-breadcrumb-item" id="parent"><a class="kxed-breadcrumb-link" href="/b">Audit</a><span class="kxed-breadcrumb-separator">/</span></li>
  <li class="kxed-breadcrumb-item" id="cur"><span class="kxed-breadcrumb-current" aria-current="page">${long}</span></li>
</ol></nav></div></div>`
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(viewport: ViewportSize, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

it('层级和视口跨过手机断点后，面包屑只隐藏较远的上级，当前项始终可见', async () => {
  await within({ width: 390, height: 800 }, async (page) => {
    for (const width of [390, 575, 576, 577, 640, 820, 1600, 320]) {
      await page.setViewportSize({ width, height: 800 })
      for (let depth = 2; depth <= 5; depth++) {
        const state = await page.evaluate((depth) => {
          const list = window.element('ol')
          while (list.children.length > depth) window.defined(list.firstElementChild).remove()
          while (list.children.length < depth) {
            const link = window.defined(list.firstElementChild).cloneNode(true) as Element
            link.removeAttribute('id')
            window.defined(link.firstElementChild).textContent = 'Tab ' + list.children.length
            list.prepend(link)
          }
          const item = window.defined(window.defined(list.lastElementChild).firstElementChild)
          const rect = item.getBoundingClientRect()
          return { visible: Array.from(list.children, (child) => child.getBoundingClientRect().width > 0), width: rect.width, right: rect.right, clipped: item.scrollWidth > item.clientWidth }
        }, depth)
        expect(state.visible).toStrictEqual(Array.from({ length: depth }, (_, i) => width >= 576 || i >= depth - 2))
        expect(state.width > 0 && state.width <= 24 * 16 + 1 && state.right <= width + 1 && state.clipped, JSON.stringify({ width, depth, state })).toBeTruthy()
      }
    }
  })
})
