import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { computeFloatingPosition } from '../extensions/floating.ts'
import { launchBrowser, openPage } from './support/real-browser.mjs'

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const asset = (path) => readFileSync(fileURLToPath(new URL(path, import.meta.url)), 'utf8')

test('topInset 让朝上展开的面板不越过顶栏', () => {
  const input = {
    trigger: { top: 300, bottom: 332, left: 100, right: 300, width: 200, height: 32 },
    panelWidth: 200,
    panelHeight: 400,
    viewportWidth: 800,
    viewportHeight: 400,
    rtl: false,
  }
  const free = computeFloatingPosition(input)
  assert.equal(free.placement, 'top')
  assert.equal(free.maxHeight, 300 - 4 - 8)
  const guarded = computeFloatingPosition({ ...input, topInset: 56 })
  assert.equal(guarded.maxHeight, 300 - 4 - 8 - 56)
  assert.equal(guarded.clampScroll, true)
})

test('高级筛选弹窗不再是 fixed 后代的定位块，下拉能越过弹窗下沿', async () => {
  const head = `<style>html,body{margin:0}${asset('../../assets/tokens.css')}${asset('../../assets/filter-advanced.css')}</style>`
  const body = `<div class="kxed-filter-modal" role="dialog" style="height:200px"><div style="height:400px"></div></div>`
  const opened = await openPage(browser, body, { head, viewport: { width: 800, height: 600 } })
  try {
    const result = await opened.page.evaluate(() => {
      const modal = document.querySelector('.kxed-filter-modal')
      const style = getComputedStyle(modal)
      const rect = modal.getBoundingClientRect()
      return { transform: style.transform, centered: Math.abs(rect.left + rect.width / 2 - 400) < 1 && Math.abs(rect.top + rect.height / 2 - 300) < 1 }
    })
    assert.equal(result.transform, 'none')
    assert.ok(result.centered)
  } finally {
    await opened.close()
  }
})
