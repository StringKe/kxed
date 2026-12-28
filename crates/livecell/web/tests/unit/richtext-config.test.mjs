import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser } from './support/real-browser.mjs'
import { carrier, carries, caret, CONTENT_CSS, editable, escaped, field, formPage, tab, toHtml, toolButton, within } from './support/richtext-page.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const setup = (body) => ({ application: '<script defer src="/setup.js"></script>', files: { '/setup.js': { type: 'text/javascript', body } } })

const effective = (page) =>
  page.evaluate(() => {
    const [jodit] = Object.values(window.Jodit.instances)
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

test('the preserve preset switches off the rewriting defaults and the jodit preset leaves them alone', async () => {
  await within(browser, formPage(field('body', { value: '<p>a</p>', config: { tools: null } })), async (page) => {
    const found = await effective(page)
    for (const name of ['removeEmptyElements', 'fillEmptyParagraph', 'replaceOldTags', 'replaceNBSP', 'safeLinksTarget', 'sandboxIframesInContent', 'denyTags', 'removeEventAttributes', 'safeJavaScriptLink', 'wraps', 'beautifyHTML', 'powered', 'about']) assert.equal(found[name], false, name)
    assert.equal(found.iframe, true)
    assert.ok(found.iframeStyle.endsWith(CONTENT_CSS))
    assert.equal(found.imageDefaultWidth, null)
    assert.equal(found.history, 300)
    assert.ok(found.ace.every((url) => url.startsWith('/vendor/')))
  })
  // 原厂默认的美化工具与 Ace 走 cdnjs，这里只看编辑区。
  await within(browser, formPage(field('body', { value: '<p>a</p>', config: { preset: 'jodit', tools: null } })), async (page) => {
    const found = await effective(page)
    assert.equal(found.about, true)
    for (const name of ['removeEmptyElements', 'fillEmptyParagraph', 'safeLinksTarget', 'beautifyHTML']) assert.equal(found[name], true, name)
    assert.deepEqual(found.replaceOldTags, { b: 'strong', i: 'em' })
    assert.equal(found.iframe, false)
    assert.equal(found.imageDefaultWidth, 300)
    assert.ok(found.ace.every((url) => url.startsWith('https://cdnjs.cloudflare.com/')))
  })
})

test('editing in rich text keeps scripts, handlers, embeds and bare text written in html', async () => {
  const kept = '<div onclick="go()">box</div><script>go()</script><p><a href="javascript:go()">run</a></p><object data="/a.pdf"></object><embed src="/b.pdf">bare <a href="/x">link</a> text'
  await within(browser, formPage(field('body', { value: `<p>a</p>${kept}` })), async (page) => {
    await editable(page).locator('p').first().click()
    await page.keyboard.press('End')
    await page.keyboard.type('b')
    await carries(page, `<p>ab</p>${kept}`)
  })
})

test('typing into an empty field starts a paragraph and focusing alone stores nothing', async () => {
  await within(browser, formPage(field('body')), async (page) => {
    await editable(page).click()
    assert.equal(await carrier(page), '')
    await page.keyboard.type('first')
    await carries(page, '<p>first</p>')
    await page.keyboard.press('ControlOrMeta+a')
    await page.keyboard.press('Backspace')
    await page.keyboard.type('again')
    await carries(page, '<p>again</p>')
  })
})

test('every preset value and any other jodit option can be set by the application', async () => {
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
    for (const name of ['removeEmptyElements', 'fillEmptyParagraph', 'replaceNBSP', 'safeLinksTarget', 'sandboxIframesInContent', 'emptyBlockAfterInit', 'beautifyHTML']) assert.equal(found[name], true, name)
    assert.equal(found.replaceOldTags.b, 'strong')
    assert.equal(found.denyTags, 'script,iframe')
    assert.equal(found.removeEventAttributes, false)
    assert.equal(found.safeJavaScriptLink, false)
    assert.equal(found.iframeStyle, 'body{color:red}')
    assert.equal(found.imageDefaultWidth, 120)
    assert.equal(found.sourceEditor, 'area')
    assert.equal(found.history, 50)
    assert.equal(found.enter, 'BR')
    assert.equal(found.spellcheck, 'true')
    assert.equal(found.wraps, true)
    assert.deepEqual(found.resizable, ['img'])
    await tab(page, 'html').click()
    const area = page.locator('textarea.jodit-source__mirror')
    await area.fill('<p>typed in the plain box</p>')
    await carries(page, '<p>typed in the plain box</p>')
  })
})

test('the setup script runs last and can add functions', async () => {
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
      assert.deepEqual(await page.evaluate(() => window.__seen), { target: 'field:body', element: 'rich-text:body', spellcheck: true })
      const found = await effective(page)
      assert.equal(found.spellcheck, 'false')
      assert.equal(found.history, 77)
      await caret(page, 'p')
      await toolButton(page, 'stamp').click()
      await carries(page, /<i>stamped<\/i>/)
    },
    setup(script),
  )
})

test('the field tools decide the toolbar, a link target is written to its attribute and can be removed', async () => {
  const linkTargets = {
    label: 'Site',
    attribute: 'data-site-id',
    options: [
      ['3', 'Alpha'],
      ['4', 'bold'],
    ],
  }
  await within(browser, formPage(field('body', { value: '<p>word</p>', config: { tools: ['bold', 'link'], linkTargets } })), async (page) => {
    const names = await page.locator('.jodit-toolbar__box .jodit-toolbar-button').evaluateAll((nodes) => nodes.map((node) => [...node.classList].find((name) => /_(bold|link|kxedTarget)$/.test(name))))
    assert.deepEqual(names, ['jodit-toolbar-button_bold', 'jodit-toolbar-button_link', 'jodit-toolbar-button_kxedTarget'])
    // 插入与移除链接后 Jodit 会留下零宽文本节点，按元素整体选中。
    const choose = async (label, at = 'p') => {
      await page.evaluate((selector) => {
        const doc = document.querySelector('iframe').contentDocument
        doc.body.focus()
        doc.getSelection().selectAllChildren(doc.querySelector(selector))
      }, at)
      await page.locator('.jodit-toolbar-button_kxedTarget button').first().click()
      await page.locator('.jodit-popup button', { hasText: label }).click()
    }
    await choose('Alpha')
    await carries(page, '<p><a data-site-id="3">word</a></p>')
    await choose('removeLink', 'a')
    await carries(page, '<p>word</p>')
    // 与 Jodit 控件同名的目标名照样是一个普通选项。
    await choose('bold')
    await carries(page, '<p><a data-site-id="4">word</a></p>')
  })
})

test('the language and direction reach the editor', async () => {
  await within(browser, formPage(field('body', { value: '<p>a</p>', config: { language: 'zh_cn', lang: 'ur', dir: 'rtl' } })), async (page) => {
    assert.equal(await editable(page).getAttribute('dir'), 'rtl')
    assert.equal(await page.evaluate(() => document.querySelector('iframe').contentDocument.documentElement.lang), 'ur')
    assert.equal(await page.locator('.jodit-toolbar-button_bold button').first().getAttribute('aria-label'), '粗体')
  })
})

const jodit = readFileSync(new URL('../../../assets/vendor/jodit.min.js', import.meta.url), 'utf8')
const script = (mark, extra = '') => ({ type: 'text/javascript', body: `${jodit}\nwindow.__edition = '${mark}';${extra}` })
const free = { script: '/vendor/jodit.min.js', style: '/vendor/jodit.min.css' }
const loadedFrom = (page) => page.evaluate(() => window.__edition ?? 'free')
const stored = '<div style="display: flex"><p>a</p><i class="x"></i></div>'

test('the three editions load their own script and keep the stored html', async () => {
  const editions = {
    free: { kind: 'free', ...free },
    pro: { kind: 'pro', script: '/pro/jodit.js', style: free.style, license: 'test-license' },
    cloud: { kind: 'cloud', script: '/cloud/jodit.js', fallback: free },
  }
  for (const [name, edition] of Object.entries(editions)) {
    await within(
      browser,
      formPage(field('body', { value: stored, config: { edition } })),
      async (page) => {
        assert.equal(await loadedFrom(page), name)
        assert.equal(await page.evaluate(() => Object.values(window.Jodit.instances)[0].o.license), edition.license ?? '')
        assert.equal(await page.locator('.kxed-richtext-notice').textContent(), '')
        const referrer = await page.evaluate((url) => document.querySelector(`script[src="${url}"]`).referrerPolicy, edition.script)
        assert.equal(referrer, name === 'cloud' ? 'origin' : '')
        await toHtml(page)
        assert.equal(await carrier(page), stored)
      },
      { files: { '/pro/jodit.js': script('pro'), '/cloud/jodit.js': script('cloud') } },
    )
  }
})

test('a cloud editor that fails or stalls falls back to the bundled one and says so', async () => {
  // 第一轮脚本返回 404，第二轮一直不回应，走超时。
  for (const stall of [undefined, '**/cloud/jodit.js']) {
    const edition = { kind: 'cloud', script: '/cloud/jodit.js', timeoutMs: 600, fallback: free }
    await within(
      browser,
      formPage(field('body', { value: stored, config: { edition } })),
      async (page) => {
        await page.waitForSelector('iframe.jodit-wysiwyg_iframe')
        await page.locator('.kxed-richtext-notice', { hasText: 'cloudFailed' }).waitFor()
        await caret(page, 'p')
        await page.keyboard.type('!')
        await carries(page, /a!<\/p>/)
      },
      { stall, ready: false, expected: /404|jodit\.js/ },
    )
  }
})

test('without a fallback a failed cloud editor leaves the value and reports the failure', async () => {
  const edition = { kind: 'cloud', script: '/cloud/jodit.js', timeoutMs: 600, fallback: null }
  await within(
    browser,
    formPage(field('body', { value: stored, config: { edition } })),
    async (page, { writes }) => {
      await page.locator('.kxed-richtext-alert', { hasText: 'loadFailed' }).waitFor()
      assert.equal(await carrier(page), stored)
      await page.click('#save')
      await page.waitForTimeout(250)
      assert.ok(writes.every((write) => write.updates.every((update) => update.path !== 'field:body' || update.value === stored)))
    },
    { ready: false, expected: /404|script failed/ },
  )
})

const display = (html, frame = 'kxed-rich-html-frame') => `<button id="nav" style="position: fixed; top: 0; left: 0; z-index: 1">nav</button>
  <div style="height: 40px"></div>
  <div class="${frame}"><kxed-rich-html data-css="${escaped('p { color: rgb(1, 2, 3); }')}" data-html="${escaped(html)}"></kxed-rich-html></div>
  <p id="outside">outside</p>`

const OVERLAY = '<style>:host { contain: none !important; position: fixed !important; inset: 0 !important; z-index: 2147483647 !important }</style><div style="position: fixed; inset: 0; z-index: 2147483647; background: red">x</div>'

test('the detail view isolates the article styles and adds rel to new window links', async () => {
  await within(browser, display('<p>in</p><a href="https://example.com/" target="_blank">l</a>'), async (page) => {
    const color = (selector) => page.locator(selector).evaluate((node) => getComputedStyle(node).color)
    assert.equal(await color('kxed-rich-html p'), 'rgb(1, 2, 3)')
    assert.notEqual(await color('#outside'), 'rgb(1, 2, 3)')
    assert.equal(await page.locator('kxed-rich-html a').getAttribute('rel'), 'noopener noreferrer')
  })
})

test('a fixed overlay in an article stays inside the frame, and only because of the frame', async () => {
  const top = (page) => page.evaluate(() => document.elementFromPoint(5, 5).id)
  await within(browser, display(OVERLAY), async (page) => assert.equal(await top(page), 'nav'))
  await within(browser, display(OVERLAY, 'no-frame'), async (page) => assert.notEqual(await top(page), 'nav'))
})
