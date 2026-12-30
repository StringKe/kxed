import { defineConfig } from 'vite-plus'
import type { OxlintOverride } from 'vite-plus/lint'
import { BUNDLES } from './build/bundles.ts'
import { DOT_PARENT_ESCAPE, PARENT_SEGMENT, RELATIVE_LAYER_SOURCE } from './lint/paths.ts'

// 依赖方向：shell -> patterns -> components -> runtime、foundation，sdk 只引用 runtime。
// 规则按导入语句里的字符串匹配；绕过 index.ts 的别名解析不到文件，由类型检查报错。
const deny = (regex: string, message: string) => ({ regex, message })
const layer = (file: string, ...patterns: object[]): OxlintOverride => ({ files: [file], rules: { 'no-restricted-imports': ['error', { patterns }] } })

const ALIAS = deny(PARENT_SEGMENT, '跨目录写 # 别名')
const ABOVE = {
  foundation: deny('^#(runtime|components|patterns|shell|sdk)(/|$)', 'foundation 不引用其他层'),
  runtime: deny('^#(components|patterns|shell|sdk)(/|$)', 'runtime 不引用上层'),
  components: deny('^#(patterns|shell|sdk)(/|$)', '组件不引用上层，也不引用 sdk'),
  patterns: deny('^#(shell|sdk)(/|$)', 'patterns 不引用外壳与 sdk'),
  shell: deny('^#sdk(/|$)', '外壳不引用 sdk'),
  sdk: deny('^#(components|patterns|shell)/', 'sdk 只引用 runtime'),
}

// oxlint 的 regex 不支持前瞻，写了也不报错，只是永远不匹配；例外只能用 group 加 !。
const sibling = (...except: string[]) => ({
  group: ['#components/*', ...except.map((name) => `!#components/${name}`)],
  message: '组件之间不互相引用；确实需要时登记到 COMPONENT_DEPS',
})
const COMPONENT_DEPS: Record<string, string[]> = {
  // 编辑器贴图与上传字段用同一套类型和大小校验。
  'src/components/rich-text/images.ts': ['upload'],
  // 单元格复制与复制按钮用同一套剪贴板写入和反馈。
  'src/components/table/table-grid.ts': ['copy'],
}

// 空值默认写 `??`。下列文件里的 `||` 左边可能是空串、0 或 false，也要取后备值，改成 `??` 会改变行为；按原因登记，整份文件不查这一条。
const FALSY_FALLBACK: Record<string, string[]> = {
  '空的 data-*、id 或字段名按没写处理，取下一个来源或默认值': [
    'src/components/color-picker/color-picker.ts',
    'src/components/countdown/countdown.ts',
    'src/components/date-picker/date-range.ts',
    'src/components/date-picker/temporal-picker.ts',
    'src/components/select/custom-select.ts',
    'src/components/select/select-sync.ts',
    'src/components/table/table-grid-helpers.ts',
    'src/components/table/table-grid-stats.ts',
    'src/components/table/table-row-highlight.ts',
    'src/components/time-display/local-time.ts',
    'src/components/tooltip/tooltip.ts',
    'src/components/transfer/transfer.ts',
    'src/components/upload/upload.ts',
    'src/runtime/behavior/hooks.ts',
    'src/runtime/dom/deferred-fields.ts',
    'src/runtime/dom/dom-tree-patch.ts',
    'src/runtime/dom/field-value.ts',
    'src/runtime/dom/field-write.ts',
    'src/runtime/dom/form-dirty.ts',
    'src/runtime/dom/unsaved-input.ts',
    'src/runtime/island/islands.ts',
    'src/runtime/session/form-draft-select.ts',
    'src/runtime/session/page-restore.ts',
    'src/shell/passkey/passkey-codec.ts',
    'src/shell/sidebar/sidebar.ts',
    'src/shell/tabs-bar/tabs-bar.ts',
    'tests/e2e/fly-ops.test.ts',
    'tests/e2e/fly-settings.test.ts',
    'tests/e2e/interactions.test.ts',
  ],
  '空的 JSON 属性按空数组或空对象解析，JSON.parse 遇空串会抛错': ['src/components/reorder/reorder.ts', 'src/components/select/picker.ts', 'src/runtime/behavior/affordances.ts', 'src/runtime/dom/event-action.ts'],
  空文案换成下一份文案: ['src/components/rich-text/rich-text.ts', 'src/components/upload/upload-status.ts', 'src/runtime/transport/sse-push.ts', 'src/runtime/ui/form-draft-toast.ts', 'src/runtime/ui/notice-text.ts', 'src/shell/passkey/passkey.ts'],
  空的预签名地址用默认端点: ['src/runtime/transport/upload.ts'],
  '浏览器把 platform 报成空串时改看 userAgent': ['src/shell/global-search/global-search.ts'],
  '不是 drop 事件时左边是 false': ['src/components/tree/tree.ts'],
  '重连间隔为 0 时用 100ms，html 为假值时当空串': ['src/runtime/dom/view-patcher.ts'],
  '属性、事件字段与服务端参数为空串时按没给处理': ['src/components/chart/echarts-colors.ts', 'src/components/chart/echarts-driver.ts', 'src/components/chart/heatmap-overlay.ts'],
}

const TESTS = ['**/__tests__/**', 'tests/**']

// 先把 `expect(promise).rejects` 存成变量，触发失败后再 await：断言必须在失败发生前挂上。valid-expect 只认写在一起的 await，这些文件不查它；漏掉的 await 由 vitest 运行时判失败。
const STORED_REJECTS = [
  'src/components/upload/__tests__/upload-retry.test.ts',
  'src/runtime/session/__tests__/command-deadline.test.ts',
  'src/runtime/session/__tests__/navigation-fallback.test.ts',
  'src/runtime/session/__tests__/page-lifecycle.test.ts',
  'src/runtime/session/__tests__/page-recovery.test.ts',
  'src/runtime/session/__tests__/patch-seq-sync.test.ts',
  'src/runtime/session/__tests__/post-recovery.test.ts',
  'src/runtime/session/__tests__/pump-recovery.test.ts',
  'src/runtime/session/__tests__/queued-dirty-snapshots.test.ts',
  'src/runtime/session/__tests__/remount-recovery.test.ts',
  'src/runtime/session/__tests__/remount.test.ts',
  'src/runtime/session/__tests__/sse-inflight-post.test.ts',
  'src/runtime/session/__tests__/ws-busy.test.ts',
  'src/runtime/transport/__tests__/assets.test.ts',
]

export default defineConfig({
  fmt: {
    printWidth: 320,
    semi: false,
    singleQuote: true,
    // src/scripts 里的脚本逐字节复制到 ../assets，格式化会改变下发内容和资源地址里的哈希。
    // Markdown 由 docs-check 管：它要求「不编译」注释紧贴代码围栏，格式化器会在两者之间插空行。
    ignorePatterns: ['src/scripts/**', 'node_modules/**', '**/*.md'],
    // 样式里的属性选择器写双引号，与 Rust 输出的 HTML 属性一致。
    overrides: [{ files: ['**/*.css'], options: { singleQuote: false } }],
  },
  lint: {
    ignorePatterns: ['node_modules/**'],
    // 写了 plugins 会覆盖默认集合，前三个就是默认集合。
    plugins: ['typescript', 'unicorn', 'oxc', 'import', 'vitest'],
    jsPlugins: ['./lint/layers.ts', './lint/classes.ts'],
    // typeCheck 按各目录最近的 tsconfig.json（strict）检查源码、测试、build 与 lint 下的 .ts，需与 typeAware 同时开启。
    options: { typeAware: true, typeCheck: true, denyWarnings: true },
    rules: {
      // 默认忽略类型导入，只由类型构成的循环会漏掉。
      'import/no-cycle': ['error', { ignoreTypes: false }],
      'import/no-duplicates': ['error', { preferInline: true }],
      'typescript/consistent-type-imports': 'error',
      'typescript/explicit-member-accessibility': ['error', { accessibility: 'no-public' }],
      'typescript/no-floating-promises': 'error',
      'typescript/unbound-method': 'error',
      'unicorn/filename-case': 'error',
    },
    // 后一条会整个替换前一条里的同名规则，不会合并：每个文件只受命中的最后一条 no-restricted-imports 约束。
    overrides: [
      // Alpine 调方法时把 this 绑到求值元素的合并作用域，嵌套组件的同名状态会遮住本组件；组件在 init 里记下自己根元素上的 this，后续方法都经它读写。
      { files: ['src/components/**', 'src/patterns/**', 'src/shell/**'], rules: { 'typescript/no-this-alias': 'off' } },
      // 配置文件、构建脚本、lint 插件与源码里的 TypeScript 写法一致。
      {
        files: ['**/*.ts'],
        rules: {
          // String() 接收任意值，这条会把它参数上的断言当成多余；去掉后 no-base-to-string 又报对象会拼成 [object Object]。
          'typescript/no-unnecessary-type-assertion': ['error', { typesToIgnore: ['string | number | boolean', 'number | boolean'] }],
          'typescript/no-unnecessary-type-arguments': 'error',
          'typescript/no-inferrable-types': 'error',
          'typescript/consistent-type-definitions': 'error',
          'typescript/prefer-readonly': 'error',
          'typescript/adjacent-overload-signatures': 'error',
          'typescript/no-unsafe-function-type': 'error',
          'unicorn/prefer-includes': 'error',
          'unicorn/prefer-logical-operator-over-ternary': 'error',
          // nursery 分类的规则只有写在这里才会启用。
          'import/export': 'error',
          'logical-assignment-operators': 'error',
          'no-unneeded-ternary': 'error',
          'prefer-exponentiation-operator': 'error',
          'no-array-constructor': 'error',
          'prefer-rest-params': 'error',
          'prefer-spread': 'error',
          'grouped-accessor-pairs': 'error',
        },
      },
      {
        files: ['src/**/*.ts', 'build/**/*.ts', 'tests/**/*.ts', 'lint/__tests__/**/*.ts'],
        rules: {
          'classes/member-order': 'error',
          'classes/no-private-keyword': 'error',
          'typescript/parameter-properties': 'error',
          'typescript/prefer-nullish-coalescing': 'error',
          'typescript/prefer-optional-chain': 'error',
        },
      },
      { files: Object.values(FALSY_FALLBACK).flat(), rules: { 'typescript/prefer-nullish-coalescing': 'off' } },
      // vitest 插件的 correctness 规则默认全开，这里只写要配置、补开或关闭的。
      {
        files: TESTS,
        rules: {
          'vitest/consistent-test-it': ['error', { fn: 'it' }],
          'vitest/expect-expect': ['error', { assertFunctionNames: ['expect', 'expect*', 'expect*.*'] }],
          // 第二个参数是失败说明。
          'vitest/valid-expect': ['error', { maxArgs: 2 }],
          'typescript/no-explicit-any': 'error',
          'typescript/ban-ts-comment': ['error', { 'ts-expect-error': 'allow-with-description', 'ts-ignore': true, 'ts-nocheck': true }],
          // 取必有的值用 #tests/defined 与 window.element，取不到时报出缺的是什么。
          'typescript/no-non-null-assertion': 'error',
          // 替身的方法与回调里也有断言，由用例触发。
          'vitest/no-standalone-expect': 'off',
          // 同一条用例按参数表逐格核对，有的格子没有对应的断言。
          'vitest/no-conditional-expect': 'off',
          // 有的用例只关心失败与否，错误文案由替身决定。
          'vitest/require-to-throw-message': 'off',
          // 替身的 closest 从自己开始逐级往上找。
          'typescript/no-this-alias': 'off',
        },
      },
      { files: STORED_REJECTS, rules: { 'vitest/valid-expect': 'off' } },
      layer('src/foundation/**/*.ts', ALIAS, ABOVE.foundation),
      layer('src/runtime/**/*.ts', ALIAS, ABOVE.runtime),
      layer('src/components/**/*.ts', ALIAS, ABOVE.components, sibling()),
      layer('src/patterns/**/*.ts', ALIAS, ABOVE.patterns),
      layer('src/shell/**/*.ts', ALIAS, ABOVE.shell),
      layer('src/sdk/**/*.ts', ALIAS, ABOVE.sdk),
      layer('src/entries/**/*.ts', ALIAS),
      ...Object.entries(COMPONENT_DEPS).flatMap(([file, deps]): OxlintOverride[] => [layer(file, ALIAS, ABOVE.components, sibling(...deps)), { files: [file], rules: { 'layers/used-exception': ['error', deps.map((name) => `#components/${name}`)] } }]),
      // entries 没有别名，测试引用它只能写相对路径。
      layer('src/**/__tests__/**', { group: ['../../**', '!../../**/entries/*'], message: '出了被测目录就写 # 别名' }, deny(DOT_PARENT_ESCAPE, '出了被测目录就写 # 别名')),
      layer('tests/**', deny(RELATIVE_LAYER_SOURCE, '引用源码写 # 别名')),
    ],
  },
  // 核心 runtime.js 与按需功能包共用同一套 IIFE 打包规则：不发布独立 SDK、不产出 dts，也不开启 clean 以免删掉同目录 vendor 与 CSS。
  pack: BUNDLES.map(([entry, fileName]) => ({
    entry,
    format: 'iife' as const,
    platform: 'browser' as const,
    target: 'es2022' as const,
    dts: false,
    sourcemap: true,
    minify: true,
    clean: false,
    hash: false,
    // 别名拼错时打包器只警告，并把它当成外部依赖打出坏包。
    failOnWarn: true,
    outDir: '../assets',
    outputOptions: (options) => ({
      ...options,
      comments: false,
      entryFileNames: fileName,
    }),
  })),
  test: {
    include: ['lint/__tests__/**/*.test.ts', 'src/**/__tests__/**/*.test.ts', 'tests/integration/**/*.test.ts'],
    hookTimeout: 60_000,
    maxWorkers: 6,
  },
  run: {
    tasks: {
      // 产物在本包之外，任务缓存不能声明它，每次都重新打包和复制。
      bundle: { command: 'vp pack && node build/copy-static.ts', cache: false },
    },
  },
})
