import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { insertMention, mentionToken } from '../mentions'

test('mention token only starts at a configured prefix after whitespace', () => {
  assert.deepEqual(mentionToken('hi @al', 6, '@#'), { start: 3, query: '@al' })
  assert.deepEqual(mentionToken('#to', 3, '@#'), { start: 0, query: '#to' })
  assert.equal(mentionToken('mail a@b', 8, '@'), null)
  assert.equal(mentionToken('hi @al ', 7, '@'), null)
  assert.equal(mentionToken('hi @al', 6, '#'), null)
})

test('inserting a mention replaces the query at the caret and keeps the tail', () => {
  const token = mentionToken('hi @al tail', 6, '@')
  assert.deepEqual(insertMention('hi @al tail', token, 6, 'alice'), { text: 'hi @alice  tail', caret: 10 })
})
