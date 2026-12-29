import type { Browser, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectReached, launchBrowser } from '#tests/real-browser'
import { aceValue, caret, editable, expectCarrier, field, loaded, tab, toHtml, within } from './richtext-page'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const drawer = (content: string) => `<button id="outside" type="button">outside</button>
  <main data-livecell-page="demo" data-livecell-revision="1">
    <div x-data="kxedDrawer({path:'$drawer.edit', open:false, live:false})" x-effect="kxedSync()">
      <input type="hidden" value="false" x-ref="kxedDrawerState" data-livecell-restore="field:$drawer.edit">
      <button id="open" type="button" x-ref="kxedDrawerTrigger" x-on:click="kxedSet(true)">open</button>
      <div class="kxed-drawer" x-show="kxedOpen()">
        <div class="kxed-drawer-backdrop"></div>
        <section id="panel" role="dialog" aria-modal="true" tabindex="-1" x-ref="kxedDrawerPanel" x-on:keydown.tab="kxedTrap($event)">${content}</section>
      </div>
    </div>
    <button id="behind" type="button">behind</button>
  </main>`

const expectFocused = (page: Page, id: string) => expectReached(page, '', id)
const inBody = (page: Page) =>
  page.evaluate(() => {
    const active = window.defined(document.activeElement) as HTMLIFrameElement
    return active.matches('iframe.jodit-wysiwyg_iframe') && window.defined(active.contentDocument).hasFocus()
  })
const inPanel = (page: Page) => page.evaluate(() => window.element('#panel').contains(document.activeElement))

async function open(page: Page) {
  await page.click('#open')
  await expectFocused(page, 'name')
  // 没有 moveBefore() 的浏览器在抽屉搬进 Portal 时会重新载入 iframe，编辑器随之重建，等它就绪。
  await loaded(page)
  await editable(page).locator('p, li').first().waitFor()
}

// 正文前面有几个模式与宽度按钮不归这里管，按到正文或 limit 次为止；途中焦点一次都不能离开面板。
async function tabToBody(page: Page, key: string, limit = 10) {
  for (let step = 0; step < limit; step += 1) {
    await page.keyboard.press(key)
    expect(await inPanel(page)).toBe(true)
    if (await inBody(page)) return
  }
  expect.unreachable(`${key} 一直没有到达编辑器正文`)
}

it('对话框里 Tab 从两侧都能到达编辑器正文，打字进入正文，离开后仍留在对话框内', async () => {
  await within(browser, drawer(`<input id="name">${field('body', { value: '<p>abc</p>' })}<button id="submit" type="button">go</button>`), async (page) => {
    await open(page)
    await tabToBody(page, 'Tab')
    await page.keyboard.type('X')
    await expectCarrier(page, /X/)
    await page.keyboard.press('Shift+Tab')
    expect(await inBody(page)).toBe(false)
    expect(await inPanel(page)).toBe(true)

    await tabToBody(page, 'Tab')
    await page.keyboard.press('Tab')
    await expectFocused(page, 'submit')
    await page.keyboard.press('Tab')
    await expectFocused(page, 'name')
    await tabToBody(page, 'Shift+Tab')
  })
})

it('点进编辑器正文后按 Tab 仍留在对话框内，并绕回第一个字段', async () => {
  await within(browser, drawer(`<input id="name">${field('body', { value: '<p>abc</p>' })}`), async (page) => {
    await open(page)
    await editable(page).locator('p').click()
    expect(await inBody(page)).toBe(true)
    await page.keyboard.press('Tab')
    await expectFocused(page, 'name')
  })
})

it('点进编辑器正文后按 Tab 直接到下一个字段，不停在工具栏按钮上', async () => {
  await within(browser, drawer(`<input id="name">${field('body', { value: '<p>abc</p>' })}<input id="next">`), async (page) => {
    await open(page)
    await editable(page).locator('p').click()
    await page.keyboard.press('Tab')
    await expectFocused(page, 'next')
  })
})

// 按 key 直到焦点落到 id 上，返回途中进过正文的字段名。
async function bodiesUntil(page: Page, key: string, id: string, limit = 20) {
  const bodies: string[] = []
  for (let step = 0; step < limit; step += 1) {
    await page.keyboard.press(key)
    const active = await page.evaluate(() => {
      const element = window.defined(document.activeElement)
      return { id: element.id, body: element.matches('.jodit-wysiwyg_iframe, .jodit-wysiwyg') && window.defined(element.closest<HTMLElement>('[data-livecell-field]')).dataset.livecellField }
    })
    if (active.id === id) return bodies
    if (active.body) bodies.push(active.body)
  }
  expect.unreachable(`${key} 一直没有到达 #${id}`)
}

for (const preset of ['preserve', 'jodit'] as const) {
  it(`${preset} 预设的编辑器正文在页面和对话框里都只占一个 Tab 停靠点`, async () => {
    const fields = `<input id="name">${field('body', { value: '<p>abc</p>', config: { preset } })}<input id="next">`
    await within(browser, `<main>${fields}</main>`, async (page) => {
      await page.focus('#name')
      expect(await bodiesUntil(page, 'Tab', 'next')).toStrictEqual(['body'])
      await page.keyboard.press('Shift+Tab')
      await page.keyboard.type('X')
      await expectCarrier(page, /X/)
      expect(await bodiesUntil(page, 'Shift+Tab', 'name')).toStrictEqual([])
    })
    await within(browser, drawer(fields), async (page) => {
      await page.click('#open')
      await expectFocused(page, 'name')
      await loaded(page)
      expect(await bodiesUntil(page, 'Tab', 'next')).toStrictEqual(['body'])
      expect(await bodiesUntil(page, 'Shift+Tab', 'name')).toStrictEqual(['body'])
    })
  })
}

it('只读编辑器的正文仍在 Tab 顺序里，禁用的移出', async () => {
  const fields = `<input id="name">${field('open', { value: '<p>a</p>', locked: 'readonly' })}${field('shut', { value: '<p>b</p>', locked: 'disabled' })}<input id="next">`
  await within(browser, `<main>${fields}</main>`, async (page) => {
    await page.focus('#name')
    expect(await bodiesUntil(page, 'Tab', 'next')).toStrictEqual(['open'])
  })
  await within(browser, drawer(fields), async (page) => {
    await page.click('#open')
    await expectFocused(page, 'name')
    await loaded(page)
    expect(await bodiesUntil(page, 'Tab', 'next')).toStrictEqual(['open'])
    expect(await bodiesUntil(page, 'Shift+Tab', 'name')).toStrictEqual(['open'])
  })
})

it('HTML 代码框有名称与按键提示，Esc 退出编辑后 Tab 与 Shift+Tab 都能离开', async () => {
  await within(browser, `<main>${field('body', { value: '<p>abc</p>' })}<button type="button">next</button></main>`, async (page) => {
    await toHtml(page)
    const box = page.getByRole('group', { name: 'body htmlMode' })
    const described = (element: Element) => (element.getAttribute('aria-describedby') ?? '').split(' ').map((id) => document.getElementById(id)?.textContent)
    expect(await box.evaluate(described)).toContain('sourceKeys')
    expect(await page.getByText('sourceKeys').isVisible()).toBe(true)

    await box.focus()
    await page.keyboard.press('Enter')
    const input = page.getByRole('textbox', { name: /^body htmlMode/ })
    expect(await input.evaluate((element) => element === document.activeElement)).toBe(true)
    await page.keyboard.press('Escape')
    expect(await box.evaluate((element) => element === document.activeElement)).toBe(true)
    await page.keyboard.press('Tab')
    expect(await page.getByRole('button', { name: 'next' }).evaluate((element) => element === document.activeElement)).toBe(true)
    expect(await aceValue(page)).toBe('<p>abc</p>')

    await box.focus()
    await page.keyboard.press('Shift+Tab')
    expect(await page.evaluate(() => window.defined(document.activeElement).closest('.ace_scroller') === null)).toBe(true)

    await tab(page, 'rich').click()
    expect(await page.getByText('sourceKeys').isVisible()).toBe(false)
  })
})

it('纯文本代码框有名称，Tab 直接离开，不出现按键提示', async () => {
  await within(browser, `<main>${field('body', { value: '<p>abc</p>', config: { options: { sourceEditor: 'area' } } })}<button type="button">next</button></main>`, async (page) => {
    await tab(page, 'html').click()
    const input = page.getByRole('textbox', { name: 'body htmlMode' })
    await input.focus()
    await page.keyboard.press('Tab')
    expect(await page.getByRole('button', { name: 'next' }).evaluate((element) => element === document.activeElement)).toBe(true)
    expect(await page.getByText('sourceKeys').isVisible()).toBe(false)
  })
})

it('对话框里在列表项上按 Tab 仍是缩进，不离开编辑器', async () => {
  await within(browser, drawer(`<input id="name">${field('body', { value: '<ul><li>one</li><li id="two">two</li></ul>' })}`), async (page) => {
    await open(page)
    await tabToBody(page, 'Tab')
    await caret(page, '#two')
    await page.keyboard.press('Tab')
    expect(await inBody(page)).toBe(true)
    expect(await editable(page).locator('li li').textContent()).toBe('two')
  })
})
