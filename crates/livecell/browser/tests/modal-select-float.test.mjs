import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage, reaches } from './support/real-browser.mjs'

// 弹窗里的下拉是 fixed 定位的浮层：不被弹窗裁切、叠在弹窗页脚按钮之上，点得到每个选项。
const ASSETS = fileURLToPath(new URL('../../assets/', import.meta.url))
const css = (...names) => `<style>[x-cloak]{display:none!important}${names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')}</style>`
const HEAD = css('tokens.css', 'tokens-components.css', 'livecell.css', 'motion.css', 'buttons.css', 'color.css', 'components.css', 'field-shell.css', 'pickers.css', 'select-dropdown.css', 'actions.css', 'overlay.css')

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const BODY = `
<div id="modal" class="kxed-modal" data-kxed-overlay-size="sm">
  <div class="kxed-modal-backdrop"></div>
  <div class="kxed-modal-panel" role="dialog" aria-modal="true" aria-labelledby="mh" tabindex="-1">
    <div class="kxed-modal-header"><h2 id="mh" class="kxed-modal-heading">Export</h2></div>
    <div class="kxed-modal-body">
      <div class="kxed-field">
        <label id="fl" class="kxed-label">Format</label>
        <div class="kxed-select-panel kxed-picker-root" x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="open=false">
          <input type="hidden" value="csv">
          <div id="trigger" aria-labelledby="fl" class="kxed-input kxed-select-trigger" role="combobox" aria-haspopup="listbox" aria-controls="lb" tabindex="0" x-bind:aria-expanded="open" x-on:click="open = !open"><span>CSV</span></div>
          <div id="dropdown" class="kxed-select-dropdown" x-show="open" x-cloak="" x-transition:enter="kxed-motion-slide-enter" x-transition:leave="kxed-motion-slide-leave">
            <div id="lb" class="kxed-select-list" role="listbox" aria-labelledby="fl">
              <button class="kxed-select-option" type="button" role="option" aria-selected="true" x-on:click="open = false">CSV</button>
              <button id="xlsx" class="kxed-select-option" type="button" role="option" aria-selected="false" x-on:click="open = false">Excel</button>
            </div>
          </div>
        </div>
      </div>
    </div>
    <div class="kxed-modal-footer"><button id="cancel" class="kxed-button kxed-button-default" type="button">Cancel</button><button id="confirm" class="kxed-button kxed-button-filled" type="button">Confirm</button></div>
  </div>
</div>`

test('a select dropdown inside a modal floats above the footer buttons and is not clipped by the modal', async () => {
  const opened = await openPage(browser, BODY, { head: HEAD, viewport: { width: 1000, height: 700 } })
  try {
    const { page } = opened
    await page.click('#trigger')
    await reaches(page, '#dropdown', true)
    const result = await page.evaluate(() => {
      const dropdown = document.getElementById('dropdown')
      const rect = dropdown.getBoundingClientRect()
      const hit = (x, y) => document.elementFromPoint(x, y)?.closest('#dropdown') !== null
      const clip = []
      for (let el = dropdown.parentElement; el; el = el.parentElement) {
        const { overflow, position } = getComputedStyle(el)
        if (overflow !== 'visible') clip.push(el.className || el.tagName)
        if (el.id === 'modal') break
      }
      const confirm = document.getElementById('confirm').getBoundingClientRect()
      const overlapsFooter = rect.bottom > confirm.top && rect.top < confirm.bottom
      return {
        position: getComputedStyle(dropdown).position,
        clip,
        overlapsFooter,
        topAtCenter: hit(rect.left + rect.width / 2, rect.top + rect.height / 2),
        topAtFooter: overlapsFooter ? hit(confirm.left + confirm.width / 2, confirm.top + confirm.height / 2) || confirm.left > rect.right || confirm.right < rect.left : true,
      }
    })
    assert.equal(result.position, 'fixed')
    assert.deepEqual(
      result.clip.filter((name) => !String(name).includes('kxed-modal')),
      [],
      'no ancestor between the dropdown and the modal clips it',
    )
    assert.equal(result.topAtCenter, true)
    assert.equal(result.topAtFooter, true, 'where the dropdown overlaps the footer it is drawn above the buttons')
    await page.click('#xlsx')
    await reaches(page, '#dropdown', false)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
