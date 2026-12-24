# NOTICE

This crate vendors and/or bundles Datastar runtime code.

- Original work: <https://github.com/starfederation/datastar>
- Upstream sync/base: `v1.0.5` (`fb03989a5fbb5584d15198e1a4bac151a848ef08`)
- Copyright: © Star Federation
- License: MIT
- License text: [`LICENSES/datastar-MIT.txt`](LICENSES/datastar-MIT.txt)

`src/router/assets/runtime` contains this code, bundled and minified together with Cheers' own.

The crate also preserves Datastar's vendored license at [`vendor/datastar/LICENSE.md`](vendor/datastar/LICENSE.md).

`vendor/datastar/src` is upstream's `library/src` without `rocket` and the Rocket and aliased bundles.
It keeps upstream's formatting, so that a diff against that tag shows only these changes:

- `engine/signals.ts`, `engine/engine.ts`, `engine/types.ts`, `utils/paths.ts` and the attribute
  plugins address signals by a list of path segments, written `root['segment']`, instead of a dotted
  string, so that a segment can contain any character. `data-signals` and `data-computed` take only
  an object.
- `engine/engine.ts` skips elements that have left the page, and attribute changes already applied,
  when it handles a batch of DOM changes. It also recognizes comments and regex literals in
  expressions.
- `engine/csp.ts` applies the Trusted Types policy to attributes of patched elements and scripts.
- `engine/consts.ts` defines `ALIAS`, which upstream's bundler does.
- `plugins/actions/fetch.ts` aborts an earlier request from the same element rather than to the same
  URL, finishes a request that is answered with a script or whose form is missing or invalid, stops
  blocking a form's own submission after a retry, starts the retry count over for a `GET` stream
  that stayed connected, and reads the `datastar-optional` header.
- `plugins/attributes/on.ts` still runs a delayed event when its element was only moved.
- `plugins/attributes/bind.ts` clears an incomplete entry when its signal is emptied.
- `plugins/watchers/patchElements.ts` reports patches that match nothing, unless they are optional,
  runs each script a patch brings once and none that is already on the page, and updates templates
  in otherwise unchanged elements.
