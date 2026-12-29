import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage, type OpenPageOptions } from '#tests/real-browser'

const STYLES = [readFileSync(ASSETS + 'tokens.css', 'utf8'), readFileSync(ASSETS + 'tokens-components.css', 'utf8'), readFileSync(ASSETS + 'panel-navigation.css', 'utf8'), readFileSync(ASSETS + 'panel-navigation-groups.css', 'utf8')].join('\n')

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body: string, run: (page: Page) => Promise<void>, options: OpenPageOptions = {}) {
  const head = `<style>${STYLES}</style>${options.head ?? ''}`
  const opened = await openPage(browser, body, { ...options, head })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const NESTED_NAV = `
  <div id="panel" class="kxed-panel" data-kxed-sidebar="open" data-kxed-sidebar-ready="true">
    <aside class="kxed-panel-sidebar" style="width:240px">
      <nav class="kxed-navigation" aria-label="Main">
        <div id="outer" class="kxed-nav-group" data-kxed-group="platform" x-data="kxedNavGroup()" data-kxed-group-open="false" x-bind:data-kxed-group-open="openState">
          <div class="kxed-overlay-anchor kxed-nav-tooltip">
            <button id="outer-btn" class="kxed-nav-group-header" type="button" aria-expanded="false" x-bind:aria-expanded="expanded" x-bind:inert="rail" x-on:click="toggle()">
              <span class="kxed-nav-group-label">Platform</span>
            </button>
          </div>
          <div id="outer-body" class="kxed-nav-group-body" x-bind:inert="collapsed" inert>
            <div class="kxed-nav-group-inner">
              <ul class="kxed-nav-group-items">
                <li><a class="kxed-nav-item" href="/overview"><span class="kxed-nav-item-label">Overview</span></a></li>
                <li><a class="kxed-nav-item" href="/billing"><span class="kxed-nav-item-label">Billing</span></a></li>
              </ul>
              <div id="inner" class="kxed-nav-group" data-kxed-group="security" x-data="kxedNavGroup()" data-kxed-group-open="false" x-bind:data-kxed-group-open="openState">
                <div class="kxed-overlay-anchor kxed-nav-tooltip">
                  <button id="inner-btn" class="kxed-nav-group-header" type="button" aria-expanded="false" x-bind:aria-expanded="expanded" x-bind:inert="rail" x-on:click="toggle()">
                    <span class="kxed-nav-group-label">Security</span>
                  </button>
                </div>
                <div id="inner-body" class="kxed-nav-group-body" x-bind:inert="collapsed" inert>
                  <div class="kxed-nav-group-inner">
                    <ul class="kxed-nav-group-items">
                      <li><a class="kxed-nav-item" href="/security/audit"><span class="kxed-nav-item-label">Audit</span></a></li>
                      <li><a class="kxed-nav-item" href="/security/keys"><span class="kxed-nav-item-label">API Keys</span></a></li>
                    </ul>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>
      </nav>
    </aside>
  </div>`

it('kxedNavGroup 展开与收起时高度和透明度同步平滑过渡，不瞬间跳变', async () => {
  const slow = '<style>:root { --kxed-duration-mid: 0.35s; }</style>'
  await within(
    NESTED_NAV,
    async (page) => {
      const read = () =>
        page.evaluate(() => {
          const body = window.element('#outer-body')
          const style = getComputedStyle(body)
          return {
            height: body.getBoundingClientRect().height,
            opacity: parseFloat(style.opacity),
            inert: body.hasAttribute('inert'),
            open: window.element('#outer').getAttribute('data-kxed-group-open'),
            expanded: window.element('#outer-btn').getAttribute('aria-expanded'),
          }
        })

      const initial = await read()
      expect(initial.height).toBe(0)
      expect(initial.opacity).toBe(0)
      expect(initial.inert).toBe(true)
      expect(initial.open).toBe('false')
      expect(initial.expanded).toBe('false')
      const chevron = () => page.evaluate(() => getComputedStyle(window.element('#outer-btn'), '::after').rotate)
      expect(await chevron()).toBe('-45deg')

      // 展开过程采样：高度与透明度应处于中间态，而非瞬间撑满。
      await page.click('#outer-btn')
      await page.waitForTimeout(80)
      const opening = await read()
      await page.waitForTimeout(380)
      const opened = await read()

      expect(opened.height > 80, `展开后高度应大于 80，实际 ${opened.height}`).toBeTruthy()
      expect(opening.height > 0 && opening.height < opened.height, `展开中应是中间高度，实际 ${opening.height} / ${opened.height}`).toBeTruthy()
      expect(opening.opacity > 0 && opening.opacity < 1, `展开中应是中间透明度，实际 ${opening.opacity}`).toBeTruthy()
      expect(opened.opacity).toBe(1)
      expect(opened.inert).toBe(false)
      expect(opened.open).toBe('true')
      expect(opened.expanded).toBe('true')
      expect(await chevron()).toBe('45deg')

      // 收起过程采样：高度与透明度应同步平滑回落，而非瞬间坍塌为 0。
      await page.click('#outer-btn')
      await page.waitForTimeout(80)
      const closing = await read()
      await page.waitForTimeout(380)
      const closed = await read()

      expect(closing.height > 0 && closing.height < opened.height, `收起中应是中间高度，实际 ${closing.height} / ${opened.height}`).toBeTruthy()
      expect(closing.opacity > 0 && closing.opacity < 1, `收起中应是中间透明度，实际 ${closing.opacity}`).toBeTruthy()
      expect(closed.height).toBe(0)
      expect(closed.opacity).toBe(0)
      expect(closed.inert).toBe(true)
      expect(closed.open).toBe('false')
      expect(closed.expanded).toBe('false')
    },
    { head: slow, viewport: { width: 1280, height: 800 } },
  )
})

it('嵌套的 kxedNavGroup 状态互不串改、各自保留，折叠的窄栏里正常露出', async () => {
  await within(
    NESTED_NAV,
    async (page) => {
      await page.click('#outer-btn')
      await page.waitForTimeout(260)
      const outerOnlyHeight = await page.evaluate(() => window.element('#outer-body').getBoundingClientRect().height)
      expect(await page.getAttribute('#outer', 'data-kxed-group-open')).toBe('true')
      expect(await page.getAttribute('#inner', 'data-kxed-group-open')).toBe('false')
      expect(await page.evaluate(() => window.element('#inner-body').getBoundingClientRect().height)).toBe(0)

      // 展开内嵌子组：外层高度随之增长，外层状态不被串改。
      await page.click('#inner-btn')
      await page.waitForTimeout(260)
      const bothOpenHeight = await page.evaluate(() => window.element('#outer-body').getBoundingClientRect().height)
      const innerOpenHeight = await page.evaluate(() => window.element('#inner-body').getBoundingClientRect().height)
      expect(innerOpenHeight > 40, `内层分组高度应大于 40，实际 ${innerOpenHeight}`).toBeTruthy()
      expect(bothOpenHeight > outerOnlyHeight + 30, `外层高度 ${bothOpenHeight} 应超过 ${outerOnlyHeight}`).toBeTruthy()
      expect(await page.getAttribute('#outer', 'data-kxed-group-open')).toBe('true')
      expect(await page.getAttribute('#inner', 'data-kxed-group-open')).toBe('true')

      // 收起外层组：整体收成 0px，内层展开状态保留。
      await page.click('#outer-btn')
      await page.waitForTimeout(260)
      expect(await page.evaluate(() => window.element('#outer-body').getBoundingClientRect().height)).toBe(0)
      expect(await page.getAttribute('#inner', 'data-kxed-group-open')).toBe('true')

      // 桌面折叠态（collapsed rail）：收起的外层组与嵌套子组都正常露出且缩进归零。
      await page.evaluate(() => window.element('#panel').setAttribute('data-kxed-sidebar', 'collapsed'))
      await page.waitForTimeout(260)
      const rail = await page.evaluate(() => ({
        outerHeight: window.element('#outer-body').getBoundingClientRect().height,
        innerPadding: parseFloat(getComputedStyle(window.element('#inner')).paddingInlineStart),
      }))
      expect(rail.outerHeight > 80, `折叠的窄栏必须露出菜单项，实际高度 ${rail.outerHeight}`).toBeTruthy()
      expect(rail.innerPadding).toBe(0)
    },
    { viewport: { width: 1280, height: 800 } },
  )
})

it('图标栏形态下收起分组的条目能用键盘逐个到达，分组头退出 Tab 序', async () => {
  const shell = NESTED_NAV.replace('data-kxed-sidebar="open"', `data-kxed-sidebar="open" x-data="kxedSidebar()" x-bind:data-kxed-sidebar="desktop ? 'open' : 'collapsed'"`).replace('<aside', '<button type="button" x-on:click="toggle()">menu</button><aside')
  await within(
    shell,
    async (page) => {
      const menu = page.getByRole('button', { name: 'menu' })
      const focused = (role: 'link' | 'button', name: string) => page.getByRole(role, { name }).evaluate((element) => element === document.activeElement)
      const inert = () => page.evaluate(() => [window.element('#outer-body').inert, window.element('#inner-body').inert])
      await menu.press('Enter')
      await nextFrame(page)
      expect(await inert()).toStrictEqual([false, false])
      for (const name of ['Overview', 'Billing', 'Audit', 'API Keys']) {
        await page.keyboard.press('Tab')
        expect(await focused('link', name), name).toBe(true)
      }
      await menu.press('Enter')
      await nextFrame(page)
      expect(await inert()).toStrictEqual([true, true])
      await page.keyboard.press('Tab')
      expect(await focused('button', 'Platform'), '展开侧栏后分组头回到 Tab 序').toBe(true)
    },
    { viewport: { width: 1280, height: 800 } },
  )
})

it('固定折叠的侧栏没有外层作用域时，宽屏放开收起分组的条目，窄屏照常收起', async () => {
  await within(
    NESTED_NAV.replace('data-kxed-sidebar="open"', 'data-kxed-sidebar="collapsed"'),
    async (page) => {
      const inert = () => page.evaluate(() => [window.element('#outer-body').inert, window.element('#inner-body').inert])
      await nextFrame(page)
      expect(await inert()).toStrictEqual([false, false])
      await page.setViewportSize({ width: 600, height: 800 })
      await expect(page.waitForFunction(() => window.element('#outer-body').inert && window.element('#inner-body').inert, null, { timeout: 4_000 })).resolves.not.toThrow()
      await page.setViewportSize({ width: 1280, height: 800 })
      await expect(page.waitForFunction(() => !window.element('#outer-body').inert && !window.element('#inner-body').inert, null, { timeout: 4_000 })).resolves.not.toThrow()
    },
    { viewport: { width: 1280, height: 800 } },
  )
})

it('prefers-reduced-motion 下 kxedNavGroup 不带过渡地展开与收起', async () => {
  await within(
    NESTED_NAV,
    async (page) => {
      await page.emulateMedia({ reducedMotion: 'reduce' })
      await nextFrame(page)
      const duration = await page.evaluate(() => getComputedStyle(window.element('#outer-body')).transitionDuration)
      expect(duration).toBe('0s')
      const open = { outer: false, inner: false }
      for (let n = 0; n < 12; n++) {
        const target = open.outer && n % 3 !== 2 ? 'inner' : 'outer'
        open[target] = !open[target]
        await page.click(`#${target}-btn`)
        await nextFrame(page)
        for (const name of Object.keys(open) as (keyof typeof open)[]) {
          const state = await page.evaluate((name) => {
            const body = window.element('#' + name + '-body')
            return [window.element('#' + name + '-btn').getAttribute('aria-expanded'), body.inert, body.getBoundingClientRect().height > 0]
          }, name)
          expect(state, JSON.stringify({ n, name, open })).toStrictEqual([String(open[name]), !open[name], open[name]])
        }
      }
    },
    { viewport: { width: 1280, height: 800 } },
  )
})
