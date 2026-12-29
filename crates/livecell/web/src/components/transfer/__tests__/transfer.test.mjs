import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { transferNext } from '../transfer'

test('transfer moves add missing ids in pick order and removals keep the rest in place', () => {
  assert.deepEqual(transferNext(['a'], ['c', 'a', 'b', 'c'], 'target'), ['a', 'c', 'b'])
  assert.deepEqual(transferNext(['a', 'b', 'c'], ['b'], 'source'), ['a', 'c'])
  assert.deepEqual(transferNext([], [], 'target'), [])
})
