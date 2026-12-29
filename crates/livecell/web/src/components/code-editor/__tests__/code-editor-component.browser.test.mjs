import { expect, it } from 'vite-plus/test'
import { useBrowser, value } from '#tests/within'

const within = useBrowser()

it('Prism 晚于 Alpine 加载时 kxedCodeEditor 仍完成高亮，Tab 缩进，morph 后重画', async () => {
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
      expect(await value(page, '#code')).toBe('  a\nb')
      expect(await page.textContent('[x-ref=code]')).toBe('  a\nb')
      await page.keyboard.press('Shift+Tab')
      expect(await value(page, '#code')).toBe('a\nb')
      await page.evaluate(() => {
        document.querySelector('[x-ref=code]').textContent = 'stale'
        window.dispatchEvent(new CustomEvent('kxed:morph.updated', { detail: { element: document.body } }))
      })
      expect(await page.textContent('[x-ref=code]')).toBe('a\nb')
    },
    options,
  )
})
