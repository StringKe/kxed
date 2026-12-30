import type { Browser, Locator, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { launchBrowser, openPage } from '#tests/real-browser'
import type { RichTextConfig } from '../config'
import { type AceHost, aceValue, componentPage, editable, field, formPage, toHtml, toolButton, toRich, within } from './richtext-page'

// 用例用到的 Jodit 实例接口。
interface JoditProbe {
  o: { direction: string }
  e: { fire(event: string): unknown }
  confirm(message: string, title: string, callback: () => void): unknown
  execCommand(command: string): unknown
  i18n(key: string): string
}

type ProbeWindow = typeof window & { Jodit: { instances: Record<string, JoditProbe> } }

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
  // 首次打开页面要现场打包全部脚本，在这里做完，不占第一条用例的时限。
  await (await openPage(browser, '', { richtext: true })).close()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const LONG = Array.from({ length: 60 }, (_, index) => `<p>line ${index}</p>`).join('')
const URDU = '<p>یہ اردو ہے</p>'
// 语言页签把正文的书写方向写在面板上。
const rtl = (value: string, config: Partial<RichTextConfig> = {}) => formPage(`<div dir="rtl">${field('body', { value, config: { lang: 'ur', dir: 'rtl', language: 'zh_cn', ...config } })}</div>`)
const direction = (locator: Locator) => locator.evaluate((element) => getComputedStyle(element).direction)

it('编辑器开着时离开页面不报任何错误', async () => {
  await within(browser, componentPage(field('first', { value: '<p>a</p>' }) + field('second', { value: '<p>b</p>' })), async (page) => {
    await page.evaluate(() => {
      // 页面导航的顺序：先换掉内容，再通知 morph 完成。
      window.element('main').replaceChildren()
      window.dispatchEvent(new CustomEvent('kxed:morph.updated'))
    })
    await page.waitForTimeout(500)
    expect(await page.evaluate(() => Object.keys((window as ProbeWindow).Jodit.instances).length)).toBe(0)
  })
})

it('从右到左的字段里，界面仍从左到右，正文从右到左', async () => {
  const tools = ['bold', 'italic', 'link', 'image', 'undo']
  await within(browser, rtl(URDU, { tools }), async (page) => {
    for (const selector of ['.kxed-richtext-bar', '.kxed-richtext-count', '.jodit-container', '.jodit-toolbar__box', '.jodit-status-bar']) expect(await direction(page.locator(selector)), selector).toBe('ltr')
    const left = async (tool: string) => defined(await toolButton(page, tool).boundingBox(), '工具按钮的位置').x
    expect((await left('bold')) < (await left('italic')) && (await left('italic')) < (await left('undo'))).toBeTruthy()
    expect(await direction(editable(page))).toBe('rtl')
    await toolButton(page, 'link').click()
    expect(await direction(page.locator('.jodit-popup .jodit-ui-form'))).toBe('ltr')
    await page.keyboard.press('Escape')
    await page.evaluate(() => void window.defined(Object.values((window as ProbeWindow).Jodit.instances)[0]).confirm('message', 'title', () => {}))
    expect(await direction(page.locator('.jodit-dialog__panel'))).toBe('ltr')
    await page.keyboard.press('Escape')
    // 缩进仍按正文方向加在右边。
    await editable(page).locator('p').click()
    await page.evaluate(() => void window.defined(Object.values((window as ProbeWindow).Jodit.instances)[0]).execCommand('indent'))
    expect(await editable(page).locator('p').getAttribute('style')).toMatch(/margin-right/)
  })
})

// within 收集控制台警告：Ace 收到它不认识的 rtl 选项会让用例失败。
it('从右到左字段的代码框从左到右显示，且不产生任何警告', async () => {
  await within(browser, rtl(URDU), async (page) => {
    await toHtml(page)
    expect(await aceValue(page)).toBe(URDU)
    expect(await direction(page.locator('.ace_editor'))).toBe('ltr')
    await toRich(page)
    expect(await direction(editable(page))).toBe('rtl')
    expect(await page.evaluate(() => window.defined(Object.values((window as ProbeWindow).Jodit.instances)[0]).o.direction)).toBe('rtl')
  })
})

it('从右到左的空字段，占位文字从右边缘开始', async () => {
  await within(browser, rtl('', { language: 'en' }), async (page) => {
    for (const width of ['phone', 'desktop']) {
      await page.locator(`.kxed-richtext-button[data-width="${width}"]`).click()
      const gap = await page.evaluate(() => {
        const range = document.createRange()
        range.selectNodeContents(window.element('.jodit-placeholder'))
        return window.element('iframe.jodit-wysiwyg_iframe').getBoundingClientRect().right - range.getBoundingClientRect().right
      })
      expect(gap >= 0 && gap < 24, `${width}: ${gap}`).toBeTruthy()
    }
  })
})

// 编辑器界面里看得见或读屏读得到、却没有译成中文的文字；字体名、代码与单位本来就是英文。
// 路径栏的文字是光标所在元素的标签名，Jodit 延后刷新它，读到哪几个标签不确定，所以不查文字，只查它的 title。
const untranslated = (page: Page) =>
  page.evaluate(() => {
    const found = new Set<string>()
    const plain = /^(?:https?:\/\/|HTML|HEX|Id|#[0-9A-F]{6}|\d+px|Arial|Courier New|Georgia|Lucida Sans Unicode|Tahoma|Times New Roman|Trebuchet MS|Helvetica|Impact|Verdana)$/
    const check = (text: string | null, element: Element) => {
      const value = text?.trim()
      if (value && /[A-Za-z]{2}/.test(value) && !/[一-鿿]/.test(value) && !plain.test(value) && !/^X+$/.test(value)) found.add(`${value} @ ${element.className || element.tagName}`)
    }
    for (const element of document.querySelectorAll('.jodit-container *, .jodit-box, .jodit-box *, .jodit-dialog *')) {
      if (!element.getClientRects().length || element.closest('.ace_scroller, .ace_gutter, style, .jodit-wysiwyg_iframe')) continue
      if (!element.matches('.jodit-xpath__item a')) for (const node of element.childNodes) if (node.nodeType === 3) check(node.textContent, element)
      for (const name of ['title', 'placeholder', 'aria-label']) check(element.getAttribute(name), element)
    }
    return [...found]
  })

const CONTENT = '<p class="text">a <a href="https://example.com/">b</a></p><p><img src="/media/a" width="60" height="60"></p><table><tbody><tr><td>c</td><td>d</td></tr></tbody></table><hr><ul><li>e</li></ul><ol><li>f</li></ol>'

it('中文编辑器的工具栏、浮层、对话框与代码搜索里不残留英文', async () => {
  const config = { language: 'zh_cn', tools: null, options: { toolbarAdaptive: false } }
  await within(
    browser,
    formPage(field('body', { value: CONTENT, config })),
    async (page) => {
      const seen = new Set<string>()
      const audit = async (label: string) => {
        for (const text of await untranslated(page)) seen.add(`${label}: ${text}`)
      }
      const content = editable(page)
      const closed = async () => {
        await page.evaluate(() => void window.defined(Object.values((window as ProbeWindow).Jodit.instances)[0]).e.fire('closeAllPopups'))
        await page.locator('.jodit-popup').waitFor({ state: 'detached' })
      }
      await audit('toolbar')
      const triggers = page.locator('.jodit-toolbar__box .jodit-toolbar-button__trigger:not([disabled]):visible')
      for (let index = 0; index < (await triggers.count()); index += 1) {
        const name = await triggers.nth(index).evaluate((element) => window.defined(window.defined(element.closest<HTMLElement>('[data-ref]')).dataset.ref))
        // 这一项列的是 Jodit 示例里的 CSS 类名，不是文字。
        if (name === 'classSpan') continue
        await content.locator('.text').click()
        await triggers.nth(index).click()
        await page.locator('.jodit-popup').first().waitFor()
        await audit(name)
        await closed()
      }
      for (const tool of ['link', 'image', 'video', 'file', 'table']) {
        await content.locator('.text').click({ position: { x: 2, y: 5 } })
        await toolButton(page, tool).click()
        await page.locator('.jodit-popup').first().waitFor()
        const tabs = page.locator('.jodit-popup .jodit-tabs__buttons button')
        for (let index = 0; index < (await tabs.count()); index += 1) {
          await tabs.nth(index).click()
          await audit(`${tool} ${index}`)
        }
        await audit(tool)
        await closed()
      }
      for (const selector of ['a', 'img', 'td', 'hr']) {
        await content.locator(selector).first().click()
        // Jodit 在点击分隔线后还排了一个 1ms 定时器再开一次浮层：让它先跑完，否则下面刚关掉的浮层又会打开。
        await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 1)))
        await page.locator('.jodit-popup').first().waitFor()
        await audit(`${selector} popup`)
        await closed()
      }
      await content.locator('img').dblclick()
      await page.locator('.jodit-dialog__panel:visible').waitFor()
      await audit('image properties')
      await page.locator('.jodit-dialog__panel:visible').getByText('高级', { exact: true }).click()
      await audit('image properties, advanced')
      await page.keyboard.press('Escape')
      await content.locator('.text').click()
      await page.keyboard.press('ControlOrMeta+f')
      await page.locator('.jodit-ui-search input').first().waitFor()
      await audit('search')
      await page.keyboard.press('Escape')
      await toHtml(page)
      await page.locator('.ace_editor textarea').focus()
      await page.keyboard.press('ControlOrMeta+f')
      await page.locator('.ace_search').waitFor()
      await audit('code search')
      expect([...seen]).toStrictEqual([])
    },
    { viewport: { width: 1400, height: 900 } },
  )
}, 60_000)

it('应用仍可用自己的文字替换某条翻译', async () => {
  const options = { i18n: { zh_cn: { Src: '地址' } } }
  await within(browser, formPage(field('body', { value: '<p>a</p>', config: { language: 'zh_cn', options } })), async (page) => {
    const [own, shipped] = await page.evaluate(() => ['Src', 'Title'].map((key) => window.defined(Object.values((window as ProbeWindow).Jodit.instances)[0]).i18n(key)))
    expect([own, shipped]).toStrictEqual(['地址', '标题'])
  })
})

for (const viewport of [
  { width: 1400, height: 900 },
  { width: 500, height: 800 },
]) {
  it(`视口宽 ${viewport.width}px 时预览填满对话框，左右留白相等`, async () => {
    await within(
      browser,
      formPage(field('body', { value: '<p>a</p>', config: { tools: ['bold', 'preview'] } })),
      async (page) => {
        await toolButton(page, 'preview').click()
        await page.locator('.jodit__preview-box iframe').waitFor()
        await page.waitForTimeout(300)
        const [left, right, overflow] = await page.evaluate(() => {
          const content = window.element('.jodit-dialog__content')
          const outer = content.getBoundingClientRect()
          const frame = window.element('iframe', content).getBoundingClientRect()
          return [frame.left - outer.left, outer.left + content.clientWidth - frame.right, content.scrollWidth - content.clientWidth] as const
        })
        expect(Math.abs(left - right) < 1.5 && left < 40, `${left} ${right}`).toBeTruthy()
        expect(overflow).toBe(0)
      },
      { viewport },
    )
  })
}

// 滚轮要让正文与代码滚到底。
it('height 为 auto 且设了上限时，两种模式都能用滚轮滚到底', async () => {
  const config = { options: { height: 'auto', maxHeight: 320 } }
  await within(browser, formPage(field('body', { value: LONG, config })), async (page) => {
    await page.waitForFunction(() => window.element('.jodit-container').offsetHeight === 320)
    const wheel = async () => {
      const box = defined(await page.locator('.jodit-workplace').boundingBox(), '编辑区的位置')
      await page.mouse.move(box.x + box.width / 2, box.y + 60)
      for (let turn = 0; turn < 10; turn += 1) {
        await page.mouse.wheel(0, 400)
        await page.waitForTimeout(30)
      }
    }
    const container = defined(await page.locator('.jodit-container').boundingBox(), '编辑器的位置')
    await wheel()
    const last = editable(page).locator('p').last()
    await page.waitForTimeout(200)
    const line = defined(await last.boundingBox(), '末段的位置')
    expect(line.y > container.y && line.y + line.height <= container.y + container.height, JSON.stringify({ line, container })).toBeTruthy()
    await toHtml(page)
    await page.waitForTimeout(400)
    await wheel()
    const end = await page.evaluate(() => {
      const box = window.element('.jodit-container').getBoundingClientRect()
      const { bottom } = window.defined([...document.querySelectorAll('.ace_line')].at(-1)).getBoundingClientRect()
      return [bottom, box.bottom, window.element<AceHost>('.ace_editor').env.editor.session.getLength()] as const
    })
    expect(end[0] <= end[1] + 1, JSON.stringify(end)).toBeTruthy()
  })
}, 20_000)

it('height 为 auto 且没有上限时自身不滚动，全屏时才滚动', async () => {
  const config = { tools: ['bold', 'fullsize'], options: { height: 'auto' } }
  await within(browser, formPage(field('body', { value: LONG, config })), async (page) => {
    const overflow = () => editable(page).evaluate((body) => getComputedStyle(body.ownerDocument.documentElement).overflowY)
    expect(await overflow()).toBe('hidden')
    await toolButton(page, 'fullsize').click()
    expect(await overflow()).toBe('auto')
    await toolButton(page, 'fullsize').click()
    expect(await overflow()).toBe('hidden')
  })
})
