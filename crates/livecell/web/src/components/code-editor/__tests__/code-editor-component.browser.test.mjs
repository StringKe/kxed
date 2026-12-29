import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { useBrowser, value } from '#tests/within'

const within = useBrowser()

test('kxedCodeEditor highlights once Prism loads after Alpine, indents with Tab and repaints after a morph', async () => {
  const body = `<div id="editor" x-data="kxedCodeEditor({tab:'  '})"><pre x-ref="gutter"></pre><pre><code x-ref="code"></code></pre><textarea id="code" x-ref="input" x-on:input="paint()" x-on:keydown.tab="indent($event)">a\nb</textarea></div>`
  const prism = { type: 'text/javascript', body: 'window.Prism = { highlightElement: function (element) { element.setAttribute("data-highlighted", element.textContent) } }' }
  const options = { application: '<script defer src="/prism.js"></script>', files: { '/prism.js': prism } }
  await within(
    body,
    async (page) => {
      await page.waitForFunction(() => document.querySelector('[x-ref=gutter]').textContent === '1\n2')
      await page.waitForFunction(() => document.querySelector('[x-ref=code]').getAttribute('data-highlighted') === 'a\nb')
      await page.focus('#code')
      await page.evaluate(() => document.getElementById('code').setSelectionRange(0, 0))
      await page.keyboard.press('Tab')
      assert.equal(await value(page, '#code'), '  a\nb')
      assert.equal(await page.textContent('[x-ref=code]'), '  a\nb')
      await page.keyboard.press('Shift+Tab')
      assert.equal(await value(page, '#code'), 'a\nb')
      await page.evaluate(() => {
        document.querySelector('[x-ref=code]').textContent = 'stale'
        window.dispatchEvent(new CustomEvent('kxed:morph.updated', { detail: { element: document.body } }))
      })
      assert.equal(await page.textContent('[x-ref=code]'), 'a\nb')
    },
    options,
  )
})
