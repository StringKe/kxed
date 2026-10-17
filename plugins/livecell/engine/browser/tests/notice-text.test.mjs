import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'vite-plus/test'
import { NOTICE_DEFAULTS, noticeText } from '../dom/notice-text.ts'

// engine 内置英文目录：每条都是单行 `key = 文本`，提示以外的 key 不在浏览器缺省里。
function englishCatalog() {
  const source = readFileSync(new URL('../../src/i18n/en.ftl', import.meta.url), 'utf8')
  const entries = new Map()
  for (const line of source.split('\n')) {
    if (line.startsWith('#') || !line.includes(' = ')) continue
    const [key, ...text] = line.split(' = ')
    entries.set(key.trim(), text.join(' = '))
  }
  entries.delete('livecell-notification-close')
  return entries
}

test('the browser defaults match the engine English catalog item by item', () => {
  globalThis.document = { querySelector: () => null }
  const defaults = new Map()
  for (const notice of Object.keys(NOTICE_DEFAULTS)) {
    for (const [item, text] of Object.entries(noticeText(notice))) defaults.set(`livecell-${notice}-${item}`, text)
  }
  assert.deepEqual(defaults, englishCatalog())
})
