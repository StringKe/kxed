import { expect, it } from 'vite-plus/test'
import { nextFrame } from '#tests/real-browser'
import { useBrowser } from '#tests/within'

const within = useBrowser()

type ProbeWindow = typeof window & { tabCanceled: boolean[] }

const SIDEBAR = `
  <div id="layout" data-kxed-sidebar="open" x-data="kxedSidebar()" x-on:keydown.escape.window="close()" x-on:keydown.tab.window="trap($event)" x-bind:data-kxed-sidebar="desktop ? 'open' : 'collapsed'" x-bind:data-kxed-drawer="narrow && sidebar ? 'open' : 'closed'" x-bind:data-kxed-sidebar-ready="ready">
    <button id="toggle" type="button" x-ref="toggle" x-on:click="toggle()">menu</button>
    <aside x-ref="sidebar" x-on:click="closeOnLink($event)"><a id="first" href="#a">a</a><a id="last" href="#b">b</a></aside>
  </div>`

it.each([320, 390, 600])('窄屏侧栏没有可聚焦内容时，两个方向的 Tab 都留在抽屉中（%ipx）', async (width) => {
  await within(
    SIDEBAR,
    async (page) => {
      await page.waitForFunction(() => document.querySelector<HTMLElement>('#layout')?.dataset.kxedSidebarReady === 'true')
      await page.locator('aside').evaluate((panel) => panel.replaceChildren())
      await page.click('#toggle')
      expect(await page.getAttribute('#layout', 'data-kxed-drawer')).toBe('open')
      await page.evaluate(() => {
        const probe = window as ProbeWindow
        probe.tabCanceled = []
        window.addEventListener('keydown', (event) => {
          if (event.key === 'Tab') probe.tabCanceled.push(event.defaultPrevented)
        })
      })
      await page.keyboard.press('Tab')
      await page.keyboard.press('Shift+Tab')
      expect(await page.evaluate(() => (window as ProbeWindow).tabCanceled)).toStrictEqual([true, true])
      await page.keyboard.press('Escape')
      await page.waitForFunction(() => document.activeElement?.id === 'toggle')
    },
    { viewport: { width, height: 700 } },
  )
})

it('kxedSidebar 窄屏是带焦点圈定的抽屉，宽屏记住折叠偏好', async () => {
  await within(
    SIDEBAR,
    async (page) => {
      expect(await page.getAttribute('#layout', 'data-kxed-drawer')).toBe('closed')
      await page.waitForFunction(() => document.querySelector<HTMLElement>('#layout')?.dataset.kxedSidebarReady === 'true')
      await page.click('#toggle')
      await page.waitForFunction(() => document.activeElement?.id === 'first')
      expect(await page.getAttribute('#layout', 'data-kxed-drawer')).toBe('open')
      await page.keyboard.press('Shift+Tab')
      expect(await page.evaluate(() => window.defined(document.activeElement).id)).toBe('last')
      await page.keyboard.press('Escape')
      await page.waitForFunction(() => document.activeElement?.id === 'toggle')
      expect(await page.getAttribute('#layout', 'data-kxed-drawer')).toBe('closed')
      expect(await page.getAttribute('#layout', 'data-kxed-sidebar'), '抽屉从不改动桌面端的折叠偏好').toBe('open')
      expect(await page.evaluate(() => localStorage.getItem('kxed-sidebar'))).toBe(null)
    },
    { viewport: { width: 375, height: 700 } },
  )
  await within(SIDEBAR, async (page) => {
    expect(await page.getAttribute('#layout', 'data-kxed-sidebar')).toBe('open')
    await page.click('#toggle')
    await nextFrame(page)
    expect(await page.getAttribute('#layout', 'data-kxed-sidebar')).toBe('collapsed')
    expect(await page.evaluate(() => localStorage.getItem('kxed-sidebar'))).toBe('collapsed')
  })
})
