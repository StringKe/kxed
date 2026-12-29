import { expect, it } from 'vite-plus/test'
import { nextFrame } from '#tests/real-browser'
import { useBrowser, value } from '#tests/within'

const within = useBrowser()

// 生产代码不用 $data，全局类型里没有它。
type AlpineData = typeof window.Alpine & { $data: (element: Element) => { modal: boolean } }

it('kxedSearch 的方向键在已渲染的选项间移动，Enter 激活当前项', async () => {
  const body = `<div x-data="{picked:''}"><div x-data="kxedSearch({open:false})" x-on:click.outside="close()"><input id="q" x-on:input="reset()" x-on:keydown.arrow-down.prevent="next()" x-on:keydown.arrow-up.prevent="previous()" x-on:keydown.enter.prevent="activate()" x-bind:aria-expanded="open"><div x-ref="panel" x-show="open"><button role="option" type="button" x-on:click="picked = 'a'">a</button><button role="option" type="button" x-on:click="picked = 'b'">b</button></div></div><p id="picked" x-text="picked"></p></div>`
  await within(body, async (page) => {
    await page.fill('#q', 'x')
    expect(await page.getAttribute('#q', 'aria-expanded')).toBe('true')
    for (const key of ['ArrowDown', 'ArrowDown', 'ArrowDown', 'ArrowUp', 'ArrowDown']) await page.keyboard.press(key)
    await page.keyboard.press('Enter')
    expect(await page.textContent('#picked')).toBe('b')
  })
})

it('kxedSearch 面板打开时按 Escape 只关闭面板，不清空搜索框、不关闭外层对话框', async () => {
  const body = `<div id="outer" x-data="{modal:true}" x-on:keydown.escape="modal = false"><div x-data="kxedSearch({open:false})" x-on:keydown.escape="escape($event)"><input id="q" type="search" x-bind:aria-activedescendant="activeId()" x-on:input="reset()" x-on:keydown.arrow-down.prevent="next()" x-on:keydown.home.prevent="first()" x-on:keydown.end.prevent="last()"><div id="panel" x-ref="panel" x-show="open"><a id="hit-0" role="option" href="#a">a</a><a id="hit-1" role="option" href="#b">b</a></div></div></div>`
  await within(body, async (page) => {
    await page.fill('#q', 'ab')
    await page.keyboard.press('End')
    expect(await page.getAttribute('#q', 'aria-activedescendant')).toBe('hit-1')
    await page.keyboard.press('Home')
    expect(await page.getAttribute('#q', 'aria-activedescendant')).toBe('hit-0')
    await page.keyboard.press('Escape')
    await nextFrame(page)
    expect(await page.isVisible('#panel')).toBe(false)
    expect(await page.getAttribute('#q', 'aria-activedescendant')).toBe(null)
    expect(await value(page, '#q')).toBe('ab')
    expect(await page.evaluate(() => (window.Alpine as AlpineData).$data(window.element('#outer')).modal)).toBe(true)
    await page.keyboard.press('Escape')
    expect(await value(page, '#q'), '面板已关闭时 Escape 交还浏览器').toBe('')
    expect(await page.evaluate(() => (window.Alpine as AlpineData).$data(window.element('#outer')).modal)).toBe(false)
  })
})

it('kxedSearch 焦点用 Tab 移出搜索框后结果面板收起，移回来再打开', async () => {
  const body = `<div x-data="kxedSearch({open:false})" x-on:focusout="focusOut($event)"><input type="search" aria-label="Search" x-on:focus="show()" x-on:input="reset()"><div x-ref="panel" x-show="open"><a role="option" href="#a">hit</a></div></div><button type="button">next</button>`
  await within(body, async (page) => {
    const hit = page.getByRole('option', { name: 'hit' })
    await page.getByRole('searchbox', { name: 'Search' }).fill('ab')
    await hit.waitFor({ state: 'visible' })
    await page.keyboard.press('Tab')
    await nextFrame(page)
    expect(await hit.isVisible(), '焦点进到结果里时面板保持展开').toBe(true)
    await page.keyboard.press('Tab')
    await hit.waitFor({ state: 'hidden' })
    await page.keyboard.press('Shift+Tab')
    await hit.waitFor({ state: 'visible' })
  })
})

// 结果晚于 Escape 到达：服务端按有结果渲染 open:true，morph 改写 x-data 后面板仍保持用户的收起，下一次输入才重新打开。
it('kxedSearch 在结果到达前被收起的面板，结果 morph 进来后保持收起', async () => {
  const shell = (open: boolean, results: string) => `<div id="search" x-data="kxedSearch({open:${open}})" x-on:keydown.escape="escape($event)" x-on:click.outside="close()"><input id="q" type="search" x-on:input="reset()" x-on:focus="show()"><div id="panel" x-ref="panel" x-show="open">${results}</div></div>`
  await within(`<div id="host">${shell(false, '')}</div>`, async (page) => {
    const morph = (html: string) => page.evaluate((next) => window.defined(window.Kxed?.patchDomTree)(window.element('#search'), next), html)
    await page.fill('#q', 'ab')
    await page.keyboard.press('Escape')
    await morph(shell(true, '<a role="option" href="#a">a</a>'))
    await nextFrame(page)
    expect(await page.isVisible('#panel')).toBe(false)
    await page.type('#q', 'c')
    await nextFrame(page)
    expect(await page.isVisible('#panel')).toBe(true)
    await morph(shell(true, '<a role="option" href="#b">b</a>'))
    await nextFrame(page)
    expect(await page.isVisible('#panel')).toBe(true)
  })
})
