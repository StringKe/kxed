import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage, reaches } from '#tests/real-browser'

// 模态面板里 Tab 的停靠点与顺序。真实富文本编辑器的用例在 src/components/rich-text/__tests__/richtext-tab.browser.test.mjs。
let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const focused = (page, id) => reaches(page, '', id)

// 背景在页面根里外各放一个按钮：焦点漏出面板时会停在它们上面。
async function withDrawer(content, run) {
  const { page, failures, close } = await openPage(
    browser,
    `<button id="outside" type="button">outside</button>
    <main data-livecell-page="demo" data-livecell-revision="1">
      <div x-data="kxedDrawer({path:'$drawer.edit', open:false, live:false})" x-effect="kxedSync()">
        <input type="hidden" value="false" x-ref="kxedDrawerState" data-livecell-restore="field:$drawer.edit">
        <button id="open" type="button" x-ref="kxedDrawerTrigger" x-on:click="kxedSet(true)">open</button>
        <div class="kxed-drawer" x-show="kxedOpen()">
          <div class="kxed-drawer-backdrop"></div>
          <section role="dialog" aria-modal="true" tabindex="-1" x-ref="kxedDrawerPanel" x-on:keydown.tab="kxedTrap($event)">
            <button id="close" type="button" class="kxed-close-button">x</button>
            ${content}
            <button id="submit" type="button">go</button>
          </section>
        </div>
      </div>
      <button id="behind" type="button">behind</button>
    </main>`,
  )
  try {
    await page.click('#open')
    await run(page)
    assert.deepEqual(await failures(), [])
  } finally {
    await close()
  }
}

async function walks(page, key, ids) {
  for (const id of ids) {
    await page.keyboard.press(key)
    await focused(page, id)
  }
}

const FOLD = '<details><summary id="fold">more</summary><input id="folded"></details>'
const radios = (name, checked) => [1, 2, 3].map((index) => `<label><input type="radio" id="${name}${index}" name="${name}" value="${index}"${index === checked ? ' checked' : ''}>${index}</label>`).join('')

test('a dialog that starts with a folded section opens on its first input, and Tab loops through the section title', async () => {
  await withDrawer(`${FOLD}<input id="name"><div id="note" contenteditable="true">note</div>`, async (page) => {
    await focused(page, 'name')
    // 收起的分节里的输入框不可见，不占一站。
    await walks(page, 'Tab', ['note', 'submit', 'close', 'fold', 'name'])
    await walks(page, 'Shift+Tab', ['fold', 'close', 'submit', 'note', 'name', 'fold'])
    await page.keyboard.press('Enter')
    await walks(page, 'Tab', ['folded', 'name'])
  })
})

test('a popover that starts with a folded section also opens on its first control', async () => {
  const popover = `<div x-data="kxedDisclosure({trigger:'t', panel:'p'})">
    <button id="more" type="button" x-ref="t" x-on:click="toggle('first')">more</button>
    <div role="dialog" tabindex="-1" x-ref="p" x-show="open" x-on:keydown.tab="trap($event)">${FOLD}<button id="apply" type="button">apply</button></div>
  </div>`
  await withDrawer(popover, async (page) => {
    await page.click('#more')
    await focused(page, 'apply')
    await walks(page, 'Tab', ['fold', 'apply'])
  })
})

test('a radio group is one Tab stop: the checked option, else the first, and arrow keys still move inside it', async () => {
  await withDrawer(`<input id="name">${radios('free', 0)}${radios('set', 2)}`, async (page) => {
    await focused(page, 'name')
    await walks(page, 'Tab', ['free1', 'set2', 'submit'])
    await walks(page, 'Shift+Tab', ['set2', 'free1'])
    await walks(page, 'ArrowDown', ['free2', 'free3'])
    assert.equal(await page.isChecked('#free3'), true)
    await walks(page, 'Tab', ['set2'])
    await walks(page, 'Shift+Tab', ['free3', 'name'])
  })
})

test('radio groups with the same name in different forms are separate stops', async () => {
  await withDrawer(`<form><input type="radio" id="a" name="kind"></form><form><input type="radio" id="b" name="kind"></form>`, async (page) => {
    await focused(page, 'a')
    await walks(page, 'Tab', ['b', 'submit'])
  })
})

test('elements taken out of the Tab order are not stops, and a roving group stops on its current item', async () => {
  const locked = '<details class="kxed-collapse-panel kxed-collapse-disabled"><summary id="locked" class="kxed-collapse-header" aria-disabled="true" tabindex="-1" x-data="{}" x-on:click="$event.preventDefault()">locked</summary></details>'
  const editor = '<iframe id="frame" tabindex="-1" title="body"></iframe><div id="note" contenteditable="true" tabindex="-1">note</div>'
  const roving = '<button id="day1" type="button" tabindex="-1">1</button><button id="day2" type="button" tabindex="0">2</button><button id="day3" type="button" tabindex="-1">3</button>'
  await withDrawer(`<input id="name">${locked}${editor}${roving}`, async (page) => {
    await focused(page, 'name')
    await walks(page, 'Tab', ['day2', 'submit', 'close', 'name'])
    await walks(page, 'Shift+Tab', ['close', 'submit', 'day2', 'name'])
  })
})

// 从 tabindex="-1" 的元素出发：每一步都先把焦点放回 id 上，再按键看落点。
async function leaves(page, id, stops) {
  for (const [key, stop] of Object.entries(stops)) {
    await page.focus(`#${id}`)
    await walks(page, key, [stop])
  }
}

test('Tab continues from a number stepper after it was clicked', async () => {
  const step = (side) => `<button id="${side}" type="button" class="kxed-number-step kxed-number-step-${side}" tabindex="-1" data-kxed-number-step="${side}" aria-label="${side}">${side}</button>`
  const number = `<div class="kxed-input-wrap" data-livecell-number-input><input id="qty" class="kxed-input" type="text" inputmode="numeric" step="any" value="1"><div class="kxed-number-controls">${step('up')}${step('down')}</div></div>`
  await withDrawer(`<input id="name">${number}<input id="next">`, async (page) => {
    await focused(page, 'name')
    for (const [side, key, stop, value] of [
      ['up', 'Tab', 'next', '2'],
      ['up', 'Shift+Tab', 'qty', '3'],
      ['down', 'Tab', 'next', '2'],
      ['down', 'Shift+Tab', 'qty', '1'],
    ]) {
      await page.click(`#${side}`)
      await focused(page, side)
      assert.equal(await page.inputValue('#qty'), value)
      await walks(page, key, [stop])
    }
  })
})

test('Tab continues from a tab that the arrow keys moved to without selecting it', async () => {
  const tab = (index) =>
    `<button id="tab${index}" class="kxed-tab" type="button" role="tab" aria-selected="${index === 0}" aria-controls="panel${index}" tabindex="${index === 0 ? 0 : -1}" x-bind:aria-selected="active === ${index}" x-bind:tabindex="active === ${index} ? 0 : -1" x-on:click="activate(${index})">${index}</button>`
  const panel = (index) => `<div id="panel${index}" class="kxed-tab-panel" role="tabpanel" aria-labelledby="tab${index}" x-cloak x-show="active === ${index}"><input id="field${index}"></div>`
  const tabs = `<div class="kxed-tabs" x-data="kxedTabs({active: 0})"><div class="kxed-tab-list" role="tablist" data-livecell-tabs>${[0, 1, 2].map(tab).join('')}</div>${[0, 1, 2].map(panel).join('')}</div>`
  await withDrawer(`<input id="name">${tabs}`, async (page) => {
    await focused(page, 'name')
    await walks(page, 'Tab', ['tab0'])
    await walks(page, 'ArrowRight', ['tab1'])
    await walks(page, 'Tab', ['field0'])
    await walks(page, 'Shift+Tab', ['tab0'])
    await walks(page, 'ArrowRight', ['tab1', 'tab2'])
    await walks(page, 'Shift+Tab', ['tab0', 'name'])
  })
})

test('Tab closes an open menu and continues from its button', async () => {
  const item = (index) => `<div class="kxed-menu-row" role="none"><button id="item${index}" type="button" class="kxed-menu-item" role="menuitem" tabindex="-1">${index}</button></div>`
  const menu = `<div class="kxed-menu" data-livecell-menu x-data="kxedMenu({trigger: 'kxedMenuTrigger', panel: 'kxedMenuPanel'})" x-on:click.outside="close()" x-on:click="select($event)" x-on:keydown.escape="escape($event)" x-on:keydown.tab="tab($event)">
    <button id="more" type="button" class="kxed-menu-trigger" aria-haspopup="menu" x-ref="kxedMenuTrigger" x-on:click="toggle()" x-on:keydown.arrow-down.prevent="openAt(false)">more</button>
    <div id="items" class="kxed-menu-panel" role="menu" tabindex="-1" x-ref="kxedMenuPanel" x-show="open" x-cloak>${item(1)}${item(2)}</div>
  </div>`
  await withDrawer(`<input id="name">${menu}<input id="next">`, async (page) => {
    await focused(page, 'name')
    for (const [key, stop] of [
      ['Tab', 'next'],
      ['Shift+Tab', 'more'],
    ]) {
      await page.focus('#more')
      await walks(page, 'ArrowDown', ['item1'])
      await walks(page, key, [stop])
      await reaches(page, '#items', false)
      await focused(page, stop)
    }
  })
})

test('Tab from a focused container enters it, Shift+Tab reaches the stop around it, and the dialog itself loops', async () => {
  await withDrawer('<input id="name"><div id="around" tabindex="0"><div id="box" tabindex="-1"><input id="inside"></div></div>', async (page) => {
    await focused(page, 'name')
    await leaves(page, 'box', { Tab: 'inside', 'Shift+Tab': 'around' })
    await page.evaluate(() => (document.querySelector('[role=dialog]').id = 'dialog'))
    await leaves(page, 'dialog', { Tab: 'close', 'Shift+Tab': 'submit' })
  })
})

test('a dialog that starts with an editable region opens in it, and Tab gets past the regions and links nested inside', async () => {
  await withDrawer('<div id="outer" contenteditable="true">text <a id="link" href="#x">link</a><div id="inner" contenteditable="true">nested</div><button id="chip" type="button">x</button></div><input id="name">', async (page) => {
    await focused(page, 'outer')
    // 可编辑区里的按钮接受焦点，仍占一站。
    await walks(page, 'Tab', ['chip', 'name', 'submit'])
    await walks(page, 'Shift+Tab', ['name', 'chip', 'outer', 'close'])
  })
})

test('controls in a disabled fieldset or an inert area are not stops and do not hold the focus', async () => {
  const off = (id) => `<input id="${id}"><button type="button">off</button><select></select><textarea></textarea>`
  await withDrawer(`<fieldset disabled>${off('first')}</fieldset><input id="name"><fieldset disabled><legend><input id="allowed"></legend>${off('second')}</fieldset><div inert>${off('third')}</div><input inert>`, async (page) => {
    await focused(page, 'name')
    // 禁用的 fieldset 不禁用它第一个 legend 里的控件。
    await walks(page, 'Tab', ['allowed', 'submit', 'close', 'name'])
    await walks(page, 'Shift+Tab', ['close', 'submit', 'allowed', 'name'])
  })
})

test('Tab enters the document of an iframe and leaves it for the neighbours inside the dialog', async () => {
  await withDrawer('<input id="name"><iframe id="frame" title="body"></iframe>', async (page) => {
    await focused(page, 'name')
    // 没有 moveBefore() 的浏览器在抽屉搬进 Portal 时会重新载入 iframe，正文等抽屉打开后再设。
    await page.evaluate(() => document.getElementById('frame').contentDocument.body.setAttribute('contenteditable', 'true'))
    await walks(page, 'Tab', ['frame'])
    await page.keyboard.type('hi')
    assert.equal(await page.frameLocator('#frame').locator('body').textContent(), 'hi')
    await walks(page, 'Tab', ['submit'])
    await walks(page, 'Shift+Tab', ['frame', 'name'])
    // 正文是最后一站时，浏览器的默认顺序会离开页面；循环要接回面板开头。
    await page.evaluate(() => (document.getElementById('submit').disabled = true))
    await walks(page, 'Tab', ['frame', 'close'])
  })
})

test('Tab visits the controls of a page embedded in the dialog before moving on', async () => {
  await withDrawer('<input id="name"><iframe id="frame" title="page"></iframe>', async (page) => {
    await focused(page, 'name')
    await page.evaluate(() => (document.getElementById('frame').contentDocument.body.innerHTML = '<button>play</button>'))
    await walks(page, 'Tab', ['frame'])
    await page.keyboard.press('Tab')
    assert.equal(await page.evaluate(() => document.activeElement.contentDocument?.activeElement.textContent), 'play')
    await walks(page, 'Tab', ['submit'])
  })
})

test('an iframe whose document cannot be reached is still a stop and does not hold the focus', async () => {
  await withDrawer('<input id="name"><iframe id="video" sandbox title="video"></iframe>', async (page) => {
    await focused(page, 'name')
    await walks(page, 'Tab', ['video', 'submit'])
    await walks(page, 'Shift+Tab', ['video', 'name'])
  })
})
