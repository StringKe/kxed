import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser } from '#tests/real-browser'
import type { Browser, Page } from 'playwright-core'
import type { RichTextConfig } from '../config'
import { carrier, caret, CONTENT_CSS, editable, escaped, expectCarrier, field, formPage, tab, toHtml, toolButton, within } from './richtext-page'

// 用例读到的 Jodit 实例字段。
interface JoditProbe {
  o: {
    cleanHTML: Record<'removeEmptyElements' | 'fillEmptyParagraph' | 'replaceNBSP' | 'safeLinksTarget' | 'sandboxIframesInContent' | 'denyTags' | 'removeEventAttributes' | 'safeJavaScriptLink', unknown> & { replaceOldTags: Record<string, string> }
    wrapNodes: { emptyBlockAfterInit: boolean }
    disablePlugins: Iterable<string>
    beautifyHTML: boolean
    iframe: boolean
    iframeStyle: string
    imageDefaultWidth: number | null
    sourceEditor: string
    sourceEditorCDNUrlsJS: Iterable<string>
    hidePoweredByJodit: boolean
    history: { timeout: number }
    enter: string
    allowResizeTags: Iterable<string>
    license: string
  }
  editor: HTMLElement
  container: HTMLElement
}

type ProbeWindow = typeof window & { Jodit: { instances: Record<string, JoditProbe> }; __seen: unknown; __edition?: string }

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const setup = (body: string) => ({ application: '<script defer src="/setup.js"></script>', files: { '/setup.js': { type: 'text/javascript', body } } })

const effective = (page: Page) =>
  page.evaluate(() => {
    const jodit = window.defined(Object.values((window as ProbeWindow).Jodit.instances)[0], 'Jodit 实例')
    const { o } = jodit
    return {
      removeEmptyElements: o.cleanHTML.removeEmptyElements,
      fillEmptyParagraph: o.cleanHTML.fillEmptyParagraph,
      replaceOldTags: o.cleanHTML.replaceOldTags,
      replaceNBSP: o.cleanHTML.replaceNBSP,
      safeLinksTarget: o.cleanHTML.safeLinksTarget,
      sandboxIframesInContent: o.cleanHTML.sandboxIframesInContent,
      denyTags: o.cleanHTML.denyTags,
      removeEventAttributes: o.cleanHTML.removeEventAttributes,
      safeJavaScriptLink: o.cleanHTML.safeJavaScriptLink,
      emptyBlockAfterInit: o.wrapNodes.emptyBlockAfterInit,
      wraps: ![...o.disablePlugins].includes('wrapNodes'),
      beautifyHTML: o.beautifyHTML,
      iframe: o.iframe,
      iframeStyle: o.iframeStyle,
      imageDefaultWidth: o.imageDefaultWidth,
      sourceEditor: o.sourceEditor,
      ace: [...o.sourceEditorCDNUrlsJS],
      hidePoweredByJodit: o.hidePoweredByJodit,
      history: o.history.timeout,
      enter: o.enter,
      spellcheck: jodit.editor.getAttribute('spellcheck'),
      resizable: [...o.allowResizeTags],
      powered: !!jodit.container.querySelector('.jodit-status-bar a[href*="xdsoft"]'),
      about: !!jodit.container.querySelector('.jodit-toolbar-button_about'),
    }
  })

it('preserve 预设关掉会改写内容的默认项，jodit 预设保持原厂默认', async () => {
  await within(browser, formPage(field('body', { value: '<p>a</p>', config: { tools: null } })), async (page) => {
    const found = await effective(page)
    for (const name of ['removeEmptyElements', 'fillEmptyParagraph', 'replaceOldTags', 'replaceNBSP', 'safeLinksTarget', 'sandboxIframesInContent', 'denyTags', 'removeEventAttributes', 'safeJavaScriptLink', 'wraps', 'beautifyHTML', 'powered', 'about'] as const) expect(found[name], name).toBe(false)
    expect(found.iframe).toBe(true)
    expect(found.iframeStyle.endsWith(CONTENT_CSS)).toBeTruthy()
    expect(found.imageDefaultWidth).toBe(null)
    expect(found.history).toBe(300)
    expect(found.ace.every((url) => url.startsWith('/vendor/'))).toBeTruthy()
  })
  // 原厂默认的美化工具与 Ace 走 cdnjs，这里只看编辑区。
  await within(browser, formPage(field('body', { value: '<p>a</p>', config: { preset: 'jodit', tools: null } })), async (page) => {
    const found = await effective(page)
    expect(found.about).toBe(true)
    for (const name of ['removeEmptyElements', 'fillEmptyParagraph', 'safeLinksTarget', 'beautifyHTML'] as const) expect(found[name], name).toBe(true)
    expect(found.replaceOldTags).toStrictEqual({ b: 'strong', i: 'em' })
    expect(found.iframe).toBe(false)
    expect(found.imageDefaultWidth).toBe(300)
    expect(found.ace.every((url) => url.startsWith('https://cdnjs.cloudflare.com/'))).toBeTruthy()
  })
})

it('在富文本里编辑，保留 html 里写的脚本、事件处理属性、嵌入内容与裸文本', async () => {
  const kept = '<div onclick="go()">box</div><script>go()</script><p><a href="javascript:go()">run</a></p><object data="/a.pdf"></object><embed src="/b.pdf">bare <a href="/x">link</a> text'
  await within(browser, formPage(field('body', { value: `<p>a</p>${kept}` })), async (page) => {
    await editable(page).locator('p').first().click()
    await page.keyboard.press('End')
    await page.keyboard.type('b')
    await expectCarrier(page, `<p>ab</p>${kept}`)
  })
})

it('在空字段里打字会起一个段落，只聚焦不会存入任何内容', async () => {
  await within(browser, formPage(field('body')), async (page) => {
    await editable(page).click()
    expect(await carrier(page)).toBe('')
    await page.keyboard.type('first')
    await expectCarrier(page, '<p>first</p>')
    await page.keyboard.press('ControlOrMeta+a')
    await page.keyboard.press('Backspace')
    await page.keyboard.type('again')
    await expectCarrier(page, '<p>again</p>')
  })
})

it('应用可以设置每个预设值与任意其他 jodit 选项', async () => {
  const options = {
    cleanHTML: { removeEmptyElements: true, fillEmptyParagraph: true, replaceOldTags: { b: 'strong' }, replaceNBSP: true, safeLinksTarget: true, sandboxIframesInContent: true, denyTags: 'script,iframe', removeEventAttributes: false, safeJavaScriptLink: false },
    wrapNodes: { emptyBlockAfterInit: true, exclude: ['hr'] },
    disablePlugins: ['about'],
    allowResizeTags: ['img'],
    beautifyHTML: true,
    iframeStyle: 'body{color:red}',
    imageDefaultWidth: 120,
    sourceEditor: 'area',
    hidePoweredByJodit: false,
    history: { timeout: 50 },
    enter: 'BR',
    spellcheck: true,
  }
  await within(browser, formPage(field('body', { value: '<p>a</p>', config: { options } })), async (page) => {
    const found = await effective(page)
    for (const name of ['removeEmptyElements', 'fillEmptyParagraph', 'replaceNBSP', 'safeLinksTarget', 'sandboxIframesInContent', 'emptyBlockAfterInit', 'beautifyHTML'] as const) expect(found[name], name).toBe(true)
    expect(found.replaceOldTags.b).toBe('strong')
    expect(found.denyTags).toBe('script,iframe')
    expect(found.removeEventAttributes).toBe(false)
    expect(found.safeJavaScriptLink).toBe(false)
    expect(found.iframeStyle).toBe('body{color:red}')
    expect(found.imageDefaultWidth).toBe(120)
    expect(found.sourceEditor).toBe('area')
    expect(found.history).toBe(50)
    expect(found.enter).toBe('BR')
    expect(found.spellcheck).toBe('true')
    expect(found.wraps).toBe(true)
    expect(found.resizable).toStrictEqual(['img'])
    await tab(page, 'html').click()
    const area = page.locator('textarea.jodit-source__mirror')
    await area.fill('<p>typed in the plain box</p>')
    await expectCarrier(page, '<p>typed in the plain box</p>')
  })
})

it('setup 脚本最后执行，可以添加函数', async () => {
  const script = `window.kxedRichTextSetup = (options, field) => {
    window.__seen = { target: field.target, element: field.element.dataset.livecellKey, spellcheck: options.spellcheck }
    options.spellcheck = false
    options.history.timeout = 77
    options.controls = { ...options.controls, stamp: { text: 'stamp', exec: (editor) => editor.s.insertHTML('<i>stamped</i>') } }
    options.buttons = ['stamp']
  }`
  await within(
    browser,
    formPage(field('body', { value: '<p>a</p>', config: { options: { spellcheck: true } } })),
    async (page) => {
      expect(await page.evaluate(() => (window as ProbeWindow).__seen)).toStrictEqual({ target: 'field:body', element: 'rich-text:body', spellcheck: true })
      const found = await effective(page)
      expect(found.spellcheck).toBe('false')
      expect(found.history).toBe(77)
      await caret(page, 'p')
      await toolButton(page, 'stamp').click()
      await expectCarrier(page, /<i>stamped<\/i>/)
    },
    setup(script),
  )
})

it('工具栏由字段的 tools 决定，链接目标写进指定属性并可移除', async () => {
  const linkTargets: NonNullable<RichTextConfig['linkTargets']> = {
    label: 'Site',
    attribute: 'data-site-id',
    options: [
      ['3', 'Alpha'],
      ['4', 'bold'],
    ],
  }
  await within(browser, formPage(field('body', { value: '<p>word</p>', config: { tools: ['bold', 'link'], linkTargets } })), async (page) => {
    const names = await page.locator('.jodit-toolbar__box .jodit-toolbar-button').evaluateAll((nodes) => nodes.map((node) => [...node.classList].find((name) => /_(bold|link|kxedTarget)$/.test(name))))
    expect(names).toStrictEqual(['jodit-toolbar-button_bold', 'jodit-toolbar-button_link', 'jodit-toolbar-button_kxedTarget'])
    // 插入与移除链接后 Jodit 会留下零宽文本节点，按元素整体选中。
    const choose = async (label: string, at = 'p') => {
      await page.evaluate((selector) => {
        const doc = window.defined(window.element<HTMLIFrameElement>('iframe').contentDocument)
        doc.body.focus()
        window.defined(doc.getSelection()).selectAllChildren(window.element(selector, doc))
      }, at)
      await page.locator('.jodit-toolbar-button_kxedTarget button').first().click()
      await page.locator('.jodit-popup button', { hasText: label }).click()
    }
    await choose('Alpha')
    await expectCarrier(page, '<p><a data-site-id="3">word</a></p>')
    await choose('removeLink', 'a')
    await expectCarrier(page, '<p>word</p>')
    // 与 Jodit 控件同名的目标名照样是一个普通选项。
    await choose('bold')
    await expectCarrier(page, '<p><a data-site-id="4">word</a></p>')
  })
})

it('语言与书写方向传到编辑器', async () => {
  await within(browser, formPage(field('body', { value: '<p>a</p>', config: { language: 'zh_cn', lang: 'ur', dir: 'rtl' } })), async (page) => {
    expect(await editable(page).getAttribute('dir')).toBe('rtl')
    expect(await page.evaluate(() => window.defined(window.element<HTMLIFrameElement>('iframe').contentDocument).documentElement.lang)).toBe('ur')
    expect(await page.locator('.jodit-toolbar-button_bold button').first().getAttribute('aria-label')).toBe('粗体')
  })
})

const jodit = readFileSync(ASSETS + 'vendor/jodit.min.js', 'utf8')
const script = (mark: string, extra = '') => ({ type: 'text/javascript', body: `${jodit}\nwindow.__edition = '${mark}';${extra}` })
const free = { script: '/vendor/jodit.min.js', style: '/vendor/jodit.min.css' }
const loadedFrom = (page: Page) => page.evaluate(() => (window as ProbeWindow).__edition ?? 'free')
const stored = '<div style="display: flex"><p>a</p><i class="x"></i></div>'

it('三个版本各自加载自己的脚本，存储的 html 保持不变', async () => {
  const editions: Record<string, RichTextConfig['edition']> = {
    free: { kind: 'free', ...free },
    pro: { kind: 'pro', script: '/pro/jodit.js', style: free.style, license: 'test-license' },
    cloud: { kind: 'cloud', script: '/cloud/jodit.js', fallback: free },
  }
  for (const [name, edition] of Object.entries(editions)) {
    await within(
      browser,
      formPage(field('body', { value: stored, config: { edition } })),
      async (page) => {
        expect(await loadedFrom(page)).toBe(name)
        expect(await page.evaluate(() => window.defined(Object.values((window as ProbeWindow).Jodit.instances)[0]).o.license)).toBe(edition.license ?? '')
        expect(await page.locator('.kxed-richtext-notice').textContent()).toBe('')
        const referrer = await page.evaluate((url) => window.element<HTMLScriptElement>(`script[src="${url}"]`).referrerPolicy, edition.script)
        expect(referrer).toBe(name === 'cloud' ? 'origin' : '')
        await toHtml(page)
        expect(await carrier(page)).toBe(stored)
      },
      { files: { '/pro/jodit.js': script('pro'), '/cloud/jodit.js': script('cloud') } },
    )
  }
})

it('云端编辑器加载失败或卡住时回退到内置版本并提示', async () => {
  // 第一轮脚本返回 404，第二轮一直不回应，走超时。
  for (const stall of [undefined, '**/cloud/jodit.js']) {
    const edition: RichTextConfig['edition'] = { kind: 'cloud', script: '/cloud/jodit.js', timeoutMs: 600, fallback: free }
    await within(
      browser,
      formPage(field('body', { value: stored, config: { edition } })),
      async (page) => {
        await page.waitForSelector('iframe.jodit-wysiwyg_iframe')
        await page.locator('.kxed-richtext-notice', { hasText: 'cloudFailed' }).waitFor()
        await caret(page, 'p')
        await page.keyboard.type('!')
        await expectCarrier(page, /a!<\/p>/)
      },
      { stall, ready: false, expected: /404|jodit\.js/ },
    )
  }
})

it('没有回退版本时云端编辑器加载失败，值保持不变并报告失败', async () => {
  const edition: RichTextConfig['edition'] = { kind: 'cloud', script: '/cloud/jodit.js', timeoutMs: 600, fallback: null }
  await within(
    browser,
    formPage(field('body', { value: stored, config: { edition } })),
    async (page, { writes }) => {
      await page.locator('.kxed-richtext-alert', { hasText: 'loadFailed' }).waitFor()
      expect(await carrier(page)).toBe(stored)
      await page.click('#save')
      await page.waitForTimeout(250)
      expect(writes.every((write) => write.updates.every((update) => update.path !== 'field:body' || update.value === stored))).toBeTruthy()
    },
    { ready: false, expected: /404|script failed/ },
  )
})

const display = (html: string, frame = 'kxed-rich-html-frame') => `<button id="nav" style="position: fixed; top: 0; left: 0; z-index: 1">nav</button>
  <div style="height: 40px"></div>
  <div class="${frame}"><kxed-rich-html data-css="${escaped('p { color: rgb(1, 2, 3); }')}" data-html="${escaped(html)}"></kxed-rich-html></div>
  <p id="outside">outside</p>`

const OVERLAY = '<style>:host { contain: none !important; position: fixed !important; inset: 0 !important; z-index: 2147483647 !important }</style><div style="position: fixed; inset: 0; z-index: 2147483647; background: red">x</div>'

it('详情展示隔离文章样式，并给新窗口链接补上 rel', async () => {
  await within(browser, display('<p>in</p><a href="https://example.com/" target="_blank">l</a>'), async (page) => {
    const color = (selector: string) => page.locator(selector).evaluate((node) => getComputedStyle(node).color)
    expect(await color('kxed-rich-html p')).toBe('rgb(1, 2, 3)')
    expect(await color('#outside')).not.toBe('rgb(1, 2, 3)')
    expect(await page.locator('kxed-rich-html a').getAttribute('rel')).toBe('noopener noreferrer')
  })
})

it('文章里的固定定位浮层被限制在外框内，去掉外框就会跑出来', async () => {
  const top = (page: Page) => page.evaluate(() => window.defined(document.elementFromPoint(5, 5)).id)
  await within(browser, display(OVERLAY), async (page) => expect(await top(page)).toBe('nav'))
  await within(browser, display(OVERLAY, 'no-frame'), async (page) => expect(await top(page)).not.toBe('nav'))
})
