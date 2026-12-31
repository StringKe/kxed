import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectReached, launchBrowser, openPage } from '#tests/real-browser'

type ProbeWindow = typeof window & { __clicked: string[] }

const STYLE = ['tokens', 'tokens-components', 'motion', 'livecell', 'buttons', 'button-variants', 'overlay', 'resource'].map((name) => readFileSync(`${ASSETS}${name}.css`, 'utf8')).join('\n')

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 标记照服务端渲染的属性写：气泡紧跟在提交按钮后面，出现与消失都等一次 morph。
const bubble = `<div class="kxed-form-confirm-bubble" data-livecell-key="form-confirm:save" data-kxed-form-confirm="true" x-data="kxedFormConfirm()" x-on:keydown.escape="escape($event)">
  <div id="panel" class="kxed-overlay-panel kxed-popconfirm-panel kxed-motion-pop-enter" data-placement="top" role="alertdialog" aria-labelledby="title" tabindex="-1" x-show="open" x-on:click.outside="outside($event)" x-on:keydown.tab="trap($event)">
    <p id="title" class="kxed-popconfirm-title">Publish now?</p><p class="kxed-popconfirm-description">Visitors see it right away.</p>
    <div class="kxed-popconfirm-actions"><button id="no" type="button" class="kxed-button kxed-button-default" x-ref="formConfirmCancel">Cancel</button><button id="yes" type="button" class="kxed-button">Publish</button></div>
  </div></div>`
const region = (open: boolean) => `<div id="lc-b" data-livecell-id="b"><div class="kxed-resource-form"><input id="field" class="kxed-input" aria-label="Title">
  <div class="kxed-resource-form-actions" style="margin-top:300px"><a id="back" class="kxed-button kxed-button-default" href="#x">Back</a><button id="save" type="button" class="kxed-button">Save</button>${open ? bubble : ''}</div></div></div>`

const settle = (page: Page, open: boolean) => page.evaluate((html) => window.kxedHooks.morph('b', window.element('#lc-b'), html), region(open))
const clicks = (page: Page, id: string) => page.evaluate((id) => (window as ProbeWindow).__clicked.filter((name) => name === id).length, id)
const box = (page: Page, id: string) =>
  page.evaluate((id) => {
    const { left, right, top, bottom } = window.element(id).getBoundingClientRect()
    return { left, right, top, bottom }
  }, id)

for (const width of [1280, 390]) {
  it(`${width}px：确认气泡贴在提交按钮上方，按钮不挪位，Escape 与点外部都是取消，再点提交不算取消`, async () => {
    const opened = await openPage(browser, `<main data-livecell-page="b">${region(false)}</main>`, { head: `<style>${STYLE}</style>`, viewport: { width, height: 800 } })
    const { page } = opened
    try {
      await page.evaluate(() => {
        const probe = window as ProbeWindow
        probe.__clicked = []
        document.addEventListener('click', (event) => event.target instanceof Element && probe.__clicked.push(event.target.id), true)
      })
      const before = await box(page, '#save')
      await page.click('#save')
      await settle(page, true)
      await expectReached(page, '', 'no')
      const [save, panel] = [await box(page, '#save'), await box(page, '#panel')]
      expect(save).toStrictEqual(before)
      expect(Math.round(save.top - panel.bottom)).toBe(8)
      expect(panel.left).toBeGreaterThanOrEqual(8)
      expect(panel.right).toBeLessThanOrEqual(width - 8)
      expect(panel.left < save.right && panel.right > save.left, '气泡与提交按钮上下对着').toBe(true)

      // 服务端重绘后仍在原处，背景没有停用。
      await settle(page, true)
      expect(await box(page, '#panel')).toStrictEqual(panel)
      expect(await page.locator('[inert]').count()).toBe(0)

      await page.click('#save')
      expect(await clicks(page, 'no')).toBe(0)
      await page.focus('#yes')
      await page.keyboard.press('Tab')
      expect(await page.evaluate(() => document.activeElement?.id)).toBe('no')
      await page.keyboard.press('Escape')
      expect(await clicks(page, 'no')).toBe(1)
      await settle(page, false)
      await expectReached(page, '', 'save')

      await settle(page, true)
      await expectReached(page, '', 'no')
      await page.click('#field')
      expect(await clicks(page, 'no')).toBe(2)
      await settle(page, false)
      expect(await page.evaluate(() => document.activeElement?.id), '焦点留在点到的字段上').toBe('field')
      expect(await opened.failures()).toStrictEqual([])
    } finally {
      await opened.close()
    }
  })
}
