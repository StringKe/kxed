import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { nextFrame } from '#tests/real-browser'
import { useBrowser } from '#tests/within'

const within = useBrowser()

const SIDEBAR = `
  <div id="layout" data-kxed-sidebar="open" x-data="kxedSidebar()" x-on:keydown.escape.window="close()" x-on:keydown.tab.window="trap($event)" x-bind:data-kxed-sidebar="desktop ? 'open' : 'collapsed'" x-bind:data-kxed-drawer="narrow && sidebar ? 'open' : 'closed'" x-bind:data-kxed-sidebar-ready="ready">
    <button id="toggle" type="button" x-ref="toggle" x-on:click="toggle()">menu</button>
    <aside x-ref="sidebar" x-on:click="closeOnLink($event)"><a id="first" href="#a">a</a><a id="last" href="#b">b</a></aside>
  </div>`

test.each([320, 390, 600])('窄屏侧栏没有可聚焦内容时，两个方向的 Tab 都留在抽屉中（%ipx）', async (width) => {
  await within(
    SIDEBAR,
    async (page) => {
      await page.waitForFunction(() => document.querySelector('#layout')?.dataset.kxedSidebarReady === 'true')
      await page.locator('aside').evaluate((panel) => panel.replaceChildren())
      await page.click('#toggle')
      assert.equal(await page.getAttribute('#layout', 'data-kxed-drawer'), 'open')
      await page.evaluate(() => {
        window.tabCanceled = []
        window.addEventListener('keydown', (event) => {
          if (event.key === 'Tab') window.tabCanceled.push(event.defaultPrevented)
        })
      })
      await page.keyboard.press('Tab')
      await page.keyboard.press('Shift+Tab')
      assert.deepEqual(await page.evaluate(() => window.tabCanceled), [true, true])
      await page.keyboard.press('Escape')
      await page.waitForFunction(() => document.activeElement?.id === 'toggle')
    },
    { viewport: { width, height: 700 } },
  )
})

test('kxedSidebar is a drawer with a focus trap on narrow screens and a stored preference on wide screens', async () => {
  await within(
    SIDEBAR,
    async (page) => {
      assert.equal(await page.getAttribute('#layout', 'data-kxed-drawer'), 'closed')
      await page.waitForFunction(() => document.querySelector('#layout')?.dataset.kxedSidebarReady === 'true')
      await page.click('#toggle')
      await page.waitForFunction(() => document.activeElement?.id === 'first')
      assert.equal(await page.getAttribute('#layout', 'data-kxed-drawer'), 'open')
      await page.keyboard.press('Shift+Tab')
      assert.equal(await page.evaluate(() => document.activeElement.id), 'last')
      await page.keyboard.press('Escape')
      await page.waitForFunction(() => document.activeElement?.id === 'toggle')
      assert.equal(await page.getAttribute('#layout', 'data-kxed-drawer'), 'closed')
      assert.equal(await page.getAttribute('#layout', 'data-kxed-sidebar'), 'open', 'the drawer never changes the desktop fold preference')
      assert.equal(await page.evaluate(() => localStorage.getItem('kxed-sidebar')), null)
    },
    { viewport: { width: 375, height: 700 } },
  )
  await within(SIDEBAR, async (page) => {
    assert.equal(await page.getAttribute('#layout', 'data-kxed-sidebar'), 'open')
    await page.click('#toggle')
    await nextFrame(page)
    assert.equal(await page.getAttribute('#layout', 'data-kxed-sidebar'), 'collapsed')
    assert.equal(await page.evaluate(() => localStorage.getItem('kxed-sidebar')), 'collapsed')
  })
})
