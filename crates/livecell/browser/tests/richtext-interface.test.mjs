import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser } from './support/real-browser.mjs'
import { aceValue, componentPage, editable, field, formPage, toHtml, toolButton, toRich, within } from './support/richtext-page.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const LONG = Array.from({ length: 60 }, (_, index) => `<p>line ${index}</p>`).join('')
const URDU = '<p>یہ اردو ہے</p>'
// 语言页签把正文的书写方向写在面板上。
const rtl = (value, config = {}) => formPage(`<div dir="rtl">${field('body', { value, config: { lang: 'ur', dir: 'rtl', language: 'zh_cn', ...config } })}</div>`)
const direction = (locator) => locator.evaluate((element) => getComputedStyle(element).direction)

test('leaving the page with an editor open reports nothing', async () => {
  await within(browser, componentPage(field('first', { value: '<p>a</p>' }) + field('second', { value: '<p>b</p>' })), async (page) => {
    await page.evaluate(() => {
      // 页面导航的顺序：先换掉内容，再通知 morph 完成。
      document.querySelector('main').replaceChildren()
      window.dispatchEvent(new CustomEvent('kxed:morph.updated'))
    })
    await page.waitForTimeout(500)
    assert.equal(await page.evaluate(() => Object.keys(window.Jodit.instances).length), 0)
  })
})

test('a right-to-left field keeps the interface left-to-right and the text right-to-left', async () => {
  const tools = ['bold', 'italic', 'link', 'image', 'undo']
  await within(browser, rtl(URDU, { tools }), async (page) => {
    for (const selector of ['.kxed-richtext-bar', '.kxed-richtext-count', '.jodit-container', '.jodit-toolbar__box', '.jodit-status-bar']) assert.equal(await direction(page.locator(selector)), 'ltr', selector)
    const left = async (tool) => (await toolButton(page, tool).boundingBox()).x
    assert.ok((await left('bold')) < (await left('italic')) && (await left('italic')) < (await left('undo')))
    assert.equal(await direction(editable(page)), 'rtl')
    await toolButton(page, 'link').click()
    assert.equal(await direction(page.locator('.jodit-popup .jodit-ui-form')), 'ltr')
    await page.keyboard.press('Escape')
    await page.evaluate(() => void Object.values(window.Jodit.instances)[0].confirm('message', 'title', () => {}))
    assert.equal(await direction(page.locator('.jodit-dialog__panel')), 'ltr')
    await page.keyboard.press('Escape')
    // 缩进仍按正文方向加在右边。
    await editable(page).locator('p').click()
    await page.evaluate(() => void Object.values(window.Jodit.instances)[0].execCommand('indent'))
    assert.match(await editable(page).locator('p').getAttribute('style'), /margin-right/)
  })
})

// within 收集控制台警告：Ace 收到它不认识的 rtl 选项会让用例失败。
test('the code box of a right-to-left field is left-to-right and warns about nothing', async () => {
  await within(browser, rtl(URDU), async (page) => {
    await toHtml(page)
    assert.equal(await aceValue(page), URDU)
    assert.equal(await direction(page.locator('.ace_editor')), 'ltr')
    await toRich(page)
    assert.equal(await direction(editable(page)), 'rtl')
    assert.equal(await page.evaluate(() => Object.values(window.Jodit.instances)[0].o.direction), 'rtl')
  })
})

test('the placeholder of an empty right-to-left field starts at the right edge', async () => {
  await within(browser, rtl('', { language: 'en' }), async (page) => {
    for (const width of ['phone', 'desktop']) {
      await page.locator(`.kxed-richtext-button[data-width="${width}"]`).click()
      const gap = await page.evaluate(() => {
        const range = document.createRange()
        range.selectNodeContents(document.querySelector('.jodit-placeholder'))
        return document.querySelector('iframe.jodit-wysiwyg_iframe').getBoundingClientRect().right - range.getBoundingClientRect().right
      })
      assert.ok(gap >= 0 && gap < 24, `${width}: ${gap}`)
    }
  })
})

// 编辑器界面里看得见或读屏读得到、却没有译成中文的文字；字体名、代码与单位本来就是英文。
const untranslated = (page) =>
  page.evaluate(() => {
    const found = new Set()
    const plain = /^(?:https?:\/\/|HTML|HEX|Id|#[0-9A-F]{6}|\d+px|Arial|Courier New|Georgia|Lucida Sans Unicode|Tahoma|Times New Roman|Trebuchet MS|Helvetica|Impact|Verdana)$/
    const check = (text, element) => {
      const value = text?.trim()
      if (value && /[A-Za-z]{2}/.test(value) && !/[一-鿿]/.test(value) && !plain.test(value) && !/^X+$/.test(value)) found.add(`${value} @ ${element.className || element.tagName}`)
    }
    for (const element of document.querySelectorAll('.jodit-container *, .jodit-box, .jodit-box *, .jodit-dialog *')) {
      if (!element.getClientRects().length || element.closest('.ace_scroller, .ace_gutter, style, .jodit-wysiwyg_iframe')) continue
      for (const node of element.childNodes) if (node.nodeType === 3) check(node.textContent, element)
      for (const name of ['title', 'placeholder', 'aria-label']) check(element.getAttribute(name), element)
    }
    return [...found]
  })

const CONTENT = '<p class="text">a <a href="https://example.com/">b</a></p><p><img src="/media/a" width="60" height="60"></p><table><tbody><tr><td>c</td><td>d</td></tr></tbody></table><hr><ul><li>e</li></ul><ol><li>f</li></ol>'

test('a Chinese editor has no English left in its toolbar, popups, dialogs and code search', async () => {
  const config = { language: 'zh_cn', tools: null, options: { toolbarAdaptive: false } }
  await within(
    browser,
    formPage(field('body', { value: CONTENT, config })),
    async (page) => {
      const seen = new Set()
      const audit = async (label) => {
        for (const text of await untranslated(page)) seen.add(`${label}: ${text}`)
      }
      const content = editable(page)
      const closed = async () => {
        await page.evaluate(() => void Object.values(window.Jodit.instances)[0].e.fire('closeAllPopups'))
        await page.locator('.jodit-popup').waitFor({ state: 'detached' })
      }
      await audit('toolbar')
      const triggers = page.locator('.jodit-toolbar__box .jodit-toolbar-button__trigger:not([disabled]):visible')
      for (let index = 0; index < (await triggers.count()); index += 1) {
        const name = await triggers.nth(index).evaluate((element) => element.closest('[data-ref]').dataset.ref)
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
      assert.deepEqual([...seen], [])
    },
    { viewport: { width: 1400, height: 900 } },
  )
}, 60_000)

test('an application can still replace a translation of its own', async () => {
  const options = { i18n: { zh_cn: { Src: '地址' } } }
  await within(browser, formPage(field('body', { value: '<p>a</p>', config: { language: 'zh_cn', options } })), async (page) => {
    const [own, shipped] = await page.evaluate(() => ['Src', 'Title'].map((key) => Object.values(window.Jodit.instances)[0].i18n(key)))
    assert.deepEqual([own, shipped], ['地址', '标题'])
  })
})

for (const viewport of [
  { width: 1400, height: 900 },
  { width: 500, height: 800 },
]) {
  test(`the preview fills its dialog with equal margins at ${viewport.width}px`, async () => {
    await within(
      browser,
      formPage(field('body', { value: '<p>a</p>', config: { tools: ['bold', 'preview'] } })),
      async (page) => {
        await toolButton(page, 'preview').click()
        await page.locator('.jodit__preview-box iframe').waitFor()
        await page.waitForTimeout(300)
        const [left, right, overflow] = await page.evaluate(() => {
          const content = document.querySelector('.jodit-dialog__content')
          const outer = content.getBoundingClientRect()
          const frame = content.querySelector('iframe').getBoundingClientRect()
          return [frame.left - outer.left, outer.left + content.clientWidth - frame.right, content.scrollWidth - content.clientWidth]
        })
        assert.ok(Math.abs(left - right) < 1.5 && left < 40, `${left} ${right}`)
        assert.equal(overflow, 0)
      },
      { viewport },
    )
  })
}

// 滚轮要让正文与代码滚到底。
test('height auto with a maximum scrolls with the wheel in both modes', async () => {
  const config = { options: { height: 'auto', maxHeight: 320 } }
  await within(browser, formPage(field('body', { value: LONG, config })), async (page) => {
    await page.waitForFunction(() => document.querySelector('.jodit-container').offsetHeight === 320)
    const wheel = async () => {
      const box = await page.locator('.jodit-workplace').boundingBox()
      await page.mouse.move(box.x + box.width / 2, box.y + 60)
      for (let turn = 0; turn < 10; turn += 1) {
        await page.mouse.wheel(0, 400)
        await page.waitForTimeout(30)
      }
    }
    const container = await page.locator('.jodit-container').boundingBox()
    await wheel()
    const last = editable(page).locator('p').last()
    await page.waitForTimeout(200)
    const line = await last.boundingBox()
    assert.ok(line.y > container.y && line.y + line.height <= container.y + container.height, JSON.stringify({ line, container }))
    await toHtml(page)
    await page.waitForTimeout(400)
    await wheel()
    const end = await page.evaluate(() => {
      const box = document.querySelector('.jodit-container').getBoundingClientRect()
      const { bottom } = [...document.querySelectorAll('.ace_line')].at(-1).getBoundingClientRect()
      return [bottom, box.bottom, document.querySelector('.ace_editor').env.editor.session.getLength()]
    })
    assert.ok(end[0] <= end[1] + 1, JSON.stringify(end))
  })
}, 20_000)

test('height auto without a maximum never scrolls on its own, and scrolls in full screen', async () => {
  const config = { tools: ['bold', 'fullsize'], options: { height: 'auto' } }
  await within(browser, formPage(field('body', { value: LONG, config })), async (page) => {
    const overflow = () => editable(page).evaluate((body) => getComputedStyle(body.ownerDocument.documentElement).overflowY)
    assert.equal(await overflow(), 'hidden')
    await toolButton(page, 'fullsize').click()
    assert.equal(await overflow(), 'auto')
    await toolButton(page, 'fullsize').click()
    assert.equal(await overflow(), 'hidden')
  })
})
