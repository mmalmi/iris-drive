# Umbrel

This directory contains the Umbrel app template for Iris Drive:

- `docker-compose.yml` runs `idrive-web` (which supervises `idrive daemon`) behind
  Umbrel's `app_proxy` with no host privileges, no host networking, and all durable
  state persisted under `${APP_DATA_DIR}/data`.
- `docker-compose.local.yml` exposes the web UI on `127.0.0.1:38190` for local Docker
  validation outside Umbrel.
- `umbrel-app.yml`, `icon.svg`, and `exports.sh` provide app metadata and the home
  screen status widget.
- `Dockerfile` builds the Svelte control panel (`web/control-panel`), `idrive`, and
  `idrive-web` into a single digest-pinned multi-architecture image.

## Why native backend + lightweight web UI

Umbrel serves apps over plain HTTP (`http://umbrel.local:38190`), where browser
`crypto.subtle` and Service Workers are unavailable. Running the Rust `idrive`
daemon and `iris-drive-app-core` inside the container keeps keys, encryption,
Nostr/FIPS sync, share-link auto-approval, and friend backups running 24/7 on
Umbrel while exposing a fast browser UI that works over plain HTTP on any LAN
device.

## Local validation

From the repository root:

```sh
docker compose -f umbrel/docker-compose.local.yml up --build -d
curl http://127.0.0.1:38190/api/health
curl http://127.0.0.1:38190/api/state
```

Open <http://127.0.0.1:38190> to set up or link the node, browse/upload files,
and manage devices, shares, and backups. Stop the stack with:

```sh
docker compose -f umbrel/docker-compose.local.yml down
```

## Release bundle

Umbrel App Store submissions require a public, digest-pinned multi-architecture
image (`linux/amd64` and `linux/arm64`). Build, push, verify anonymous registry
readback, and render the submission bundle with:

```sh
node scripts/umbrel-release.mjs \
  --push \
  --image-repo ghcr.io/mmalmi/iris-drive-umbrel
```

To render a bundle from an already-published pinned image reference:

```sh
node scripts/umbrel-release.mjs \
  --image-ref ghcr.io/mmalmi/iris-drive-umbrel:v0.1.53@sha256:...
```

The script writes a submission-ready bundle under `dist/umbrel-vX.Y.Z/` without
overwriting an existing bundle.
