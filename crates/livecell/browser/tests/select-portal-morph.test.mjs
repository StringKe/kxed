import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage, reaches } from './support/real-browser.mjs'

// hub-M132：打开的 Modal 移进 body 末端的 Portal，服务端回写弹窗其他部分后，两个 Select 的触发键仍要显示已选项。
let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const select = (name, value, options) => {
  const path = `$modal:transfer.${name}`
  const label = options.find(([key]) => key === value)[1]
  return `<div class="kxed-select-panel kxed-picker-root" x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="open=false">
    <input class="kxed-input kxed-select" data-livecell-bind="field:${path}" id="${path}" type="hidden" name="${path}" value="${value}">
    <div id="${name}-trigger" class="kxed-input kxed-select-trigger" role="combobox" tabindex="0" x-bind:aria-expanded="open" x-on:click="open = !open"><span data-livecell-selected-label="${path}">${label}</span></div>
    <div class="kxed-select-dropdown" x-show="open" x-cloak="">
      <div class="kxed-select-list" role="listbox">${options.map(([key, text]) => `<button class="kxed-select-option" type="button" role="option" aria-selected="${key === value}" data-kxed-value="${key}" data-livecell-label="${text}" data-livecell-key="option:${name}:${key}">${text}</button>`).join('')}</div>
    </div>
  </div>`
}

const region = (customDays) => `<div id="lc-demo" data-livecell-id="demo">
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

test('select triggers in a portaled modal keep their labels after the server re-renders the modal', async () => {
  const opened = await openPage(browser, `<main data-livecell-page="demo" data-livecell-revision="1">${region(false)}</main>`)
  const { page } = opened
  const labels = () => page.evaluate(() => Array.from(document.querySelectorAll('[data-livecell-selected-label]'), (el) => el.textContent.trim()))
  try {
    await page.click('#open')
    await reaches(page, '#modal', true)
    assert.equal(await page.evaluate(() => document.getElementById('modal').parentElement.hasAttribute('data-kxed-portal')), true)
    assert.deepEqual(await labels(), ['Org A', 'Custom days'])

    for (const showDays of [true, false, true]) {
      await page.evaluate((html) => window.$kxed.hooks.morph('demo', document.getElementById('lc-demo'), html), region(showDays))
      assert.equal(await page.locator('#days').count(), Number(showDays))
      if (showDays) await reaches(page, '#days', true)
      await nextFrame(page)
      await nextFrame(page)
      assert.deepEqual(await labels(), ['Org A', 'Custom days'])
      assert.deepEqual(await page.evaluate(() => [window.$kxed.fields.get('$modal:transfer.from_group'), window.$kxed.fields.get('$modal:transfer.handover_mode')]), ['org-a', 'custom'])
    }
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('弹窗移到 Portal 后仍能读写原有作用域，关闭后页面恢复交互', async () => {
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
      await reaches(page, '#increment', true)
      assert.equal(await page.locator('body > [data-kxed-portal] #increment').count(), 1)
      assert.equal(await main.evaluate((root) => root.inert), true)
      await page.click('#increment')
      assert.equal(await page.textContent('#value'), value)
      await page.click('#cancel')
      await reaches(page, '#increment', false)
      assert.equal(await main.evaluate((root) => root.inert), false)
    }
    assert.deepEqual(await failures(), [])
  } finally {
    await close()
  }
})
