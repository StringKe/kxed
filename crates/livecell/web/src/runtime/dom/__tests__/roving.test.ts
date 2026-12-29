import { expect, it } from 'vite-plus/test'
import { fake } from '#tests/fake'
import { roveFocus, stepIndex } from '../roving'

it('stepIndex 在两端回绕，没有当前项时从按键对应的那一端起步', () => {
  expect(stepIndex(-1, 3, 'ArrowDown')).toBe(0)
  expect(stepIndex(-1, 3, 'ArrowUp')).toBe(2)
  expect(stepIndex(2, 3, 'ArrowDown')).toBe(0)
  expect(stepIndex(0, 3, 'ArrowUp')).toBe(2)
  expect(stepIndex(1, 3, 'ArrowDown')).toBe(2)
  expect(stepIndex(1, 3, 'ArrowUp')).toBe(0)
})

it('stepIndex 按 Home、End 跳到两端，忽略其他按键，空列表返回 -1', () => {
  expect(stepIndex(1, 3, 'Home')).toBe(0)
  expect(stepIndex(1, 3, 'End')).toBe(2)
  expect(stepIndex(1, 3, 'a')).toBe(1)
  expect(stepIndex(-1, 0, 'ArrowDown')).toBe(-1)
  expect(stepIndex(-1, 0, 'Home')).toBe(-1)
})

it('roveFocus 只留一个停靠点，聚焦它时不滚动', () => {
  const calls: [string, FocusOptions | undefined][] = []
  const cell = (name: string) => fake<HTMLElement>({ tabIndex: 0, focus: (options?: FocusOptions) => calls.push([name, options]) })
  const [first, second, third] = [cell('a'), cell('b'), cell('c')]
  const cells = [first, second, third]
  roveFocus(cells, second)
  expect(cells.map((entry) => entry.tabIndex)).toStrictEqual([-1, 0, -1])
  roveFocus(cells, third)
  expect(cells.map((entry) => entry.tabIndex)).toStrictEqual([-1, -1, 0])
  expect(calls).toStrictEqual([
    ['b', { preventScroll: true }],
    ['c', { preventScroll: true }],
  ])
})
