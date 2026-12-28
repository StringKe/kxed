import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const hash = '0123456789abcdef'
const url = (name) => `/live/assets/${hash}/kxed-${name}.js`
const tag = (name) => `<script defer src="${url(name)}" data-kxed-asset="script:file:assets/kxed-${name}.js:${hash}" data-kxed-asset-order="before_alpine"></script>`
// 只登记组件名的最小脚本：这里验证的是哪个脚本被取来、根元素何时初始化。
const script = (name, component) => `window.Kxed.registerComponents((alpine) => alpine.data('${component}', () => ({ label: '${name}' })), '${name}')
document.currentScript.setAttribute('data-kxed-ready', '1')`

let browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

test('a component whose script failed waits for its own bundle and loads no other', async () => {
  const body = `<main id="lc-p" data-livecell-bundles="form-widgets:${hash} richtext:${hash}" data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="0" data-livecell-push="none">
    <div x-data="kxedRichtext({})"><button id="edit" type="button">edit</button><span id="editor" x-text="label">waiting</span></div>
    <div x-data="kxedPicker()"><button id="pick" type="button">pick</button><span id="picker" x-text="label">waiting</span></div>
  </main>`
  const empty = { type: 'text/javascript', body: '' }
  const opened = await openPage(browser, body, {
    runtime: false,
    head: `<script defer src="/runtime.js"></script>${tag('form-widgets')}${tag('richtext')}`,
    files: { '/live': { type: 'application/json', body: JSON.stringify({ protocol: 1, transport: ['post'] }) }, [url('form-widgets')]: empty, [url('richtext')]: empty },
  })
  const { page } = opened
  const downloads = []
  const texts = () => page.evaluate(() => ['editor', 'picker'].map((id) => document.getElementById(id).textContent))
  try {
    for (const [name, component] of [
      ['richtext', 'kxedRichtext'],
      ['form-widgets', 'kxedPicker'],
    ]) {
      await page.route(`**${url(name)}`, (route) => {
        downloads.push(name)
        return route.fulfill({ contentType: 'text/javascript', body: script(name, component) })
      })
    }
    assert.deepEqual(await texts(), ['waiting', 'waiting'])

    await page.focus('#edit')
    await page.waitForFunction(() => document.getElementById('editor').textContent === 'richtext')
    assert.deepEqual(downloads, ['richtext'])
    assert.deepEqual(await texts(), ['richtext', 'waiting'])

    await page.focus('#pick')
    await page.waitForFunction(() => document.getElementById('picker').textContent === 'form-widgets')
    assert.deepEqual(downloads, ['richtext', 'form-widgets'])
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
