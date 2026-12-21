import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { nextFrame, openPage } from './real-browser.mjs'

// 富文本字段的 DOM 夹具，只保留组件与 runtime 用到的结构；工具分组、Tooltip 与按钮样式以 src/sdui/fields/rich_text 为准。
export const ALL_TOOLS = ['heading2', 'heading3', 'bold', 'italic', 'underline', 'strike', 'textColor', 'highlight', 'fontSize', 'lineHeight', 'clearFormat', 'alignLeft', 'alignCenter', 'alignRight', 'alignJustify', 'bullet', 'number', 'outdent', 'indent', 'quote', 'code', 'link', 'image', 'table', 'undo', 'redo']
const COMMANDS = ['clearFormat', 'outdent', 'indent', 'image', 'table', 'undo', 'redo']
const COLORS = ['', 'gray', 'red', 'orange', 'green', 'blue', 'purple']
const PRESETS = { textColor: COLORS, highlight: COLORS, fontSize: ['', 'small', 'large', 'huge'], lineHeight: ['', 'compact', 'relaxed', 'loose'] }
const TABLE_ACTIONS = {
  rowAbove: 'tableOff.addRow',
  rowBelow: 'tableOff.addRow',
  deleteRow: 'tableOff.deleteRow',
  columnLeft: 'tableOff.addColumn',
  columnRight: 'tableOff.addColumn',
  deleteColumn: 'tableOff.deleteColumn',
  toggleHeader: '',
  deleteTable: '',
}
export const TEXT = {
  uploadFailed: 'Upload failed',
  tooLarge: 'File too large',
  unsupported: 'File type not supported',
  uploading: 'Uploading image',
  tooLong: 'Content too long',
  unsupportedContent: 'Content cannot be edited here',
}

const mac = process.platform === 'darwin'
export const MOD = mac ? 'Meta' : 'Control'
export const DOC_START = mac ? 'Meta+ArrowUp' : 'Control+Home'
export const DOC_END = mac ? 'Meta+ArrowDown' : 'Control+End'

// 1x1 的 PNG。
export const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==', 'base64')
export const IMAGE_FILE = { type: 'image/png', body: PNG }

const stylesheet = (name) => readFileSync(new URL(`../../../assets/${name}.css`, import.meta.url), 'utf8')
const HEAD = `<style>${['tokens', 'tokens-components', 'livecell', 'components', 'menu', 'richtext', 'richtext-body'].map(stylesheet).join('\n')}</style>`
const CAPABILITIES = { protocol: 1, transport: ['get', 'post'] }

const escaped = (text) => text.replaceAll('&', '&amp;').replaceAll('"', '&quot;').replaceAll('<', '&lt;')

export const text = (value, marks) => ({ type: 'text', text: value, ...(marks && { marks }) })
export const paragraph = (...content) => ({ type: 'paragraph', ...(content.length > 0 && { content: content.map((item) => (typeof item === 'string' ? text(item) : item)) }) })
export const docOf = (...content) => ({ type: 'doc', content })

const option = (slug, value) => `<button type="button" class="kxed-menu-item" role="menuitemradio" tabindex="-1" data-kxed-richtext-option="${slug}:${value}" x-bind:aria-checked="choice.${slug} === '${value}'"${slug === 'block' && value ? ` x-bind:disabled="off.${value}"` : ''}>${value || 'default'}</button>`

const dropdown = (slug, attributes, values) =>
  `<span class="kxed-menu" data-livecell-menu x-data="kxedMenu({trigger: 'kxedMenuTrigger', panel: 'kxedMenuPanel'})" x-on:click.outside="close()" x-on:click="select($event)" x-on:keydown.escape="escape($event)" x-on:keydown.tab="tab($event)">
    <button ${attributes} aria-haspopup="menu" x-ref="kxedMenuTrigger" x-bind:aria-expanded="open ? 'true' : 'false'" x-bind:data-kxed-active="active.${slug}" x-on:click="toggle()" x-on:keydown.arrow-down.prevent="openAt(false)" x-on:keydown.arrow-up.prevent="openAt(true)">${slug}</button>
    <span class="kxed-menu-panel" role="menu" tabindex="-1" x-ref="kxedMenuPanel" x-show="open" x-cloak data-placement="bottom-start">${values.map((value) => option(slug, value)).join('')}</span>
  </span>`

// 两个标题级别合成一个下拉。
function controls(tools, locked) {
  const levels = tools.filter((tool) => tool.startsWith('heading'))
  return tools
    .filter((tool) => tool !== levels[1])
    .map((tool, index) => {
      const slug = tool === levels[0] ? 'block' : tool
      const attributes = `type="button" class="kxed-rich-text-button" data-kxed-richtext-tool="${slug}" aria-label="${slug}" tabindex="${index === 0 ? 0 : -1}" x-bind:disabled="off.${slug}"${locked && ' disabled'}`
      const values = slug === 'block' ? ['', ...levels] : PRESETS[slug]
      if (values) return dropdown(slug, attributes, values)
      return `<button ${attributes}${COMMANDS.includes(slug) ? '' : ` x-bind:aria-pressed="active.${slug}"`}><svg viewBox="0 0 24 24"></svg></button>`
    })
    .join('')
}

// value 是文档对象或原样写进载体的字符串；locked 是 disabled 或 readonly；path 是按条目身份的字段路径；live 是实时字段的回传时机。载体与根元素带增量补丁的槽位号 0 与 1。
export function field(name, { value = '', tools = ALL_TOOLS, locked = '', aria = {}, targets = [], rules = [], path = name, live = '', autofocus = false, config = {} } = {}) {
  const image = tools.includes('image')
  const binding = live ? `data-livecell-model="field:${path}" data-livecell-events="${live}" data-livecell-debounce="0"` : `data-livecell-bind="field:${path}"`
  const settings = {
    name,
    target: `field:${path}`,
    tools,
    protocols: ['http', 'https', 'mailto'],
    maxDepth: 12,
    maxWireBytes: 60 * 1024,
    class: 'kxed-input kxed-rich-text',
    ...(image && { imageUrl: '/media/{token}', accept: 'image/png,image/jpeg' }),
    text: TEXT,
    ...config,
  }
  const raw = typeof value === 'string' ? value : JSON.stringify(value)
  const tableActions = Object.entries(TABLE_ACTIONS).map(([action, off]) => `<button type="button" x-on:click="editTable('${action}')"${off && ` x-bind:disabled="${off}"`}>${action}</button>`)
  const options = targets.map((target) => `<option value="${target}">${target}</option>`).join('')
  return `<div class="kxed-field" data-livecell-field="${name}" x-data="kxedRichtext()">
    <span id="${name}-label">${name}</span>
    <div class="kxed-rich-text-editor" x-ref="root" data-kx-s="1" data-livecell-key="rich-text:${name}" data-kxed-richtext="${escaped(JSON.stringify(settings))}" data-kxed-richtext-attrs="${escaped(JSON.stringify({ 'aria-labelledby': `${name}-label`, ...aria }))}"${locked && ` data-kxed-richtext-locked="${locked}"`}${autofocus ? ' data-kxed-richtext-autofocus' : ''}>
      <input type="hidden" id="${name}-value" name="${name}" x-ref="value" data-kx-s="0" value="${escaped(raw)}"${locked && ` ${locked}`} data-livecell-value="json" ${binding} data-livecell-rules="${escaped(JSON.stringify(rules))}" x-on:input="adopt()">
      <div class="kxed-rich-text-toolbar" role="toolbar" aria-label="Formatting" aria-controls="${name}" x-on:click="run($event)" x-on:mousedown="hold($event)" x-on:keydown="rove($event)" x-on:keydown.escape.capture="leaveMenu($event)"><span class="kxed-rich-text-group" data-kxed-richtext-group="text-tools">${controls(tools, locked)}</span></div>
      <div class="kxed-rich-text-panel" x-show="linkOpen" x-cloak x-on:keydown.escape.stop="closePanel($event)" x-on:input.stop x-on:change.stop>
        ${options && `<select class="kxed-select" x-ref="linkTarget" aria-label="Page" x-on:change="pickTarget()"><option value="">URL</option>${options}</select>`}
        <input class="kxed-input" type="text" inputmode="url" x-ref="linkUrl" aria-label="URL" x-bind:disabled="usingTarget" x-on:keydown.enter="applyLink($event)">
        <button type="button" x-on:click="applyLink()">Apply link</button>
        <button type="button" x-on:click="removeLink()">Remove link</button>
        <span class="kxed-rich-text-panel-error" role="alert" x-show="linkError" x-cloak>Invalid URL</span>
      </div>
      <div class="kxed-rich-text-panel" x-show="altOpen" x-cloak x-on:keydown.escape.stop="closePanel($event)" x-on:input.stop x-on:change.stop>
        <input class="kxed-input" type="text" x-ref="imageAlt" aria-label="Alternative text" maxlength="512" x-on:keydown.enter="applyAlt($event)">
        <button type="button" x-on:click="applyAlt()">Apply text</button>
      </div>
      ${tools.includes('table') ? `<div class="kxed-rich-text-panel" role="group" aria-label="Table actions" x-show="inTable" x-cloak x-on:keydown.escape.stop="closePanel($event)" x-on:mousedown="hold($event)">${tableActions.join('')}</div>` : ''}
      ${image && !locked ? `<input type="file" hidden multiple x-ref="file" accept="${settings.accept}" x-on:input.stop x-on:change.stop="pick()">` : ''}
      <div class="kxed-rich-text-content" id="${name}" x-ref="mount" data-livecell-ignore data-livecell-key="rich-text-content:${name}"></div>
      <div class="kxed-rich-text-status" x-ref="status" data-livecell-ignore data-livecell-key="rich-text-status:${name}" tabindex="-1"></div>
      ${locked ? '' : '<button type="button" x-show="unsupported" x-cloak x-on:click="clearContent()">Clear content</button>'}
    </div>
    <p id="${name}-error" data-livecell-error-for="${path}" hidden></p>
  </div>`
}

// 能提交的页面：命令与上传请求都由 within 截下来。
export function formPage(fields) {
  return `<main id="lc-p" data-livecell-page="p" data-livecell-endpoint="/custom" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1" data-livecell-push="none">
    <form data-livecell-submit="save">${fields}<button id="save" type="submit" data-livecell-validate>Save</button></form>
  </main>`
}

// 会被 morph 的组件，单独导出是为了拿它的新版本当服务端回写的 HTML。
export function component(fields) {
  return `<div id="lc-demo" data-livecell-id="demo">${fields}</div>`
}

export function componentPage(fields) {
  return `<main data-livecell-page="demo" data-livecell-revision="1">${component(fields)}</main>`
}

// 用例结束时页面不能有 console 错误与 CSP 违规；expected 匹配被测失败路径必然留下的那一条。
export async function within(browser, body, run, { files = {}, upload, expected } = {}) {
  const opened = await openPage(browser, body, { head: HEAD, richtext: true, files: { '/custom': { type: 'application/json', body: JSON.stringify(CAPABILITIES) }, ...files } })
  const { page } = opened
  const writes = []
  const uploads = []
  await page.route('**/custom', (route) => {
    if (route.request().method() === 'GET') return route.fulfill({ json: CAPABILITIES })
    const request = route.request().postDataJSON()
    writes.push(request)
    return route.fulfill({ json: { version: 1, page: 'p', revision: 1 + writes.length, event_id: request.event_id, returns: [], assets: [], effects: [] } })
  })
  await page.route('**/custom/upload', (route) => {
    uploads.push(route.request().headers())
    return upload(route)
  })
  try {
    await run(page, { writes, uploads })
    assert.deepEqual(
      (await opened.failures()).filter((failure) => !expected?.test(failure)),
      [],
    )
  } finally {
    await opened.close()
  }
}

export const editable = (page, name = 'body') => page.locator(`#${name} > .ProseMirror`)
export const toolButton = (page, tool, name = 'body') => page.locator(`[data-livecell-field="${name}"] [data-kxed-richtext-tool="${tool}"]`)
export const alertLine = (page, name = 'body') => page.locator(`[data-livecell-field="${name}"] .kxed-rich-text-status [role="alert"]`)

export const carrier = (page, name = 'body') => page.evaluate((id) => document.getElementById(id).value, `${name}-value`)

export async function carriedDoc(page, name = 'body') {
  const raw = await carrier(page, name)
  return raw === '' ? null : JSON.parse(raw)
}

// ProseMirror 聚焦 20ms 后会把自己的选区写回 DOM，移动光标要等它写完。
export async function caretAt(page, key, name = 'body') {
  await editable(page, name).focus()
  await page.waitForTimeout(50)
  await page.keyboard.press(key)
  await nextFrame(page)
}

export async function selectAll(page, name = 'body') {
  await editable(page, name).focus()
  await page.keyboard.press(`${MOD}+a`)
}

// 命令之后编辑器在下一帧才拿回焦点。
export async function useTool(page, tool, name = 'body') {
  await toolButton(page, tool, name).click()
  await nextFrame(page)
}

// 从下拉里选一项，value 为空串是「默认」。菜单收起后焦点先回触发键，编辑器随后才拿回，光标要等它写完选区才能动。
export async function choose(page, tool, value, name = 'body') {
  await toolButton(page, tool, name).click()
  await page.locator(`[data-livecell-field="${name}"] [data-kxed-richtext-option="${tool}:${value}"]`).click()
  await page.locator(`#${name} > .ProseMirror:focus`).waitFor()
  await page.waitForTimeout(50)
}

export const tableAction = (page, action, name = 'body') => page.locator(`[data-livecell-field="${name}"] [aria-label="Table actions"]`).getByRole('button', { name: action, exact: true })

export async function reads(locator, expected) {
  await locator.filter({ hasText: expected === '' ? /^$/ : expected }).waitFor({ state: 'attached' })
}

// 字段的命令请求发出并得到回执；上传走另一个地址，不算在内。
export const fieldRequest = (page) => page.waitForResponse((response) => response.url().endsWith('/custom') && response.request().method() === 'POST')

// 输入法确认或取消候选词时的按键。Safari 在组字刚结束时派发它，只能靠 keyCode 229 认出。
export async function imeKey(locator, key) {
  for (const ime of [{ isComposing: true }, { keyCode: 229 }]) {
    const passed = await locator.evaluate((node, init) => node.dispatchEvent(new KeyboardEvent('keydown', { ...init, bubbles: true, cancelable: true })), { key, ...ime })
    assert.equal(passed, true, `${key} belongs to the input method`)
  }
  await nextFrame(locator.page())
}

// 载体上冒泡的 input 次数。
export const countInputs = (page) =>
  page.evaluate(() => {
    window.__inputs = 0
    document.addEventListener('input', (event) => {
      if (event.target.matches('[data-livecell-value="json"]')) window.__inputs += 1
    })
  })
export const inputs = (page) => page.evaluate(() => window.__inputs)

// 剪贴板与拖放都只能用合成事件带文件；type 是 paste 或 drop，body 用 base64 传进页面。
export function transfer(page, type, { html = '', plain = '', files = [] }, name = 'body') {
  return page.evaluate(
    ({ selector, type, html, plain, files }) => {
      const target = document.querySelector(selector)
      const data = new DataTransfer()
      if (html) data.setData('text/html', html)
      if (plain) data.setData('text/plain', plain)
      for (const file of files) data.items.add(new File([Uint8Array.from(atob(file.base64), (char) => char.charCodeAt(0))], file.name, { type: file.type }))
      const box = target.getBoundingClientRect()
      const init = { bubbles: true, cancelable: true }
      target.dispatchEvent(type === 'paste' ? new ClipboardEvent('paste', { ...init, clipboardData: data }) : new DragEvent('drop', { ...init, dataTransfer: data, clientX: box.x + box.width / 2, clientY: box.y + 15 }))
    },
    { selector: `#${name} > .ProseMirror`, type, html, plain, files: files.map(({ name: fileName, type: fileType, body }) => ({ name: fileName, type: fileType, base64: body.toString('base64') })) },
  )
}
