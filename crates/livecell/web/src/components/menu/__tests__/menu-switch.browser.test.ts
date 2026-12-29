import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectReached, launchBrowser, openPage } from '#tests/real-browser'

type OverlapWindow = typeof window & { overlap: string[][] }

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

const styles = ['tokens', 'tokens-components', 'motion', 'menu', 'account-menus'].map((name) => readFileSync(ASSETS + name + '.css', 'utf8')).join('\n')
const slide = 'x-cloak x-transition:enter="kxed-motion-pop-enter" x-transition:leave="kxed-motion-pop-leave"'
const submenu = `
  <div x-data="kxedSubmenu()">
    <button id="more" role="menuitem" tabindex="-1" aria-haspopup="menu" x-on:keydown.arrow-right.prevent="expand($event)" x-bind:aria-expanded="sub ? 'true' : 'false'">More</button>
    <div id="sub" class="kxed-menu-panel kxed-menu-submenu" role="menu" x-show="sub" x-on:keydown.escape="escape($event)" ${slide}>
      <button id="inner" role="menuitem" tabindex="-1">Inner</button>
    </div>
  </div>`

function menu(id: string, className = 'kxed-menu') {
  return `
    <div class="${className}" data-livecell-menu x-data="kxedMenu({trigger:'kxedMenuTrigger', panel:'kxedMenuPanel'})"
         x-on:click.outside="close()" x-on:click="select($event)" x-on:keydown.escape="escape($event)" x-on:keydown.tab="tab($event)">
      <button id="${id}" type="button" aria-haspopup="menu" x-ref="kxedMenuTrigger" x-bind:aria-expanded="open ? 'true' : 'false'"
              x-on:click="toggle()" x-on:keydown.arrow-down.prevent="openAt(false)" x-on:keydown.arrow-up.prevent="openAt(true)">${id}</button>
      <div id="${id}-panel" class="${className}-panel" role="menu" tabindex="-1" x-ref="kxedMenuPanel" x-show="open" ${slide}>
        <button id="${id}-first" role="menuitem" tabindex="-1">First</button>
        ${id === 'layout' ? submenu : ''}
        <button id="${id}-last" role="menuitem" tabindex="-1">Last</button>
      </div>
    </div>`
}

async function within(run: (page: Page) => Promise<void>) {
  const body = `<header>${menu('layout')}<span>${menu('account', 'kxed-user-menu')}</span>${menu('theme')}</header><button id="outside">Outside</button>`
  const opened = await openPage(browser, body, { head: `<style>[x-cloak]{display:none!important}${styles}</style>` })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

it('按 ArrowDown 与 ArrowUp 在顶栏菜单间切换，焦点不回到原触发键', async () => {
  await within(async (page) => {
    await page.click('#layout')
    await expectReached(page, '', 'layout-panel')
    await page.focus('#account')
    await page.keyboard.press('ArrowDown')
    await expectReached(page, '', 'account-first')
    expect(await page.getAttribute('#layout', 'aria-expanded')).toBe('false')
    await expectReached(page, '#layout-panel', false)
    await page.focus('#theme')
    await page.keyboard.press('ArrowUp')
    await expectReached(page, '', 'theme-last')
    await expectReached(page, '#account-panel', false)
    await page.keyboard.press('Escape')
    await expectReached(page, '', 'theme')
    await expectReached(page, '#theme-panel', false)
  })
})

it('子菜单留在所属根菜单内，切走再切回时复位', async () => {
  await within(async (page) => {
    await page.click('#layout')
    await expectReached(page, '', 'layout-panel')
    await page.keyboard.press('ArrowDown')
    await expectReached(page, '', 'layout-first')
    await page.keyboard.press('ArrowDown')
    await expectReached(page, '', 'more')
    await page.keyboard.press('ArrowRight')
    await expectReached(page, '', 'inner')
    expect(await page.getAttribute('#layout', 'aria-expanded')).toBe('true')
    await page.focus('#account')
    await page.keyboard.press('ArrowDown')
    await expectReached(page, '', 'account-first')
    await expectReached(page, '#sub', false)
    await page.focus('#layout')
    await page.keyboard.press('ArrowUp')
    await expectReached(page, '', 'layout-last')
    expect(await page.getAttribute('#more', 'aria-expanded')).toBe('false')
    await expectReached(page, '#sub', false)
  })
})

it('切换菜单时任何一帧都不同时画出两个根面板，淡出期间也一样', async () => {
  await within(async (page) => {
    await page.click('#layout')
    await expectReached(page, '', 'layout-panel')
    await page.evaluate(() => {
      ;(window as OverlapWindow).overlap = []
      function sample() {
        const visible = [...document.querySelectorAll('[data-livecell-menu] > [role=menu]')].filter((panel) => panel.checkVisibility({ opacityProperty: true, visibilityProperty: true }))
        if (visible.length > 1) (window as OverlapWindow).overlap.push(visible.map((panel) => panel.id))
        else requestAnimationFrame(sample)
      }
      sample()
    })
    await page.click('#theme')
    await expectReached(page, '', 'theme-panel')
    await expectReached(page, '#layout-panel', false)
    await page.click('#layout')
    await expectReached(page, '', 'layout-panel')
    await expectReached(page, '#theme-panel', false)
    expect(await page.evaluate(() => (window as OverlapWindow).overlap)).toStrictEqual([])
    await page.keyboard.press('Tab')
    await expectReached(page, '', 'account')
    await expectReached(page, '#layout-panel', false)
    await page.keyboard.press('ArrowDown')
    await expectReached(page, '', 'account-first')
    await page.click('#outside')
    await expectReached(page, '', 'outside')
    await expectReached(page, '#account-panel', false)
  })
})

it('同一帧内打开多个菜单时只有最后一个取得焦点', async () => {
  await within(async (page) => {
    await page.evaluate(() => {
      window.element('#layout').click()
      window.element('#account').click()
      window.element('#theme').click()
    })
    await expectReached(page, '', 'theme-panel')
    await expectReached(page, '#layout-panel', false)
    await expectReached(page, '#account-panel', false)
    expect(await page.getAttribute('#theme', 'aria-expanded')).toBe('true')
  })
})

it('同级菜单切换时，前一个面板在本帧退出布局', async () => {
  await within(async (page) => {
    const ids = ['layout', 'account', 'theme']
    for (const first of ids) {
      for (const last of ids) {
        if (first === last) continue
        await page.evaluate((id) => window.element(`#${id}`).click(), first)
        await expectReached(page, '#' + first + '-panel', true)
        const previous = await page.evaluate(
          ([first, last]) => {
            window.element(`#${last}`).click()
            return window.element(`#${first}-panel`).getClientRects().length
          },
          [first, last],
        )
        expect(previous, `${first} → ${last}`).toBe(0)
        await expectReached(page, '#' + last + '-panel', true)
        await page.evaluate((id) => window.element(`#${id}`).click(), last)
        await expectReached(page, '#' + last + '-panel', false)
      }
    }
  })
})
