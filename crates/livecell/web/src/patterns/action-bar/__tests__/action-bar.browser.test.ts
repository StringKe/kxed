import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { expectAccessible } from '#tests/axe'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { bundle, expectReached, launchBrowser, openPage } from '#tests/real-browser'

const css = ['tokens', 'tokens-components', 'motion', 'livecell', 'buttons', 'actions', 'tables', 'overlay', 'action-bar'].map((name) => readFileSync(ASSETS + name + '.css', 'utf8')).join('\n')
let browser: Browser

type ProbeWindow = typeof window & { clicks: number; clicked: number[] }

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const bar = (attrs = '') => `<div class="kxed-table-action-bar-slot" data-livecell-key="slot"><div class="kxed-action-bar kxed-action-bar-bottom" role="group" data-livecell-key="action-bar:t" ${attrs}><span>1 selected</span><button type="button" class="kxed-close-button kxed-action-bar-close">x</button></div></div>`
const open = async (body: string) => {
  const opened = await openPage(browser, body, {
    runtime: false,
    head: `<style>${css}</style>`,
    application: '<script defer src="/bar.js"></script>',
    files: { '/bar.js': { type: 'text/javascript', body: await bundle('src/patterns/action-bar/__tests__/action-bar-entry.ts') } },
  })
  await opened.page.waitForFunction(() => typeof window.kxedMorph === 'function')
  return opened
}
const countClicks = () => {
  const probe = window as ProbeWindow
  probe.clicks = 0
  window.element('.kxed-action-bar-close').addEventListener('click', () => (probe.clicks += 1))
}

const ESCAPES: [string, string, number][] = [
  ['data-kxed-close-on-escape="true"', '', 1],
  ['', '', 0],
  ['data-kxed-close-on-escape="true"', '<div data-kxed-floating="true">menu</div>', 0],
]

it('只有操作条声明了 Escape 关闭且没有浮层打开时，Escape 才清除选择', async () => {
  for (const [attrs, popup, expected] of ESCAPES) {
    const opened = await open(bar(attrs) + popup)
    try {
      await expectAccessible(opened.page)
      await opened.page.evaluate(countClicks)
      // 弹层自己在冒泡途中收起：操作条仍要按按键那一刻它还开着处理。
      await opened.page.evaluate(() => document.addEventListener('keydown', () => document.querySelector('[data-kxed-floating]')?.remove()))
      await opened.page.keyboard.press('Escape')
      expect(await opened.page.evaluate(() => (window as ProbeWindow).clicks), attrs + popup).toBe(expected)
    } finally {
      await opened.close()
    }
  }
})

const EMPTY = '<div id="root"><div class="kxed-table-action-bar-slot" data-livecell-key="slot"></div></div>'
const drop = () => window.kxedMorph(window.element('#root'), '<div id="root"><div class="kxed-table-action-bar-slot" data-livecell-key="slot"></div></div>')

it('离场中的操作条不带回打开的对话框与浮层，内嵌操作条直接移除', async () => {
  const layers = '<div class="kxed-modal"><div class="kxed-modal-panel" role="dialog">Sure?</div></div><div data-kxed-floating="true">menu</div>'
  const opened = await open(`<div id="root">${bar().replace('</span>', `</span>${layers}`)}</div>`)
  try {
    await opened.page.evaluate(drop)
    expect(await opened.page.evaluate(() => document.querySelector<HTMLElement>('.kxed-action-bar')?.dataset.state)).toBe('leaving')
    expect(await opened.page.locator('.kxed-modal, [data-kxed-floating="true"]').count()).toBe(0)
  } finally {
    await opened.close()
  }
  const inline = await open(`<div id="root">${bar().replace('kxed-action-bar-bottom', 'kxed-action-bar-top')}</div>`)
  try {
    await inline.page.evaluate(drop)
    expect(await inline.page.locator('.kxed-action-bar').count(), EMPTY).toBe(0)
  } finally {
    await inline.close()
  }
})

it('多条操作条时按一次 Escape 只清除画在最上层的那条', async () => {
  const attrs = 'data-kxed-close-on-escape="true"'
  const opened = await open(bar(attrs) + bar(attrs))
  try {
    await opened.page.evaluate(() => {
      const probe = window as ProbeWindow
      probe.clicked = []
      document.querySelectorAll('.kxed-action-bar-close').forEach((close, index) => close.addEventListener('click', () => probe.clicked.push(index)))
    })
    await opened.page.keyboard.press('Escape')
    expect(await opened.page.evaluate(() => (window as ProbeWindow).clicked)).toStrictEqual([1])
  } finally {
    await opened.close()
  }
})

const confirm = `<div class="kxed-overlay-anchor kxed-popconfirm" x-data="kxedDisclosure({trigger: 'kxedPopconfirmTrigger', panel: 'kxedPopconfirmPanel'})" x-on:keydown.escape="escape($event)">
    <button id="stop" type="button" x-ref="kxedPopconfirmTrigger" x-on:click="toggle('kxedPopconfirmCancel')">Stop</button>
    <div id="bubble" class="kxed-overlay-panel kxed-popconfirm-panel" data-placement="top" role="alertdialog" tabindex="-1" x-ref="kxedPopconfirmPanel" x-show="open" x-cloak=""><button type="button" x-ref="kxedPopconfirmCancel">Cancel</button></div></div>`

it('确认气泡打开时第一次 Escape 只关闭气泡，第二次才清除选择', async () => {
  const opened = await openPage(browser, `<div data-livecell-page>${bar('data-kxed-close-on-escape="true"').replace('</span>', `</span>${confirm}`)}</div>`, {
    head: `<style>[x-cloak]{display:none!important}${css}</style>`,
  })
  try {
    await opened.page.evaluate(countClicks)
    await opened.page.click('#stop')
    await expectReached(opened.page, '#bubble', true)
    await opened.page.waitForSelector('#bubble[data-kxed-floating="true"]')
    await opened.page.keyboard.press('Escape')
    await expectReached(opened.page, '#bubble', false)
    // 浮层标记在面板隐藏后的下一帧才摘掉，操作条按这个标记判断有没有弹层开着。
    await opened.page.waitForSelector('#bubble:not([data-kxed-floating])', { state: 'attached' })
    expect(await opened.page.evaluate(() => (window as ProbeWindow).clicks)).toBe(0)
    await opened.page.keyboard.press('Escape')
    expect(await opened.page.evaluate(() => (window as ProbeWindow).clicks)).toBe(1)
  } finally {
    await opened.close()
  }
})

// 进场动画带缩放，量位置前等它结束。
const settled = (page: Page) => page.evaluate(() => Promise.all(document.getAnimations().map((animation) => animation.finished)).then(() => {}))

it('浮动操作条出现时页面为它让出空间，并隐藏空的操作区', async () => {
  const actions = (buttons: string) => `<div class="kxed-action-bar-divider"></div><div class="kxed-action-bar-actions">${buttons}</div>`
  const floating = (buttons: string) => bar().replace('</span>', `</span>${actions(buttons)}`)
  const opened = await openPage(browser, `<div style="height: 60rem"></div><p id="last">pagination</p>${floating('')}`, {
    runtime: false,
    head: `<style>${css}</style>`,
    viewport: { width: 600, height: 500 },
  })
  try {
    await settled(opened.page)
    const layout = await opened.page.evaluate(() => {
      window.scrollTo(0, document.body.scrollHeight)
      const node = window.element('.kxed-action-bar')
      return {
        gap: node.getBoundingClientRect().top - window.element('#last').getBoundingClientRect().bottom,
        offset: window.innerHeight - node.getBoundingClientRect().bottom,
        position: getComputedStyle(node).position,
        hidden: ['.kxed-action-bar-divider', '.kxed-action-bar-actions'].map((selector) => getComputedStyle(window.element(selector)).display),
      }
    })
    expect(layout.gap >= 0, JSON.stringify(layout)).toBeTruthy()
    expect([layout.offset, layout.position, layout.hidden]).toStrictEqual([30, 'fixed', ['none', 'none']])
  } finally {
    await opened.close()
  }
})

it('两张表格的浮动操作条向上堆叠、不挡页面末尾，移除一条后另一条落回原位', async () => {
  const page = (bars: string) => `<div id="root"><div style="height: 60rem"></div><p id="last">pagination</p>${bars}</div>`
  const second = bar().replace('kxed-action-bar kxed', 'kxed-action-bar second kxed')
  const opened = await open(page(bar() + second))
  try {
    await opened.page.setViewportSize({ width: 800, height: 500 })
    await settled(opened.page)
    const read = () =>
      opened.page.evaluate(() => {
        window.scrollTo(0, document.body.scrollHeight)
        const boxes = Array.from(document.querySelectorAll('.kxed-action-bar'), (node) => node.getBoundingClientRect())
        return { offset: window.innerHeight - boxes[0].bottom, gap: boxes[1] && boxes[0].top - boxes[1].bottom, room: window.defined(boxes.at(-1), '操作条').top - window.element('#last').getBoundingClientRect().bottom }
      })
    const both = await read()
    expect([both.offset, both.gap]).toStrictEqual([30, 8])
    expect(both.room >= 0, JSON.stringify(both)).toBeTruthy()
    await opened.page.evaluate((html) => window.kxedMorph(window.element('#root'), html), page('<div class="kxed-table-action-bar-slot" data-livecell-key="slot"></div>' + second))
    await opened.page.waitForFunction(() => document.querySelectorAll('.kxed-action-bar').length === 1)
    expect((await read()).offset).toBe(30)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('两条操作条堆叠时，下面那条弹出的确认气泡盖过上面那条', async () => {
  const opened = await openPage(browser, bar().replace('</span>', `</span>${confirm}`) + bar().replace('kxed-action-bar kxed', 'kxed-action-bar second kxed'), {
    head: `<style>[x-cloak]{display:none!important}#bubble{height:6rem}${css}</style>`,
  })
  try {
    await opened.page.click('#stop')
    await opened.page.waitForSelector('#bubble[data-kxed-placement="top"]')
    await settled(opened.page)
    const seen = await opened.page.evaluate(() => {
      const bubble = window.element('#bubble')
      const [over, under] = [bubble, window.element('.second')].map((node) => node.getBoundingClientRect())
      const [left, right, top, bottom] = [Math.max(over.left, under.left), Math.min(over.right, under.right), Math.max(over.top, under.top), Math.min(over.bottom, under.bottom)]
      return { overlaps: right - left > 10 && bottom - top > 10, covers: bubble.contains(document.elementFromPoint((left + right) / 2, (top + bottom) / 2)) }
    })
    expect(seen).toStrictEqual({ overlaps: true, covers: true })
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('在对话框正文里时浮动操作条不压住页脚', async () => {
  const body = `<div class="kxed-modal"><div class="kxed-modal-panel" role="dialog"><div class="kxed-modal-body"><div class="kxed-table-wrap"><div style="height: 60rem"></div>${bar()}</div></div><div class="kxed-modal-footer"><button type="button" id="save">Save</button></div></div></div>`
  const opened = await openPage(browser, body, { runtime: false, head: `<style>${css}</style>`, viewport: { width: 800, height: 600 } })
  try {
    await settled(opened.page)
    const layout = await opened.page.evaluate(() => {
      const box = (selector: string) => window.element(selector).getBoundingClientRect()
      return { bar: box('.kxed-action-bar').bottom, body: box('.kxed-modal-body').bottom, footer: box('#save').top }
    })
    expect(layout.bar <= layout.body + 1 && layout.body <= layout.footer, JSON.stringify(layout)).toBeTruthy()
  } finally {
    await opened.close()
  }
})

it('服务端移除操作条时先播完离场过渡再移除', async () => {
  const opened = await open(`<div id="root">${bar()}</div>`)
  try {
    const during = await opened.page.evaluate(() => {
      window.kxedMorph(window.element('#root'), '<div id="root"><div class="kxed-table-action-bar-slot" data-livecell-key="slot"></div></div>')
      const node = document.querySelector<HTMLElement>('.kxed-action-bar')
      return node && { state: node.dataset.state, inert: node.inert }
    })
    expect(during).toStrictEqual({ state: 'leaving', inert: true })
    await opened.page.waitForSelector('.kxed-action-bar', { state: 'detached' })
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
