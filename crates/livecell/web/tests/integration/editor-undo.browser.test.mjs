import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const UNDO = process.platform === 'darwin' ? 'Meta+z' : 'Control+z'

async function within(body, run) {
  const opened = await openPage(browser, body)
  try {
    await run(opened.page)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

// 记录 input 与 change 次数，程序写入后事件数量是合同的一部分。
const countEvents = (page) =>
  page.evaluate(() => {
    window.__events = { input: 0, change: 0 }
    for (const type of ['input', 'change']) document.addEventListener(type, () => window.__events[type]++)
  })

test('markdown toolbar edits can be undone with the keyboard', async () => {
  const body = `<div x-data="kxedMarkdown()"><button id="bold" type="button" data-kxed-md-before="**" data-kxed-md-after="**" data-kxed-md-mode="wrap" x-on:click="insert($event)">B</button><textarea id="ed" x-ref="mdEditor"></textarea></div>`
  await within(body, async (page) => {
    await page.focus('#ed')
    await page.keyboard.type('hello world')
    await page.keyboard.press(UNDO.replace('z', 'a'))
    await countEvents(page)
    await page.click('#bold')
    assert.equal(await page.inputValue('#ed'), '**hello world**')
    assert.equal(await page.evaluate(() => window.__events.input), 1)
    await page.focus('#ed')
    await page.keyboard.press(UNDO)
    assert.equal(await page.inputValue('#ed'), 'hello world')
  })
})

test('code editor Tab indentation can be undone with the keyboard', async () => {
  const body = `<div x-data="kxedCodeEditor({ tab: '  ' })"><textarea id="ed" x-ref="input" x-on:keydown.tab="indent($event)"></textarea><pre><code x-ref="code"></code></pre></div>`
  await within(body, async (page) => {
    await page.focus('#ed')
    await page.keyboard.type('abc')
    await countEvents(page)
    await page.keyboard.press('Tab')
    assert.equal(await page.inputValue('#ed'), 'abc  ')
    assert.deepEqual(await page.evaluate(() => window.__events), { input: 1, change: 0 })
    await page.keyboard.press(UNDO)
    assert.equal(await page.inputValue('#ed'), 'abc')
  })
})
