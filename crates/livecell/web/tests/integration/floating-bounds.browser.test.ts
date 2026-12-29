import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const asset = (name: string) => readFileSync(ASSETS + name, 'utf8')

it('朝上展开的面板限高出滚动条，且不越过 sticky 顶栏', async () => {
  const body = (topbar: number, anchor: number) => `
    ${topbar ? `<header class="kxed-panel-topbar" style="position:fixed;inset:0 0 auto 0;height:${topbar}px"></header>` : ''}
    <div class="kxed-overlay-anchor kxed-tooltip" data-kxed-tooltip="" style="position:absolute;left:100px;top:${anchor}px;--kxed-delay-tooltip-open:0ms">
      <button id="trigger" type="button" style="width:200px;height:32px">trigger</button>
      <span id="panel" class="kxed-tooltip-panel" data-placement="top" role="tooltip" hidden="" style="width:200px;height:400px">tall</span>
    </div>`
  const measure = async (topbar: number, anchor: number) => {
    const opened = await openPage(browser, body(topbar, anchor), { head: `<style>${asset('livecell.css')}</style>`, viewport: { width: 800, height: 400 } })
    try {
      await opened.page.focus('#trigger')
      await opened.page.waitForFunction(() => window.element('#panel').hasAttribute('data-kxed-placement'))
      const result = await opened.page.evaluate(() => {
        const panel = window.element('#panel')
        const box = panel.getBoundingClientRect()
        return { placement: panel.getAttribute('data-kxed-placement'), maxHeight: panel.style.maxHeight, overflowY: panel.style.overflowY, top: Math.round(box.top), bottom: Math.round(box.bottom) }
      })
      expect(await opened.failures()).toStrictEqual([])
      return result
    } finally {
      await opened.close()
    }
  }
  for (let i = 0; i < 7; i++) {
    const topbar = i * 14
    const anchor = 300 + (i % 3) * 20
    const top = topbar + 8
    const bottom = anchor - 5
    expect(await measure(topbar, anchor)).toStrictEqual({ placement: 'top', maxHeight: `${bottom - top}px`, overflowY: 'auto', top, bottom })
  }
})

it('高级筛选弹窗不再是 fixed 后代的定位块，下拉能越过弹窗下沿', async () => {
  const head = `<style>html,body{margin:0}${asset('tokens.css')}${asset('tokens-components.css')}${asset('filter-advanced.css')}</style>`
  const body = `<div class="kxed-filter-modal" role="dialog" style="height:200px"><div style="height:400px"></div></div>`
  const opened = await openPage(browser, body, { head, viewport: { width: 800, height: 600 } })
  try {
    const result = await opened.page.evaluate(() => {
      const modal = window.element('.kxed-filter-modal')
      const style = getComputedStyle(modal)
      const rect = modal.getBoundingClientRect()
      return { transform: style.transform, centered: Math.abs(rect.left + rect.width / 2 - 400) < 1 && Math.abs(rect.top + rect.height / 2 - 300) < 1 }
    })
    expect(result.transform).toBe('none')
    expect(result.centered).toBeTruthy()
  } finally {
    await opened.close()
  }
})
