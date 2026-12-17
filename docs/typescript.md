# JavaScript and TypeScript call resolution

[Native targets](polyglot.md) for `javascript` (`.js`, `.jsx`, `.mjs`, `.cjs`)
and `typescript` (`.ts`, `.tsx`) share a source graph. Bind operations to their
**declarations**, not their import aliases. For example:

```ts
// store.ts
export function load() { return db.query('SELECT * FROM orders'); }

// api.ts
export { load as read } from './store.js';

// app.tsx
import { read as retrieve } from './api';
export function preview() { return <p>{retrieve()}</p>; }
```

`app.tsx::preview` calls `store.ts::load`, so the read of `orders` reaches the
entry point. The re-export alone does not create an operation. Use
`inspect --json` to check the call graph and `conform` to compare it with your target.

The adapter follows relative, literal module paths using the [host import
rules](native-languages.md). It recognizes named, renamed, default and namespace
imports, explicit re-exports, local export lists, and a single `export *` for
non-default names. It also handles top-level `const` bindings of `require`,
including simple object destructuring, and identifier exports through
`exports.name`, `module.exports.name`, `module.exports` and object literals.

This is syntax analysis, not the TypeScript checker or a Node loader. Package
resolution, `tsconfig` aliases, dynamic imports, computed calls, type-only
imports, unresolved exports, cyclic forwarding and competing star re-exports
are not evidence of a unique callable. Such unmodeled calls remain gaps.
Parameter, local, loop and catch bindings (including destructuring) can shadow
imports. These checks are conservative, not full scope analysis.
The adapter does not track mutations of exports, runtime dispatch, or every
CommonJS assignment form. Only callables present in the host inventory can be
resolved; inventory coverage itself is not restricted to exported declarations.
