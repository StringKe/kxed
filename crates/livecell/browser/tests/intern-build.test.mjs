import assert from 'node:assert/strict'
import { SourceMap } from 'node:module'
import { rolldown } from 'rolldown'
import { parseAst } from 'vite-plus'
import { test } from 'vite-plus/test'
import { internProperties } from '../../browser-build/intern.mjs'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const options = { format: 'iife', minify: true }

test('only repeated literals and member reads in a minified IIFE qualify', () => {
  const intern = internProperties()
  const source = '(() => { globalThis.value = "infrequent" })()'
  assert.equal(intern.renderChunk(source, {}, options), undefined)
  const repeated = 'globalThis.value = [' + 'globalThis.repeatedProperty,'.repeat(24) + ']'
  assert.equal(intern.renderChunk(repeated, {}, options), undefined)
  assert.equal(internProperties(1000).renderChunk(`(() => { ${repeated} })()`, {}, options), undefined)
  assert.equal(intern.renderChunk(`(() => { ${repeated} })()`, {}, { ...options, minify: false }), undefined)
  assert.equal(intern.renderChunk(`(() => { ${repeated} })()`, {}, { ...options, format: 'es' }), undefined)
})

test('aliases respect parameter scope, nested bindings, directives and literal keys', () => {
  const code = `(function (obj = globalThis.repeatedProperty) {
    const upper = "repeatedProperty";
    function inner($kxIntern0) {
      "use strict";
      delete "repeatedProperty";
      const record = { "repeatedProperty": obj.repeatedProperty };
      return $kxIntern0?.repeatedProperty ?? record.repeatedProperty ?? upper;
    }
    globalThis.output = inner(obj);
  })()`
  const output = internProperties(0).renderChunk(code, {}, options).code
  assert.ok(output.includes('obj = globalThis.repeatedProperty'))
  assert.ok(output.includes('delete "repeatedProperty"'))
  assert.ok(output.includes('"repeatedProperty": obj[$kxIntern1]'))
  assert.ok(output.includes('$kxIntern0?.[$kxIntern1]'))
  parseAst(output)
  const strict = `(function() { "use strict"; ${'globalThis.repeatedProperty();'.repeat(12)} })()`
  const ast = parseAst(internProperties().renderChunk(strict, {}, options).code)
  assert.equal(ast.body[0].expression.callee.body.body[0].directive, 'use strict')
})

test('minification preserves source locations, optional calls, receivers and tagged templates under CSP', async () => {
  const input = [
    'const target = { count: 0, incrementCounter() { return ++this.count } }',
    'let calls = 0',
    'const values = [target.incrementCounter(), target?.incrementCounter(), globalThis.neverDefined?.incrementCounter(++calls), target.incrementCounter()]',
    'const tag = strings => strings.raw[0]',
    'const names = [tag`incrementCounter`, `incrementCounter`, "incrementCounter"]',
    'globalThis.probeResult = { values, calls, names, marker: 98765432 }',
  ].join('\n')
  const build = await rolldown({ input: 'intern-entry', plugins: [{ name: 'fixture', resolveId: (id) => id, load: () => input }, internProperties(0)] })
  const { code, map } = await build.generate({ ...options, sourcemap: true }).then((result) => result.output[0])
  await build.close()
  assert.ok(!code.includes('?.incrementCounter'))
  const line = code.split('\n').findIndex((text) => text.includes('98765432'))
  const mapped = new SourceMap(map).findEntry(line, code.split('\n')[line].indexOf('98765432'))
  assert.equal(mapped.originalLine, 5)
  assert.match(mapped.originalSource, /intern-entry$/)
  const browser = await launchBrowser()
  try {
    const { page, failures } = await openPage(browser, '', { runtime: false, head: '<script defer src="/intern.js"></script>', files: { '/intern.js': { type: 'text/javascript', body: code } } })
    const result = await page.evaluate(() => window.probeResult)
    assert.deepEqual(result, { values: [1, 2, undefined, 3], calls: 0, names: Array(3).fill('incrementCounter'), marker: 98765432 })
    assert.deepEqual(await failures(), [])
  } finally {
    await browser.close()
  }
})
