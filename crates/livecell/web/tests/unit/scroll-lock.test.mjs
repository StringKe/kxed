import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

const locked = (page) => page.evaluate(() => document.documentElement.hasAttribute('data-kxed-scroll-lock'))
const reachesLock = (page, expected) => page.waitForFunction((wanted) => document.documentElement.hasAttribute('data-kxed-scroll-lock') === wanted, expected)

const drawerPage = (options, surface) => `<style>[x-cloak]{display:none!important}</style>
  <p id="unsaved" data-livecell-dirty hidden>unsaved</p>
  <div x-data="kxedDrawer({path:'$drawer.edit'${options}})" x-effect="kxedSync()">
    <button id="open" type="button" x-ref="kxedDrawerTrigger" x-on:click="kxedSet(true)">open</button>
    ${surface}
  </div>`
const CONTENT = '<input id="name" data-livecell-bind="field:name"><button id="close" type="button" x-on:click="kxedSet(false)">close</button>'
const DRAWER = drawerPage(
  '',
  `<div class="kxed-drawer" x-show="kxedOpen()" x-cloak x-transition:leave="kxed-drawer-leave"><div class="kxed-drawer-backdrop"></div>
    <section role="dialog" aria-modal="true" tabindex="-1" x-ref="kxedDrawerPanel">${CONTENT}</section></div>`,
)
const SHEET = drawerPage(", media:'(width < 36rem)'", `<div class="kxed-query-filter" role="search" tabindex="-1" x-show="kxedOpen()" x-cloak x-transition:leave="kxed-query-leave" x-ref="kxedDrawerPanel">${CONTENT}</div>`)

for (const [name, body, width] of [
  ['drawer', DRAWER, 1280],
  ['narrow filter sheet', SHEET, 390],
]) {
  test(`typing in an open ${name} keeps the background locked until it closes`, async () => {
    const opened = await openPage(browser, body, { viewport: { width, height: 844 } })
    const { page } = opened
    try {
      await page.click('#open')
      await reachesLock(page, true)
      await page.fill('#name', 'edited')
      // runtime 在显示未保存标记的同一次刷新里重算滚动锁。
      await page.locator('#unsaved').waitFor()
      assert.equal(await locked(page), true)
      await page.click('#close')
      await reachesLock(page, false)
      assert.deepEqual(await opened.failures(), [])
    } finally {
      await opened.close()
    }
  })
}

test('an open filter sheet locks the background only while the viewport is narrow', async () => {
  const opened = await openPage(browser, SHEET, { viewport: { width: 390, height: 844 } })
  const { page } = opened
  try {
    await page.click('#open')
    await reachesLock(page, true)
    await page.setViewportSize({ width: 1280, height: 844 })
    await reachesLock(page, false)
    await page.setViewportSize({ width: 390, height: 844 })
    await reachesLock(page, true)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
