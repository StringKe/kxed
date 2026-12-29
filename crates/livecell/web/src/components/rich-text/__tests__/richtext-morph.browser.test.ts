import type { Browser, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { WirePatchFrame } from '#runtime/protocol/index'
import { launchBrowser, nextFrame } from '#tests/real-browser'
import { type AceHost, aceValue, carrier, caret, component, componentPage, editable, expectCarrier, field, formPage, IMAGE_FILE, toHtml, toRich, transfer, uploaded, within, PNG } from './richtext-page'

type ProbeWindow = typeof window & { __seq?: number; __frame?: Element | null }

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

async function patch(page: Page, ops: WirePatchFrame['ops']) {
  const applied = await page.evaluate((list) => {
    const probe = window as ProbeWindow
    const seq = probe.__seq ?? 0
    probe.__seq = seq + 1
    return window.kxedHooks.patchFrame('demo', window.element('#lc-demo'), { base_seq: seq, next_seq: seq + 1, templates: [], ops: list })
  }, ops)
  expect(applied).toBe(true)
  await nextFrame(page)
}

const setAttr = (slot: number, name: string, value: string) => ({ SetAttr: { slot, name, value, force: true } })

// 服务端重渲染到达浏览器的两条路径；没给的项等于服务端没有输出。
type Next = NonNullable<Parameters<typeof field>[1]>
const PATHS = {
  整块同步: (page: Page, next: Next) => patch(page, [{ FullSync: { html: component(field('body', next)) } }]),
  增量补丁: (page: Page, { value = '', aria = {}, locked = '' }: Next) =>
    patch(page, [setAttr(0, 'value', value), setAttr(1, 'data-kxed-richtext-attrs', JSON.stringify({ 'aria-labelledby': 'body-label', ...aria })), locked ? setAttr(1, 'data-kxed-richtext-locked', locked) : { RemoveAttr: { slot: 1, name: 'data-kxed-richtext-locked' } }]),
}

const keepNode = (page: Page) => page.evaluate(() => void ((window as ProbeWindow).__frame = document.querySelector('iframe.jodit-wysiwyg_iframe')))
const sameNode = (page: Page) => page.evaluate(() => (window as ProbeWindow).__frame === document.querySelector('iframe.jodit-wysiwyg_iframe'))
const undo = (page: Page) => page.keyboard.press('ControlOrMeta+z')

for (const [path, sync] of Object.entries(PATHS)) {
  it(`${path}：服务端按已输入的值重渲染时，保留编辑器、光标与撤销历史`, async () => {
    await within(browser, componentPage(field('body', { value: '<p>abc</p>' })), async (page) => {
      await keepNode(page)
      await caret(page, 'p')
      await page.keyboard.type('XY')
      await page.keyboard.press('ArrowLeft')
      await expectCarrier(page, '<p>abcXY</p>')
      await sync(page, { value: '<p>abcXY</p>' })
      expect(await sameNode(page)).toBe(true)
      await page.keyboard.type('Z')
      await expectCarrier(page, '<p>abcXZY</p>')
      for (let step = 0; step < 4 && (await carrier(page)) !== '<p>abc</p>'; step += 1) {
        await page.waitForTimeout(350)
        await undo(page)
      }
      await expectCarrier(page, '<p>abc</p>')
    })
  })

  it(`${path}：服务端给出另一个值时替换内容，且没有可撤销的步骤`, async () => {
    await within(browser, componentPage(field('body', { value: '<p>old</p>' })), async (page) => {
      await keepNode(page)
      await sync(page, { value: '<p  data-x=1>new</p>' })
      expect(await sameNode(page)).toBe(true)
      expect(await editable(page).innerText()).toBe('new')
      expect(await carrier(page)).toBe('<p  data-x=1>new</p>')
      await caret(page, 'p')
      await undo(page)
      await page.waitForTimeout(200)
      expect(await editable(page).innerText(), '撤销不得找回被替换掉的文档').toBe('new')
      await sync(page, { value: '' })
      expect((await editable(page).innerText()).trim()).toBe('')
      expect(await carrier(page)).toBe('')
    })
  })

  it(`${path}：代码框在重渲染后保留光标，服务端给出另一个值时跟随`, async () => {
    await within(browser, componentPage(field('body', { value: '<p>abc</p>' })), async (page) => {
      await toHtml(page)
      const cursor = () => page.evaluate(() => window.element<AceHost>('.ace_editor').env.editor.getCursorPosition())
      await page.evaluate(() => {
        const { editor } = window.element<AceHost>('.ace_editor').env
        editor.focus()
        editor.moveCursorTo(0, 4)
      })
      await sync(page, { value: '<p>abc</p>' })
      expect(await cursor()).toStrictEqual({ row: 0, column: 4 })
      await sync(page, { value: '<p>zzz</p>' })
      expect(await aceValue(page)).toBe('<p>zzz</p>')
      await toRich(page)
      expect(await editable(page).innerText()).toBe('zzz')
    })
  })

  it(`${path}：只读与禁用锁住两种模式，解锁后恢复`, async () => {
    const value = '<p>base</p>'
    await within(browser, componentPage(field('body', { value })), async (page) => {
      await keepNode(page)
      const contenteditable = () => editable(page).getAttribute('contenteditable')
      for (const locked of ['readonly', 'disabled']) {
        await sync(page, { value, locked })
        expect(await contenteditable(), locked).not.toBe('true')
        await editable(page).click({ force: true })
        await page.keyboard.type('no')
        expect(await carrier(page)).toBe(value)
        await sync(page, { value })
        expect(await contenteditable(), locked).toBe('true')
      }
      await caret(page, 'p')
      await page.keyboard.type('!')
      await expectCarrier(page, '<p>base!</p>')
      await toHtml(page)
      const readonly = () => page.evaluate(() => window.element<AceHost>('.ace_editor').env.editor.getReadOnly())
      await sync(page, { value: '<p>base!</p>', locked: 'readonly' })
      expect(await readonly()).toBe(true)
      await sync(page, { value: '<p>base!</p>' })
      expect(await readonly()).toBe(false)
    })
  })

  it(`${path}：服务端的错误状态落到可编辑元素上`, async () => {
    await within(browser, componentPage(field('body')), async (page) => {
      await sync(page, { aria: { 'aria-invalid': 'true' } })
      expect(await editable(page).getAttribute('aria-invalid')).toBe('true')
      await sync(page, {})
      expect(await editable(page).getAttribute('aria-invalid')).toBe(null)
    })
  })
}

it('输入法组字期间不回写也不替换内容', async () => {
  await within(browser, componentPage(field('body', { value: '<p>a</p>' })), async (page) => {
    const ime = await page.context().newCDPSession(page)
    const compose = (text: string) => ime.send('Input.imeSetComposition', { text, selectionStart: text.length, selectionEnd: text.length })
    await caret(page, 'p')
    await compose('ni')
    await page.waitForTimeout(400)
    expect(await carrier(page)).toBe('<p>a</p>')
    await PATHS['整块同步'](page, { value: '<p>a</p>' })
    await compose('nihao')
    await ime.send('Input.insertText', { text: '你好' })
    await expectCarrier(page, '<p>a你好</p>')
  })
})

it('组字期间传完的图片等文字上屏后再插入', async () => {
  const gate = Promise.withResolvers<void>()
  await within(
    browser,
    formPage(field('body', { value: '<p>a</p>' })),
    async (page) => {
      const ime = await page.context().newCDPSession(page)
      await caret(page, 'p')
      await page.evaluate(() => window.defined(window.defined(window.element<HTMLIFrameElement>('iframe').contentDocument).getSelection()).collapseToEnd())
      await transfer(page, 'paste', { files: [{ name: 'a.png', type: 'image/png', body: PNG }] })
      await ime.send('Input.imeSetComposition', { text: 'ni', selectionStart: 2, selectionEnd: 2 })
      gate.resolve()
      await page.waitForTimeout(400)
      expect(await editable(page).locator('img').count()).toBe(0)
      await ime.send('Input.insertText', { text: '你' })
      await expectCarrier(page, /你.*<img src="media:a\/b\.png" alt="">|<img src="media:a\/b\.png" alt="">.*你/)
    },
    {
      files: { '/media/a/b.png': IMAGE_FILE },
      upload: async (route) => {
        await gate.promise
        return uploaded('a/b.png')(route)
      },
    },
  )
})

it('配置变化时用同一个值重建编辑器', async () => {
  await within(browser, componentPage(field('body', { value: '<p>a</p>' })), async (page) => {
    await keepNode(page)
    await patch(page, [{ FullSync: { html: component(field('body', { value: '<p>a</p>', config: { tools: ['bold'] } })) } }])
    await page.waitForFunction(() => document.querySelector('iframe.jodit-wysiwyg_iframe') && (window as ProbeWindow).__frame !== document.querySelector('iframe.jodit-wysiwyg_iframe'))
    expect(await page.locator('.jodit-container').count()).toBe(1)
    expect(await editable(page).innerText()).toBe('a')
    expect(await carrier(page)).toBe('<p>a</p>')
  })
})

it('接手另一个字段外壳的字段，拿到的是自己的值', async () => {
  await within(browser, componentPage(field('first', { value: '<p>one</p>' })), async (page) => {
    await patch(page, [{ FullSync: { html: component(field('second', { value: '<p>two</p>' })) } }])
    await page.waitForFunction(() => document.querySelector<HTMLIFrameElement>('[data-livecell-field="second"] iframe')?.contentDocument?.body.textContent === 'two')
    expect(await page.locator('.jodit-container').count()).toBe(1)
    await caret(page, 'p', undefined, 'second')
    await page.keyboard.type('!')
    await expectCarrier(page, '<p>two!</p>', 'second')
  })
})
