import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { useBrowser } from '#tests/within'

const within = useBrowser()

const NOTE = `<div id="note" x-data="kxedNotification({ms:500})"><p>saved</p><button type="button" data-kxed-notification-dismiss x-data="{clicks:0}" x-on:click="clicks = clicks + 1" x-text="clicks"></button></div>`

test('closing a focused notification leaves the others running', async () => {
  await within('<div class="kxed-notifications" id="host"></div>', async (page) => {
    await page.evaluate((note) => {
      const host = document.getElementById('host')
      host.innerHTML = note.replace('id="note"', 'id="closed"') + note
      window.Alpine.initTree(host)
      document.querySelector('#closed button').focus()
      document.getElementById('closed').remove()
    }, NOTE)
    await page.waitForFunction(() => document.querySelector('#note [data-kxed-notification-dismiss]').textContent === '1', null, { timeout: 4_000 })
  })
})

test('kxedNotification pauses while hovered and clicks its dismiss control when the time runs out', async () => {
  await within('<div id="host"></div>', async (page) => {
    // 计时从 init 开始；挂载、init 与 mouseenter 放在同一个 task 里，第一次 tick 一定排在停表之后，悬停期间不会到点。
    const left = await page.evaluate((note) => {
      document.getElementById('host').innerHTML = note
      const root = document.getElementById('note')
      window.Alpine.initTree(root)
      root.dispatchEvent(new MouseEvent('mouseenter'))
      return window.Alpine.$data(root).left
    }, NOTE)
    assert.equal(left, 500)
    await page.waitForTimeout(800)
    assert.equal(await page.textContent('[data-kxed-notification-dismiss]'), '0')
    assert.equal(await page.evaluate(() => window.Alpine.$data(document.getElementById('note')).left), 500)
    await page.dispatchEvent('#note', 'mouseleave')
    await page.waitForFunction(() => document.querySelector('[data-kxed-notification-dismiss]').textContent === '1', null, { timeout: 4_000 })
  })
})
