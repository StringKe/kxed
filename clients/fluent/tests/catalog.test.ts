import { describe, expect, it } from 'vitest'
import { FluentCatalog, localeDirection, parseLocale, type FluentIssue } from '../src/index.js'

describe('FluentCatalog', () => {
  it('更新层只盖住同语言的自带文案，默认语言的更新不抢在当前语言前面', () => {
    const catalog = new FluentCatalog({ defaultLocale: 'en' })
    catalog.add('en', 'title = Title\nsave = Save')
    catalog.add('zh-CN', 'title = 标题\nsave = 保存')

    catalog.replaceOverlay({ en: 'title = New title', 'zh-CN': 'save = 立即保存' })
    expect(catalog.format('en', 'title')).toBe('New title')
    expect(catalog.format('zh-CN', 'title')).toBe('标题')
    expect(catalog.format('zh-CN', 'save')).toBe('立即保存')

    // 新的一份整体替换旧的，不与上一份合并。
    catalog.replaceOverlay({ en: 'save = Save now' })
    expect(catalog.format('en', 'title')).toBe('Title')
    expect(catalog.format('zh-CN', 'save')).toBe('保存')

    catalog.clearOverlay()
    expect(catalog.format('en', 'save')).toBe('Save')
  })

  it('更新的条目可以引用自带的术语和消息，改了术语后自带文案跟着变', () => {
    const catalog = new FluentCatalog()
    catalog.add('en', '-brand = Kxed\nname = App\nabout = About { -brand }\ntitle = Title')
    catalog.replaceOverlay({ en: 'title = { name } by { -brand }' })
    expect(catalog.format('en', 'title')).toBe('App by Kxed')
    catalog.replaceOverlay({ en: '-brand = Kxed 2' })
    expect(catalog.format('en', 'about')).toBe('About Kxed 2')
  })

  it('更新里有非法语言标签时整份拒绝，正在用的更新不变', () => {
    const catalog = new FluentCatalog()
    catalog.add('en', 'title = Title')
    catalog.replaceOverlay({ en: 'title = First' })
    expect(() => catalog.replaceOverlay({ en: 'title = Second', 'not a tag': 'title = X' })).toThrow(RangeError)
    expect(catalog.format('en', 'title')).toBe('First')
  })

  it('按上级标签逐段回退，再到默认语言', () => {
    const catalog = new FluentCatalog({ defaultLocale: 'hi' })
    catalog.add('en', 'a = en\nb = en\nc = en\nd = en')
    catalog.add('hi', 'a = hi\nb = hi\nc = hi')
    catalog.add('zh', 'a = zh\nb = zh')
    catalog.add('zh-Hant', 'a = zh-Hant')
    expect(['a', 'b', 'c', 'd'].map((key) => catalog.format('zh-Hant-TW', key))).toEqual(['zh-Hant', 'zh', 'hi', 'en'])
  })

  it('缺键和插值出错各报一次，仍给出可显示的文字', () => {
    const issues: FluentIssue[] = []
    const catalog = new FluentCatalog({ onIssue: (issue) => issues.push(issue) })
    catalog.add('en', 'hello = Hello, { $name }!\nwhen = On { DATETIME($at) }')
    for (let i = 0; i < 2; i += 1) {
      expect(catalog.format('en', 'gone')).toBe('gone')
      expect(catalog.format('en', 'hello')).toBe('Hello, {$name}!')
      expect(catalog.format('en', 'when', { at: '2026-02-30' })).toContain('On {')
    }
    expect(issues.map(({ kind, key }) => [kind, key])).toEqual([
      ['missing', 'gone'],
      ['format', 'hello'],
      ['format', 'when'],
    ])
    expect(catalog.get('en', 'gone')).toBeUndefined()
  })
})

describe('固定用 0-9', () => {
  it('数字、金额与日期都不用语言自己的数字，复数照常判定', () => {
    const catalog = new FluentCatalog({ numberingSystem: 'latn' })
    const ftl = [
      'rows = { $n ->',
      '    [one] { $n } row',
      '   *[other] { $n } rows',
      '}',
      'price = { NUMBER($n, style: "currency", currency: "INR") }',
      'when = { DATETIME($at, dateStyle: "short") }',
    ].join('\n')
    for (const tag of ['as-IN', 'mr-IN', 'ur-IN']) {
      catalog.add(tag, ftl)
      expect(catalog.format(tag, 'rows', { n: 1 })).toBe('1 row')
      expect(catalog.format(tag, 'rows', { n: 1234 })).toBe('1,234 rows')
      expect(catalog.format(tag, 'price', { n: 1234.5 })).toContain('1,234.50')
      expect(catalog.format(tag, 'when', { at: '2026-10-22' })).toMatch(/22/)
    }
  })
})

describe('语言标签', () => {
  it('规范大小写与分隔符，非法标签返回 undefined', () => {
    expect(parseLocale('ZH_hant_tw')).toBe('zh-Hant-TW')
    expect(parseLocale('not a tag')).toBeUndefined()
    expect(parseLocale('')).toBeUndefined()
  })

  it('显式文字系统优先于语言的默认方向', () => {
    expect(['ur-IN', 'pa-Arab', 'ur-Latn', 'pa-IN', 'ckb'].map(localeDirection)).toEqual(['rtl', 'rtl', 'ltr', 'ltr', 'rtl'])
  })
})
