import { readFileSync } from 'node:fs'
import { WEB } from '#tests/paths'
import { expect, it, vi } from 'vite-plus/test'
import { NOTICE_DEFAULTS, noticeText, type NoticeName } from '../notice-text'

// engine 内置目录：每条都是单行 `key = 文本`，通知关闭键不在浏览器缺省里。
function catalog(name: string) {
  const source = readFileSync(`${WEB}../src/i18n/${name}.ftl`, 'utf8')
  const entries = new Map<string, string>()
  for (const line of source.split('\n')) {
    if (line.startsWith('#') || !line.includes(' = ')) continue
    const [key = '', ...text] = line.split(' = ')
    entries.set(key.trim(), text.join(' = '))
  }
  expect(entries.delete('livecell-notification-close'), name).toBeTruthy()
  return entries
}

// 与 Rust 侧 NOTICES 对两份目录的集合相等断言合起来，四处的 key 集合两两相等，缺项与多余项都失败。
it('浏览器缺省文案与 engine 内置目录逐项一致', () => {
  vi.stubGlobal('document', { querySelector: () => null })
  const defaults = new Map<string, string>()
  for (const notice of Object.keys(NOTICE_DEFAULTS) as NoticeName[]) {
    for (const [item, text] of Object.entries(noticeText(notice))) defaults.set(`livecell-${notice}-${item}`, text)
  }
  expect(defaults).toStrictEqual(catalog('en'))
  expect(new Set(catalog('zh-CN').keys())).toStrictEqual(new Set(defaults.keys()))
})
