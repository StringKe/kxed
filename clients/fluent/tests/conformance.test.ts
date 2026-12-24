import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { FluentCatalog, type MessageArgs } from '../src/index.js'

interface Fixture {
  defaultLocale: string
  sources: Record<string, string>
  cases: { locale: string; key: string; args: MessageArgs; text: string }[]
}

const fixture = JSON.parse(
  readFileSync(new URL('../../../crates/i18n/src/tests/conformance.json', import.meta.url), 'utf8'),
) as Fixture

describe('与 kxed-i18n 共用的对照样例', () => {
  const catalog = new FluentCatalog({ defaultLocale: fixture.defaultLocale })
  for (const [locale, ftl] of Object.entries(fixture.sources)) catalog.add(locale, ftl)

  it.each(fixture.cases)('$locale $key $args', ({ locale, key, args, text }) => {
    expect(catalog.format(locale, key, args)).toBe(text)
  })
})
