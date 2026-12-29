import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { registerPlugin, TestNode } from '#tests/test-node'
import { composeDateTime, formatTimeValue, isTimeOutOfBounds, temporalPickerPlugin } from '../temporal-picker'

test('temporalPickerPlugin handles TimePicker bounds, presets and DateTimePicker merging', () => {
  assert.equal(formatTimeValue(9, 5, 3, false), '09:05')
  assert.equal(formatTimeValue(9, 5, 3, true), '09:05:03')
  assert.equal(composeDateTime('2026-09-05T08:00', '2026-01-01', '14:30'), '2026-09-05T14:30')
  assert.equal(composeDateTime('', '2026-09-05', '14:30'), '2026-09-05T14:30')
  assert.equal(isTimeOutOfBounds(7 * 3600, '08:00', '18:00'), true)

  const dirs = registerPlugin(temporalPickerPlugin)
  const root = new TestNode('div', ['kxed-time-picker'], {
    livecellTimePicker: '',
    kxedTimeMode: 'time',
    kxedTimeMin: '08:30',
    kxedTimeMax: '18:00',
  })
  const wrap = new TestNode('div', ['kxed-input-wrap'])
  const trigger = new TestNode('button', ['kxed-input', 'kxed-date-input'])
  const text = new TestNode('span', ['kxed-date-input-text'], { kxedDateText: '' })
  trigger.append(text)
  const input = new TestNode('input', [], { kxedCarrier: '' })
  wrap.append(trigger, input)
  const hours = new TestNode('div', ['kxed-time-col-list'])
  const minutes = new TestNode('div', ['kxed-time-col-list'])
  const h08 = new TestNode('button', ['kxed-time-cell'], { kxedTimePart: 'hour', kxedTimeValue: '08' })
  const m15 = new TestNode('button', ['kxed-time-cell'], { kxedTimePart: 'minute', kxedTimeValue: '15' })
  const m45 = new TestNode('button', ['kxed-time-cell'], { kxedTimePart: 'minute', kxedTimeValue: '45' })
  hours.append(h08)
  minutes.append(m15, m45)
  const chip = new TestNode('button', ['kxed-time-preset'], { kxedTimePreset: '13:30' })
  root.append(wrap, hours, minutes, chip)

  // 选 08 时，原本 00 分早于 min=08:30，自动夹紧到 08:30 且 15 分按钮禁用；值进载体，按钮文字同步重画。
  dirs['time-picker'].callback(root, { type: 'click', target: h08 }, '')
  assert.equal(input.value, '08:30')
  assert.equal(text.textContent, '08:30')
  assert.equal(m15.disabled, true)
  assert.equal(m45.disabled, false)
  assert.equal(h08.tabIndex, 0)
  assert.equal(m45.tabIndex, 0, 'no selected minute: the first enabled cell is the column tab stop')
  assert.equal(m15.tabIndex, -1)

  dirs['time-picker'].callback(root, { type: 'click', target: m45 }, '')
  assert.equal(input.value, '08:45')
  assert.equal(m45.getAttribute('aria-selected'), 'true')
  assert.equal(m45.tabIndex, 0)

  dirs['time-picker'].callback(root, { type: 'click', target: chip }, '')
  assert.equal(input.value, '13:30')
  assert.equal(text.textContent, '13:30')

  // DateTimePicker 模式保留日期部分并拼接时分秒。
  const dtRoot = new TestNode('div', ['kxed-date-picker'], {
    livecellTimePicker: '',
    kxedTimeMode: 'datetime',
    kxedDefaultDate: '2026-09-05',
    kxedTimeSeconds: 'true',
  })
  const dtWrap = new TestNode('div', ['kxed-input-wrap'])
  const dtText = new TestNode('span', ['kxed-date-input-text'], { kxedDateText: '' })
  const dtInput = new TestNode('input', [], { kxedCarrier: '' })
  dtInput.value = '2026-09-05T10:15:00'
  dtWrap.append(dtText, dtInput)
  const s30 = new TestNode('button', ['kxed-time-cell'], { kxedTimePart: 'second', kxedTimeValue: '30' })
  dtRoot.append(dtWrap, s30)
  dirs['time-picker'].callback(dtRoot, { type: 'click', target: s30 }, '')
  assert.equal(dtInput.value, '2026-09-05T10:15:30')
  assert.equal(dtText.textContent, '2026-09-05 10:15:30', 'datetime text uses the server display form')
})
