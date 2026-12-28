import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { failingMessage, parseRules } from '../../src/dom/validation-rules.ts'

const rule = (name, value) => ({ rule: name, value, message: `${name} failed` })
const verdict = (rules, value) => failingMessage(rules, value)

test('only required judges empty values and whitespace counts as empty like the server', () => {
  const rules = [rule('required'), rule('email'), rule('min_length', 5)]
  for (const empty of ['', '   ', null, undefined, []]) assert.equal(verdict(rules, empty), 'required failed')
  for (const empty of ['', null, []]) assert.equal(verdict([rule('email'), rule('min_length', 5), rule('integer')], empty), null)
  assert.equal(verdict([rule('required')], false), null)
  assert.equal(verdict([rule('required')], 0), null)
})

test('length counts code points and array items', () => {
  assert.equal(verdict([rule('max_length', 2)], '𠀀𠀀'), null)
  assert.equal(verdict([rule('max_length', 2)], '𠀀𠀀𠀀'), 'max_length failed')
  assert.equal(verdict([rule('min_length', 2)], ['a']), 'min_length failed')
  assert.equal(verdict([rule('min_length', 2)], ['a', 'b']), null)
})

test('numeric rules accept the decimal text the server accepts and nothing else', () => {
  assert.equal(verdict([rule('min', 1), rule('max', 10)], ' 5.5 '), null)
  assert.equal(verdict([rule('min', 1)], '0'), 'min failed')
  assert.equal(verdict([rule('max', 10)], '1e2'), 'max failed')
  for (const text of ['0x10', 'abc', 'Infinity', '1_0']) assert.equal(verdict([rule('numeric')], text), 'numeric failed', text)
  assert.equal(verdict([rule('min', 1)], 'abc'), 'min failed')
  assert.equal(verdict([rule('integer')], '-12'), null)
  assert.equal(verdict([rule('integer')], '1.5'), 'integer failed')
  assert.equal(verdict([rule('integer')], 2), null)
})

test('email, url and pattern match the whole text', () => {
  assert.equal(verdict([rule('email')], 'user@example.test'), null)
  for (const text of ['a@b', 'a b@c.d', '@c.d', 'a@c..d', 'a@-c.d']) assert.equal(verdict([rule('email')], text), 'email failed', text)
  assert.equal(verdict([rule('url')], 'https://kxed.dev/a?b#c'), null)
  for (const text of ['kxed.dev', '://x', 'https://', 'ht tp://x', 'https://a b']) assert.equal(verdict([rule('url')], text), 'url failed', text)
  assert.equal(verdict([rule('pattern', '[a-z]+')], 'abc'), null)
  assert.equal(verdict([rule('pattern', '[a-z]+')], 'abc1'), 'pattern failed')
  assert.equal(verdict([rule('pattern', '(')], 'anything'), null, 'a source the browser cannot compile defers to the server')
})

test('the first failing rule decides the message and unknown rules or bad parameters pass', () => {
  assert.equal(verdict([rule('min_length', 3), rule('email')], 'a'), 'min_length failed')
  assert.equal(verdict([rule('confirmed'), rule('min_length', 'many')], 'a'), null)
})

test('malformed rule lists parse to nothing', () => {
  assert.deepEqual(parseRules(undefined), [])
  assert.deepEqual(parseRules('not json'), [])
  assert.deepEqual(parseRules('{"rule":"required"}'), [])
  assert.deepEqual(parseRules('[{"rule":"required","message":"m"},{"rule":1},null]'), [{ rule: 'required', message: 'm' }])
})
