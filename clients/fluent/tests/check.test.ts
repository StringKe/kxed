import { describe, expect, it } from 'vitest'
import { checkTranslations, readMessages } from '../src/check.js'

const EN = `# 注释
-brand = Kxed
title = Title
items = { $count ->
    [one] One item for { $name }
   *[other] { $count } items
} left
lines =
    first
    second
`

describe('readMessages', () => {
  it('给出键、可以写回的正文和变量名', () => {
    const messages = readMessages(EN)
    expect(messages.map(({ key, variables }) => [key, variables])).toEqual([
      ['title', []],
      ['items', ['count', 'name']],
      ['lines', []],
    ])
    expect(messages[2]!.value).toBe('first\nsecond')
    const rewritten = messages.map(({ key, value }) => `${key} =\n${value.replace(/^/gm, '    ')}\n`).join('')
    expect(readMessages(rewritten)).toEqual(messages)
  })

  it.each([
    ['语法错误', 'title = T\nbroken = { $n', /line 2/],
    ['键名带点', 'game.title = T', /line 1/],
    ['重复键', 'a = A\na = B', /`a` is defined twice/],
    ['只有属性', 'a =\n    .hint = H', /`a` must have a value/],
  ])('拒绝%s', (_name, ftl, message) => {
    expect(() => readMessages(ftl)).toThrow(message)
  })
})

describe('checkTranslations', () => {
  it('列出缺键、多键和变量不一致，语法错误带上语言', () => {
    const reference = 'title = Title\nscore = Score { $n }\n'
    expect(checkTranslations(reference, { hi: 'score = { $n } स्कोर\ntitle = शीर्षक\n' })).toEqual([])
    expect(checkTranslations(reference, { hi: 'score = स्कोर\nextra = X\n' })).toEqual([
      { kind: 'missing', locale: 'hi', key: 'title' },
      { kind: 'variables', locale: 'hi', key: 'score', expected: ['n'], actual: [] },
      { kind: 'unknown', locale: 'hi', key: 'extra' },
    ])
    expect(() => checkTranslations(reference, { ur: 'title = {' })).toThrow(/^ur: line 1/)
  })
})
