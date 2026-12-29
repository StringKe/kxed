import type { Browser, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectReached, launchBrowser, openPage } from '#tests/real-browser'

// 模态面板里 Tab 的停靠点与顺序。真实富文本编辑器的用例在 src/components/rich-text/__tests__/richtext-tab.browser.test.ts。
let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const expectFocused = (page: Page, id: string) => expectReached(page, '', id)

// 背景在页面根里外各放一个按钮：焦点漏出面板时会停在它们上面。
async function withDrawer(content: string, run: (page: Page) => Promise<void>) {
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
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
}

async function expectWalks(page: Page, key: string, ids: string[]) {
  for (const id of ids) {
    await page.keyboard.press(key)
    await expectFocused(page, id)
  }
}

const FOLD = '<details><summary id="fold">more</summary><input id="folded"></details>'
const radios = (name: string, checked: number) => [1, 2, 3].map((index) => `<label><input type="radio" id="${name}${index}" name="${name}" value="${index}"${index === checked ? ' checked' : ''}>${index}</label>`).join('')

it('对话框以收起的分节开头时，打开后焦点落在第一个输入框，Tab 循环经过分节标题', async () => {
  await withDrawer(`${FOLD}<input id="name"><div id="note" contenteditable="true">note</div>`, async (page) => {
    await expectFocused(page, 'name')
    // 收起的分节里的输入框不可见，不占一站。
    await expectWalks(page, 'Tab', ['note', 'submit', 'close', 'fold', 'name'])
    await expectWalks(page, 'Shift+Tab', ['fold', 'close', 'submit', 'note', 'name', 'fold'])
    await page.keyboard.press('Enter')
    await expectWalks(page, 'Tab', ['folded', 'name'])
  })
})

it('浮层以收起的分节开头时，打开后焦点同样落在第一个控件', async () => {
  const popover = `<div x-data="kxedDisclosure({trigger:'t', panel:'p'})">
    <button id="more" type="button" x-ref="t" x-on:click="toggle('first')">more</button>
    <div role="dialog" tabindex="-1" x-ref="p" x-show="open" x-on:keydown.tab="trap($event)">${FOLD}<button id="apply" type="button">apply</button></div>
  </div>`
  await withDrawer(popover, async (page) => {
    await page.click('#more')
    await expectFocused(page, 'apply')
    await expectWalks(page, 'Tab', ['fold', 'apply'])
  })
})

it('一组单选只占一个 Tab 停靠点：停在选中项，没有选中时停在第一项，方向键仍在组内移动', async () => {
  await withDrawer(`<input id="name">${radios('free', 0)}${radios('set', 2)}`, async (page) => {
    await expectFocused(page, 'name')
    await expectWalks(page, 'Tab', ['free1', 'set2', 'submit'])
    await expectWalks(page, 'Shift+Tab', ['set2', 'free1'])
    await expectWalks(page, 'ArrowDown', ['free2', 'free3'])
    expect(await page.isChecked('#free3')).toBe(true)
    await expectWalks(page, 'Tab', ['set2'])
    await expectWalks(page, 'Shift+Tab', ['free3', 'name'])
  })
})

it('不同表单里 name 相同的单选组各占一个停靠点', async () => {
  await withDrawer(`<form><input type="radio" id="a" name="kind"></form><form><input type="radio" id="b" name="kind"></form>`, async (page) => {
    await expectFocused(page, 'a')
    await expectWalks(page, 'Tab', ['b', 'submit'])
  })
})

it('移出 Tab 顺序的元素不是停靠点，roving tabindex 分组停在当前项', async () => {
  const locked = '<details class="kxed-collapse-panel kxed-collapse-disabled"><summary id="locked" class="kxed-collapse-header" aria-disabled="true" tabindex="-1" x-data="{}" x-on:click="$event.preventDefault()">locked</summary></details>'
  const editor = '<iframe id="frame" tabindex="-1" title="body"></iframe><div id="note" contenteditable="true" tabindex="-1">note</div>'
  const roving = '<button id="day1" type="button" tabindex="-1">1</button><button id="day2" type="button" tabindex="0">2</button><button id="day3" type="button" tabindex="-1">3</button>'
  await withDrawer(`<input id="name">${locked}${editor}${roving}`, async (page) => {
    await expectFocused(page, 'name')
    await expectWalks(page, 'Tab', ['day2', 'submit', 'close', 'name'])
    await expectWalks(page, 'Shift+Tab', ['close', 'submit', 'day2', 'name'])
  })
})

// 从 tabindex="-1" 的元素出发：每一步都先把焦点放回 id 上，再按键看落点。
async function expectLeaves(page: Page, id: string, stops: Record<string, string>) {
  for (const [key, stop] of Object.entries(stops)) {
    await page.focus(`#${id}`)
    await expectWalks(page, key, [stop])
  }
}

it('点过数字步进按钮后，Tab 从该按钮的位置继续', async () => {
  const step = (side: string) => `<button id="${side}" type="button" class="kxed-number-step kxed-number-step-${side}" tabindex="-1" data-kxed-number-step="${side}" aria-label="${side}">${side}</button>`
  const number = `<div class="kxed-input-wrap" data-livecell-number-input><input id="qty" class="kxed-input" type="text" inputmode="numeric" step="any" value="1"><div class="kxed-number-controls">${step('up')}${step('down')}</div></div>`
  await withDrawer(`<input id="name">${number}<input id="next">`, async (page) => {
    await expectFocused(page, 'name')
    for (const [side, key, stop, value] of [
      ['up', 'Tab', 'next', '2'],
      ['up', 'Shift+Tab', 'qty', '3'],
      ['down', 'Tab', 'next', '2'],
      ['down', 'Shift+Tab', 'qty', '1'],
    ]) {
      await page.click(`#${side}`)
      await expectFocused(page, side)
      expect(await page.inputValue('#qty')).toBe(value)
      await expectWalks(page, key, [stop])
    }
  })
})

it('方向键移到某个页签但没有选中时，Tab 从这个页签继续', async () => {
  const tab = (index: number) =>
    `<button id="tab${index}" class="kxed-tab" type="button" role="tab" aria-selected="${index === 0}" aria-controls="panel${index}" tabindex="${index === 0 ? 0 : -1}" x-bind:aria-selected="active === ${index}" x-bind:tabindex="active === ${index} ? 0 : -1" x-on:click="activate(${index})">${index}</button>`
  const panel = (index: number) => `<div id="panel${index}" class="kxed-tab-panel" role="tabpanel" aria-labelledby="tab${index}" x-cloak x-show="active === ${index}"><input id="field${index}"></div>`
  const tabs = `<div class="kxed-tabs" x-data="kxedTabs({active: 0})"><div class="kxed-tab-list" role="tablist" data-livecell-tabs>${[0, 1, 2].map(tab).join('')}</div>${[0, 1, 2].map(panel).join('')}</div>`
  await withDrawer(`<input id="name">${tabs}`, async (page) => {
    await expectFocused(page, 'name')
    await expectWalks(page, 'Tab', ['tab0'])
    await expectWalks(page, 'ArrowRight', ['tab1'])
    await expectWalks(page, 'Tab', ['field0'])
    await expectWalks(page, 'Shift+Tab', ['tab0'])
    await expectWalks(page, 'ArrowRight', ['tab1', 'tab2'])
    await expectWalks(page, 'Shift+Tab', ['tab0', 'name'])
  })
})

it('菜单打开时按 Tab 关闭菜单，并从触发键继续', async () => {
  const item = (index: number) => `<div class="kxed-menu-row" role="none"><button id="item${index}" type="button" class="kxed-menu-item" role="menuitem" tabindex="-1">${index}</button></div>`
  const menu = `<div class="kxed-menu" data-livecell-menu x-data="kxedMenu({trigger: 'kxedMenuTrigger', panel: 'kxedMenuPanel'})" x-on:click.outside="close()" x-on:click="select($event)" x-on:keydown.escape="escape($event)" x-on:keydown.tab="tab($event)">
    <button id="more" type="button" class="kxed-menu-trigger" aria-haspopup="menu" x-ref="kxedMenuTrigger" x-on:click="toggle()" x-on:keydown.arrow-down.prevent="openAt(false)">more</button>
    <div id="items" class="kxed-menu-panel" role="menu" tabindex="-1" x-ref="kxedMenuPanel" x-show="open" x-cloak>${item(1)}${item(2)}</div>
  </div>`
  await withDrawer(`<input id="name">${menu}<input id="next">`, async (page) => {
    await expectFocused(page, 'name')
    for (const [key, stop] of [
      ['Tab', 'next'],
      ['Shift+Tab', 'more'],
    ]) {
      await page.focus('#more')
      await expectWalks(page, 'ArrowDown', ['item1'])
      await expectWalks(page, key, [stop])
      await expectReached(page, '#items', false)
      await expectFocused(page, stop)
    }
  })
})

it('焦点在容器上时，Tab 进入容器，Shift+Tab 到外层停靠点，焦点在对话框自身时首尾循环', async () => {
  await withDrawer('<input id="name"><div id="around" tabindex="0"><div id="box" tabindex="-1"><input id="inside"></div></div>', async (page) => {
    await expectFocused(page, 'name')
    await expectLeaves(page, 'box', { Tab: 'inside', 'Shift+Tab': 'around' })
    await page.evaluate(() => (window.element('[role=dialog]').id = 'dialog'))
    await expectLeaves(page, 'dialog', { Tab: 'close', 'Shift+Tab': 'submit' })
  })
})

it('对话框以可编辑区开头时，打开后焦点落在可编辑区，Tab 越过其中嵌套的可编辑区与链接', async () => {
  await withDrawer('<div id="outer" contenteditable="true">text <a id="link" href="#x">link</a><div id="inner" contenteditable="true">nested</div><button id="chip" type="button">x</button></div><input id="name">', async (page) => {
    await expectFocused(page, 'outer')
    // 可编辑区里的按钮接受焦点，仍占一站。
    await expectWalks(page, 'Tab', ['chip', 'name', 'submit'])
    await expectWalks(page, 'Shift+Tab', ['name', 'chip', 'outer', 'close'])
  })
})

it('禁用的 fieldset 与 inert 区域里的控件不是停靠点，也不会困住焦点', async () => {
  const off = (id: string) => `<input id="${id}"><button type="button">off</button><select></select><textarea></textarea>`
  await withDrawer(`<fieldset disabled>${off('first')}</fieldset><input id="name"><fieldset disabled><legend><input id="allowed"></legend>${off('second')}</fieldset><div inert>${off('third')}</div><input inert>`, async (page) => {
    await expectFocused(page, 'name')
    // 禁用的 fieldset 不禁用它第一个 legend 里的控件。
    await expectWalks(page, 'Tab', ['allowed', 'submit', 'close', 'name'])
    await expectWalks(page, 'Shift+Tab', ['close', 'submit', 'allowed', 'name'])
  })
})

it('Tab 进入 iframe 的文档，离开后落到对话框内相邻的控件', async () => {
  await withDrawer('<input id="name"><iframe id="frame" title="body"></iframe>', async (page) => {
    await expectFocused(page, 'name')
    // 没有 moveBefore() 的浏览器在抽屉搬进 Portal 时会重新载入 iframe，正文等抽屉打开后再设。
    await page.evaluate(() => window.defined(window.element<HTMLIFrameElement>('#frame').contentDocument).body.setAttribute('contenteditable', 'true'))
    await expectWalks(page, 'Tab', ['frame'])
    await page.keyboard.type('hi')
    expect(await page.frameLocator('#frame').locator('body').textContent()).toBe('hi')
    await expectWalks(page, 'Tab', ['submit'])
    await expectWalks(page, 'Shift+Tab', ['frame', 'name'])
    // 正文是最后一站时，浏览器的默认顺序会离开页面；循环要接回面板开头。
    await page.evaluate(() => (window.element<HTMLButtonElement>('#submit').disabled = true))
    await expectWalks(page, 'Tab', ['frame', 'close'])
  })
})

it('对话框里嵌入页面时，Tab 先走完页面内的控件再继续', async () => {
  await withDrawer('<input id="name"><iframe id="frame" title="page"></iframe>', async (page) => {
    await expectFocused(page, 'name')
    await page.evaluate(() => (window.defined(window.element<HTMLIFrameElement>('#frame').contentDocument).body.innerHTML = '<button>play</button>'))
    await expectWalks(page, 'Tab', ['frame'])
    await page.keyboard.press('Tab')
    expect(await page.evaluate(() => (document.activeElement as HTMLIFrameElement).contentDocument?.activeElement?.textContent)).toBe('play')
    await expectWalks(page, 'Tab', ['submit'])
  })
})

it('读不到文档的 iframe 仍是停靠点，且不会困住焦点', async () => {
  await withDrawer('<input id="name"><iframe id="video" sandbox title="video"></iframe>', async (page) => {
    await expectFocused(page, 'name')
    await expectWalks(page, 'Tab', ['video', 'submit'])
    await expectWalks(page, 'Shift+Tab', ['video', 'name'])
  })
})
