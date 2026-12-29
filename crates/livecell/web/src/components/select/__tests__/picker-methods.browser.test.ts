import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectReached, launchBrowser, openPage } from '#tests/real-browser'

// 标记照服务端输出写：指令只调 kxedPicker 的方法。
const HEAD = `<style>[x-cloak]{display:none!important}${['tokens.css', 'pickers.css', 'select-dropdown.css'].map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')}</style>`

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

async function withPage(body: string, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, body, { head: HEAD })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const option = (id: string, label: string) => `<button id="${id}" type="button" role="option" class="kxed-select-option" data-livecell-label="${label}" x-show="matches($el)">${label}</button>`

const SEARCHABLE = `
    <button id="outside" type="button">outside</button>
    <div class="kxed-select-panel kxed-picker-root" x-data="kxedPicker({search:''})" x-on:keydown.escape="escape($event)" x-on:click.outside="close()">
      <div id="trigger" class="kxed-select-trigger" role="combobox" tabindex="0" x-on:click="toggleFromTrigger($event)" x-on:keydown.enter.prevent="toggle()" x-on:keydown.space.prevent="toggle()" x-on:keydown.arrow-down.prevent="show()">
        <button id="clear" type="button" data-livecell-click="$field.clear"><span id="clear-icon">x</span></button><button id="remove" type="button" data-livecell-click="$field.toggle">y</button><span id="label">Pick</span>
      </div>
      <div id="popup" class="kxed-select-dropdown" x-show="open" x-cloak="">
        <input id="search" type="search" class="kxed-options-search" x-model="search">
        <div role="listbox">
          <div id="uae" role="group" x-show="matchesGroup($el)">${option('dubai', 'Dubai')}${option('sharjah', 'Sharjah')}</div>
          <div id="uk" role="group" x-show="matchesGroup($el)">${option('london', 'London')}</div>
        </div>
        <p id="empty" x-show="noMatch()" x-cloak="">No matching options</p>
      </div>
    </div>`

it('本地搜索过滤选项与分组，全部不匹配时显示空提示', async () => {
  await withPage(SEARCHABLE, async (page) => {
    await page.click('#label')
    await expectReached(page, '#popup', true)
    await expectReached(page, '#empty', false)

    await page.fill('#search', 'DUB')
    await expectReached(page, '#sharjah', false)
    await expectReached(page, '#dubai', true)
    await expectReached(page, '#uae', true)
    await expectReached(page, '#uk', false)
    await expectReached(page, '#empty', false)

    await page.fill('#search', 'zzz')
    await expectReached(page, '#uae', false)
    await expectReached(page, '#empty', true)
  })
})

it('搜索中服务端补丁带来新选项时，过滤结果、分组与空提示随之更新', async () => {
  await withPage(SEARCHABLE, async (page) => {
    const patch = (from: string, to: string) =>
      page.evaluate(
        ([before, after]: string[]) => {
          const list = window.element('[role="listbox"]')
          window.defined(window.Kxed?.patchDomTree)(list, list.outerHTML.replace(before, after))
        },
        [from, to],
      )
    await page.click('#label')
    await expectReached(page, '#popup', true)
    await page.fill('#search', 'fuj')
    await expectReached(page, '#empty', true)
    await expectReached(page, '#uae', false)

    // 加载更多：新选项落进已有分组。
    await patch('<button id="dubai"', `${option('fujairah', 'Fujairah')}<button id="dubai"`)
    await expectReached(page, '#fujairah', true)
    await expectReached(page, '#empty', false)
    await expectReached(page, '#dubai', false)

    await page.fill('#search', 'leeds')
    await expectReached(page, '#empty', true)
    await patch('data-livecell-label="London"', 'data-livecell-label="Leeds"')
    await expectReached(page, '#london', true)
    await expectReached(page, '#empty', false)
  })
})

it('选择触发键可用点击与键盘开合，清除键从不打开浮层', async () => {
  await withPage(SEARCHABLE, async (page) => {
    await page.click('#clear-icon')
    await expectReached(page, '#popup', false)
    await page.click('#label')
    await expectReached(page, '#popup', true)
    // 标签移除键在展开时点下去会收起浮层。每个键只点一次：点过的键会等服务端回应而停用。
    await page.click('#remove')
    await expectReached(page, '#popup', false)

    for (const key of ['Enter', 'Space', 'ArrowDown']) {
      await page.focus('#trigger')
      await page.keyboard.press(key)
      await expectReached(page, '#popup', true)
      await expectReached(page, '#dubai', true)
      await page.click('#outside')
      await expectReached(page, '#popup', false)
    }

    await page.click('#label')
    await expectReached(page, '#popup', true)
    await page.focus('#trigger')
    await page.keyboard.press('Enter')
    await expectReached(page, '#popup', false)
  })
})

it('搜索触发框点击或输入时打开，清除键不打开，按 Tab 收起', async () => {
  const body = `
    <div class="kxed-select-panel kxed-picker-root" x-data="kxedPicker({search:''})" x-on:click.outside="close()">
      <div class="kxed-select-trigger kxed-select-search-trigger" x-on:click="showFromTrigger($event)">
        <input id="input" type="text" class="kxed-select-search-input" role="combobox" x-model="search" x-on:keyup.tab="show()" x-on:input="show()" x-on:keydown.arrow-down="show()" x-on:keydown.tab="close()">
        <button id="clear" type="button" data-livecell-click="$field.clear">x</button>
      </div>
      <div id="popup" class="kxed-select-dropdown" x-show="open" x-cloak="">list</div>
    </div>`
  await withPage(body, async (page) => {
    await page.click('#clear')
    await expectReached(page, '#popup', false)
    await page.click('#input')
    await expectReached(page, '#popup', true)
    await page.keyboard.press('Tab')
    await expectReached(page, '#popup', false)
    // Tab 进入即展开；收起后直接打字再展开。
    await page.keyboard.press('Shift+Tab')
    await expectReached(page, '#popup', true)
    await page.keyboard.press('Tab')
    await expectReached(page, '#popup', false)
    await page.focus('#input')
    await expectReached(page, '#popup', false)
    await page.keyboard.press('a')
    await expectReached(page, '#popup', true)
  })
})

it('只有带 data-kxed-close 的选项被点击时才收起浮层', async () => {
  const body = `
    <div class="kxed-picker-root" x-data="kxedPicker()">
      <button id="trigger" type="button" x-on:click="toggle()">Region</button>
      <div id="popup" class="kxed-picker-popup" x-show="open" x-cloak="">
        <div x-on:click="closeOnPick($event)">
          <button id="branch" type="button">Asia</button>
          <button id="leaf" type="button" data-kxed-close=""><span id="leaf-label">Dubai</span></button>
        </div>
      </div>
    </div>`
  await withPage(body, async (page) => {
    await page.click('#trigger')
    await page.click('#branch')
    await expectReached(page, '#popup', true)
    await page.click('#leaf-label')
    await expectReached(page, '#popup', false)
    await page.click('#trigger')
    await expectReached(page, '#popup', true)
    await page.click('#trigger')
    await expectReached(page, '#popup', false)
  })
})
