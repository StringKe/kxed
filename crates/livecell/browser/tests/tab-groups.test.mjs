import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage } from './support/real-browser.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const css = ['tokens.css', 'tokens-components.css', 'livecell.css', 'components.css', 'tabs.css', 'tab-groups.css'].map((name) => readFileSync(new URL('../../assets/' + name, import.meta.url), 'utf8')).join('\n')

const GROUPS = [
  ['India', [1, 2]],
  ['Pakistan', [3, 4]],
]
const own = (index) => GROUPS.findIndex(([, members]) => members.includes(index))
const tab = (index) =>
  `<button id="t-${index}" class="kxed-tab" type="button" role="tab" aria-selected="${index === 0}" aria-controls="p-${index}" tabindex="${index === 0 ? 0 : -1}"${own(index) < 0 ? ' x-bind:hidden="!shows(-1)"' : ''} x-bind:aria-selected="active === ${index}" x-bind:tabindex="active === ${index} ? 0 : -1" x-on:click="select(${index}, ${own(index)})">Language ${index}</button>`
const frame = ([name, members], group) => `<span class="kxed-tab-group" role="presentation" data-kxed-tone="${group}" x-bind:hidden="!shows(${group})" x-bind:data-kxed-bare="group >= 0"><span class="kxed-tab-group-name" id="g-${group}" aria-hidden="true">${name}</span>${members.map(tab).join('')}</span>`
const pick = (label, group, controls) =>
  `<button id="f-${group}" class="kxed-tab" type="button" role="tab" aria-selected="${group === -1}" tabindex="${group === -1 ? 0 : -1}" x-bind:aria-selected="group === ${group}" x-bind:tabindex="group === ${group} ? 0 : -1" x-on:click="pick(${group})"${controls ? ` aria-controls="${controls}"` : ''}>${label}</button>`
const panel = (index) => `<div id="p-${index}" class="kxed-tab-panel" role="tabpanel" aria-labelledby="t-${index}" x-cloak x-show="active === ${index}"><div data-livecell-field><input id="i-${index}" name="n${index}"></div></div>`
const INK = '<span class="kxed-tab-ink" aria-hidden="true"></span>'
const row = `<div id="row" class="kxed-tab-list kxed-tab-group-filter" role="tablist" data-livecell-tabs x-data="kxedTabGroups({tabs:'lang',group:-1})">${pick('All', -1)}${GROUPS.map(([name, members], group) => pick(name, group, members.map((index) => `p-${index}`).join(' '))).join('')}${INK}</div>`
// 与 SDUI Tabs::with_group_filter 的输出同构：页签 0 不分组，1、2 与 3、4 各一组，筛选那一排隔着别的内容。
const html = (note = '') => `<div id="host" style="width:320px"><div id="top">${row}</div><p>${note}</p>
  <div class="kxed-tabs" x-data="kxedTabGroups({tabs:'lang',active:0,group:-1,own:-1,first:[1, 3]})">
    <div id="strip" class="kxed-tab-list" role="tablist" data-livecell-tabs>${tab(0)}${GROUPS.map(frame).join('')}${INK}</div>
    ${[0, 1, 2, 3, 4].map(panel).join('')}
  </div></div>`

async function within(run) {
  const opened = await openPage(browser, html(), { head: '<link rel="stylesheet" href="/tabs.css">', files: { '/tabs.css': { type: 'text/css', body: css } } })
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

const shownTabs = (page) => page.evaluate(() => Array.from(document.querySelectorAll('#strip [role=tab]')).flatMap((tab) => (tab.getClientRects().length > 0 ? [tab.id] : [])))
const selected = (page, list = '#strip') => page.evaluate((list) => document.querySelector(list + ' [role=tab][aria-selected=true]').id, list)

test('filtering shows one group, moves the selection into it and keeps every field in the document', async () => {
  await within(async (page) => {
    assert.deepEqual(await shownTabs(page), ['t-0', 't-1', 't-2', 't-3', 't-4'])
    assert.equal(await page.isVisible('#g-1'), true)
    await page.click('#f-1')
    await page.waitForFunction(() => document.getElementById('t-3').getAttribute('aria-selected') === 'true')
    assert.deepEqual(await shownTabs(page), ['t-3', 't-4'])
    assert.equal(await page.isVisible('#g-1'), false)
    assert.equal(await selected(page, '#row'), 'f-1')
    // Alpine 的 x-show 用 setTimeout 显示元素，面板比页签的 aria-selected 晚一拍。
    await page.locator('#i-3').waitFor({ state: 'visible' })
    assert.equal(await page.locator('input').count(), 5)

    await page.click('#t-4')
    await page.click('#f--1')
    await page.waitForFunction(() => document.getElementById('t-0').getClientRects().length > 0)
    assert.equal(await selected(page), 't-4')
    await page.click('#f-1')
    await nextFrame(page)
    assert.equal(await selected(page), 't-4')
  })
})

test('arrow keys, Home and End stay on the visible tabs', async () => {
  await within(async (page) => {
    await page.click('#f-0')
    await page.waitForFunction(() => document.getElementById('t-0').hidden)
    await page.focus('#t-1')
    const seen = []
    for (const key of ['ArrowRight', 'ArrowRight', 'ArrowLeft', 'Home', 'End']) {
      await page.keyboard.press(key)
      seen.push(await page.evaluate(() => document.activeElement.id))
    }
    assert.deepEqual(seen, ['t-2', 't-1', 't-2', 't-1', 't-2'])
  })
})

test('the ink sits under the label inside a frame and under the whole tab elsewhere, and the strip keeps its height', async () => {
  await within(async (page) => {
    const height = await page.evaluate(() => document.getElementById('strip').clientHeight)
    for (const target of ['#t-1', '#f-0', '#f-1', '#f--1', '#t-0', '#f-0']) {
      await page.click(target)
      await page.waitForFunction(() => {
        const list = document.getElementById('strip')
        const ink = list.querySelector('.kxed-tab-ink').getBoundingClientRect()
        const tab = list.querySelector('[role=tab][aria-selected=true]')
        const box = tab.getBoundingClientRect()
        const framed = tab.closest('.kxed-tab-group:not([data-kxed-bare])')
        const inset = framed ? 12 : 0
        const floor = framed ? framed.getBoundingClientRect().bottom - 1 : list.getBoundingClientRect().bottom
        return Math.abs(ink.left - box.left - inset) < 1 && Math.abs(ink.width - box.width + inset * 2) < 1 && Math.abs(ink.bottom - floor) < 1
      })
      // 指示条接手后页签自己的底线要收起，否则组内页签会有两条线。
      await page.waitForFunction(() => getComputedStyle(document.querySelector('#strip [aria-selected=true]')).borderBottomColor === 'rgba(0, 0, 0, 0)')
      assert.equal(await page.evaluate(() => document.getElementById('strip').clientHeight), height)
    }
  })
})

test('a narrow strip scrolls inside its own box', async () => {
  await within(async (page) => {
    const box = await page.evaluate(() => {
      const list = document.getElementById('strip')
      return { scrolls: list.scrollWidth > list.clientWidth, width: list.getBoundingClientRect().width, page: document.documentElement.scrollWidth <= window.innerWidth }
    })
    assert.deepEqual(box, { scrolls: true, width: 320, page: true })
  })
})

test('filter tabs total the errors of a hidden group and opening its tab switches the group', async () => {
  await within(async (page) => {
    await page.click('#f-0')
    await page.evaluate(() => {
      for (const id of ['i-3', 'i-4']) document.getElementById(id).setAttribute('aria-invalid', 'true')
    })
    await page.waitForFunction(() => document.getElementById('f-1').getAttribute('data-kxed-errors') === '2')
    assert.equal(await page.getAttribute('#f-0', 'data-kxed-errors'), null)
    // 校验失败时 runtime 直接点击收起的页签。
    await page.evaluate(() => document.getElementById('t-4').click())
    await page.waitForFunction(() => document.getElementById('t-4').getClientRects().length > 0)
    assert.deepEqual(await shownTabs(page), ['t-3', 't-4'])
    assert.equal(await selected(page, '#row'), 'f-1')
  })
})

test('a live update of the page or of the filter row alone keeps the chosen group, tab and error totals', async () => {
  await within(async (page) => {
    await page.click('#f-1')
    await page.click('#t-4')
    await page.evaluate(() => document.getElementById('i-3').setAttribute('aria-invalid', 'true'))
    await page.waitForFunction(() => document.getElementById('f-1').hasAttribute('data-kxed-errors'))
    const steps = [
      ['host', html('updated')],
      ['top', `<div id="top">${row}</div>`],
    ]
    for (const [id, next] of steps) {
      await page.evaluate(
        ([id, next]) => {
          window.Kxed.patchDomTree(document.getElementById(id), next)
          document.getElementById('i-3').setAttribute('aria-invalid', 'true')
          window.$kxed.hooks.emit('morph.updated', { element: document.getElementById(id) })
        },
        [id, next],
      )
      await nextFrame(page)
      assert.equal(await page.textContent('#host p'), 'updated')
      assert.deepEqual(await shownTabs(page), ['t-3', 't-4'])
      assert.equal(await selected(page), 't-4')
      assert.equal(await selected(page, '#row'), 'f-1')
      assert.equal(await page.getAttribute('#f-1', 'data-kxed-errors'), '1')
    }
  })
})
