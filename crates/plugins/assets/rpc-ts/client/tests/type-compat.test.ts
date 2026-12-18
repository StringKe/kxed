import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { test } from 'vite-plus/test'

const clientDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const tscBin = path.join(clientDir, 'node_modules', '.bin', process.platform === 'win32' ? 'tsc.cmd' : 'tsc')

function runTsc(tsconfigPath: string, types?: string[]): { status: number; output: string } {
  try {
    const args = ['--noEmit', '-p', tsconfigPath]
    if (types) args.push('--types', types.join(','))
    const stdout = execFileSync(tscBin, args, {
      cwd: clientDir,
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
    })
    return { status: 0, output: stdout }
  } catch (error) {
    const err = error as { status?: number; stdout?: string; stderr?: string }
    return {
      status: err.status ?? 1,
      output: `${err.stdout ?? ''}${err.stderr ?? ''}`,
    }
  }
}

for (const [label, config] of [
  ['DOM only', 'tests/tsconfig.dom.json'],
  ['Bun only', 'tests/tsconfig.bun.json'],
  ['Bun + DOM mixed', 'tests/tsconfig.bun-dom.json'],
] as const) {
  test(`generated client passes tsc --noEmit under ${label} types`, () => {
    const file = path.join(clientDir, config)
    const { compilerOptions } = JSON.parse(readFileSync(file, 'utf8')) as { compilerOptions: { types: string[] } }
    const { types } = compilerOptions
    const variants = Array.from({ length: types.length + 1 }, (_, i) => [...types.slice(0, i), 'node', ...types.slice(i)])
    const errors = [undefined, ...variants].flatMap((variant) => {
      const result = runTsc(file, variant)
      return result.status === 0 ? [] : [`${label} with ${variant?.join(',') ?? 'default'} types:\n${result.output}`]
    })
    assert.equal(errors.length, 0, errors.join('\n'))
  })
}

test('Bun + DOM mixed typecheck catches hardcoded ReadableStreamReadResult<Uint8Array>', () => {
  const generatedPath = path.join(clientDir, 'tests', 'generated', 'kxed-rpc.ts')
  const source = readFileSync(generatedPath, 'utf8')
  const marker = 'let chunk: Awaited<ReturnType<typeof reader.read>>'
  assert.ok(source.includes(marker), 'generated client must derive chunk type from reader.read()')

  const scratch = mkdtempSync(path.join(tmpdir(), 'kxed-rpc-ts-compat-'))
  try {
    const brokenClient = path.join(scratch, 'kxed-rpc.ts')
    const tsconfig = path.join(scratch, 'tsconfig.json')
    writeFileSync(brokenClient, source.replace(marker, 'let chunk: ReadableStreamReadResult<Uint8Array>'))
    writeFileSync(
      tsconfig,
      JSON.stringify({
        compilerOptions: {
          target: 'ES2020',
          module: 'ESNext',
          moduleResolution: 'Bundler',
          lib: ['ES2020', 'DOM'],
          strict: true,
          noEmit: true,
          skipLibCheck: true,
          typeRoots: [path.join(clientDir, 'node_modules'), path.join(clientDir, 'node_modules', '@types')],
          types: ['bun-types'],
        },
        files: [brokenClient],
      }),
    )
    const result = runTsc(tsconfig)
    assert.notEqual(result.status, 0, 'expected Bun + DOM check to reject ReadableStreamReadResult<Uint8Array>')
    assert.match(result.output, /TS2322/)
  } finally {
    rmSync(scratch, { recursive: true, force: true })
  }
})
