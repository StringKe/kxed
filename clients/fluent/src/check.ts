import {
  FluentParser,
  FluentSerializer,
  Junk,
  Message,
  Resource,
  Term,
  Visitor,
  lineOffset,
  type VariableReference,
} from '@fluent/syntax'

export interface FluentMessageEntry {
  readonly key: string
  /** 等号右边的 FTL 写法，多行正文已去掉公共缩进。 */
  readonly value: string
  readonly variables: readonly string[]
}

export type FluentProblem =
  | { readonly kind: 'missing' | 'unknown'; readonly locale: string; readonly key: string }
  | {
      readonly kind: 'variables'
      readonly locale: string
      readonly key: string
      readonly expected: readonly string[]
      readonly actual: readonly string[]
    }

class VariableNames extends Visitor {
  readonly names = new Set<string>()

  override visitVariableReference(node: VariableReference): void {
    this.names.add(node.id.name)
  }
}

/** 按出现顺序列出一份 FTL 里的消息；语法错误、重复键、没有正文或带属性的消息抛 `SyntaxError`，而运行时只会跳过它们。 */
export function readMessages(ftl: string): FluentMessageEntry[] {
  const serializer = new FluentSerializer()
  const seen = new Set<string>()
  const messages: FluentMessageEntry[] = []
  for (const entry of new FluentParser().parse(ftl).body) {
    if (entry instanceof Junk) {
      const [first] = entry.annotations
      const line = lineOffset(ftl, first?.span?.start ?? entry.span?.start ?? 0) + 1
      throw new SyntaxError(`line ${line}: ${first?.message ?? 'invalid Fluent syntax'}`)
    }
    if (!(entry instanceof Message || entry instanceof Term)) continue
    const key = entry instanceof Term ? `-${entry.id.name}` : entry.id.name
    if (seen.has(key)) throw new SyntaxError(`\`${key}\` is defined twice`)
    seen.add(key)
    if (entry instanceof Term) continue
    if (!entry.value || entry.attributes.length > 0) {
      throw new SyntaxError(`\`${key}\` must have a value and no attributes`)
    }
    const names = new VariableNames()
    names.visit(entry.value)
    const text = serializer.serialize(new Resource([new Message(entry.id, entry.value)]))
    messages.push({
      key,
      value: text
        .slice(`${key} =`.length)
        .replace(/^[ \n]+/, '')
        .trimEnd()
        .replaceAll('\n    ', '\n'),
      variables: [...names.names].sort(),
    })
  }
  return messages
}

/** 把每种译文和 `reference` 逐键核对，列出缺的键、多出的键和变量不一致的键。没有问题时返回空数组。 */
export function checkTranslations(reference: string, translations: Readonly<Record<string, string>>): FluentProblem[] {
  const expected = readMessages(reference)
  const known = new Set(expected.map(({ key }) => key))
  return Object.entries(translations).flatMap(([locale, ftl]) => {
    const actual = new Map(parseLocaleSource(locale, ftl).map((message) => [message.key, message]))
    const problems: FluentProblem[] = []
    for (const { key, variables } of expected) {
      const translated = actual.get(key)
      if (!translated) problems.push({ kind: 'missing', locale, key })
      else if (translated.variables.join() !== variables.join()) {
        problems.push({ kind: 'variables', locale, key, expected: variables, actual: translated.variables })
      }
    }
    for (const key of actual.keys()) {
      if (!known.has(key)) problems.push({ kind: 'unknown', locale, key })
    }
    return problems
  })
}

function parseLocaleSource(locale: string, ftl: string): FluentMessageEntry[] {
  try {
    return readMessages(ftl)
  } catch (cause) {
    if (cause instanceof SyntaxError) throw new SyntaxError(`${locale}: ${cause.message}`, { cause })
    throw cause
  }
}
