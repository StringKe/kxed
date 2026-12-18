import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage, reaches } from './support/real-browser.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

const styles = ['tokens', 'tokens-components', 'motion', 'menu', 'account-menus'].map((name) => readFileSync(new URL(`../../assets/${name}.css`, import.meta.url), 'utf8')).join('\n')
const slide = 'x-cloak x-transition:enter="kxed-motion-slide-enter" x-transition:leave="kxed-motion-slide-leave"'
const submenu = `
  <div x-data="kxedSubmenu()">
    <button id="more" role="menuitem" tabindex="-1" aria-haspopup="menu" x-on:keydown.arrow-right.prevent="expand($event)" x-bind:aria-expanded="sub ? 'true' : 'false'">More</button>
    <div id="sub" class="kxed-menu-panel kxed-menu-submenu" role="menu" x-show="sub" x-on:keydown.escape="escape($event)" ${slide}>
      <button id="inner" role="menuitem" tabindex="-1">Inner</button>
    </div>
  </div>`

function menu(id, className = 'kxed-menu') {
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

async function within(run) {
  const body = `<header>${menu('layout')}<span>${menu('account', 'kxed-user-menu')}</span>${menu('theme')}</header><button id="outside">Outside</button>`
  const opened = await openPage(browser, body, { head: `<style>[x-cloak]{display:none!important}${styles}</style>` })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

test('ArrowDown and ArrowUp switch between topbar menus without returning focus to the old trigger', async () => {
  await within(async (page) => {
    await page.click('#layout')
    await reaches(page, '', 'layout-panel')
    await page.focus('#account')
    await page.keyboard.press('ArrowDown')
    await reaches(page, '', 'account-first')
    assert.equal(await page.getAttribute('#layout', 'aria-expanded'), 'false')
    await reaches(page, '#layout-panel', false)
    await page.focus('#theme')
    await page.keyboard.press('ArrowUp')
    await reaches(page, '', 'theme-last')
    await reaches(page, '#account-panel', false)
    await page.keyboard.press('Escape')
    await reaches(page, '', 'theme')
    await reaches(page, '#theme-panel', false)
  })
})

test('a submenu stays inside its root and resets when switching away and back', async () => {
  await within(async (page) => {
    await page.click('#layout')
    await reaches(page, '', 'layout-panel')
    await page.keyboard.press('ArrowDown')
    await reaches(page, '', 'layout-first')
    await page.keyboard.press('ArrowDown')
    await reaches(page, '', 'more')
    await page.keyboard.press('ArrowRight')
    await reaches(page, '', 'inner')
    assert.equal(await page.getAttribute('#layout', 'aria-expanded'), 'true')
    await page.focus('#account')
    await page.keyboard.press('ArrowDown')
    await reaches(page, '', 'account-first')
    await reaches(page, '#sub', false)
    await page.focus('#layout')
    await page.keyboard.press('ArrowUp')
    await reaches(page, '', 'layout-last')
    assert.equal(await page.getAttribute('#more', 'aria-expanded'), 'false')
    await reaches(page, '#sub', false)
  })
})

test('switching menus never paints two root panels, including during the leave animation', async () => {
  await within(async (page) => {
    await page.click('#layout')
    await reaches(page, '', 'layout-panel')
    await page.evaluate(() => {
      window.overlap = []
      function sample() {
        const visible = [...document.querySelectorAll('[data-livecell-menu] > [role=menu]')].filter((panel) => panel.checkVisibility({ opacityProperty: true, visibilityProperty: true }))
        if (visible.length > 1) window.overlap.push(visible.map((panel) => panel.id))
        else requestAnimationFrame(sample)
      }
      sample()
    })
    await page.click('#theme')
    await reaches(page, '', 'theme-panel')
    await reaches(page, '#layout-panel', false)
    await page.click('#layout')
    await reaches(page, '', 'layout-panel')
    await reaches(page, '#theme-panel', false)
    assert.deepEqual(await page.evaluate(() => window.overlap), [])
    await page.keyboard.press('Tab')
    await reaches(page, '', 'account')
    await reaches(page, '#layout-panel', false)
    await page.keyboard.press('ArrowDown')
    await reaches(page, '', 'account-first')
    await page.click('#outside')
    await reaches(page, '', 'outside')
    await reaches(page, '#account-panel', false)
  })
})

test('only the last menu in the same frame takes focus', async () => {
  await within(async (page) => {
    await page.evaluate(() => {
      document.querySelector('#layout').click()
      document.querySelector('#account').click()
      document.querySelector('#theme').click()
    })
    await reaches(page, '', 'theme-panel')
    await reaches(page, '#layout-panel', false)
    await reaches(page, '#account-panel', false)
    assert.equal(await page.getAttribute('#theme', 'aria-expanded'), 'true')
  })
})

test('同级菜单切换时，前一个面板在本帧退出布局', async () => {
  await within(async (page) => {
    const ids = ['layout', 'account', 'theme']
    for (const first of ids) {
      for (const last of ids) {
        if (first === last) continue
        await page.evaluate((id) => document.getElementById(id).click(), first)
        await reaches(page, '#' + first + '-panel', true)
        const previous = await page.evaluate(
          ([first, last]) => {
            document.getElementById(last).click()
            return document.getElementById(first + '-panel').getClientRects().length
          },
          [first, last],
        )
        assert.equal(previous, 0, `${first} → ${last}`)
        await reaches(page, '#' + last + '-panel', true)
        await page.evaluate((id) => document.getElementById(id).click(), last)
        await reaches(page, '#' + last + '-panel', false)
      }
    }
  })
})
