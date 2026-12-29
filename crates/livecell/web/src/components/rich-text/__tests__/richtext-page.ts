import { readFileSync } from 'node:fs'
import type { Ace } from 'ace-builds'
import type { Browser, Page, Route } from 'playwright-core'
import { expect } from 'vite-plus/test'
import type { WireMessage } from '#runtime/protocol/index'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { openPage, type OpenPageOptions } from '#tests/real-browser'
import type { RichTextConfig } from '../config'

export interface AceHost extends HTMLElement {
  env: { editor: Ace.Editor }
}

interface FieldOptions {
  value?: string
  locked?: string
  config?: Partial<RichTextConfig>
  live?: string
  autofocus?: boolean
  aria?: Record<string, string>
}

/** 上传与导入的应答；count 从 1 数起。 */
export type UploadReply = (route: Route, count: number) => Promise<unknown>

interface WithinOptions extends Pick<OpenPageOptions, 'files' | 'application' | 'viewport' | 'stall'> {
  upload?: UploadReply
  imports?: UploadReply
  expected?: RegExp
  ready?: boolean
}

/** 页面在用例期间发出的请求，按到达顺序。 */
export interface Sent {
  writes: WireMessage[]
  uploads: Record<string, string>[]
  imported: { url: string; headers: Record<string, string> }[]
}

export interface TransferFile {
  name: string
  type: string
  body: Buffer
}

// 富文本字段的 DOM 夹具：服务端只渲染值载体、挂载元素与配置，其余由组件建。
const asset = (name: string) => readFileSync(ASSETS + name)
const HEAD = `<style>${['tokens', 'tokens-components', 'color', 'livecell', 'input', 'components', 'richtext', 'richtext-theme', 'richtext-body'].map((name) => asset(name + '.css')).join('\n')}</style>`
const CAPABILITIES = { protocol: 1, transport: ['get', 'post'] }

const vendor = (name: string) => ({ type: name.endsWith('.css') ? 'text/css' : 'text/javascript', body: asset('vendor/' + name) })
const ACE = ['ace.min.js', 'ace-mode-html.min.js', 'ace-theme-idle_fingers.min.js', 'ace-ext-searchbox.min.js']
const BEAUTIFY = ['beautify.js', 'beautify-css.js', 'beautify-html.js']
const VENDOR_FILES = Object.fromEntries(['jodit.min.js', 'jodit.min.css', 'ace-theme-chrome.min.js', ...ACE, ...BEAUTIFY].map((name) => ['/vendor/' + name, vendor(name)]))

export const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==', 'base64')
export const IMAGE_FILE = { type: 'image/png', body: PNG }

const TEXT_KEYS = 'richMode htmlMode tidy phoneWidth desktopWidth images imageAlt line imageReady imagePending imageUploading imageImporting imageFailed retry replace remove removeLink uploadFailed importFailed tooLarge unsupported badImageKey unfinishedImages tooLong characters cloudFailed loadFailed sourceKeys'
export const TEXT = { ...Object.fromEntries(TEXT_KEYS.split(' ').map((key) => [key, key])), line: 'line {line}', characters: '{count} characters' }

export const CONTENT_CSS = ':host, body { font: 16px/1.5 sans-serif; padding: 8px; } h2 { font-size: 22px; color: rgb(10, 20, 30); }'
export function settings(name: string, config: Partial<RichTextConfig> = {}) {
  return {
    target: `field:${name}`,
    preset: 'preserve',
    options: {},
    tools: ['heading2', 'bold', 'italic', 'link', 'image', 'table', 'undo', 'redo'],
    contentCss: CONTENT_CSS,
    lang: 'en',
    dir: 'ltr',
    language: 'en',
    maxBytes: 512 * 1024,
    imageUrl: '/media/{token}',
    accept: 'image/png,image/jpeg',
    imageMaxBytes: 1024 * 1024,
    importImages: true,
    edition: { kind: 'free', script: '/vendor/jodit.min.js', style: '/vendor/jodit.min.css' },
    assets: { ace: ACE.map((file) => '/vendor/' + file), beautify: BEAUTIFY.map((file) => '/vendor/' + file) },
    text: TEXT,
    ...config,
  }
}

export const escaped = (text: string) => text.replaceAll('&', '&amp;').replaceAll('"', '&quot;').replaceAll('<', '&lt;')

// value 是存储里的 HTML；locked 是 disabled 或 readonly；live 是实时字段的回传时机。载体与根元素带增量补丁的槽位号 0 与 1。
export function field(name: string, { value = '', locked = '', config = {}, live = '', autofocus = false, aria = {} }: FieldOptions = {}) {
  const config_ = settings(name, config)
  const binding = live ? `data-livecell-model="field:${name}" data-livecell-events="${live}" data-livecell-debounce="0"` : `data-livecell-bind="field:${name}"`
  return `<div class="kxed-field" data-livecell-field="${name}" x-data="kxedRichtext()">
    <span id="${name}-label">${name}</span>
    <div class="kxed-rich-text-editor" x-ref="root" dir="ltr" data-kx-s="1" data-livecell-key="rich-text:${name}" data-kxed-richtext="${escaped(JSON.stringify(config_))}" data-kxed-richtext-attrs="${escaped(JSON.stringify({ 'aria-labelledby': `${name}-label`, ...aria }))}"${locked && ` data-kxed-richtext-locked="${locked}"`}${autofocus ? ' data-kxed-richtext-autofocus' : ''}>
      <input type="hidden" id="${name}-value" name="${name}" x-ref="value" data-kx-s="0" value="${escaped(value)}" ${binding} data-livecell-parts="${config_.maxBytes}" x-on:input="adopt()">
      <div class="kxed-rich-text-content" id="${name}" x-ref="mount" data-livecell-ignore data-livecell-key="rich-text-content:${name}"></div>
    </div>
    <p id="${name}-error" data-livecell-error-for="${name}" hidden></p>
  </div>`
}

export function formPage(fields: string) {
  return `<main id="lc-p" data-livecell-page="p" data-livecell-endpoint="/custom" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1" data-livecell-push="none">
    <form data-livecell-submit="save">${fields}<button id="save" type="submit" data-livecell-validate>Save</button></form>
  </main>`
}

// 会被 morph 的组件，单独导出是为了拿它的新版本当服务端回写的 HTML。
export function component(fields: string) {
  return `<div id="lc-demo" data-livecell-id="demo">${fields}</div>`
}

export function componentPage(fields: string) {
  return `<main data-livecell-page="demo" data-livecell-revision="1">${component(fields)}</main>`
}

// 正文里的外站图片、视频、嵌入页与内联脚本被页面 CSP 挡下是预期内的：放行哪些来源由应用的安全策略决定。
const BLOCKED_EXTERNAL = /(?:img|media|frame)-src https?:|(?:Loading the image|Loading media from|Framing) +'https?:|violates the following Content Security Policy.*img-src|script-src-(?:attr|elem) inline|Executing inline (?:event handler|script) violates|Failed to load resource/

// 只派发到 window 的错误（ResizeObserver 回调里改了被观察的尺寸）控制台不打印，应用的错误监控却收得到。
const reportWindowErrors = () => addEventListener('error', (event) => console.error(`window error: ${event.message}`))

// 用例结束时页面不能有 console 错误、window 错误事件与 CSP 违规；expected 匹配被测失败路径必然留下的那一条。
export async function within(browser: Browser, body: string, run: (page: Page, sent: Sent) => Promise<unknown>, { files = {}, upload, imports, expected, ready = true, application = '', viewport, stall }: WithinOptions = {}) {
  const opened = await openPage(browser, body, { head: HEAD, richtext: true, application, viewport, stall, init: reportWindowErrors, files: { ...VENDOR_FILES, '/custom': { type: 'application/json', body: JSON.stringify(CAPABILITIES) }, ...files } })
  const { page } = opened
  const writes: Sent['writes'] = []
  const uploads: Sent['uploads'] = []
  const imported: Sent['imported'] = []
  await page.route('**/media/**', (route) => route.fulfill({ contentType: 'image/png', body: PNG }))
  await page.route('**/custom', (route) => {
    if (route.request().method() === 'GET') return route.fulfill({ json: CAPABILITIES })
    const request = route.request().postDataJSON() as WireMessage
    writes.push(request)
    return route.fulfill({ json: { version: 1, page: 'p', revision: 1 + writes.length, event_id: request.event_id, returns: [], assets: [], effects: [] } })
  })
  await page.route('**/custom/upload', (route) => {
    uploads.push(route.request().headers())
    return defined(upload, 'upload 应答')(route, uploads.length)
  })
  await page.route('**/custom/upload/import', (route) => {
    imported.push({ url: (route.request().postDataJSON() as { url: string }).url, headers: route.request().headers() })
    return defined(imports, 'imports 应答')(route, imported.length)
  })
  try {
    if (ready) await loaded(page)
    await run(page, { writes, uploads, imported })
    expect((await opened.failures()).filter((failure) => !BLOCKED_EXTERNAL.test(failure) && !expected?.test(failure))).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

export const uploaded = (token: string) => (route: Route) => route.fulfill({ json: { token, name: 'a.png', content_type: 'image/png', size: PNG.length } })

// 编辑器异步加载；页面上每个字段都建好才开始操作。
export const loaded = (page: Page) => page.waitForFunction(() => Array.from(document.querySelectorAll('[data-kxed-richtext]')).every((root) => root.querySelector('.jodit-container iframe, .jodit-container .jodit-wysiwyg')))

const scope = (name: string) => `[data-livecell-field="${name}"]`
export const editable = (page: Page, name = 'body') => page.frameLocator(`${scope(name)} iframe.jodit-wysiwyg_iframe`).locator('body')
export const carrier = (page: Page, name = 'body') => page.evaluate((id) => window.element<HTMLInputElement>(`#${id}`).value, `${name}-value`)
export const tab = (page: Page, mode: string, name = 'body') => page.locator(`${scope(name)} .kxed-richtext-tab[data-mode="${mode}"]`)
export const toolButton = (page: Page, tool: string, name = 'body') => page.locator(`${scope(name)} .jodit-toolbar-button_${tool} button`).first()
export const rows = (page: Page, name = 'body') => page.locator(`${scope(name)} .kxed-richtext-image`)
export const alertLine = (page: Page, name = 'body') => page.locator(`${scope(name)} .kxed-richtext-alert`)
export const aceValue = (page: Page, name = 'body') => page.evaluate((selector) => window.element<AceHost>(selector).env.editor.getValue(), `${scope(name)} .ace_editor`)
export const aceSet = (page: Page, value: string, name = 'body') => page.evaluate(([selector, text]) => window.element<AceHost>(selector).env.editor.setValue(text, 1), [`${scope(name)} .ace_editor`, value])

export async function toHtml(page: Page, name = 'body') {
  await tab(page, 'html', name).click()
  await page.locator(`${scope(name)} .ace_editor`).waitFor()
}

export async function toRich(page: Page, name = 'body') {
  await tab(page, 'rich', name).click()
  await page.locator(`${scope(name)} iframe.jodit-wysiwyg_iframe`).waitFor()
}

// 光标放到编辑区里匹配 selector 的元素的文字末尾（start 给定时选中从 start 到末尾）。
export function caret(page: Page, selector: string, start?: number, name = 'body') {
  return page.evaluate(
    ({ frame, target, from }) => {
      const doc = window.defined(window.element<HTMLIFrameElement>(frame).contentDocument, '编辑区文档')
      const element = doc.body.querySelector(target) ?? doc.body
      const walker = doc.createTreeWalker(element, 4)
      let node = window.defined(walker.nextNode(), '编辑区里的文字') as Text
      for (let next = walker.nextNode(); next; next = walker.nextNode()) node = next as Text
      doc.body.focus()
      const range = doc.createRange()
      range.setStart(node, from ?? node.length)
      range.setEnd(node, node.length)
      const selection = window.defined(doc.getSelection(), '编辑区选区')
      selection.removeAllRanges()
      selection.addRange(range)
    },
    { frame: `${scope(name)} iframe.jodit-wysiwyg_iframe`, target: selector, from: start },
  )
}

// 剪贴板与拖放都只能用合成事件带文件；事件在编辑区里派发。
export function transfer(page: Page, type: 'paste' | 'drop', { html = '', plain = '', files = [] }: { html?: string; plain?: string; files?: TransferFile[] }, name = 'body', inSource = false) {
  return page.evaluate(
    ({ frame, source, type, html, plain, files }) => {
      const target = source ? window.element(source) : window.defined(window.element<HTMLIFrameElement>(frame).contentDocument, '编辑区文档').body
      const data = new DataTransfer()
      if (html) data.setData('text/html', html)
      if (plain) data.setData('text/plain', plain)
      for (const file of files) data.items.add(new File([Uint8Array.from(atob(file.base64), (char) => char.charCodeAt(0))], file.name, { type: file.type }))
      const init = { bubbles: true, cancelable: true }
      target.dispatchEvent(type === 'paste' ? new ClipboardEvent('paste', { ...init, clipboardData: data }) : new DragEvent('drop', { ...init, dataTransfer: data, clientX: 20, clientY: 20 }))
    },
    { frame: `${scope(name)} iframe.jodit-wysiwyg_iframe`, source: inSource ? `${scope(name)} .ace_editor textarea` : '', type, html, plain, files: files.map(({ name: fileName, type: fileType, body }) => ({ name: fileName, type: fileType, base64: body.toString('base64') })) },
  )
}

// 等载体变成满足条件的值。
export async function expectCarrier(page: Page, expected: string | RegExp, name = 'body') {
  const matches = (value: string) => (expected instanceof RegExp ? expected.test(value) : value === expected)
  const deadline = Date.now() + 4_000
  let value = await carrier(page, name)
  while (!matches(value) && Date.now() < deadline) {
    await page.waitForTimeout(25)
    value = await carrier(page, name)
  }
  expect(matches(value), `载体的值是 ${value}，应为 ${expected}`).toBeTruthy()
}
