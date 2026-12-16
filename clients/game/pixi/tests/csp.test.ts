import { execFileSync } from 'node:child_process'
import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { beforeAll, describe, expect, it } from 'vitest'

const testDir = dirname(fileURLToPath(import.meta.url))
const pkgRoot = resolve(testDir, '..')
const distDir = join(pkgRoot, 'dist')

function collectJsFiles(dir: string): string[] {
  const files: string[] = []
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const fullPath = join(dir, entry.name)
    if (entry.isDirectory()) {
      files.push(...collectJsFiles(fullPath))
    } else if (entry.isFile() && /\.(?:m|c)?js$/.test(entry.name)) {
      files.push(fullPath)
    }
  }
  return files
}

function runStrictCspScript(script: string): string {
  return execFileSync(
    process.execPath,
    [
      '--conditions=browser',
      '--disallow-code-generation-from-strings',
      '--input-type=module',
      '-e',
      script,
    ],
    {
      cwd: pkgRoot,
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
    },
  )
}

const DOM_STUB_PRELUDE = `
const drawCalls = [];
function createFakeContext2D() {
  return new Proxy({
    globalAlpha: 1,
    globalCompositeOperation: 'source-over',
    fillStyle: '#000',
    strokeStyle: '#000',
    imageSmoothingEnabled: true,
  }, {
    get(target, prop) {
      if (prop in target) return target[prop];
      return () => { drawCalls.push(String(prop)); };
    },
  });
}
function createFakeCanvas(w = 64, h = 64) {
  const ctx = createFakeContext2D();
  return {
    width: w,
    height: h,
    style: {},
    parentNode: null,
    getContext(type) { return type === '2d' ? ctx : null; },
    addEventListener() {},
    removeEventListener() {},
  };
}
globalThis.requestAnimationFrame = () => 1;
globalThis.cancelAnimationFrame = () => {};
globalThis.addEventListener = () => {};
globalThis.removeEventListener = () => {};
globalThis.document = {
  createElement(tag) {
    if (tag === 'canvas') return createFakeCanvas(64, 64);
    return { style: {}, appendChild() {}, removeChild() {}, remove() {}, setAttribute() {} };
  },
  addEventListener() {},
  removeEventListener() {},
};
`

describe('严格 CSP（禁止 unsafe-eval）兼容', () => {
  beforeAll(() => {
    const tscBin = resolve(pkgRoot, '../node_modules/typescript/bin/tsc')
    const coreRoot = resolve(pkgRoot, '../core')
    if (!existsSync(join(coreRoot, 'dist/index.js'))) {
      execFileSync(process.execPath, [tscBin, '-p', 'tsconfig.build.json'], {
        cwd: coreRoot,
        stdio: 'pipe',
      })
    }
    if (!existsSync(join(distDir, 'stage.js'))) {
      execFileSync(process.execPath, [tscBin, '-p', 'tsconfig.build.json'], {
        cwd: pkgRoot,
        stdio: 'pipe',
      })
    }
  })

  it('构建产物不含 new Function 与 eval(，且 stage.js 显式声明副作用导入与 sideEffects', () => {
    const jsFiles = collectJsFiles(distDir)
    expect(jsFiles.length).toBeGreaterThan(0)

    for (const file of jsFiles) {
      const content = readFileSync(file, 'utf8')
      expect(content, `${file} 不应包含 new Function`).not.toMatch(/\bnew\s+Function\b/)
      expect(content, `${file} 不应包含 eval(`).not.toMatch(/\beval\s*\(/)
    }

    const stageJs = readFileSync(join(distDir, 'stage.js'), 'utf8')
    expect(stageJs).toMatch(/import\s+['"]pixi\.js\/unsafe-eval['"]/)

    const pkg = JSON.parse(readFileSync(join(pkgRoot, 'package.json'), 'utf8')) as {
      sideEffects?: unknown
    }
    expect(pkg.sideEffects).toEqual(['./dist/stage.js'])
  })

  it('未引入 @kxed/game-pixi 时，禁止 eval 环境下 PixiJS Application 初始化会因 unsafe-eval 报错', () => {
    const stdout = runStrictCspScript(`
      let evalBlocked = false;
      try {
        new Function('return 1');
      } catch (err) {
        evalBlocked = err instanceof EvalError;
      }
      const { Application } = await import('pixi.js');
      const app = new Application();
      let errorMessage = '';
      try {
        await app.init({ preference: 'canvas', width: 64, height: 64, autoStart: false, sharedTicker: false });
      } catch (err) {
        errorMessage = err instanceof Error ? err.message : String(err);
      }
      console.log(JSON.stringify({ evalBlocked, errorMessage }));
    `)

    const result = JSON.parse(stdout.trim()) as { evalBlocked: boolean; errorMessage: string }
    expect(result.evalBlocked).toBe(true)
    expect(result.errorMessage).toContain('unsafe-eval')
  })

  it('引入 @kxed/game-pixi 后，可在 --disallow-code-generation-from-strings 下创建 Application 并渲染一帧', () => {
    const distEntryUrl = pathToFileURL(join(distDir, 'index.js')).href
    const stdout = runStrictCspScript(`
      ${DOM_STUB_PRELUDE}
      const { Application, Graphics, DOMAdapter } = await import('pixi.js');
      const { createPixiStageManager } = await import(${JSON.stringify(distEntryUrl)});
      const { createMasterClock } = await import('@kxed/game-core');

      const baseAdapter = DOMAdapter.get();
      DOMAdapter.set({
        ...baseAdapter,
        createCanvas(w, h) { return createFakeCanvas(w, h); },
        getCanvasRenderingContext2D() { return function FakeContext2D() {}; },
        getWebGLRenderingContext() { return function FakeWebGL() {}; },
      });

      const appCanvas = createFakeCanvas(128, 128);
      const app = new Application();
      await app.init({
        preference: 'canvas',
        canvas: appCanvas,
        width: 128,
        height: 128,
        autoStart: false,
        sharedTicker: false,
        backgroundColor: 0x112233,
      });
      app.stage.addChild(new Graphics().rect(8, 8, 32, 32).fill(0xff0000));
      app.render();
      const directTick = app.renderer.tick;
      const directCalls = drawCalls.slice();
      app.destroy(true, { children: true, texture: true, textureSource: true });

      drawCalls.length = 0;
      const stageCanvas = createFakeCanvas(128, 128);
      const clock = createMasterClock({
        scheduler: { requestFrame: () => 1, cancelFrame: () => {}, now: () => 0 },
        autoPauseOnHidden: false,
      });
      const stage = createPixiStageManager({
        clock,
        gsapDriver: { detachTicker: () => {}, attachTicker: () => {}, updateRoot: () => {} },
      });
      await stage.init({
        preference: 'canvas',
        canvas: stageCanvas,
        width: 128,
        height: 128,
        backgroundColor: 0x223344,
      });
      stage.stage.addChild(new Graphics().rect(4, 4, 24, 24).fill(0x00ff00));
      stage.renderNow();
      const stageBackend = stage.rendererBackend();
      const stageInitialized = stage.initialized();
      const stageCalls = drawCalls.slice();
      stage.destroy();
      clock.dispose();

      console.log(JSON.stringify({
        directTick,
        directCalls,
        stageBackend,
        stageInitialized,
        stageCalls,
      }));
    `)

    const result = JSON.parse(stdout.trim()) as {
      directTick: number
      directCalls: string[]
      stageBackend: string
      stageInitialized: boolean
      stageCalls: string[]
    }

    expect(result.directTick).toBeGreaterThanOrEqual(1)
    expect(result.directCalls).toEqual(expect.arrayContaining(['clearRect', 'beginPath', 'rect', 'fill']))
    expect(result.stageInitialized).toBe(true)
    expect(result.stageBackend).toBe('canvas')
    expect(result.stageCalls).toEqual(expect.arrayContaining(['clearRect', 'beginPath', 'rect', 'fill']))
  })
})
