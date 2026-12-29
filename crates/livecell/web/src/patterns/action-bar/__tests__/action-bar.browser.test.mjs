import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { bundle, launchBrowser, openPage, reaches } from '#tests/real-browser'

const css = ['tokens', 'tokens-components', 'motion', 'livecell', 'buttons', 'actions', 'tables', 'overlay', 'action-bar'].map((name) => readFileSync(ASSETS + name + '.css', 'utf8')).join('\n')
let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const bar = (attrs = '') => `<div class="kxed-table-action-bar-slot" data-livecell-key="slot"><div class="kxed-action-bar kxed-action-bar-bottom" role="group" data-livecell-key="action-bar:t" ${attrs}><span>1 selected</span><button type="button" class="kxed-close-button kxed-action-bar-close">x</button></div></div>`
const open = async (body) => {
  const opened = await openPage(browser, body, {
    runtime: false,
    head: `<style>${css}</style>`,
    application: '<script defer src="/bar.js"></script>',
    files: { '/bar.js': { type: 'text/javascript', body: await bundle('src/patterns/action-bar/__tests__/action-bar-entry.mjs') } },
  })
  await opened.page.waitForFunction(() => typeof window.kxedMorph === 'function')
  return opened
}
const countClicks = () => {
  window.clicks = 0
  document.querySelector('.kxed-action-bar-close').addEventListener('click', () => (window.clicks += 1))
}

test('Escape clears the selection only when the bar asks for it and no popup is open', async () => {
  for (const [attrs, popup, expected] of [
    ['data-kxed-close-on-escape="true"', '', 1],
    ['', '', 0],
    ['data-kxed-close-on-escape="true"', '<div data-kxed-floating="true">menu</div>', 0],
  ]) {
    const opened = await open(bar(attrs) + popup)
    try {
      await opened.page.evaluate(countClicks)
      // 弹层自己在冒泡途中收起：操作条仍要按按键那一刻它还开着处理。
      await opened.page.evaluate(() => document.addEventListener('keydown', () => document.querySelector('[data-kxed-floating]')?.remove()))
      await opened.page.keyboard.press('Escape')
      assert.equal(await opened.page.evaluate(() => window.clicks), expected, attrs + popup)
    } finally {
      await opened.close()
    }
  }
})

const EMPTY = '<div id="root"><div class="kxed-table-action-bar-slot" data-livecell-key="slot"></div></div>'
const drop = () => window.kxedMorph(document.getElementById('root'), '<div id="root"><div class="kxed-table-action-bar-slot" data-livecell-key="slot"></div></div>')

test('a leaving bar takes no open dialog or popup back with it, and an inline bar just goes', async () => {
  const layers = '<div class="kxed-modal"><div class="kxed-modal-panel" role="dialog">Sure?</div></div><div data-kxed-floating="true">menu</div>'
  const opened = await open(`<div id="root">${bar().replace('</span>', `</span>${layers}`)}</div>`)
  try {
    await opened.page.evaluate(drop)
    assert.equal(await opened.page.evaluate(() => document.querySelector('.kxed-action-bar')?.dataset.state), 'leaving')
    assert.equal(await opened.page.locator('.kxed-modal, [data-kxed-floating="true"]').count(), 0)
  } finally {
    await opened.close()
  }
  const inline = await open(`<div id="root">${bar().replace('kxed-action-bar-bottom', 'kxed-action-bar-top')}</div>`)
  try {
    await inline.page.evaluate(drop)
    assert.equal(await inline.page.locator('.kxed-action-bar').count(), 0, EMPTY)
  } finally {
    await inline.close()
  }
})

test('one Escape clears only the bar painted on top', async () => {
  const attrs = 'data-kxed-close-on-escape="true"'
  const opened = await open(bar(attrs) + bar(attrs))
  try {
    await opened.page.evaluate(() => {
      window.clicked = []
      document.querySelectorAll('.kxed-action-bar-close').forEach((close, index) => close.addEventListener('click', () => window.clicked.push(index)))
    })
    await opened.page.keyboard.press('Escape')
    assert.deepEqual(await opened.page.evaluate(() => window.clicked), [1])
  } finally {
    await opened.close()
  }
})

const confirm = `<div class="kxed-overlay-anchor kxed-popconfirm" x-data="kxedDisclosure({trigger: 'kxedPopconfirmTrigger', panel: 'kxedPopconfirmPanel'})" x-on:keydown.escape="escape($event)">
    <button id="stop" type="button" x-ref="kxedPopconfirmTrigger" x-on:click="toggle('kxedPopconfirmCancel')">Stop</button>
    <div id="bubble" class="kxed-overlay-panel kxed-popconfirm-panel" data-placement="top" role="alertdialog" tabindex="-1" x-ref="kxedPopconfirmPanel" x-show="open" x-cloak=""><button type="button" x-ref="kxedPopconfirmCancel">Cancel</button></div></div>`

test('the first Escape closes an open popconfirm and only the second clears the selection', async () => {
  const opened = await openPage(browser, `<div data-livecell-page>${bar('data-kxed-close-on-escape="true"').replace('</span>', `</span>${confirm}`)}</div>`, {
    head: `<style>[x-cloak]{display:none!important}${css}</style>`,
  })
  try {
    await opened.page.evaluate(countClicks)
    await opened.page.click('#stop')
    await reaches(opened.page, '#bubble', true)
    await opened.page.waitForSelector('#bubble[data-kxed-floating="true"]')
    await opened.page.keyboard.press('Escape')
    await reaches(opened.page, '#bubble', false)
    // 浮层标记在面板隐藏后的下一帧才摘掉，操作条按这个标记判断有没有弹层开着。
    await opened.page.waitForSelector('#bubble:not([data-kxed-floating])', { state: 'attached' })
    assert.equal(await opened.page.evaluate(() => window.clicks), 0)
    await opened.page.keyboard.press('Escape')
    assert.equal(await opened.page.evaluate(() => window.clicks), 1)
  } finally {
    await opened.close()
  }
})

// 进场动画带缩放，量位置前等它结束。
const settled = (page) => page.evaluate(() => Promise.all(document.getAnimations().map((animation) => animation.finished)).then(() => {}))

test('the page makes room for the floating bar and hides an empty action area', async () => {
  const actions = (buttons) => `<div class="kxed-action-bar-divider"></div><div class="kxed-action-bar-actions">${buttons}</div>`
  const floating = (buttons) => bar().replace('</span>', `</span>${actions(buttons)}`)
  const opened = await openPage(browser, `<div style="height: 60rem"></div><p id="last">pagination</p>${floating('')}`, {
    runtime: false,
    head: `<style>${css}</style>`,
    viewport: { width: 600, height: 500 },
  })
  try {
    await settled(opened.page)
    const layout = await opened.page.evaluate(() => {
      window.scrollTo(0, document.body.scrollHeight)
      const node = document.querySelector('.kxed-action-bar')
      return {
        gap: node.getBoundingClientRect().top - document.getElementById('last').getBoundingClientRect().bottom,
        offset: window.innerHeight - node.getBoundingClientRect().bottom,
        position: getComputedStyle(node).position,
        hidden: ['.kxed-action-bar-divider', '.kxed-action-bar-actions'].map((selector) => getComputedStyle(document.querySelector(selector)).display),
      }
    })
    assert.ok(layout.gap >= 0, JSON.stringify(layout))
    assert.deepEqual([layout.offset, layout.position, layout.hidden], [30, 'fixed', ['none', 'none']])
  } finally {
    await opened.close()
  }
})

test('floating bars from two tables stack upwards, keep the page end clear and drop back when one goes', async () => {
  const page = (bars) => `<div id="root"><div style="height: 60rem"></div><p id="last">pagination</p>${bars}</div>`
  const second = bar().replace('kxed-action-bar kxed', 'kxed-action-bar second kxed')
  const opened = await open(page(bar() + second))
  try {
    await opened.page.setViewportSize({ width: 800, height: 500 })
    await settled(opened.page)
    const read = () =>
      opened.page.evaluate(() => {
        window.scrollTo(0, document.body.scrollHeight)
        const boxes = Array.from(document.querySelectorAll('.kxed-action-bar'), (node) => node.getBoundingClientRect())
        return { offset: window.innerHeight - boxes[0].bottom, gap: boxes[1] && boxes[0].top - boxes[1].bottom, room: boxes.at(-1).top - document.getElementById('last').getBoundingClientRect().bottom }
      })
    const both = await read()
    assert.deepEqual([both.offset, both.gap], [30, 8])
    assert.ok(both.room >= 0, JSON.stringify(both))
    await opened.page.evaluate((html) => window.kxedMorph(document.getElementById('root'), html), page('<div class="kxed-table-action-bar-slot" data-livecell-key="slot"></div>' + second))
    await opened.page.waitForFunction(() => document.querySelectorAll('.kxed-action-bar').length === 1)
    assert.equal((await read()).offset, 30)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('a popconfirm from the lower of two stacked bars covers the upper bar', async () => {
  const opened = await openPage(browser, bar().replace('</span>', `</span>${confirm}`) + bar().replace('kxed-action-bar kxed', 'kxed-action-bar second kxed'), {
    head: `<style>[x-cloak]{display:none!important}#bubble{height:6rem}${css}</style>`,
  })
  try {
    await opened.page.click('#stop')
    await opened.page.waitForSelector('#bubble[data-kxed-placement="top"]')
    await settled(opened.page)
    const seen = await opened.page.evaluate(() => {
      const bubble = document.getElementById('bubble')
      const [over, under] = [bubble, document.querySelector('.second')].map((node) => node.getBoundingClientRect())
      const [left, right, top, bottom] = [Math.max(over.left, under.left), Math.min(over.right, under.right), Math.max(over.top, under.top), Math.min(over.bottom, under.bottom)]
      return { overlaps: right - left > 10 && bottom - top > 10, covers: bubble.contains(document.elementFromPoint((left + right) / 2, (top + bottom) / 2)) }
    })
    assert.deepEqual(seen, { overlaps: true, covers: true })
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('inside a dialog body the floating bar stays clear of the footer', async () => {
  const body = `<div class="kxed-modal"><div class="kxed-modal-panel" role="dialog"><div class="kxed-modal-body"><div class="kxed-table-wrap"><div style="height: 60rem"></div>${bar()}</div></div><div class="kxed-modal-footer"><button type="button" id="save">Save</button></div></div></div>`
  const opened = await openPage(browser, body, { runtime: false, head: `<style>${css}</style>`, viewport: { width: 800, height: 600 } })
  try {
    await settled(opened.page)
    const layout = await opened.page.evaluate(() => {
      const box = (selector) => document.querySelector(selector).getBoundingClientRect()
      return { bar: box('.kxed-action-bar').bottom, body: box('.kxed-modal-body').bottom, footer: box('#save').top }
    })
    assert.ok(layout.bar <= layout.body + 1 && layout.body <= layout.footer, JSON.stringify(layout))
  } finally {
    await opened.close()
  }
})

test('a bar dropped by the server plays its leave transition before it goes', async () => {
  const opened = await open(`<div id="root">${bar()}</div>`)
  try {
    const during = await opened.page.evaluate(() => {
      window.kxedMorph(document.getElementById('root'), '<div id="root"><div class="kxed-table-action-bar-slot" data-livecell-key="slot"></div></div>')
      const node = document.querySelector('.kxed-action-bar')
      return node && { state: node.dataset.state, inert: node.inert }
    })
    assert.deepEqual(during, { state: 'leaving', inert: true })
    await opened.page.waitForSelector('.kxed-action-bar', { state: 'detached' })
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
