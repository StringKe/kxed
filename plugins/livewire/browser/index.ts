import { PageSession } from './client/page-session'
import { KxedUiState } from './dom'
import { KxedHooks, uploadPlugin } from './extensions'

const hooks = new KxedHooks()
const session = new PageSession(hooks)
session.start()
session.api.use(uploadPlugin)
new KxedUiState(hooks).start()
