export const DATASTAR_FETCH_EVENT = 'datastar-fetch'
export const DATASTAR_PROP_CHANGE_EVENT = 'datastar-prop-change'
export const DATASTAR_READY_EVENT = 'datastar-ready'
export const DATASTAR_SCOPE_CHILDREN_EVENT = 'datastar-scope-children'
export const DATASTAR_SIGNAL_PATCH_EVENT = 'datastar-signal-patch'
export const DOCUMENT = document
export const HTMLInput = HTMLInputElement
export const MutationObserverClass = MutationObserver
// Cheers: upstream has its bundler define this, to rename the `data-*` attributes. It can't be in
// `utils/text.ts`: that module and `engine/csp.ts` import each other, and SWC then puts it after
// its first use.
export const ALIAS = null as string | null
