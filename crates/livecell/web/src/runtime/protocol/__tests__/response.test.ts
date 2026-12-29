import { expect, it } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { decodeWireResponse, MAX_ASSETS, MAX_DISPATCHES, MAX_DISPATCH_PARAMS, MAX_EFFECTS, MAX_HTML_BYTES, MAX_JSON_ARRAY_ITEMS, MAX_JSON_DEPTH, MAX_JSON_NODES, MAX_JSON_OBJECT_PROPERTIES, MAX_JSON_STRING_BYTES, MAX_RESPONSE_BYTES, MAX_RETURN_VALUES, wireResponseEventId } from '../index'

function response(overrides: Record<string, unknown> = {}) {
  return { version: 1, page: 'page-a', revision: 4, assets: [], effects: [], ...overrides }
}

it('响应解码器校验并归一化完整的服务端信封', () => {
  const pluginPayload = { rows: [{ id: 7, label: '保留' }], ready: true }
  const decoded = decodeWireResponse(
    response({
      connection: 'connection-a',
      csrf: 'csrf-a',
      event_id: 'event-a',
      debug_trace_id: 'dbg-trace-1',
      returns: [null, { saved: true }],
      dispatches: [{ name: 'saved', params: [7, { source: 'server' }], self: true }],
      error: { code: 'component_invalid', message: 'title is required', operation_index: 1, target: 'publish', fields: { title: ['title is required'] } },
      assets: [
        { kind: 'style', key: 'style:remote:test', source: { kind: 'remote', url: 'https://cdn.example.test/ready.css' } },
        { kind: 'script', key: 'script:file:test', source: { kind: 'file', url: 'assets/0123456789abcdef/plugin.js' }, defer: true, module: false, order: 'application' },
      ],
      effects: [
        { kind: 'morph', target: 'page-a', html: '<main>ready</main>' },
        { kind: 'redirect', url: '/signed-out' },
        { kind: 'navigate', url: '/next' },
        { kind: 'validation', errors: { email: ['required'] } },
        { kind: 'event', name: 'server:event', payload: { id: 7 } },
        { kind: 'plugin:table', payload: pluginPayload },
      ],
    }),
  )

  expect(decoded.version).toBe(1)
  expect(decoded.connection).toBe('connection-a')
  expect(decoded.csrf).toBe('csrf-a')
  expect(decoded.event_id).toBe('event-a')
  expect(decoded.debug_trace_id).toBe('dbg-trace-1')
  expect(decoded.returns).toStrictEqual([null, { saved: true }])
  expect(decoded.dispatches).toStrictEqual([{ name: 'saved', params: [7, { source: 'server' }], self: true }])
  expect((defined(decoded.effects.at(-1), '插件 effect') as { payload: unknown }).payload).toBe(pluginPayload)
  expect(decoded.assets.length).toBe(2)
  expect(decoded.error).toStrictEqual({ code: 'component_invalid', message: 'title is required', operation_index: 1, target: 'publish', fields: { title: ['title is required'] } })
  expect(defined(decodeWireResponse(response({ event_id: 'event-b', error: { code: 'busy', message: 'busy', operation_index: 0, target: '$runtime' } })).error, '错误信息').fields).toBe(undefined)
  expect(decodeWireResponse(response())).toStrictEqual({ version: 1, page: 'page-a', revision: 4, returns: [], dispatches: [], assets: [], effects: [] })
})

it('响应解码器接受 remount effect，拒绝格式错误的 reason', () => {
  expect(decodeWireResponse(response({ effects: [{ kind: 'remount', reason: 'gone' }] })).effects).toStrictEqual([{ kind: 'remount', reason: 'gone' }])
  expect(decodeWireResponse(response({ effects: [{ kind: 'remount', reason: 'unavailable' }] })).effects).toStrictEqual([{ kind: 'remount', reason: 'unavailable' }])
  const invalid = [response({ effects: [{ kind: 'remount', reason: 'expired' }] }), response({ effects: [{ kind: 'remount' }] }), response({ effects: [{ kind: 'remount', reason: 7 }] }), response({ effects: [{ kind: 'remount', reason: 'gone', payload: null }] })]
  for (const value of invalid) expect(() => decodeWireResponse(value)).toThrow(/Invalid Livecell response/)
})

it('响应解码器接受 stream 与 append effect，拒绝格式错误的放置参数', () => {
  const insert = { kind: 'stream_insert', name: 'messages', key: 'm1', html: '<li>hi</li>', at: 'start', limit: 50 }
  const remove = { kind: 'stream_delete', name: 'messages', key: 'm1' }
  const append = { kind: 'append', target: 'log', html: '<li>token</li>' }
  expect(decodeWireResponse(response({ effects: [insert, remove, append] })).effects).toStrictEqual([insert, remove, append])
  expect(() => decodeWireResponse(response({ effects: [{ ...append, payload: null }] }))).toThrow(/Invalid Livecell response/)
  const unlimited: Partial<typeof insert> = { ...insert, at: 'end' }
  delete unlimited.limit
  expect(decodeWireResponse(response({ effects: [unlimited] })).effects).toStrictEqual([unlimited])
  const invalid = [
    { ...insert, at: 'middle' },
    { ...insert, limit: 0 },
    { ...insert, limit: 1.5 },
    { ...insert, key: '' },
    { ...insert, payload: null },
    { ...remove, html: '' },
    { kind: 'stream_delete', name: 'messages' },
  ]
  for (const effect of invalid) expect(() => decodeWireResponse(response({ effects: [effect] }))).toThrow(/Invalid Livecell response/)
})

it('信封字段或分层协议形状无效时，响应解码器拒绝', () => {
  const invalid = [
    null,
    response({ version: 2 }),
    response({ page: '' }),
    response({ page: '界'.repeat(86) }),
    response({ revision: -1 }),
    response({ revision: 1.5 }),
    response({ revision: Number.MAX_SAFE_INTEGER + 1 }),
    response({ event_id: '' }),
    response({ debug_trace_id: '' }),
    response({ debug_trace_id: 42 }),
    response({ connection: 'connection-a' }),
    response({ csrf: 'csrf-a' }),
    response({ extra: true }),
    response({ returns: {} }),
    response({ dispatches: [{ name: 'saved', params: [], self: 'yes' }] }),
    response({ dispatches: [{ name: 'saved', params: Array(MAX_DISPATCH_PARAMS + 1).fill(null), self: false }] }),
    response({ effects: [{ kind: 'morph', target: 'page-a' }] }),
    response({ effects: [{ kind: 'navigate', url: '/next', payload: null }] }),
    response({ effects: [{ kind: 'plugin:test' }] }),
    response({ effects: [{ kind: 'x'.repeat(65), payload: null }] }),
    response({ error: { code: 'component_error', message: 'failed', operation_index: 0, target: 'save' } }),
    response({ assets: [{ kind: 'script', key: 'script:test', source: { kind: 'file', url: 'assets/0123456789abcdef/a.js' }, defer: true, module: false, order: 'late' }] }),
    response({ assets: [{ kind: 'script', key: 'script:test', source: { kind: 'inline', content: 'x' }, defer: true, module: false, order: 'application' }] }),
    response({ assets: [{ kind: 'style', key: 'style:test', source: { kind: 'inline', content: '.a{}' } }] }),
    response({ error: { code: 'component_invalid', message: 'bad', operation_index: 0, target: 'save', fields: { title: [7] } } }),
    response({ error: { code: 'component_invalid', message: 'bad', operation_index: 0, target: 'save', field: 'title' } }),
  ]
  for (const value of invalid) expect(() => decodeWireResponse(value)).toThrow(/Invalid Livecell response/)
})

it('出现原型污染键或非普通 JSON 结构时，响应解码器拒绝', () => {
  for (const key of ['__proto__', 'constructor', 'prototype']) {
    const polluted = response({ effects: [{ kind: 'plugin:test', payload: JSON.parse(`{"safe":{"${key}":{"polluted":true}}}`) }] })
    expect(() => decodeWireResponse(polluted)).toThrow(/prototype pollution key/)
  }
  const plain: Record<string, unknown> = {}
  expect(plain.polluted).toBe(undefined)

  const nullPrototype = Object.create(null)
  nullPrototype.safe = true
  expect(() => decodeWireResponse(response({ returns: [nullPrototype] }))).toThrow(/ordinary JSON object/)
  expect(() => decodeWireResponse(response({ returns: [new Date()] }))).toThrow(/ordinary JSON object/)
  expect(() => decodeWireResponse(response({ returns: [Array(1)] }))).toThrow(/dense JSON array/)

  const shared = { safe: true }
  expect(() => decodeWireResponse(response({ returns: [shared, shared] }))).toThrow(/repeated or cyclic object/)

  let accessed = false
  const accessor = response()
  Object.defineProperty(accessor, 'event_id', {
    enumerable: true,
    get() {
      accessed = true
      return 'event-a'
    },
  })
  expect(() => decodeWireResponse(accessor)).toThrow(/ordinary JSON property/)
  expect(wireResponseEventId(accessor)).toBe(undefined)
  expect(accessed).toBe(false)
})

it('响应解码器执行集合、深度、节点数与属性数上限', () => {
  expect(() => decodeWireResponse(response({ effects: Array.from({ length: MAX_RETURN_VALUES + 1 }, () => ({ kind: 'plugin:test', payload: null })) }))).not.toThrow()
  expect(() => decodeWireResponse(response({ returns: Array(MAX_RETURN_VALUES + 1).fill(null) }))).toThrow(/exceeds 128 items/)
  expect(() => decodeWireResponse(response({ effects: Array.from({ length: MAX_EFFECTS + 1 }, () => ({ kind: 'plugin:test', payload: null })) }))).toThrow(/exceeds 256 items/)
  expect(() => decodeWireResponse(response({ dispatches: Array.from({ length: MAX_DISPATCHES + 1 }, () => ({ name: 'event', params: [], self: false })) }))).toThrow(/exceeds 256 items/)
  expect(() => decodeWireResponse(response({ assets: Array.from({ length: MAX_ASSETS + 1 }, () => ({ kind: 'style', key: 'style:test', source: { kind: 'remote', url: 'https://cdn.example.test/a.css' } })) }))).toThrow(/exceeds 128 items/)
  expect(() => decodeWireResponse(response({ effects: [{ kind: 'plugin:test', payload: Array(MAX_JSON_ARRAY_ITEMS + 1).fill(null) }] }))).toThrow(/array items/)

  const properties: Record<string, null> = {}
  for (let index = 0; index <= MAX_JSON_OBJECT_PROPERTIES; index += 1) properties[`key${index}`] = null
  expect(() => decodeWireResponse(response({ returns: [properties] }))).toThrow(/object properties/)

  let deep: unknown = null
  for (let depth = 0; depth <= MAX_JSON_DEPTH; depth += 1) deep = [deep]
  expect(() => decodeWireResponse(response({ effects: [{ kind: 'plugin:test', payload: deep }] }))).toThrow(/JSON depth/)

  const nodeGroups = Array.from({ length: Math.ceil(MAX_JSON_NODES / MAX_JSON_ARRAY_ITEMS) }, () => Array(MAX_JSON_ARRAY_ITEMS).fill(null))
  expect(() => decodeWireResponse(response({ returns: nodeGroups }))).toThrow(/JSON nodes/)
})

it('响应解码器执行通用字符串、HTML 与整帧字节上限', () => {
  expect(() => decodeWireResponse(response({ effects: [{ kind: 'morph', target: 'page-a', html: 'x'.repeat(MAX_HTML_BYTES) }] }))).not.toThrow()
  expect(() => decodeWireResponse(response({ returns: ['x'.repeat(MAX_JSON_STRING_BYTES + 1)] }))).toThrow(/UTF-8 bytes/)
  expect(() => decodeWireResponse(response({ effects: [{ kind: 'morph', target: 'page-a', html: 'x'.repeat(MAX_HTML_BYTES + 1) }] }))).toThrow(/UTF-8 bytes/)

  const html = 'x'.repeat(MAX_HTML_BYTES)
  expect(() =>
    decodeWireResponse(
      response({
        effects: [
          { kind: 'morph', target: 'first', html },
          { kind: 'morph', target: 'second', html },
        ],
      }),
    ),
  ).toThrow(new RegExp(`exceeds ${MAX_RESPONSE_BYTES} encoded bytes`))
})

it('响应解码器接受 Rust 序列化的补丁 effect，拒绝格式错误的帧', () => {
  // Exact JSON shape emitted by Rust serde_json::to_string(&ServerMessage) with Effect::Patch
  const rustPatchJson = JSON.parse('{"version":1,"page":"pg","revision":1,"assets":[],"effects":[{"kind":"patch","target":"pg","frame":{"base_seq":0,"next_seq":1,"ops":[{"SetText":{"slot":0,"text":"1"}}]}}]}')
  const decodedSimple = decodeWireResponse(rustPatchJson)
  expect(decodedSimple.effects).toStrictEqual([
    {
      kind: 'patch',
      target: 'pg',
      frame: {
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ SetText: { slot: 0, text: '1' } }],
      },
    },
  ])

  const richPatch = {
    kind: 'patch',
    target: 'pg',
    frame: {
      base_seq: 1,
      next_seq: 2,
      templates: [{ id: 1, html: '<div></div>', slot_count: 2 }],
      ops: [
        { SetText: { slot: 0, text: '' } },
        { SetAttr: { slot: 1, name: 'class', value: 'active', force: true } },
        { RemoveAttr: { slot: 1, name: 'disabled' } },
        { SetBoolProp: { slot: 2, name: 'checked', enabled: false } },
        { ReplaceBlock: { slot: 3, html: '<span>ok</span>' } },
        { PatchChild: { slot: 4, ops: [{ SetText: { slot: 0, text: 'nested' } }] } },
        {
          KeyedList: {
            slot: 5,
            ops: [
              { Remove: { key: { UInt: 1 } } },
              { Replace: { key: { Int: -2 }, html: '<li>r</li>' } },
              { InsertBefore: { before_key: { Str: 'a' }, key: { Str: 'b' }, html: '<li>b</li>' } },
              { MoveBefore: { before_key: null, key: { Str: 'b' } } },
              { Patch: { key: { Str: 'a' }, ops: [{ SetText: { slot: 0, text: 'x' } }] } },
            ],
          },
        },
        { FullSync: { html: '<div id="lc-pg">sync</div>' } },
      ],
    },
  }
  const decodedRich = decodeWireResponse(response({ effects: [richPatch] }))
  expect(decodedRich.effects).toStrictEqual([richPatch])

  const invalid = [
    { kind: 'patch', target: 'pg' },
    { kind: 'patch', target: 'pg', frame: {} },
    { kind: 'patch', target: 'pg', frame: { base_seq: 0, next_seq: 1, ops: [{ UnknownOp: {} }] } },
    { kind: 'patch', target: 'pg', frame: { base_seq: 0, next_seq: 1, ops: [{ SetText: { slot: -1, text: 'a' } }] } },
    { kind: 'patch', target: 'pg', frame: { base_seq: 0, next_seq: 1, ops: [{ SetText: { slot: 0, text: 'a' }, FullSync: { html: '' } }] } },
    { kind: 'patch', target: 'pg', frame: { base_seq: 0, next_seq: 1, ops: [{ KeyedList: { slot: 0, ops: [{ Remove: { key: { Bad: 1 } } }] } }] } },
    { kind: 'patch', target: 'pg', frame: { base_seq: 0, next_seq: 1, ops: [{ KeyedList: { slot: 0, ops: [{ Remove: { key: { UInt: Number.MAX_SAFE_INTEGER + 2 } } }] } }] } },
    { kind: 'patch', target: 'pg', frame: { base_seq: 0, next_seq: 1, ops: [{ KeyedList: { slot: 0, ops: [{ Remove: { key: { UInt: '18446744073709551616' } } }] } }] } },
    { kind: 'patch', target: 'pg', frame: { base_seq: 0, next_seq: 1, ops: [{ KeyedList: { slot: 0, ops: [{ Remove: { key: { UInt: '01' } } }] } }] } },
    { kind: 'patch', target: 'pg', frame: { base_seq: 0, next_seq: 1, ops: [{ KeyedList: { slot: 0, ops: [{ Remove: { key: { Int: '-0' } } }] } }] } },
    { kind: 'patch', target: 'pg', frame: { base_seq: 0, next_seq: 1, ops: [{ KeyedList: { slot: 0, ops: [{ Remove: { key: { Int: '-9223372036854775809' } } }] } }] } },
    { kind: 'patch', target: 'pg', frame: { base_seq: 0, next_seq: 1, ops: [], extra: 1 } },
  ]
  for (const effect of invalid) expect(() => decodeWireResponse(response({ effects: [effect] }))).toThrow(/Invalid Livecell response/)

  const largeKeyPatch = {
    kind: 'patch',
    target: 'pg',
    frame: {
      base_seq: 0,
      next_seq: 1,
      templates: [],
      ops: [
        {
          KeyedList: {
            slot: 0,
            ops: [
              { InsertBefore: { before_key: null, key: { UInt: '9007199254740993' }, html: '<li>big-uint</li>' } },
              { InsertBefore: { before_key: null, key: { UInt: '18446744073709551615' }, html: '<li>max-u64</li>' } },
              { InsertBefore: { before_key: null, key: { Int: '-9007199254740993' }, html: '<li>big-int</li>' } },
              { InsertBefore: { before_key: null, key: { Int: '-9223372036854775808' }, html: '<li>min-i64</li>' } },
              { InsertBefore: { before_key: null, key: { Str: '9007199254740993' }, html: '<li>big-str</li>' } },
            ],
          },
        },
      ],
    },
  }
  const decodedLarge = decodeWireResponse(response({ effects: [largeKeyPatch] }))
  expect(decodedLarge.effects).toStrictEqual([largeKeyPatch])
})
