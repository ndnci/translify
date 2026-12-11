import { defineConfig } from 'tsup';

// The library entries of @ndnci/translify. The translify command itself is the native binary
// that bin/translify.js runs; it is not built here.
// No config cleans dist/: they build in parallel, and the declarations of one would be removed
// by the clean of another. The build script empties dist/ first.
export default defineConfig([
  // Browser-safe country/language data export: `@ndnci/translify/locales`
  {
    entry: { 'locales-entry': 'src/locales-entry.ts' },
    format: ['cjs', 'esm'],
    target: 'es2022',
    platform: 'neutral',
    dts: true,
    sourcemap: false,
    clean: false,
  },
  // Framework-agnostic runtime: `@ndnci/translify/vanilla` and `/runtime`
  {
    entry: { 'runtime-entry': 'src/runtime-entry.ts' },
    format: ['cjs', 'esm'],
    target: 'es2022',
    platform: 'neutral',
    dts: { resolve: ['@ndnci/translify-runtime'] },
    sourcemap: false,
    clean: false,
    noExternal: ['@ndnci/translify-runtime'],
  },
  // React hooks/provider: `@ndnci/translify/react`
  {
    entry: { 'react-entry': 'src/react-entry.ts' },
    format: ['cjs', 'esm'],
    target: 'es2022',
    platform: 'neutral',
    dts: { resolve: ['@ndnci/translify-runtime'] },
    sourcemap: false,
    clean: false,
    treeshake: false,
    external: ['react', 'react/jsx-runtime'],
    noExternal: ['@ndnci/translify-runtime'],
    banner: { js: "'use client';" },
  },
  // Request-isolated server/RSC helpers: `@ndnci/translify/next`
  {
    entry: { 'next-entry': 'src/next-entry.ts' },
    format: ['cjs', 'esm'],
    target: 'es2022',
    platform: 'neutral',
    dts: { resolve: ['@ndnci/translify-runtime'] },
    sourcemap: false,
    clean: false,
    noExternal: ['@ndnci/translify-runtime'],
  },
  // Node/serverless helpers that read .translify/config.yml and the JSON catalogs.
  {
    entry: { 'server-entry': 'src/server-entry.ts' },
    format: ['cjs', 'esm'],
    target: 'node22',
    platform: 'node',
    dts: { resolve: ['@ndnci/translify-runtime'] },
    sourcemap: false,
    clean: false,
    external: ['tinyglobby', 'yaml'],
    noExternal: ['@ndnci/translify-runtime'],
  },
  {
    entry: { 'vue-entry': 'src/vue-entry.ts' },
    format: ['cjs', 'esm'],
    target: 'es2022',
    platform: 'neutral',
    dts: { resolve: ['@ndnci/translify-runtime', '@ndnci/translify-runtime/vue'] },
    sourcemap: false,
    clean: false,
    external: ['vue'],
    noExternal: ['@ndnci/translify-runtime'],
  },
  {
    entry: { 'svelte-entry': 'src/svelte-entry.ts' },
    format: ['cjs', 'esm'],
    target: 'es2022',
    platform: 'neutral',
    dts: { resolve: ['@ndnci/translify-runtime', '@ndnci/translify-runtime/svelte'] },
    sourcemap: false,
    clean: false,
    external: ['svelte'],
    noExternal: ['@ndnci/translify-runtime'],
  },
  {
    entry: { 'angular-entry': 'src/angular-entry.ts' },
    format: ['cjs', 'esm'],
    target: 'es2022',
    platform: 'neutral',
    dts: { resolve: ['@ndnci/translify-runtime', '@ndnci/translify-runtime/angular'] },
    sourcemap: false,
    clean: false,
    external: ['@angular/core'],
    noExternal: ['@ndnci/translify-runtime'],
  },
  {
    entry: { 'solid-entry': 'src/solid-entry.ts' },
    format: ['cjs', 'esm'],
    target: 'es2022',
    platform: 'neutral',
    dts: { resolve: ['@ndnci/translify-runtime', '@ndnci/translify-runtime/solid'] },
    sourcemap: false,
    clean: false,
    external: ['solid-js'],
    noExternal: ['@ndnci/translify-runtime'],
  },
]);
