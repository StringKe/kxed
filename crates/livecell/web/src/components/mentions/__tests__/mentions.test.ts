import { expect, it } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { insertMention, mentionToken } from '../mentions'

it('提及只在空白后的配置前缀处开始', () => {
  expect(mentionToken('hi @al', 6, '@#')).toStrictEqual({ start: 3, query: '@al' })
  expect(mentionToken('#to', 3, '@#')).toStrictEqual({ start: 0, query: '#to' })
  expect(mentionToken('mail a@b', 8, '@')).toBe(null)
  expect(mentionToken('hi @al ', 7, '@')).toBe(null)
  expect(mentionToken('hi @al', 6, '#')).toBe(null)
})

it('插入提及时替换光标处的查询串，保留后面的文字', () => {
  const token = defined(mentionToken('hi @al tail', 6, '@'), '提及')
  expect(insertMention('hi @al tail', token, 6, 'alice')).toStrictEqual({ text: 'hi @alice  tail', caret: 10 })
})
