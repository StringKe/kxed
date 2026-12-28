import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage } from '#tests/real-browser'

const STYLES = [readFileSync(ASSETS + 'tokens.css', 'utf8'), readFileSync(ASSETS + 'tokens-components.css', 'utf8'), readFileSync(ASSETS + 'panel-navigation.css', 'utf8'), readFileSync(ASSETS + 'panel-navigation-groups.css', 'utf8')].join('\n')

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body, run, options = {}) {
  const head = `<style>${STYLES}</style>${options.head || ''}`
  const opened = await openPage(browser, body, { ...options, head })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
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
            <button id="outer-btn" class="kxed-nav-group-header" type="button" aria-expanded="false" x-bind:aria-expanded="expanded" x-on:click="toggle()">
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
                  <button id="inner-btn" class="kxed-nav-group-header" type="button" aria-expanded="false" x-bind:aria-expanded="expanded" x-on:click="toggle()">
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

test('kxedNavGroup smoothly animates height and opacity in sync without snapping on open or close', async () => {
  const slow = '<style>:root { --kxed-duration-mid: 0.35s; }</style>'
  await within(
    NESTED_NAV,
    async (page) => {
      const read = () =>
        page.evaluate(() => {
          const body = document.getElementById('outer-body')
          const style = getComputedStyle(body)
          return {
            height: body.getBoundingClientRect().height,
            opacity: parseFloat(style.opacity),
            inert: body.hasAttribute('inert'),
            open: document.getElementById('outer').getAttribute('data-kxed-group-open'),
            expanded: document.getElementById('outer-btn').getAttribute('aria-expanded'),
          }
        })

      const initial = await read()
      assert.equal(initial.height, 0)
      assert.equal(initial.opacity, 0)
      assert.equal(initial.inert, true)
      assert.equal(initial.open, 'false')
      assert.equal(initial.expanded, 'false')
      const chevron = () => page.evaluate(() => getComputedStyle(document.getElementById('outer-btn'), '::after').rotate)
      assert.equal(await chevron(), '-45deg')

      // 展开过程采样：高度与透明度应处于中间态，而非瞬间撑满。
      await page.click('#outer-btn')
      await page.waitForTimeout(80)
      const opening = await read()
      await page.waitForTimeout(380)
      const opened = await read()

      assert.ok(opened.height > 80, `expected expanded height > 80, got ${opened.height}`)
      assert.ok(opening.height > 0 && opening.height < opened.height, `expected smooth intermediate height while opening, got ${opening.height} of ${opened.height}`)
      assert.ok(opening.opacity > 0 && opening.opacity < 1, `expected smooth opacity while opening, got ${opening.opacity}`)
      assert.equal(opened.opacity, 1)
      assert.equal(opened.inert, false)
      assert.equal(opened.open, 'true')
      assert.equal(opened.expanded, 'true')
      assert.equal(await chevron(), '45deg')

      // 收起过程采样：高度与透明度应同步平滑回落，而非瞬间坍塌为 0。
      await page.click('#outer-btn')
      await page.waitForTimeout(80)
      const closing = await read()
      await page.waitForTimeout(380)
      const closed = await read()

      assert.ok(closing.height > 0 && closing.height < opened.height, `expected smooth intermediate height while closing, got ${closing.height} of ${opened.height}`)
      assert.ok(closing.opacity > 0 && closing.opacity < 1, `expected smooth opacity while closing, got ${closing.opacity}`)
      assert.equal(closed.height, 0)
      assert.equal(closed.opacity, 0)
      assert.equal(closed.inert, true)
      assert.equal(closed.open, 'false')
      assert.equal(closed.expanded, 'false')
    },
    { head: slow, viewport: { width: 1280, height: 800 } },
  )
})

test('nested kxedNavGroup scopes stay isolated, persist independently, and expand cleanly in collapsed rail', async () => {
  await within(
    NESTED_NAV,
    async (page) => {
      await page.click('#outer-btn')
      await page.waitForTimeout(260)
      const outerOnlyHeight = await page.evaluate(() => document.getElementById('outer-body').getBoundingClientRect().height)
      assert.equal(await page.getAttribute('#outer', 'data-kxed-group-open'), 'true')
      assert.equal(await page.getAttribute('#inner', 'data-kxed-group-open'), 'false')
      assert.equal(await page.evaluate(() => document.getElementById('inner-body').getBoundingClientRect().height), 0)

      // 展开内嵌子组：外层高度随之增长，外层状态不被串改。
      await page.click('#inner-btn')
      await page.waitForTimeout(260)
      const bothOpenHeight = await page.evaluate(() => document.getElementById('outer-body').getBoundingClientRect().height)
      const innerOpenHeight = await page.evaluate(() => document.getElementById('inner-body').getBoundingClientRect().height)
      assert.ok(innerOpenHeight > 40, `expected inner group height > 40, got ${innerOpenHeight}`)
      assert.ok(bothOpenHeight > outerOnlyHeight + 30, `expected outer height (${bothOpenHeight}) to grow beyond ${outerOnlyHeight}`)
      assert.equal(await page.getAttribute('#outer', 'data-kxed-group-open'), 'true')
      assert.equal(await page.getAttribute('#inner', 'data-kxed-group-open'), 'true')

      // 收起外层组：整体收成 0px，内层展开状态保留。
      await page.click('#outer-btn')
      await page.waitForTimeout(260)
      assert.equal(await page.evaluate(() => document.getElementById('outer-body').getBoundingClientRect().height), 0)
      assert.equal(await page.getAttribute('#inner', 'data-kxed-group-open'), 'true')

      // 桌面折叠态（collapsed rail）：收起的外层组与嵌套子组都正常露出且缩进归零。
      await page.evaluate(() => document.getElementById('panel').setAttribute('data-kxed-sidebar', 'collapsed'))
      await page.waitForTimeout(260)
      const rail = await page.evaluate(() => ({
        outerHeight: document.getElementById('outer-body').getBoundingClientRect().height,
        innerPadding: parseFloat(getComputedStyle(document.getElementById('inner')).paddingInlineStart),
      }))
      assert.ok(rail.outerHeight > 80, `collapsed rail must reveal items, got ${rail.outerHeight}`)
      assert.equal(rail.innerPadding, 0)
    },
    { viewport: { width: 1280, height: 800 } },
  )
})

test('kxedNavGroup respects prefers-reduced-motion', async () => {
  await within(
    NESTED_NAV,
    async (page) => {
      await page.emulateMedia({ reducedMotion: 'reduce' })
      await nextFrame(page)
      const duration = await page.evaluate(() => getComputedStyle(document.getElementById('outer-body')).transitionDuration)
      assert.equal(duration, '0s')
      const open = { outer: false, inner: false }
      for (let n = 0; n < 12; n++) {
        const target = open.outer && n % 3 !== 2 ? 'inner' : 'outer'
        open[target] = !open[target]
        await page.click(`#${target}-btn`)
        await nextFrame(page)
        for (const name of Object.keys(open)) {
          const state = await page.evaluate((name) => {
            const body = document.getElementById(name + '-body')
            return [document.getElementById(name + '-btn').getAttribute('aria-expanded'), body.inert, body.getBoundingClientRect().height > 0]
          }, name)
          assert.deepEqual(state, [String(open[name]), !open[name], open[name]], JSON.stringify({ n, name, open }))
        }
      }
    },
    { viewport: { width: 1280, height: 800 } },
  )
})
