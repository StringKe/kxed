import type { Browser, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

type ProbeWindow = typeof window & { __events: Record<'input' | 'change', number> }

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const UNDO = process.platform === 'darwin' ? 'Meta+z' : 'Control+z'

async function within(body: string, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, body)
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

// 记录 input 与 change 次数，程序写入后事件数量是合同的一部分。
const countEvents = (page: Page) =>
  page.evaluate(() => {
    ;(window as ProbeWindow).__events = { input: 0, change: 0 }
    for (const type of ['input', 'change'] as const) document.addEventListener(type, () => (window as ProbeWindow).__events[type]++)
  })

it('markdown 工具栏做的改动可以用键盘撤销', async () => {
  const body = `<div x-data="kxedMarkdown()"><button id="bold" type="button" data-kxed-md-before="**" data-kxed-md-after="**" data-kxed-md-mode="wrap" x-on:click="insert($event)">B</button><textarea id="ed" x-ref="mdEditor"></textarea></div>`
  await within(body, async (page) => {
    await page.focus('#ed')
    await page.keyboard.type('hello world')
    await page.keyboard.press(UNDO.replace('z', 'a'))
    await countEvents(page)
    await page.click('#bold')
    expect(await page.inputValue('#ed')).toBe('**hello world**')
    expect(await page.evaluate(() => (window as ProbeWindow).__events.input)).toBe(1)
    await page.focus('#ed')
    await page.keyboard.press(UNDO)
    expect(await page.inputValue('#ed')).toBe('hello world')
  })
})

it('代码编辑器的 Tab 缩进可以用键盘撤销', async () => {
  const body = `<div x-data="kxedCodeEditor({ tab: '  ' })"><textarea id="ed" x-ref="input" x-on:keydown.tab="indent($event)"></textarea><pre><code x-ref="code"></code></pre></div>`
  await within(body, async (page) => {
    await page.focus('#ed')
    await page.keyboard.type('abc')
    await countEvents(page)
    await page.keyboard.press('Tab')
    expect(await page.inputValue('#ed')).toBe('abc  ')
    expect(await page.evaluate(() => (window as ProbeWindow).__events)).toStrictEqual({ input: 1, change: 0 })
    await page.keyboard.press(UNDO)
    expect(await page.inputValue('#ed')).toBe('abc')
  })
})
