# Fastforge Studio Web (`studio-web`)

Standalone static SPA for [Fastforge Studio](https://studio.fastforge.dev), built with Vite, React 19, TanStack Router, and `@dazzlabs/dazzui` (zero Tailwind CSS, zero custom CSS rules).

It connects directly from the browser to a local `fastforge studio` API server via URL fragment bootstrap (`#server=http://127.0.0.1:7391&token=<token>&project=<optionalId>`) or the manual connection screen.

## Local Development

1. Start the local Studio API server from the repository root:

   ```sh
   cargo run -p fastforge_cli -- studio --web-url http://localhost:3000
   ```

2. Start the Vite dev server (default `http://localhost:3000`):

   ```sh
   pnpm studio:dev
   ```

## Scripts

Run from the repository root:

- `pnpm studio:dev` — Start the Vite dev server on port 3000
- `pnpm studio:typecheck` — Type-check `studio-api-client` and `studio-web`
- `pnpm studio:test` — Run Vitest unit tests
- `pnpm studio:build` — Build static SPA output to `apps/studio-web/dist/`
- `pnpm studio:codegen` — Regenerate `packages/studio-api-client` from `crates/studio/openapi.yaml`

## Static Deployment (`studio.fastforge.dev`)

`pnpm studio:build` produces a pure static SPA in `apps/studio-web/dist/`. Deployment to Cloudflare Workers Static Assets (`fastforge-studio` -> `https://studio.fastforge.dev`) is configured in `apps/studio-web/wrangler.jsonc` with `"not_found_handling": "single-page-application"`.

- **Deploy command**: `pnpm --filter studio-web run deploy`
- **Output directory**: `apps/studio-web/dist`
