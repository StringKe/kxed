import { definePlugin, defineRule } from 'vite-plus/lint/plugins'

// no-restricted-imports 只管没登记的引用，登记了却不再使用的例外由这条规则报告。
const usedException = defineRule({
  meta: { schema: false, messages: { stale: '例外清单里的 {{name}} 没有被这个文件引用，删掉这条登记' } },
  create(context) {
    const unused = new Set(context.options[0])
    const seen = (node) => node.source && unused.delete(node.source.value)
    return {
      ImportDeclaration: seen,
      ExportNamedDeclaration: seen,
      'Program:exit'(node) {
        for (const name of unused) context.report({ node, messageId: 'stale', data: { name } })
      },
    }
  },
})

export default definePlugin({ meta: { name: 'layers' }, rules: { 'used-exception': usedException } })
