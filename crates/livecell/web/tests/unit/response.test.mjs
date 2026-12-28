import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { decodeWireResponse, MAX_ASSETS, MAX_DISPATCHES, MAX_DISPATCH_PARAMS, MAX_EFFECTS, MAX_HTML_BYTES, MAX_JSON_ARRAY_ITEMS, MAX_JSON_DEPTH, MAX_JSON_NODES, MAX_JSON_OBJECT_PROPERTIES, MAX_JSON_STRING_BYTES, MAX_RESPONSE_BYTES, MAX_RETURN_VALUES, wireResponseEventId } from '../../src/protocol/index.ts'

function response(overrides = {}) {
  return { version: 1, page: 'page-a', revision: 4, assets: [], effects: [], ...overrides }
}

test('response decoder validates and normalizes the complete server envelope', () => {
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

  assert.equal(decoded.version, 1)
  assert.equal(decoded.connection, 'connection-a')
  assert.equal(decoded.csrf, 'csrf-a')
  assert.equal(decoded.event_id, 'event-a')
  assert.equal(decoded.debug_trace_id, 'dbg-trace-1')
  assert.deepEqual(decoded.returns, [null, { saved: true }])
  assert.deepEqual(decoded.dispatches, [{ name: 'saved', params: [7, { source: 'server' }], self: true }])
  assert.equal(decoded.effects.at(-1).payload, pluginPayload)
  assert.equal(decoded.assets.length, 2)
  assert.deepEqual(decoded.error, { code: 'component_invalid', message: 'title is required', operation_index: 1, target: 'publish', fields: { title: ['title is required'] } })
  assert.equal(decodeWireResponse(response({ event_id: 'event-b', error: { code: 'busy', message: 'busy', operation_index: 0, target: '$runtime' } })).error.fields, undefined)
  assert.deepEqual(decodeWireResponse(response()), { version: 1, page: 'page-a', revision: 4, returns: [], dispatches: [], assets: [], effects: [] })
})

test('response decoder validates the remount effect and rejects malformed reasons', () => {
  assert.deepEqual(decodeWireResponse(response({ effects: [{ kind: 'remount', reason: 'gone' }] })).effects, [{ kind: 'remount', reason: 'gone' }])
  assert.deepEqual(decodeWireResponse(response({ effects: [{ kind: 'remount', reason: 'unavailable' }] })).effects, [{ kind: 'remount', reason: 'unavailable' }])
  const invalid = [response({ effects: [{ kind: 'remount', reason: 'expired' }] }), response({ effects: [{ kind: 'remount' }] }), response({ effects: [{ kind: 'remount', reason: 7 }] }), response({ effects: [{ kind: 'remount', reason: 'gone', payload: null }] })]
  for (const value of invalid) assert.throws(() => decodeWireResponse(value), /Invalid Livecell response/)
})

test('response decoder validates stream and append effects and rejects malformed placements', () => {
  const insert = { kind: 'stream_insert', name: 'messages', key: 'm1', html: '<li>hi</li>', at: 'start', limit: 50 }
  const remove = { kind: 'stream_delete', name: 'messages', key: 'm1' }
  const append = { kind: 'append', target: 'log', html: '<li>token</li>' }
  assert.deepEqual(decodeWireResponse(response({ effects: [insert, remove, append] })).effects, [insert, remove, append])
  assert.throws(() => decodeWireResponse(response({ effects: [{ ...append, payload: null }] })), /Invalid Livecell response/)
  const unlimited = { ...insert, at: 'end' }
  delete unlimited.limit
  assert.deepEqual(decodeWireResponse(response({ effects: [unlimited] })).effects, [unlimited])
  const invalid = [
    { ...insert, at: 'middle' },
    { ...insert, limit: 0 },
    { ...insert, limit: 1.5 },
    { ...insert, key: '' },
    { ...insert, payload: null },
    { ...remove, html: '' },
    { kind: 'stream_delete', name: 'messages' },
  ]
  for (const effect of invalid) assert.throws(() => decodeWireResponse(response({ effects: [effect] })), /Invalid Livecell response/)
})

test('response decoder rejects invalid envelope fields and layered protocol shapes', () => {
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
  for (const value of invalid) assert.throws(() => decodeWireResponse(value), /Invalid Livecell response/)
})

test('response decoder rejects prototype pollution keys and non-ordinary JSON structures', () => {
  for (const key of ['__proto__', 'constructor', 'prototype']) {
    const polluted = response({ effects: [{ kind: 'plugin:test', payload: JSON.parse(`{"safe":{"${key}":{"polluted":true}}}`) }] })
    assert.throws(() => decodeWireResponse(polluted), /prototype pollution key/)
  }
  assert.equal({}.polluted, undefined)

  const nullPrototype = Object.create(null)
  nullPrototype.safe = true
  assert.throws(() => decodeWireResponse(response({ returns: [nullPrototype] })), /ordinary JSON object/)
  assert.throws(() => decodeWireResponse(response({ returns: [new Date()] })), /ordinary JSON object/)
  assert.throws(() => decodeWireResponse(response({ returns: [Array(1)] })), /dense JSON array/)

  const shared = { safe: true }
  assert.throws(() => decodeWireResponse(response({ returns: [shared, shared] })), /repeated or cyclic object/)

  let accessed = false
  const accessor = response()
  Object.defineProperty(accessor, 'event_id', {
    enumerable: true,
    get() {
      accessed = true
      return 'event-a'
    },
  })
  assert.throws(() => decodeWireResponse(accessor), /ordinary JSON property/)
  assert.equal(wireResponseEventId(accessor), undefined)
  assert.equal(accessed, false)
})

test('response decoder enforces collection, depth, node and property bounds', () => {
  assert.doesNotThrow(() => decodeWireResponse(response({ effects: Array.from({ length: MAX_RETURN_VALUES + 1 }, () => ({ kind: 'plugin:test', payload: null })) })))
  assert.throws(() => decodeWireResponse(response({ returns: Array(MAX_RETURN_VALUES + 1).fill(null) })), /exceeds 128 items/)
  assert.throws(() => decodeWireResponse(response({ effects: Array.from({ length: MAX_EFFECTS + 1 }, () => ({ kind: 'plugin:test', payload: null })) })), /exceeds 256 items/)
  assert.throws(() => decodeWireResponse(response({ dispatches: Array.from({ length: MAX_DISPATCHES + 1 }, () => ({ name: 'event', params: [], self: false })) })), /exceeds 256 items/)
  assert.throws(() => decodeWireResponse(response({ assets: Array.from({ length: MAX_ASSETS + 1 }, () => ({ kind: 'style', key: 'style:test', source: { kind: 'remote', url: 'https://cdn.example.test/a.css' } })) })), /exceeds 128 items/)
  assert.throws(() => decodeWireResponse(response({ effects: [{ kind: 'plugin:test', payload: Array(MAX_JSON_ARRAY_ITEMS + 1).fill(null) }] })), /array items/)

  const properties = {}
  for (let index = 0; index <= MAX_JSON_OBJECT_PROPERTIES; index += 1) properties[`key${index}`] = null
  assert.throws(() => decodeWireResponse(response({ returns: [properties] })), /object properties/)

  let deep = null
  for (let depth = 0; depth <= MAX_JSON_DEPTH; depth += 1) deep = [deep]
  assert.throws(() => decodeWireResponse(response({ effects: [{ kind: 'plugin:test', payload: deep }] })), /JSON depth/)

  const nodeGroups = Array.from({ length: Math.ceil(MAX_JSON_NODES / MAX_JSON_ARRAY_ITEMS) }, () => Array(MAX_JSON_ARRAY_ITEMS).fill(null))
  assert.throws(() => decodeWireResponse(response({ returns: nodeGroups })), /JSON nodes/)
})

test('response decoder enforces generic string, HTML and total frame byte limits', () => {
  assert.doesNotThrow(() => decodeWireResponse(response({ effects: [{ kind: 'morph', target: 'page-a', html: 'x'.repeat(MAX_HTML_BYTES) }] })))
  assert.throws(() => decodeWireResponse(response({ returns: ['x'.repeat(MAX_JSON_STRING_BYTES + 1)] })), /UTF-8 bytes/)
  assert.throws(() => decodeWireResponse(response({ effects: [{ kind: 'morph', target: 'page-a', html: 'x'.repeat(MAX_HTML_BYTES + 1) }] })), /UTF-8 bytes/)

  const html = 'x'.repeat(MAX_HTML_BYTES)
  assert.throws(
    () =>
      decodeWireResponse(
        response({
          effects: [
            { kind: 'morph', target: 'first', html },
            { kind: 'morph', target: 'second', html },
          ],
        }),
      ),
    new RegExp(`exceeds ${MAX_RESPONSE_BYTES} encoded bytes`),
  )
})

test('response decoder validates Rust-serialized patch effects and rejects malformed frames', () => {
  // Exact JSON shape emitted by Rust serde_json::to_string(&ServerMessage) with Effect::Patch
  const rustPatchJson = JSON.parse('{"version":1,"page":"pg","revision":1,"assets":[],"effects":[{"kind":"patch","target":"pg","frame":{"base_seq":0,"next_seq":1,"ops":[{"SetText":{"slot":0,"text":"1"}}]}}]}')
  const decodedSimple = decodeWireResponse(rustPatchJson)
  assert.deepEqual(decodedSimple.effects, [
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
  assert.deepEqual(decodedRich.effects, [richPatch])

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
  for (const effect of invalid) assert.throws(() => decodeWireResponse(response({ effects: [effect] })), /Invalid Livecell response/)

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
  assert.deepEqual(decodedLarge.effects, [largeKeyPatch])
})
