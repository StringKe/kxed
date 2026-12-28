import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { roveFocus, stepIndex } from '../../src/dom/roving.ts'

test('stepIndex wraps at both ends and starts from the edge matching the key', () => {
  assert.equal(stepIndex(-1, 3, 'ArrowDown'), 0)
  assert.equal(stepIndex(-1, 3, 'ArrowUp'), 2)
  assert.equal(stepIndex(2, 3, 'ArrowDown'), 0)
  assert.equal(stepIndex(0, 3, 'ArrowUp'), 2)
  assert.equal(stepIndex(1, 3, 'ArrowDown'), 2)
  assert.equal(stepIndex(1, 3, 'ArrowUp'), 0)
})

test('stepIndex jumps to the edges, ignores other keys and reports empty lists', () => {
  assert.equal(stepIndex(1, 3, 'Home'), 0)
  assert.equal(stepIndex(1, 3, 'End'), 2)
  assert.equal(stepIndex(1, 3, 'a'), 1)
  assert.equal(stepIndex(-1, 0, 'ArrowDown'), -1)
  assert.equal(stepIndex(-1, 0, 'Home'), -1)
})

test('roveFocus leaves exactly one tab stop and focuses it without scrolling', () => {
  const calls = []
  const cell = (name) => ({ tabIndex: 0, focus: (options) => calls.push([name, options]) })
  const cells = [cell('a'), cell('b'), cell('c')]
  roveFocus(cells, cells[1])
  assert.deepEqual(
    cells.map((entry) => entry.tabIndex),
    [-1, 0, -1],
  )
  roveFocus(cells, cells[2])
  assert.deepEqual(
    cells.map((entry) => entry.tabIndex),
    [-1, -1, 0],
  )
  assert.deepEqual(calls, [
    ['b', { preventScroll: true }],
    ['c', { preventScroll: true }],
  ])
})
