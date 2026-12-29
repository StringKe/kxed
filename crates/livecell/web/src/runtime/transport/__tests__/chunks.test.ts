import { expect, it } from 'vite-plus/test'
import { MAX_RESPONSE_BYTES } from '#runtime/protocol/limits'
import { MessageAssembler } from '../chunks'

function base64(bytes: Uint8Array) {
  return btoa(String.fromCharCode(...bytes))
}

it('分片乱序到达时按序号还原 JSON，编号不合法的分片报错', () => {
  const assembler = new MessageAssembler()
  const json = JSON.stringify({ version: 1, html: '页面'.repeat(100) })
  const bytes = new TextEncoder().encode(json)
  // 切在多字节 UTF-8 字符中间，证明解码按字节拼接而不是按字符串拼接。
  const parts = [base64(bytes.subarray(0, 100)), base64(bytes.subarray(100))]
  expect(assembler.accept({ $kxed: 'chunk', id: 'abc-123', index: 1, total: 2, encoding: 'base64', data: parts[1] })).toStrictEqual({ handled: true })
  expect(assembler.accept({ $kxed: 'chunk', id: 'abc-123', index: 0, total: 2, encoding: 'base64', data: parts[0] })).toStrictEqual({ handled: true, value: JSON.parse(json) })
  expect(() => assembler.accept({ $kxed: 'chunk', id: '../bad', index: 0, total: 1, encoding: 'base64', data: '' })).toThrow(/Invalid Livecell chunk frame/)
})

function chunk(id: string, index: number, total: number, data: unknown = 'AA==', encoding = 'base64') {
  return { $kxed: 'chunk', id, index, total, encoding, data }
}

it('已弃用的 hex 编码与格式错误的 base64 都报错', () => {
  const assembler = new MessageAssembler()
  expect(() => assembler.accept(chunk('abc-0', 0, 1, '7b7d', 'hex'))).toThrow(/Invalid Livecell chunk frame/)
  for (const data of ['AAA', 'A===', 'AA=A', 'AA AA', 'AA-_', 42]) {
    expect(() => assembler.accept(chunk('abc-0', 0, 1, data)), String(data)).toThrow(/Invalid Livecell chunk frame/)
  }
  expect(assembler.accept(chunk('abc-0', 0, 1, 'e30='))).toStrictEqual({ handled: true, value: {} })
})

it('传输途中分片总数或内容变了时报错', () => {
  const assembler = new MessageAssembler()
  expect(assembler.accept(chunk('abc-1', 0, 2))).toStrictEqual({ handled: true })
  expect(() => assembler.accept(chunk('abc-1', 1, 3))).toThrow(/chunk count changed during transfer/)

  expect(assembler.accept(chunk('abc-2', 0, 2, 'ew=='))).toStrictEqual({ handled: true })
  expect(assembler.accept(chunk('abc-2', 0, 2, 'ew=='))).toStrictEqual({ handled: true })
  expect(() => assembler.accept(chunk('abc-2', 0, 2, 'fQ=='))).toThrow(/content changed during transfer/)
})

it('一次传输超过浏览器的响应上限时报错，并清掉已收的分片', () => {
  const assembler = new MessageAssembler()
  const oversized = 'A'.repeat((Math.ceil(MAX_RESPONSE_BYTES / 3) + 1) * 4)
  expect(() => assembler.accept(chunk('abc-3', 0, 2, oversized))).toThrow(/exceeds the browser limit/)
  // 超限后该 id 的暂存必须被清掉：同一 id 以新的分片数重新开始不应再撞上 count changed。
  expect(assembler.accept(chunk('abc-3', 0, 3))).toStrictEqual({ handled: true })
})
