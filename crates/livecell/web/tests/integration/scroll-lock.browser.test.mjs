import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

const HEAD = `<style>[x-cloak]{display:none!important}${readFileSync(ASSETS + 'actions.css', 'utf8')}</style>`
const reachesLock = (page, expected) => page.waitForFunction((wanted) => (getComputedStyle(document.documentElement).overflowY === 'hidden') === wanted, expected)

const drawerPage = (options, surface) => `
  <p id="unsaved" data-livecell-dirty hidden>unsaved</p>
  <div x-data="kxedDrawer({path:'$drawer.edit'${options}})" x-effect="kxedSync()">
    <button id="open" type="button" x-ref="kxedDrawerTrigger" x-on:click="kxedSet(true)">open</button>
    ${surface}
  </div>`
const CONTENT = '<input id="name" data-livecell-bind="field:name"><button id="close" type="button" x-on:click="kxedSet(false)">close</button>'
const OPEN = 'x-show="kxedOpen()" x-cloak x-bind:data-kxed-open="kxedOpen()"'
const DRAWER = drawerPage(
  '',
  `<div class="kxed-drawer" ${OPEN} x-transition:leave="kxed-drawer-leave"><div class="kxed-drawer-backdrop"></div>
    <section role="dialog" aria-modal="true" tabindex="-1" x-ref="kxedDrawerPanel">${CONTENT}</section></div>`,
)
const sheet = (className) => drawerPage(", media:'(width < 36rem)'", `<div class="${className}" role="search" tabindex="-1" ${OPEN} x-ref="kxedDrawerPanel">${CONTENT}</div>`)

for (const [name, body, width] of [
  ['drawer', DRAWER, 1280],
  ['narrow filter sheet', sheet('kxed-query-filter'), 390],
]) {
  test(`typing in an open ${name} keeps the background locked until it closes`, async () => {
    const opened = await openPage(browser, body, { head: HEAD, viewport: { width, height: 844 } })
    const { page } = opened
    try {
      await page.click('#open')
      await reachesLock(page, true)
      await page.fill('#name', 'edited')
      await page.locator('#unsaved').waitFor()
      await reachesLock(page, true)
      await page.click('#close')
      await reachesLock(page, false)
      assert.deepEqual(await opened.failures(), [])
    } finally {
      await opened.close()
    }
  })
}

test('a drawer without a backdrop leaves the page scrollable', async () => {
  const opened = await openPage(browser, DRAWER.replace('<div class="kxed-drawer-backdrop"></div>', ''), { head: HEAD })
  const { page } = opened
  try {
    await page.click('#open')
    await page.waitForFunction(() => document.querySelector('.kxed-drawer').hasAttribute('data-kxed-open'))
    await reachesLock(page, false)
  } finally {
    await opened.close()
  }
})

for (const className of ['kxed-query-filter', 'kxed-bar-filter-drawer kxed-bar-filter-narrow-only']) {
  test(`an open .${className.split(' ').join('.')} locks the background only while the viewport is narrow`, async () => {
    const opened = await openPage(browser, sheet(className), { head: HEAD, viewport: { width: 390, height: 844 } })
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
}
