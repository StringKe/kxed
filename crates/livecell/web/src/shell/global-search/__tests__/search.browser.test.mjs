import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { nextFrame } from '#tests/real-browser'
import { useBrowser, value } from '#tests/within'

const within = useBrowser()

test('kxedSearch moves the active option within the rendered options and activates it on Enter', async () => {
  const body = `<div x-data="{picked:''}"><div x-data="kxedSearch({open:false})" x-on:click.outside="close()"><input id="q" x-on:input="reset()" x-on:keydown.arrow-down.prevent="next()" x-on:keydown.arrow-up.prevent="previous()" x-on:keydown.enter.prevent="activate()" x-bind:aria-expanded="open"><div x-ref="panel" x-show="open"><button role="option" type="button" x-on:click="picked = 'a'">a</button><button role="option" type="button" x-on:click="picked = 'b'">b</button></div></div><p id="picked" x-text="picked"></p></div>`
  await within(body, async (page) => {
    await page.fill('#q', 'x')
    assert.equal(await page.getAttribute('#q', 'aria-expanded'), 'true')
    for (const key of ['ArrowDown', 'ArrowDown', 'ArrowDown', 'ArrowUp', 'ArrowDown']) await page.keyboard.press(key)
    await page.keyboard.press('Enter')
    assert.equal(await page.textContent('#picked'), 'b')
  })
})

test('kxedSearch closes an open panel on Escape without clearing the search input or closing an outer dialog', async () => {
  const body = `<div id="outer" x-data="{modal:true}" x-on:keydown.escape="modal = false"><div x-data="kxedSearch({open:false})" x-on:keydown.escape="escape($event)"><input id="q" type="search" x-bind:aria-activedescendant="activeId()" x-on:input="reset()" x-on:keydown.arrow-down.prevent="next()" x-on:keydown.home.prevent="first()" x-on:keydown.end.prevent="last()"><div id="panel" x-ref="panel" x-show="open"><a id="hit-0" role="option" href="#a">a</a><a id="hit-1" role="option" href="#b">b</a></div></div></div>`
  await within(body, async (page) => {
    await page.fill('#q', 'ab')
    await page.keyboard.press('End')
    assert.equal(await page.getAttribute('#q', 'aria-activedescendant'), 'hit-1')
    await page.keyboard.press('Home')
    assert.equal(await page.getAttribute('#q', 'aria-activedescendant'), 'hit-0')
    await page.keyboard.press('Escape')
    await nextFrame(page)
    assert.equal(await page.isVisible('#panel'), false)
    assert.equal(await page.getAttribute('#q', 'aria-activedescendant'), null)
    assert.equal(await value(page, '#q'), 'ab')
    assert.equal(await page.evaluate(() => window.Alpine.$data(document.getElementById('outer')).modal), true)
    await page.keyboard.press('Escape')
    assert.equal(await value(page, '#q'), '', 'a closed panel leaves Escape to the browser')
    assert.equal(await page.evaluate(() => window.Alpine.$data(document.getElementById('outer')).modal), false)
  })
})

// 结果晚于 Escape 到达：服务端按有结果渲染 open:true，morph 改写 x-data 后面板仍保持用户的收起，下一次输入才重新打开。
test('kxedSearch keeps a panel dismissed before the results arrive closed after the results morph in', async () => {
  const shell = (open, results) => `<div id="search" x-data="kxedSearch({open:${open}})" x-on:keydown.escape="escape($event)" x-on:click.outside="close()"><input id="q" type="search" x-on:input="reset()" x-on:focus="show()"><div id="panel" x-ref="panel" x-show="open">${results}</div></div>`
  await within(`<div id="host">${shell(false, '')}</div>`, async (page) => {
    const morph = (html) => page.evaluate((next) => window.Kxed.patchDomTree(document.getElementById('search'), next), html)
    await page.fill('#q', 'ab')
    await page.keyboard.press('Escape')
    await morph(shell(true, '<a role="option" href="#a">a</a>'))
    await nextFrame(page)
    assert.equal(await page.isVisible('#panel'), false)
    await page.type('#q', 'c')
    await nextFrame(page)
    assert.equal(await page.isVisible('#panel'), true)
    await morph(shell(true, '<a role="option" href="#b">b</a>'))
    await nextFrame(page)
    assert.equal(await page.isVisible('#panel'), true)
  })
})
