import { bootstrap } from './bootstrap'
import { COMPONENT_BUNDLES } from './bundles/component-bundles'

if (typeof window !== 'undefined') bootstrap(COMPONENT_BUNDLES)
