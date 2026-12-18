import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage, reaches } from './support/real-browser.mjs'

// 点菜单项会触发服务端重绘；morph 不能把 runtime 写入的浮层定位属性当成多余属性删掉，否则面板退回 CSS 绝对定位却留着内联坐标，跳到别处。
const css = (name) => readFileSync(new URL(`../../assets/${name}.css`, import.meta.url), 'utf8')
const sheets = ['tokens', 'tokens-components', 'motion', 'livecell', 'components', 'buttons', 'overlay', 'menu']

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const item = (name) => `<div class="kxed-menu-row" role="none"><button class="kxed-button kxed-menu-item" role="menuitem" tabindex="-1" type="button">${name}</button></div>`
const items = `${item('Confirm pickup')}${item('Reschedule')}${item('Cancel pickup')}`
const menu = (key) => `<div class="kxed-menu" id="${key}" data-livecell-key="menu:${key}" x-data="kxedMenu({trigger: 'kxedMenuTrigger', panel: 'kxedMenuPanel'})" x-on:click.outside="close()" x-on:keydown.escape="escape($event)">
  <button class="kxed-button kxed-button-default kxed-menu-trigger" type="button" id="${key}-trigger" aria-haspopup="menu" aria-controls="${key}-panel" x-ref="kxedMenuTrigger" x-bind:aria-expanded="open ? 'true' : 'false'" x-on:click="toggle()">Pickup actions</button>
  <div id="${key}-panel" class="kxed-menu-panel" data-placement="bottom-end" role="menu" aria-labelledby="${key}-trigger" tabindex="-1" x-ref="kxedMenuPanel" x-show="open" x-cloak x-transition:enter="kxed-motion-slide-enter" x-transition:leave="kxed-motion-slide-leave">${items}</div>
</div>`
const body = `<div style="padding: 200px 40px 1200px; display: flex; justify-content: flex-end">${menu('pickup')}</div>
  <div style="display: flex; justify-content: flex-end; padding: 0 40px">${menu('row-1')}</div>`

test('服务端重绘打开着的菜单时面板留在触发键下方', async () => {
  const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport: { width: 1160, height: 900 } })
  const { page } = opened
  try {
    await page.click('#pickup-trigger')
    await reaches(page, '#pickup-panel', true)
    await page.waitForFunction(() => document.getElementById('pickup-panel').getAnimations().length === 0)
    for (const scroll of [0, 80, 160]) {
      await page.evaluate((y) => window.scrollTo(0, y), scroll)
      await nextFrame(page)
      await nextFrame(page)
      const before = await page.locator('#pickup-panel').boundingBox()
      const trigger = await page.locator('#pickup-trigger').boundingBox()
      assert.ok(Math.abs(before.y - (trigger.y + trigger.height)) <= 12, `面板 top ${before.y} 不在触发键下沿 ${trigger.y + trigger.height} 附近`)

      await page.evaluate((html) => window.Kxed.patchDomTree(document.getElementById('pickup'), html), menu('pickup'))
      await nextFrame(page)
      await nextFrame(page)
      const after = await page.locator('#pickup-panel').boundingBox()
      assert.ok(Math.abs(after.y - before.y) <= 0.5 && Math.abs(after.x - before.x) <= 0.5, `重绘后面板从 (${before.x}, ${before.y}) 跳到 (${after.x}, ${after.y})`)
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('收起途中的服务端重绘不掐断菜单的淡出', async () => {
  const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport: { width: 1160, height: 900 } })
  const { page } = opened
  try {
    await page.click('#pickup-trigger')
    await reaches(page, '#pickup-panel', true)
    await page.waitForFunction(() => document.getElementById('pickup-panel').getAnimations().length === 0)
    await page.click('#pickup-trigger')
    await page.waitForFunction(() => document.getElementById('pickup-panel').classList.contains('kxed-motion-slide-leave'))
    const leaving = await page.evaluate(
      (html) =>
        [1, 2, 3].map(() => {
          window.Kxed.patchDomTree(document.getElementById('pickup'), html)
          return document.getElementById('pickup-panel').classList.contains('kxed-motion-slide-leave')
        }),
      menu('pickup'),
    )
    assert.deepEqual(leaving, [true, true, true], '重绘删掉了淡出 class')
    await reaches(page, '#pickup-panel', false)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('点击后忙碌中的菜单项不显示禁用灰与禁止光标', async () => {
  const opened = await openPage(browser, body, { head: `<style>${sheets.map(css).join('\n')}</style>`, viewport: { width: 1160, height: 900 } })
  const { page } = opened
  try {
    await page.click('#pickup-trigger')
    await reaches(page, '#pickup-panel', true)
    const look = await page.evaluate(() => {
      const [plain, busy, disabled] = document.querySelectorAll('#pickup-panel .kxed-menu-item')
      busy.setAttribute('aria-disabled', 'true')
      busy.dataset.kxedBusy = 'true'
      disabled.setAttribute('aria-disabled', 'true')
      const pick = (el) => ({ color: getComputedStyle(el).color, cursor: getComputedStyle(el).cursor })
      return { plain: pick(plain), busy: pick(busy), disabled: pick(disabled) }
    })
    assert.deepEqual(look.busy, look.plain, `忙碌项 ${JSON.stringify(look.busy)} 与普通项 ${JSON.stringify(look.plain)} 不同`)
    assert.equal(look.disabled.cursor, 'not-allowed', '真正禁用的项仍显示禁止光标')
  } finally {
    await opened.close()
  }
})
