import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectReached, launchBrowser, nextFrame, openPage } from '#tests/real-browser'
import { defined } from '#tests/defined'
import type { Browser } from 'playwright-core'

// hub-M132：打开的 Modal 移进 body 末端的 Portal，服务端回写弹窗其他部分后，两个 Select 的触发键仍要显示已选项。
let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const select = (name: string, value: string, options: [string, string][]) => {
  const path = `$modal:transfer.${name}`
  const label = defined(
    options.find(([key]) => key === value),
    `选项 ${value}`,
  )[1]
  return `<div class="kxed-select-panel kxed-picker-root" x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="close()">
    <input class="kxed-input kxed-select" data-livecell-bind="field:${path}" id="${path}" type="hidden" name="${path}" value="${value}">
    <div id="${name}-trigger" class="kxed-input kxed-select-trigger" role="combobox" tabindex="0" x-bind:aria-expanded="open" x-on:click="toggle()"><span data-livecell-selected-label="${path}">${label}</span></div>
    <div class="kxed-select-dropdown" x-show="open" x-cloak="">
      <div class="kxed-select-list" role="listbox">${options.map(([key, text]) => `<button class="kxed-select-option" type="button" role="option" aria-selected="${key === value}" data-kxed-value="${key}" data-livecell-label="${text}" data-livecell-key="option:${name}:${key}">${text}</button>`).join('')}</div>
    </div>
  </div>`
}

const region = (customDays: boolean) => `<div id="lc-demo" data-livecell-id="demo">
  <div x-data="kxedDisclosure({trigger: 'kxedActionTrigger', panel: 'kxedModalPanel'})">
    <button id="open" type="button" x-ref="kxedActionTrigger" x-on:click="show()">Transfer</button>
    <div id="modal" class="kxed-modal" x-show="open">
      <div class="kxed-modal-panel" role="dialog" aria-modal="true" tabindex="-1" x-ref="kxedModalPanel">
        <form>
          ${select('from_group', 'org-a', [
            ['org-a', 'Org A'],
            ['org-b', 'Org B'],
          ])}
          ${select('handover_mode', 'custom', [
            ['0', 'Immediately'],
            ['custom', 'Custom days'],
          ])}
          ${customDays ? '<input id="days" data-livecell-bind="field:$modal:transfer.custom_handover_days" value="">' : ''}
        </form>
      </div>
    </div>
  </div>
</div>`

it('移进 Portal 的弹窗经服务端重渲染后，下拉触发键仍显示已选项文字', async () => {
  const opened = await openPage(browser, `<main data-livecell-page="demo" data-livecell-revision="1">${region(false)}</main>`)
  const { page } = opened
  const labels = () => page.evaluate(() => Array.from(document.querySelectorAll('[data-livecell-selected-label]'), (el) => el.textContent.trim()))
  try {
    await page.click('#open')
    await expectReached(page, '#modal', true)
    expect(await page.evaluate(() => window.defined(window.element('#modal').parentElement).hasAttribute('data-kxed-portal'))).toBe(true)
    expect(await labels()).toStrictEqual(['Org A', 'Custom days'])

    for (const showDays of [true, false, true]) {
      await page.evaluate((html) => window.kxedHooks.morph('demo', window.element('#lc-demo'), html), region(showDays))
      expect(await page.locator('#days').count()).toBe(Number(showDays))
      if (showDays) await expectReached(page, '#days', true)
      await nextFrame(page)
      await nextFrame(page)
      expect(await labels()).toStrictEqual(['Org A', 'Custom days'])
      expect(await page.evaluate(() => [window.$kxed.fields.get('$modal:transfer.from_group'), window.$kxed.fields.get('$modal:transfer.handover_mode')])).toStrictEqual(['org-a', 'custom'])
    }
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('弹窗移到 Portal 后仍能读写原有作用域，关闭后页面恢复交互', async () => {
  const body = `<main x-data="{count:0}"><span id="value" x-text="count"></span>
    <div x-data="kxedDisclosure()">
      <button id="show" x-ref="trigger" x-on:click="show('first')">Open</button>
      <div class="kxed-modal" x-ref="panel" x-show="open">
        <button id="increment" x-on:click="count++">Add</button>
        <button id="cancel" x-on:click="dismiss()">Close</button>
      </div>
    </div></main>`
  const { page, close, failures } = await openPage(browser, body)
  try {
    const main = page.locator('main')
    await main.evaluate((root) => root.setAttribute('data-livecell-page', 'form'))
    for (const value of ['1', '2']) {
      await page.click('#show')
      await expectReached(page, '#increment', true)
      expect(await page.locator('body > [data-kxed-portal] #increment').count()).toBe(1)
      expect(await main.evaluate((root: HTMLElement) => root.inert)).toBe(true)
      await page.click('#increment')
      expect(await page.textContent('#value')).toBe(value)
      await page.click('#cancel')
      await expectReached(page, '#increment', false)
      expect(await main.evaluate((root: HTMLElement) => root.inert)).toBe(false)
    }
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})
