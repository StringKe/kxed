import { expect, it } from 'vite-plus/test'
import { fake } from '#tests/fake'
import { dispatchFieldEvents, setFieldValue } from '../field-write'

function control(value = '') {
  const events: [string, boolean][] = []
  return fake<HTMLInputElement & { events: typeof events }>({
    value,
    events,
    dispatchEvent(event: Event) {
      events.push([event.type, event.bubbles])
    },
  })
}

it('dispatchFieldEvents 派发 input 与 change，或只派发 input', () => {
  const both = control()
  dispatchFieldEvents(both)
  expect(both.events).toStrictEqual([
    ['input', true],
    ['change', true],
  ])
  const inputOnly = control()
  dispatchFieldEvents(inputOnly, false)
  expect(inputOnly.events).toStrictEqual([['input', true]])
})

it('值没变时 setFieldValue 跳过 input，但仍按要求派发 change', () => {
  const same = control('a')
  setFieldValue(same, 'a', true)
  expect(same.events).toStrictEqual([['change', true]])
  const changed = control('a')
  setFieldValue(changed, 'b', false)
  expect(changed.value).toBe('b')
  expect(changed.events).toStrictEqual([['input', true]])
  const both = control('a')
  setFieldValue(both, 'b', true)
  expect(both.events).toStrictEqual([
    ['input', true],
    ['change', true],
  ])
})
