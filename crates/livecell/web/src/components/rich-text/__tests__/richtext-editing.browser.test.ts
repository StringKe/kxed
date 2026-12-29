import type { Browser } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Command, KxedWaiter } from '#runtime/protocol/index'
import { CommandQueue } from '#runtime/session/command-queue'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { launchBrowser } from '#tests/real-browser'
import FIXTURES from './richtext-fixtures'
import { type AceHost, aceSet, aceValue, carrier, caret, component, editable, expectCarrier, field, formPage, tab, toHtml, toRich, within } from './richtext-page'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

it('存储的 html 切换模式十次后逐字节不变，代码框按存储原样显示', async () => {
  for (const [name, html] of Object.entries(FIXTURES)) {
    await within(browser, formPage(field('body', { value: html })), async (page, { imported }) => {
      for (let count = 0; count < 10; count += 1) {
        await toHtml(page)
        expect(await aceValue(page), `${name}：代码框`).toBe(html)
        await toRich(page)
      }
      await page.waitForTimeout(400)
      expect(await carrier(page), `${name}：载体`).toBe(html)
      expect(imported.length, `${name}：没有编辑就不下载任何内容`).toBe(0)
    })
  }
}, 240_000)

it('在编辑区打字保留周围的标记，撤销后回到存储的原文', async () => {
  const html = '<div class="card" style="display: flex; gap: 12px"><div><p>Get 100%</p></div><img src="media:a/b.png"/></div><br/>'
  await within(browser, formPage(field('body', { value: html })), async (page) => {
    await editable(page).locator('img').waitFor()
    expect(await editable(page).locator('img').getAttribute('src')).toBe('/media/a/b.png')
    await caret(page, 'p')
    await page.keyboard.type(' now')
    await expectCarrier(page, /Get 100% now<\/p>/)
    const edited = await carrier(page)
    expect(edited).toMatch(/<img src="media:a\/b\.png">/)
    expect(edited).toMatch(/class="card" style="display: flex; gap: 12px"/)
    await page.keyboard.press('ControlOrMeta+z')
    await expectCarrier(page, html)
  })
})

it('代码框里的改动按敲入原样存储，撤销跨两种模式生效', async () => {
  await within(browser, formPage(field('body', { value: '<p>one</p>' })), async (page) => {
    await toHtml(page)
    expect(await page.locator('.jodit-toolbar__box').isVisible()).toBe(false)
    // 在末尾接着写：整篇 setValue 是「清空」加「插入」两步，用户敲字与粘贴只有插入。
    await page.evaluate((added) => {
      const { editor } = window.element<AceHost>('.ace_editor').env
      editor.navigateFileEnd()
      editor.insert(added)
    }, '\n<p  class=x>two<br/></p>')
    await expectCarrier(page, '<p>one</p>\n<p  class=x>two<br/></p>')
    await toRich(page)
    expect(await page.locator('.jodit-toolbar__box').isVisible()).toBe(true)
    expect(await editable(page).locator('p').count()).toBe(2)
    expect(await carrier(page)).toBe('<p>one</p>\n<p  class=x>two<br/></p>')
    await page.waitForTimeout(400)
    await caret(page, 'p')
    await page.keyboard.press('ControlOrMeta+z')
    await expectCarrier(page, /^<p>one<\/p>$/)
  })
})

it('两种模式高度一致', async () => {
  await within(browser, formPage(field('body', { value: '<p>x</p>' })), async (page) => {
    const height = () => page.locator('.kxed-richtext-body').evaluate((node) => node.getBoundingClientRect().height)
    const rich = await height()
    await toHtml(page)
    expect(await height()).toBe(rich)
  })
})

it('在 flex 单元格里按 Enter 只在格内换行，含段落的单元格照常分段', async () => {
  const html = '<div style="display: flex"><div id="bare">Right</div><div><p>para</p></div></div>'
  await within(browser, formPage(field('body', { value: html })), async (page) => {
    await caret(page, '#bare')
    await page.keyboard.press('Enter')
    await page.keyboard.type('next')
    await expectCarrier(page, /<div id="bare">Right<br>next(<br>)?<\/div>/)
    expect(await editable(page).locator(':scope > div > div').count()).toBe(2)
    await caret(page, 'p')
    await page.keyboard.press('Enter')
    await page.keyboard.type('more')
    await expectCarrier(page, /<p>para<\/p><p>more<\/p>/)
  })
})

it('只有按下整理按钮时才重新缩进', async () => {
  await within(browser, formPage(field('body', { value: '<div><p>x</p></div>' })), async (page) => {
    await toHtml(page)
    expect(await aceValue(page)).toBe('<div><p>x</p></div>')
    await page.locator('[data-action="tidy"]').click()
    await expectCarrier(page, '<div>\n  <p>x</p>\n</div>')
  })
})

it('超过单条消息长度的值按顺序分片提交，拼起来等于原值', async () => {
  const html = `<p>${'中"\\x𐐷'.repeat(30_000)}</p>`
  await within(browser, formPage(field('body', { value: '' })), async (page, { writes }) => {
    await toHtml(page)
    await aceSet(page, html)
    await expectCarrier(page, html)
    await page.click('#save')
    await page.waitForFunction(() => !window.element('#save').matches('[aria-busy="true"]'))
    const deadline = Date.now() + 5_000
    while (!writes.some((write) => write.calls?.length) && Date.now() < deadline) await page.waitForTimeout(50)
    const parts = writes.flatMap((write) => write.updates).filter((update) => update.path === 'field:body')
    expect(parts.length > 1).toBeTruthy()
    expect(parts.map((update) => update.part)).toStrictEqual(parts.map((_, index) => ({ index, count: parts.length })))
    expect(parts.map((update) => update.value).join('')).toBe(html)
    expect(writes.every((write) => Buffer.byteLength(JSON.stringify(write)) <= 64 * 1024)).toBeTruthy()
    expect(writes.at(-1)?.calls[0]?.method).toBe('save')
  })
})

it('打完字立即保存，最后敲的字符也会带上', async () => {
  await within(browser, formPage(field('body', { value: '<p>a</p>' })), async (page, { writes }) => {
    await caret(page, 'p')
    await page.keyboard.type('bcd')
    await page.evaluate(() => window.element('#save').click())
    await page.waitForTimeout(250)
    expect(writes.map((write) => write.updates)).toStrictEqual([[{ path: 'field:body', value: '<p>abcd</p>' }]])
  })
})

it('值超过字段上限时拦住提交并说明原因', async () => {
  await within(browser, formPage(field('body', { value: '', config: { maxBytes: 64 } })), async (page, { writes }) => {
    await toHtml(page)
    await aceSet(page, `<p>${'x'.repeat(100)}</p>`)
    await page.locator('.kxed-richtext-alert', { hasText: 'tooLong' }).waitFor()
    await page.click('#save')
    await page.waitForTimeout(200)
    expect(writes.length).toBe(0)
  })
})

it('只读或禁用的字段无法编辑', async () => {
  const fields = field('a', { value: '<p>a</p>', locked: 'readonly' }) + field('b', { value: '<p>b</p>', locked: 'disabled' })
  await within(browser, formPage(fields), async (page) => {
    for (const name of ['a', 'b']) {
      expect(await editable(page, name).getAttribute('contenteditable')).not.toBe('true')
      // disabled 的编辑区 Playwright 视为不可点。
      await editable(page, name).click({ force: true })
      await page.keyboard.type('zz')
      expect(await carrier(page, name)).toBe(`<p>${name}</p>`)
    }
    expect(await tab(page, 'html', 'b').isDisabled()).toBe(true)
    await toHtml(page, 'a')
    expect(await page.evaluate(() => window.element<AceHost>('[data-livecell-field="a"] .ace_editor').env.editor.getReadOnly())).toBe(true)
  })
})

it('编辑区的可访问名称取自字段标签', async () => {
  await within(browser, formPage(field('body', { value: '<p>a</p>' })), async (page) => {
    expect(await editable(page).getAttribute('aria-label')).toBe('body')
  })
})

it('live 字段把长值分片发送，拼起来等于原值', async () => {
  const html = `<p>${'中文𐐷'.repeat(20_000)}</p>`
  await within(browser, formPage(component(field('body', { value: '', live: 'input' }))), async (page, { writes }) => {
    await toHtml(page)
    await aceSet(page, html)
    await expectCarrier(page, html)
    const parts = () => writes.flatMap((write) => write.updates ?? []).filter((update) => update.part)
    const complete = () => {
      const part = parts().at(-1)?.part
      if (!part) return false
      return (
        part.index === part.count - 1 &&
        parts()
          .map((sent) => sent.value)
          .join('')
          .endsWith(html)
      )
    }
    const deadline = Date.now() + 5_000
    while (!complete() && Date.now() < deadline) await page.waitForTimeout(50)
    const last = parts().slice(-defined(parts().at(-1)?.part, '最后一个分片').count)
    expect(last.map((part) => part.value).join('')).toBe(html)
  })
})

it('排在一串分片之后的值，不并入这串分片之前的命令', () => {
  const queue = new CommandQueue()
  const command = (value: string, replace: boolean): Command => ({ scope: 's', target: 'field:body', payload: {}, kind: 'event', operation: 'batch', replace, loading: null, dispatch: { kind: 'event', transport: 'post', updates: [{ path: 'field:body', value }], calls: [] } })
  const commands: [string, boolean][] = [
    ['old', true],
    ['long', false],
    ['new', true],
  ]
  for (const [value, replace] of commands) queue.enqueue(command(value, replace), fake<KxedWaiter>({}), () => {})
  expect(Array.from({ length: 3 }, () => queue.next('s', () => {})?.dispatch?.updates[0]?.value)).toStrictEqual(['old', 'long', 'new'])
})

it('在代码框按撤销回到存储的原文', async () => {
  const html = '<p  class=x>a<br/></p>'
  await within(browser, formPage(field('body', { value: html })), async (page) => {
    await toHtml(page)
    await page.evaluate(() => {
      const { editor } = window.element<AceHost>('.ace_editor').env
      editor.focus()
      editor.navigateFileEnd()
    })
    await page.keyboard.type('z')
    await expectCarrier(page, html + 'z')
    await page.waitForTimeout(400)
    await page.keyboard.press('ControlOrMeta+z')
    await expectCarrier(page, html)
    expect(await aceValue(page)).toBe(html)
  })
})
