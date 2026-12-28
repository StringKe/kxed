import { bootstrap } from '#runtime/session/bootstrap'
import { COMPONENT_BUNDLES } from './component-bundles'

if (typeof window !== 'undefined') bootstrap(COMPONENT_BUNDLES)
