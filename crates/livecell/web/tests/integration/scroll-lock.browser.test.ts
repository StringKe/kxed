import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'
import type { Browser, Page } from 'playwright-core'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

const HEAD = `<style>[x-cloak]{display:none!important}${readFileSync(ASSETS + 'actions.css', 'utf8')}</style>`
const expectLock = (page: Page, expected: boolean) => expect(page.waitForFunction((wanted) => (getComputedStyle(document.documentElement).overflowY === 'hidden') === wanted, expected)).resolves.not.toThrow()

const drawerPage = (options: string, surface: string) => `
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
const sheet = (className: string) => drawerPage(", media:'(width < 36rem)'", `<div class="${className}" role="search" tabindex="-1" ${OPEN} x-ref="kxedDrawerPanel">${CONTENT}</div>`)

for (const [name, body, width] of [
  ['抽屉', DRAWER, 1280],
  ['窄屏筛选抽屉', sheet('kxed-query-filter'), 390],
] as const) {
  it(`在打开的${name}里输入时背景一直锁住，关闭后才解锁`, async () => {
    const opened = await openPage(browser, body, { head: HEAD, viewport: { width, height: 844 } })
    const { page } = opened
    try {
      await page.click('#open')
      await expectLock(page, true)
      await page.fill('#name', 'edited')
      await page.locator('#unsaved').waitFor()
      await expectLock(page, true)
      await page.click('#close')
      await expectLock(page, false)
      expect(await opened.failures()).toStrictEqual([])
    } finally {
      await opened.close()
    }
  })
}

it('没有遮罩的抽屉打开时页面仍可滚动', async () => {
  const opened = await openPage(browser, DRAWER.replace('<div class="kxed-drawer-backdrop"></div>', ''), { head: HEAD })
  const { page } = opened
  try {
    await page.click('#open')
    await page.waitForFunction(() => window.element('.kxed-drawer').hasAttribute('data-kxed-open'))
    await expectLock(page, false)
  } finally {
    await opened.close()
  }
})

for (const className of ['kxed-query-filter', 'kxed-bar-filter-drawer kxed-bar-filter-narrow-only']) {
  it(`打开的 .${className.split(' ').join('.')} 只在窄屏视口下锁住背景`, async () => {
    const opened = await openPage(browser, sheet(className), { head: HEAD, viewport: { width: 390, height: 844 } })
    const { page } = opened
    try {
      await page.click('#open')
      await expectLock(page, true)
      await page.setViewportSize({ width: 1280, height: 844 })
      await expectLock(page, false)
      await page.setViewportSize({ width: 390, height: 844 })
      await expectLock(page, true)
      expect(await opened.failures()).toStrictEqual([])
    } finally {
      await opened.close()
    }
  })
}
