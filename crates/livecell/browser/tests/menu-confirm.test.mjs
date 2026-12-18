import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage, reaches } from './support/real-browser.mjs'

// 菜单项打开弹窗或确认气泡：菜单收起、焦点回触发键、点遮罩关闭、危险项着色。标记照服务端渲染的属性写。
const ASSETS = fileURLToPath(new URL('../../assets/', import.meta.url))
const css = (...names) => `<style>[x-cloak]{display:none!important}${names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')}</style>`
const HEAD = css('tokens.css', 'tokens-components.css', 'livecell.css', 'motion.css', 'buttons.css', 'color.css', 'components.css', 'menu.css', 'actions.css', 'overlay.css')

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(run) {
  const opened = await openPage(browser, MENU, { head: HEAD, viewport: { width: 1000, height: 700 } })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

const MENU = `
<div data-livecell-page style="padding: 40px 300px 0 0; text-align: right">
<div class="kxed-menu" data-livecell-menu="" x-data="kxedMenu({trigger: 'kxedMenuTrigger', panel: 'kxedMenuPanel'})" x-on:click.outside="close()" x-on:click="select($event)" x-on:keydown.escape="escape($event)" x-on:keydown.tab="tab($event)">
  <button id="more" class="kxed-button kxed-color-primary kxed-button-filled kxed-menu-trigger" type="button" aria-haspopup="menu" aria-controls="panel" x-ref="kxedMenuTrigger" x-bind:aria-expanded="open ? 'true' : 'false'" x-on:click="toggle()" x-on:keydown.arrow-down.prevent="openAt(false)" x-on:keydown.arrow-up.prevent="openAt(true)">More</button>
  <div id="panel" class="kxed-menu-panel" data-placement="bottom-end" role="menu" aria-labelledby="more" tabindex="-1" x-ref="kxedMenuPanel" x-show="open" x-cloak="" x-transition:enter="kxed-motion-slide-enter" x-transition:leave="kxed-motion-slide-leave">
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
        <div id="bubble" class="kxed-overlay-panel kxed-popconfirm-panel" data-placement="top" role="alertdialog" aria-labelledby="bt" tabindex="-1" x-ref="kxedPopconfirmPanel" x-show="open" x-cloak="" x-on:keydown.tab="trap($event)" x-transition:enter="kxed-motion-zoom-enter" x-transition:leave="kxed-motion-zoom-leave">
          <p id="bt" class="kxed-popconfirm-title">Delete?</p>
          <div class="kxed-popconfirm-actions"><button id="bcancel" class="kxed-button kxed-color-primary kxed-button-default" x-ref="kxedPopconfirmCancel" x-on:click="dismiss()" data-kxed-size="xs" type="button">Cancel</button><button class="kxed-button kxed-color-danger kxed-button-filled" data-kxed-size="xs" type="button">Confirm</button></div>
        </div>
      </div>
    </div>
  </div>
</div>
</div>`

const hidden = (page, selector) => reaches(page, selector, false)
const shown = (page, selector) => reaches(page, selector, true)

test('opening by click leaves focus on the panel and no item is highlighted; arrow keys then enter the items', async () => {
  await within(async (page) => {
    await page.click('#more')
    await shown(page, '#panel')
    await reaches(page, '', 'panel')
    const bg = await page.evaluate(() => getComputedStyle(document.getElementById('rotate')).backgroundColor)
    assert.equal(bg, 'rgba(0, 0, 0, 0)', 'the first item carries no focus highlight')
    await page.keyboard.press('ArrowDown')
    await reaches(page, '', 'rotate')
    await page.keyboard.press('ArrowUp')
    await reaches(page, '', 'delete')
  })
})

test('delete items in the menu use the danger text color', async () => {
  await within(async (page) => {
    await page.click('#more')
    await shown(page, '#panel')
    const [danger, regular] = await page.evaluate(() => ['delete', 'rotate'].map((id) => getComputedStyle(document.getElementById(id)).color))
    assert.notEqual(danger, regular)
    const red = await page.evaluate(() => {
      const probe = document.createElement('span')
      probe.style.color = 'var(--kxed-danger-text)'
      document.body.append(probe)
      return getComputedStyle(probe).color
    })
    assert.equal(danger, red)
  })
})

for (const opener of ['click', 'ArrowDown']) {
  test(`a menu item that opens a modal returns focus to the menu button after ${opener}`, async () => {
    await within(async (page) => {
      for (const closer of ['Escape', '#mclose', '#backdrop', '#mcancel']) {
        if (opener === 'click') await page.click('#more')
        else {
          await page.focus('#more')
          await page.keyboard.press(opener)
        }
        await shown(page, '#panel')
        if (opener === 'click') await page.click('#rotate')
        else {
          await reaches(page, '', 'rotate')
          await page.keyboard.press('Enter')
        }
        await shown(page, '#modal')
        await hidden(page, '#panel')
        await reaches(page, '', 'mcancel')
        if (closer === 'Escape') await page.keyboard.press('Escape')
        else if (closer === '#backdrop') await page.mouse.click(5, 5)
        else await page.click(closer)
        await hidden(page, '#modal')
        await reaches(page, '', 'more')
        assert.equal(await page.getAttribute('#more', 'aria-expanded'), 'false')
      }
    })
  }, 15_000)
}

test('a menu item that opens a confirm bubble hides the menu body, and Escape closes bubble and menu together', async () => {
  await within(async (page) => {
    await page.click('#more')
    await shown(page, '#panel')
    await page.click('#delete')
    await shown(page, '#bubble')
    await reaches(page, '', 'bcancel')
    assert.equal(await page.evaluate(() => getComputedStyle(document.getElementById('rotate')).visibility), 'hidden')
    await page.keyboard.press('Escape')
    await hidden(page, '#bubble')
    await hidden(page, '#panel')
    await reaches(page, '', 'more')
  })
})

test.each([
  [1000, 700],
  [1280, 810],
  [800, 650],
  [1440, 900],
])('%i × %i 菜单还在进场时打开确认气泡，动画结束后确认按钮仍靠近所点的菜单项', async (width, height) => {
  await within(async (page) => {
    await page.setViewportSize({ width, height })
    await page.evaluate(() => {
      const panel = document.getElementById('panel')
      panel.style.setProperty('--kxed-motion-slide-scale-from', '1')
      panel.style.setProperty('--kxed-motion-slide-shift', '0px')
      panel.style.animationDuration = '1s'
    })
    await page.click('#more')
    await shown(page, '#panel')
    await page.waitForFunction(() => document.getElementById('panel').getAnimations().length > 0)
    await page.click('#delete', { force: true })
    await shown(page, '#bubble')
    await reaches(page, '', 'bcancel')
    await page.waitForFunction(() => document.getElementById('panel').getAnimations({ subtree: true }).length === 0)
    const item = await page.locator('#delete').boundingBox()
    const bubble = await page.locator('#bubble').boundingBox()
    assert.ok(bubble.x >= 0 && bubble.x + bubble.width <= page.viewportSize().width, JSON.stringify(bubble))
    assert.ok(bubble.y >= 0 && bubble.y + bubble.height <= page.viewportSize().height, JSON.stringify(bubble))
    assert.ok(bubble.x < item.x + item.width && bubble.x + bubble.width > item.x, JSON.stringify({ item, bubble }))
    await page.click('#bcancel')
    await hidden(page, '#panel')
  })
})

test('cancelling the confirm bubble also closes the menu', async () => {
  await within(async (page) => {
    await page.click('#more')
    await shown(page, '#panel')
    await page.click('#delete')
    await shown(page, '#bubble')
    await page.click('#bcancel')
    await hidden(page, '#bubble')
    await hidden(page, '#panel')
    await reaches(page, '', 'more')
  })
})
