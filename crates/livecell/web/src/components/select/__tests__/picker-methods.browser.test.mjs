import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage, reaches } from '#tests/real-browser'

// 标记照服务端输出写：指令只调 kxedPicker 的方法。
const HEAD = `<style>[x-cloak]{display:none!important}${['tokens.css', 'pickers.css', 'select-dropdown.css'].map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')}</style>`

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

async function withPage(body, run) {
  const opened = await openPage(browser, body, { head: HEAD })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

const option = (id, label) => `<button id="${id}" type="button" role="option" class="kxed-select-option" data-livecell-label="${label}" x-show="matches($el)">${label}</button>`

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

test('local search filters options and groups and shows the empty notice', async () => {
  await withPage(SEARCHABLE, async (page) => {
    await page.click('#label')
    await reaches(page, '#popup', true)
    await reaches(page, '#empty', false)

    await page.fill('#search', 'DUB')
    await reaches(page, '#sharjah', false)
    await reaches(page, '#dubai', true)
    await reaches(page, '#uae', true)
    await reaches(page, '#uk', false)
    await reaches(page, '#empty', false)

    await page.fill('#search', 'zzz')
    await reaches(page, '#uae', false)
    await reaches(page, '#empty', true)
  })
})

test('options patched in by the server during a search update the filter, its groups and the empty notice', async () => {
  await withPage(SEARCHABLE, async (page) => {
    const patch = (from, to) =>
      page.evaluate(
        ([before, after]) => {
          const list = document.querySelector('[role="listbox"]')
          window.Kxed.patchDomTree(list, list.outerHTML.replace(before, after))
        },
        [from, to],
      )
    await page.click('#label')
    await reaches(page, '#popup', true)
    await page.fill('#search', 'fuj')
    await reaches(page, '#empty', true)
    await reaches(page, '#uae', false)

    // 加载更多：新选项落进已有分组。
    await patch('<button id="dubai"', `${option('fujairah', 'Fujairah')}<button id="dubai"`)
    await reaches(page, '#fujairah', true)
    await reaches(page, '#empty', false)
    await reaches(page, '#dubai', false)

    await page.fill('#search', 'leeds')
    await reaches(page, '#empty', true)
    await patch('data-livecell-label="London"', 'data-livecell-label="Leeds"')
    await reaches(page, '#london', true)
    await reaches(page, '#empty', false)
  })
})

test('a select trigger toggles by click and keyboard, while its clear key never opens it', async () => {
  await withPage(SEARCHABLE, async (page) => {
    await page.click('#clear-icon')
    await reaches(page, '#popup', false)
    await page.click('#label')
    await reaches(page, '#popup', true)
    // 标签移除键在展开时点下去会收起浮层。每个键只点一次：点过的键会等服务端回应而停用。
    await page.click('#remove')
    await reaches(page, '#popup', false)

    for (const key of ['Enter', 'Space', 'ArrowDown']) {
      await page.focus('#trigger')
      await page.keyboard.press(key)
      await reaches(page, '#popup', true)
      await reaches(page, '#dubai', true)
      await page.click('#outside')
      await reaches(page, '#popup', false)
    }

    await page.click('#label')
    await reaches(page, '#popup', true)
    await page.focus('#trigger')
    await page.keyboard.press('Enter')
    await reaches(page, '#popup', false)
  })
})

test('a search trigger opens on click and typing, not from its clear key, and closes on Tab', async () => {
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
    await reaches(page, '#popup', false)
    await page.click('#input')
    await reaches(page, '#popup', true)
    await page.keyboard.press('Tab')
    await reaches(page, '#popup', false)
    // Tab 进入即展开；收起后直接打字再展开。
    await page.keyboard.press('Shift+Tab')
    await reaches(page, '#popup', true)
    await page.keyboard.press('Tab')
    await reaches(page, '#popup', false)
    await page.focus('#input')
    await reaches(page, '#popup', false)
    await page.keyboard.press('a')
    await reaches(page, '#popup', true)
  })
})

test('picking closes the popup only for options marked data-kxed-close', async () => {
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
    await reaches(page, '#popup', true)
    await page.click('#leaf-label')
    await reaches(page, '#popup', false)
    await page.click('#trigger')
    await reaches(page, '#popup', true)
    await page.click('#trigger')
    await reaches(page, '#popup', false)
  })
})
