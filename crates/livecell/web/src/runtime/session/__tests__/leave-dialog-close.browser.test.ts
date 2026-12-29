import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectReached, launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const HEAD = `<style>${['tokens.css', 'tokens-components.css', 'motion.css', 'livecell.css', 'buttons.css', 'actions.css'].map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')}</style>`
const form = `<form id="f" action="/save" data-livecell-confirm-leave><input id="name" data-livecell-model="field:name" value=""></form>`
const body = `<main data-livecell-page="p">${form}<a id="out" href="/elsewhere">Out</a><div style="height:3000px"></div></main><button id="notice" type="button">notice</button>`
const dialog = '#lc-livecell-leave'

async function within(html: string, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, html, { head: HEAD, viewport: { width: 1000, height: 800 } })
  try {
    await opened.page.locator('#name').fill('draft')
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

async function ask(page: Page) {
  await page.locator('#out').click()
  await page.locator(dialog).waitFor()
}

it('未保存确认弹窗右上角有关闭键，点它关闭弹窗并留在原页', async () => {
  await within(body, async (page) => {
    await ask(page)
    const close = page.locator(`${dialog} .kxed-modal-header > .kxed-close-button`)
    expect(await close.count()).toBe(1)
    expect(((await close.getAttribute('aria-label'))?.length ?? 0) > 0).toBeTruthy()
    await close.click()
    await page.locator(dialog).waitFor({ state: 'detached' })
    await expectReached(page, '', 'out')
    expect(new URL(page.url()).pathname).toBe('/')
    expect(await page.locator('#name').inputValue()).toBe('draft')
  })
})

it('确认弹窗打开时背景不能聚焦也不能滚动，Escape 与点遮罩关闭后恢复并还焦点', async () => {
  await within(body, async (page) => {
    const state = () =>
      page.evaluate(() => {
        const before = document.activeElement as HTMLElement | null
        const reached = ['name', 'out', 'notice'].filter((id) => {
          window.element(`#${id}`).focus()
          return window.defined(document.activeElement).id === id
        })
        before?.focus()
        return { reached, scrolls: getComputedStyle(document.documentElement).overflowY !== 'hidden' }
      })
    for (const dismiss of [() => page.keyboard.press('Escape'), () => page.locator(`${dialog} .kxed-modal-backdrop`).click({ position: { x: 5, y: 5 } })]) {
      await ask(page)
      expect(await page.evaluate(() => window.defined(document.activeElement).classList.contains('kxed-color-primary'))).toBe(true)
      expect(await state()).toStrictEqual({ reached: [], scrolls: false })
      await dismiss()
      await page.locator(dialog).waitFor({ state: 'detached' })
      await expectReached(page, '', 'out')
      expect(await state()).toStrictEqual({ reached: ['name', 'out', 'notice'], scrolls: true })
    }
  })
})

it('确认弹窗铺满视口、面板居中，从透明淡入，淡出播完才移除', async () => {
  await within(body, async (page) => {
    await page.addStyleTag({ content: ':root{--kxed-duration-mid:400ms}' })
    const entering = await page.evaluate((selector) => {
      window.element('#out').click()
      const root = window.element(selector)
      const box = root.getBoundingClientRect()
      const panel = window.element('.kxed-modal-panel', root)
      return { opacity: Number(getComputedStyle(root).opacity), translate: getComputedStyle(panel).translate, box: [box.x, box.y, box.width, box.height], width: panel.offsetWidth }
    }, dialog)
    expect(entering.opacity < 0.1, JSON.stringify(entering)).toBeTruthy()
    expect(entering.translate).not.toBe('none')
    expect(entering.box).toStrictEqual([0, 0, 1000, 800])
    expect(entering.width).toBe(380)
    await page.locator(dialog).evaluate((root) => Promise.all(root.getAnimations({ subtree: true }).map((animation) => animation.finished)))
    const shown = defined(await page.locator(`${dialog} .kxed-modal-panel`).boundingBox(), '面板的盒子')
    expect(shown.x).toBe(310)
    expect(Math.abs(shown.y + shown.height / 2 - 400) <= 1, JSON.stringify(shown)).toBeTruthy()

    await page.keyboard.press('Escape')
    const leaving = await page.evaluate((selector) => window.element(selector).getAnimations().length, dialog)
    expect(leaving).toBe(1)
    await page.locator(dialog).waitFor({ state: 'detached' })
  })
})

it('确认弹窗盖在另一个弹窗上时，Escape 只关确认弹窗', async () => {
  const modal = `<div x-data="kxedDisclosure()"><button id="open" type="button" x-ref="trigger" x-on:click="show('first')">open</button>
    <div id="modal" class="kxed-modal" x-show="open" x-cloak x-bind:data-kxed-open="open" x-on:keydown.escape.window="escape($event)">
      <div class="kxed-modal-panel" role="dialog" aria-modal="true" tabindex="-1" x-ref="panel"><a id="out" href="/elsewhere">Out</a></div>
    </div></div>`
  await within(`<main data-livecell-page="p">${form}${modal}</main>`, async (page) => {
    await page.click('#open')
    await expectReached(page, '', 'out')
    await ask(page)
    await page.keyboard.press('Escape')
    await page.locator(dialog).waitFor({ state: 'detached' })
    await expectReached(page, '', 'out')
    expect(await page.locator('#modal').isVisible()).toBe(true)
    await page.keyboard.press('Escape')
    await expectReached(page, '#modal', false)
    await expectReached(page, '', 'open')
  })
})
