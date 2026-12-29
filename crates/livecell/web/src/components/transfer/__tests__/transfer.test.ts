import { expect, it } from 'vite-plus/test'
import { transferNext } from '../transfer'

it('穿梭框移入时按点选顺序追加缺少的 id，移出时其余项保持原位', () => {
  expect(transferNext(['a'], ['c', 'a', 'b', 'c'], 'target')).toStrictEqual(['a', 'c', 'b'])
  expect(transferNext(['a', 'b', 'c'], ['b'], 'source')).toStrictEqual(['a', 'c'])
  expect(transferNext([], [], 'target')).toStrictEqual([])
})
