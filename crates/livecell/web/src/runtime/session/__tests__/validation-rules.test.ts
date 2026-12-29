import { expect, it } from 'vite-plus/test'
import { failingMessage, parseRules } from '../validation-rules'

const rule = (name: string, value?: string | number): Parameters<typeof failingMessage>[0][number] => ({ rule: name, value, message: `${name} failed` })
const verdict = (...args: Parameters<typeof failingMessage>) => failingMessage(...args)

it('只有 required 判定空值，纯空白与服务端一样算空', () => {
  const rules = [rule('required'), rule('email'), rule('min_length', 5)]
  for (const empty of ['', '   ', null, undefined, []]) expect(verdict(rules, empty)).toBe('required failed')
  for (const empty of ['', null, []]) expect(verdict([rule('email'), rule('min_length', 5), rule('integer')], empty)).toBe(null)
  expect(verdict([rule('required')], false)).toBe(null)
  expect(verdict([rule('required')], 0)).toBe(null)
})

it('长度按码点数与数组项数计算', () => {
  expect(verdict([rule('max_length', 2)], '𠀀𠀀')).toBe(null)
  expect(verdict([rule('max_length', 2)], '𠀀𠀀𠀀')).toBe('max_length failed')
  expect(verdict([rule('min_length', 2)], ['a'])).toBe('min_length failed')
  expect(verdict([rule('min_length', 2)], ['a', 'b'])).toBe(null)
})

it('数值规则只接受服务端接受的十进制文本', () => {
  expect(verdict([rule('min', 1), rule('max', 10)], ' 5.5 ')).toBe(null)
  expect(verdict([rule('min', 1)], '0')).toBe('min failed')
  expect(verdict([rule('max', 10)], '1e2')).toBe('max failed')
  for (const text of ['0x10', 'abc', 'Infinity', '1_0']) expect(verdict([rule('numeric')], text), text).toBe('numeric failed')
  expect(verdict([rule('min', 1)], 'abc')).toBe('min failed')
  expect(verdict([rule('integer')], '-12')).toBe(null)
  expect(verdict([rule('integer')], '1.5')).toBe('integer failed')
  expect(verdict([rule('integer')], 2)).toBe(null)
})

it('email、url 与 pattern 匹配整段文本', () => {
  expect(verdict([rule('email')], 'user@example.test')).toBe(null)
  for (const text of ['a@b', 'a b@c.d', '@c.d', 'a@c..d', 'a@-c.d']) expect(verdict([rule('email')], text), text).toBe('email failed')
  expect(verdict([rule('url')], 'https://kxed.dev/a?b#c')).toBe(null)
  for (const text of ['kxed.dev', '://x', 'https://', 'ht tp://x', 'https://a b']) expect(verdict([rule('url')], text), text).toBe('url failed')
  expect(verdict([rule('pattern', '[a-z]+')], 'abc')).toBe(null)
  expect(verdict([rule('pattern', '[a-z]+')], 'abc1')).toBe('pattern failed')
  expect(verdict([rule('pattern', '(')], 'anything'), '浏览器编译不了的表达式交给服务端判断').toBe(null)
})

it('第一条不通过的规则决定提示消息，未知规则或非法参数放行', () => {
  expect(verdict([rule('min_length', 3), rule('email')], 'a')).toBe('min_length failed')
  expect(verdict([rule('confirmed'), rule('min_length', 'many')], 'a')).toBe(null)
})

it('格式错误的规则列表解析为空', () => {
  expect(parseRules(undefined)).toStrictEqual([])
  expect(parseRules('not json')).toStrictEqual([])
  expect(parseRules('{"rule":"required"}')).toStrictEqual([])
  expect(parseRules('[{"rule":"required","message":"m"},{"rule":1},null]')).toStrictEqual([{ rule: 'required', message: 'm' }])
})
