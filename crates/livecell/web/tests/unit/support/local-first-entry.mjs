// 真实 Chrome 用例的本地先行入口：交互层、乐观字段与客户端校验接在受控的假命令通道上，每条发出的命令停在 window.kxedLocal.calls，由用例决定何时回执、失败与重放 morph。
import { BusyState } from '../../../src/dom/busy-state.ts'
import { ClientValidation } from '../../../src/dom/client-validation.ts'
import { KxedFieldStore } from '../../../src/dom/field-store.ts'
import { KxedInteractions } from '../../../src/dom/interactions.ts'
import { OptimisticFields } from '../../../src/dom/optimistic.ts'
import { KxedHooks } from '../../../src/extensions/hooks.ts'

const hooks = new KxedHooks()
const fields = new KxedFieldStore(hooks, () => document.body)
fields.start()
const validation = new ClientValidation()
const optimistic = new OptimisticFields(fields, (path) => validation.changed(path))
const calls = []

const pending = (entry) => new Promise((resolve, reject) => calls.push({ ...entry, resolve, reject }))
const host = {
  currentPage: () => 'page-a',
  navigate: () => new Promise(() => {}),
  call: (target, loading, params, metadata, updates = [], tag) => pending({ target, loading, params, updates, tag }),
  update: (scope, target, value, loading, tag) => pending({ target, value, loading, tag, update: true }),
}
const interactions = new KxedInteractions(host, (keep) => fields.flushStaged(keep), { optimistic, validation })
interactions.start()
optimistic.start(hooks)
validation.start(hooks)

window.kxedLocal = { calls, fields, hooks, busy: new BusyState() }
