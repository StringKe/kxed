import { readFileSync } from 'node:fs'
import { WEB } from '#tests/paths'
import { expect, it } from 'vite-plus/test'
import { holds } from '../condition'

// Rust 端 sdui/schema/condition/tests.rs 读同一份样例。
const CASES = JSON.parse(readFileSync(WEB + 'tests/fixtures/condition-cases.json', 'utf8'))

it.each(CASES)('$name', ({ condition, state, holds: expected }) => {
  expect(holds(condition, (path) => state[path])).toBe(expected)
})
