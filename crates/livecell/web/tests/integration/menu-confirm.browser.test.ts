import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectReached, launchBrowser, openPage } from '#tests/real-browser'

// 菜单项打开弹窗或确认气泡：菜单收起、焦点回触发键、点遮罩关闭、危险项着色。标记照服务端渲染的属性写。
const css = (...names: string[]) => `<style>[x-cloak]{display:none!important}${names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')}</style>`
const HEAD = css('tokens.css', 'tokens-components.css', 'livecell.css', 'motion.css', 'buttons.css', 'color.css', 'button-variants.css', 'components.css', 'menu.css', 'actions.css', 'overlay.css')

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, MENU, { head: HEAD, viewport: { width: 1000, height: 700 } })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const MENU = `
<div data-livecell-page style="padding: 40px 300px 0 0; text-align: right">
<div class="kxed-menu" data-livecell-menu="" x-data="kxedMenu({trigger: 'kxedMenuTrigger', panel: 'kxedMenuPanel'})" x-on:click.outside="close()" x-on:click="select($event)" x-on:keydown.escape="escape($event)" x-on:keydown.tab="tab($event)">
  <button id="more" class="kxed-button kxed-color-primary kxed-button-filled kxed-menu-trigger" type="button" aria-haspopup="menu" aria-controls="panel" x-ref="kxedMenuTrigger" x-bind:aria-expanded="open ? 'true' : 'false'" x-on:click="toggle()" x-on:keydown.arrow-down.prevent="openAt(false)" x-on:keydown.arrow-up.prevent="openAt(true)">More</button>
  <div id="panel" class="kxed-menu-panel" data-placement="bottom-end" role="menu" aria-labelledby="more" tabindex="-1" x-ref="kxedMenuPanel" x-show="open" x-cloak="" x-transition:enter="kxed-motion-pop-enter" x-transition:leave="kxed-motion-pop-leave">
    <div class="kxed-menu-row" role="none">
      <div class="kxed-action" x-data="kxedDisclosure({trigger: 'kxedActionTrigger', panel: 'kxedModalPanel'})">
        <button id="rotate" class="kxed-button kxed-menu-item kxed-color-primary" role="menuitem" tabindex="-1" x-ref="kxedActionTrigger" x-on:click="show('entry')" type="button">Rotate</button>
        <div id="modal" class="kxed-modal" data-kxed-backdrop-close="true" x-show="open" x-cloak="" x-transition:enter="kxed-modal-enter" x-transition:enter-start="kxed-modal-hidden" x-transition:leave="kxed-modal-leave" x-transition:leave-end="kxed-modal-hidden" x-on:keydown.escape.window="escape($event)">
          <div id="backdrop" class="kxed-modal-backdrop" data-kxed-backdrop-close="true" x-on:click="dismiss()"></div>
          <div class="kxed-modal-panel" role="dialog" aria-modal="true" aria-labelledby="mh" tabindex="-1" x-ref="kxedModalPanel" x-on:keydown.tab="trap($event)">
            <div class="kxed-modal-header"><h2 id="mh" class="kxed-modal-heading">Rotate?</h2><button id="mclose" class="kxed-close-button kxed-modal-close" type="button" aria-label="Close" x-on:click="dismiss()">x</button></div>
            <div class="kxed-modal-footer"><button id="mcancel" class="kxed-button kxed-color-primary kxed-button-default" x-on:click="dismiss()" type="button">Cancel</button><button class="kxed-button kxed-color-primary kxed-button-filled" type="button">Confirm</button></div>
          </div>
        </div>
      </div>
    </div>
    <div class="kxed-menu-divider" role="separator"></div>
    <div class="kxed-menu-row" role="none">
      <div class="kxed-overlay-anchor kxed-popconfirm" x-data="kxedDisclosure({trigger: 'kxedPopconfirmTrigger', panel: 'kxedPopconfirmPanel'})" x-on:click.outside="release()" x-on:keydown.escape="escape($event)">
        <button id="delete" class="kxed-button kxed-button-subtle kxed-menu-item kxed-color-danger" role="menuitem" tabindex="-1" aria-haspopup="dialog" x-ref="kxedPopconfirmTrigger" x-on:click="toggle('kxedPopconfirmCancel')" x-bind:aria-expanded="open ? 'true' : 'false'" type="button">Delete</button>
        <div id="bubble" class="kxed-overlay-panel kxed-popconfirm-panel" data-placement="top" role="alertdialog" aria-labelledby="bt" tabindex="-1" x-ref="kxedPopconfirmPanel" x-show="open" x-cloak="" x-on:keydown.tab="trap($event)" x-transition:enter="kxed-motion-pop-enter" x-transition:leave="kxed-motion-pop-leave">
          <p id="bt" class="kxed-popconfirm-title">Delete?</p>
          <div class="kxed-popconfirm-actions"><button id="bcancel" class="kxed-button kxed-color-primary kxed-button-default" x-ref="kxedPopconfirmCancel" x-on:click="dismiss()" data-kxed-size="xs" type="button">Cancel</button><button class="kxed-button kxed-color-danger kxed-button-filled" data-kxed-size="xs" type="button">Confirm</button></div>
        </div>
      </div>
    </div>
  </div>
</div>
</div>`

const expectHidden = (page: Page, selector: string) => expectReached(page, selector, false)
const expectShown = (page: Page, selector: string) => expectReached(page, selector, true)

it('点击打开菜单时焦点停在面板上且没有高亮项，按方向键才进入菜单项', async () => {
  await within(async (page) => {
    await page.click('#more')
    await expectShown(page, '#panel')
    await expectReached(page, '', 'panel')
    const bg = await page.evaluate(() => getComputedStyle(window.element('#rotate')).backgroundColor)
    expect(bg, '第一项没有聚焦高亮').toBe('rgba(0, 0, 0, 0)')
    await page.keyboard.press('ArrowDown')
    await expectReached(page, '', 'rotate')
    await page.keyboard.press('ArrowUp')
    await expectReached(page, '', 'delete')
  })
})

it('菜单里的删除项使用危险色文字', async () => {
  await within(async (page) => {
    await page.click('#more')
    await expectShown(page, '#panel')
    const [danger, regular] = await page.evaluate(() => ['delete', 'rotate'].map((id) => getComputedStyle(window.element(`#${id}`)).color))
    expect(danger).not.toBe(regular)
    const red = await page.evaluate(() => {
      const probe = document.createElement('span')
      probe.style.color = 'var(--kxed-danger-text)'
      document.body.append(probe)
      return getComputedStyle(probe).color
    })
    expect(danger).toBe(red)
  })
})

for (const opener of ['click', 'ArrowDown']) {
  it(`经 ${opener} 打开菜单再从菜单项打开弹窗，关闭后焦点回到菜单按钮`, async () => {
    await within(async (page) => {
      for (const closer of ['Escape', '#mclose', '#backdrop', '#mcancel']) {
        if (opener === 'click') await page.click('#more')
        else {
          await page.focus('#more')
          await page.keyboard.press(opener)
        }
        await expectShown(page, '#panel')
        if (opener === 'click') await page.click('#rotate')
        else {
          await expectReached(page, '', 'rotate')
          await page.keyboard.press('Enter')
        }
        await expectShown(page, '#modal')
        await expectHidden(page, '#panel')
        await expectReached(page, '', 'mcancel')
        if (closer === 'Escape') await page.keyboard.press('Escape')
        else if (closer === '#backdrop') await page.mouse.click(5, 5)
        else await page.click(closer)
        await expectHidden(page, '#modal')
        await expectReached(page, '', 'more')
        expect(await page.getAttribute('#more', 'aria-expanded')).toBe('false')
      }
    })
  }, 15_000)
}

it('从菜单项打开确认气泡时菜单本体隐藏，按 Escape 同时关闭气泡与菜单', async () => {
  await within(async (page) => {
    await page.click('#more')
    await expectShown(page, '#panel')
    await page.click('#delete')
    await expectShown(page, '#bubble')
    await expectReached(page, '', 'bcancel')
    expect(await page.evaluate(() => getComputedStyle(window.element('#rotate')).visibility)).toBe('hidden')
    await page.keyboard.press('Escape')
    await expectHidden(page, '#bubble')
    await expectHidden(page, '#panel')
    await expectReached(page, '', 'more')
  })
})

it.each([
  [1000, 700],
  [1280, 810],
  [800, 650],
  [1440, 900],
])('%i × %i 菜单还在进场时打开确认气泡，动画结束后确认按钮仍靠近所点的菜单项', async (width, height) => {
  await within(async (page) => {
    await page.setViewportSize({ width, height })
    await page.evaluate(() => {
      const panel = window.element('#panel')
      panel.style.setProperty('--kxed-motion-slide-scale-from', '1')
      panel.style.setProperty('--kxed-motion-slide-shift', '0px')
      panel.style.animationDuration = '1s'
    })
    await page.click('#more')
    await expectShown(page, '#panel')
    await page.waitForFunction(() => window.element('#panel').getAnimations().length > 0)
    await page.click('#delete', { force: true })
    await expectShown(page, '#bubble')
    await expectReached(page, '', 'bcancel')
    await page.waitForFunction(() => window.element('#panel').getAnimations({ subtree: true }).length === 0)
    const item = defined(await page.locator('#delete').boundingBox(), '删除项的包围盒')
    const bubble = defined(await page.locator('#bubble').boundingBox(), '气泡的包围盒')
    const viewport = defined(page.viewportSize(), '视口')
    expect(bubble.x >= 0 && bubble.x + bubble.width <= viewport.width, JSON.stringify(bubble)).toBeTruthy()
    expect(bubble.y >= 0 && bubble.y + bubble.height <= viewport.height, JSON.stringify(bubble)).toBeTruthy()
    expect(bubble.x < item.x + item.width && bubble.x + bubble.width > item.x, JSON.stringify({ item, bubble })).toBeTruthy()
    await page.click('#bcancel')
    await expectHidden(page, '#panel')
  })
})

it('取消确认气泡时菜单一起关闭', async () => {
  await within(async (page) => {
    await page.click('#more')
    await expectShown(page, '#panel')
    await page.click('#delete')
    await expectShown(page, '#bubble')
    await page.click('#bcancel')
    await expectHidden(page, '#bubble')
    await expectHidden(page, '#panel')
    await expectReached(page, '', 'more')
  })
})
