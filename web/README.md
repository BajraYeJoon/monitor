# Guardian web (React + Vite)

Phone-sized dashboard for the Rust agent. It talks to Convex only: the browser subscribes to
`dashboard.snapshot`, so the page updates the moment the agent uploads an event or the parent
changes a setting — no polling and no manual refresh.

## Run locally

```bash
cd web
npm install
cp .env.example .env.local        # set VITE_CONVEX_URL to your deployment
npm run dev -- --host             # http://localhost:5173, reachable from your phone
```

The parent key is the value you set on the deployment:

```bash
npx convex env set PARENT_KEY "$(openssl rand -hex 24)"
npx convex env set GUARDIAN_KEY "$(openssl rand -hex 24)"
```

The browser asks for `PARENT_KEY` once and keeps it in `localStorage`. The agent uses
`GUARDIAN_KEY` in its config as `convexKey`.

## Convex functions

The backend lives in `../convex/` and is deployed from the repo root, not from this folder:

```bash
npx convex deploy --yes            # needs CONVEX_DEPLOY_KEY or an interactive login
```

First deploy creates the tables. If you get `This Convex deployment does not have HTTP actions
enabled`, the functions have not been pushed yet.

## Vercel

- Root directory: `web`
- Framework: Vite (build `npm run build`, output `dist`)
- Environment: `VITE_CONVEX_URL=https://<your-deployment>.convex.cloud`

`VITE_*` values are inlined at build time, so changing the deployment URL requires a redeploy.

## Security notes

This is a prototype, not the final auth story:

- The parent key is a shared secret checked inside each Convex function. Use a long random value;
  anyone who has it can read history and change controls.
- `devices.list` is public so the page can show a device picker before the key is entered. It
  exposes only device names/status.
- Put real accounts (Convex Auth) in front of this before it is used for an actual child.
