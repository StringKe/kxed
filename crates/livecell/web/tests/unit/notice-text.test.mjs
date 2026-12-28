import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'vite-plus/test'
import { NOTICE_DEFAULTS, noticeText } from '../../src/dom/notice-text.ts'

// engine 内置目录：每条都是单行 `key = 文本`，通知关闭键不在浏览器缺省里。
function catalog(name) {
  const source = readFileSync(new URL(`../../../src/i18n/${name}.ftl`, import.meta.url), 'utf8')
  const entries = new Map()
  for (const line of source.split('\n')) {
    if (line.startsWith('#') || !line.includes(' = ')) continue
    const [key, ...text] = line.split(' = ')
    entries.set(key.trim(), text.join(' = '))
  }
  assert.ok(entries.delete('livecell-notification-close'), name)
  return entries
}

// 与 Rust 侧 NOTICES 对两份目录的集合相等断言合起来，四处的 key 集合两两相等，缺项与多余项都失败。
test('the browser defaults match the engine catalogs item by item', () => {
  globalThis.document = { querySelector: () => null }
  const defaults = new Map()
  for (const notice of Object.keys(NOTICE_DEFAULTS)) {
    for (const [item, text] of Object.entries(noticeText(notice))) defaults.set(`livecell-${notice}-${item}`, text)
  }
  assert.deepEqual(defaults, catalog('en'))
  assert.deepEqual([...catalog('zh-CN').keys()].sort(), [...defaults.keys()].sort())
})
