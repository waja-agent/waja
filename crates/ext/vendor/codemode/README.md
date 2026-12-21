# Embedded interpreter

Waja compiles `bundle.js` into the CLI. Building, using and testing the CLI
require no JavaScript package manager. To regenerate from this directory
with Node 24+ and Bun 1.5.0 run

```sh
npm ci --ignore-scripts --no-audit --no-fund
bun build entry.js --minify --target browser --format iife --outfile bundle.js
cp node_modules/acorn/LICENSE LICENSE-acorn
cp node_modules/psychoscript/LICENSE LICENSE-psychoscript
```

The VM checks its own snapshot build identifier. Test restore and interrupted
jobs before upgrading either dependency. The two dependencies are MIT licensed.
