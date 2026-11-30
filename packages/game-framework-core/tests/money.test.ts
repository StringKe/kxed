import { describe, expect, it } from 'vitest'
import { Money } from '../src/index.js'

describe('Money', () => {
  it('handles huge integers without floating-point precision loss', () => {
    const hugeA = Money.fromWire('90071992547409931234567890', 'USD', 2)
    const hugeB = Money.fromWire('10000000000000000000000010', 'USD', 2)
    const sum = hugeA.add(hugeB)

    expect(sum.toWireString()).toBe('100071992547409931234567900')
    expect(sum.toDecimalString()).toBe('1000719925474099312345679.00')
    expect(sum.format({ locale: 'en-US' })).toBe('$1,000,719,925,474,099,312,345,679.00')
  })

  it('parses major decimal strings and avoids 0.1 + 0.2 drift', () => {
    const a = Money.fromMajor('0.10', 'USD', 2)
    const b = Money.fromMajor('0.20', 'USD', 2)
    const total = a.add(b)

    expect(total.toWireString()).toBe('30')
    expect(total.toDecimalString()).toBe('0.30')
    expect(total.equals(Money.fromMajor('0.3', 'USD', 2))).toBe(true)
  })

  it('supports multiplication, division, and rounding modes', () => {
    const base = Money.fromMinor(100n, 'USD', 2)
    expect(base.mulInt(3).toWireString()).toBe('300')
    expect(base.divInt(3, 'trunc').toWireString()).toBe('33')
    expect(base.divInt(3, 'ceil').toWireString()).toBe('34')

    const half = Money.fromMinor(5n, 'USD', 2)
    expect(half.divInt(2, 'half-even').toWireString()).toBe('2')
    expect(half.divInt(2, 'half-up').toWireString()).toBe('3')
    expect(Money.fromMinor(7n, 'USD', 2).divInt(2, 'half-even').toWireString()).toBe('4')
  })

  it('formats zero-decimal, negative, and custom currency values', () => {
    const jpy = Money.fromMinor(-125000n, 'JPY', 0)
    expect(jpy.format({ locale: 'en-US' })).toBe('-¥125,000')

    const custom = Money.fromMajor('42.5000', 'CRED', 4)
    expect(custom.format({ trimTrailingZeros: true })).toBe('42.5 CRED')
    expect(custom.format({ showSign: true, symbol: 'C ' })).toBe('+C 42.5000')
  })

  it('rejects incompatible currency arithmetic and invalid inputs', () => {
    const usd = Money.fromMinor(100n, 'USD', 2)
    const eur = Money.fromMinor(100n, 'EUR', 2)
    expect(() => usd.add(eur)).toThrow(/currency mismatch/)
    expect(() => Money.fromMinor(1.5, 'USD', 2)).toThrow(RangeError)
    expect(() => Money.fromMajor('1.234', 'USD', 2)).toThrow(RangeError)
  })
})
