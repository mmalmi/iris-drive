# syntax=docker/dockerfile:1.7@sha256:a57df69d0ea827fb7266491f2813635de6f17269be881f696fbfdf2d83dda33e

ARG TARGETARCH

FROM --platform=$BUILDPLATFORM node:24-bookworm@sha256:cc20f01f0ea153efb1ec65804424f45637920784bba93874171d228c386fcb5f AS web-builder
WORKDIR /work/web/control-panel

COPY web/control-panel/package.json web/control-panel/pnpm-lock.yaml ./
RUN --mount=type=cache,id=iris-drive-umbrel-pnpm-store,target=/pnpm/store \
    corepack enable \
    && pnpm install --frozen-lockfile --store-dir /pnpm/store

COPY web/control-panel ./
RUN pnpm run build

FROM debian:bookworm-slim@sha256:99c0b25c46d0214d5a2091092e7908907dcaecd6a962cde0ac700acee222b6f3 AS bookworm-index
ADD --checksum=sha256:796f1389bfea13c0ed78f663b765baaff54a508e5483786bd6ece73c5e3e3cbe https://curl.se/ca/cacert-2026-10-20.pem /tmp/idrive-ca.pem
RUN install -D -m 0644 /tmp/idrive-ca.pem /etc/ssl/certs/ca-certificates.crt \
    && rm -f /etc/apt/sources.list /etc/apt/sources.list.d/* \
    && rm -rf /var/lib/apt/lists/* \
    && printf '%s\n' \
      'deb [signed-by=/usr/share/keyrings/debian-archive-keyring.gpg check-valid-until=no] https://snapshot.debian.org/archive/debian/20261027T000000Z bookworm main' \
      'deb [signed-by=/usr/share/keyrings/debian-archive-keyring.gpg check-valid-until=no] https://snapshot.debian.org/archive/debian-security/20261027T000000Z bookworm-security main' \
      > /etc/apt/sources.list \
    && apt-get -o APT::Update::Error-Mode=any -o Acquire::Retries=2 -o Acquire::https::CaInfo=/etc/ssl/certs/ca-certificates.crt update \
    && printf '%s\n' \
      '77737fa4b34f2693e982cc9ee35736816c35a7778fc2d326cc1bbf5b301fe1aa  /var/lib/apt/lists/snapshot.debian.org_archive_debian_20261027T000000Z_dists_bookworm_InRelease' \
      'c04f97133debb797fa029bbc8ffe42fd5c8c039bad32cbb1e69cdbebce349b76  /var/lib/apt/lists/snapshot.debian.org_archive_debian-security_20261027T000000Z_dists_bookworm-security_InRelease' \
      | sha256sum --check --strict \
    && printf '%s\n' \
      'Dir::Etc::sourcelist "/snapshot/etc/apt/sources.list";' \
      'Dir::Etc::sourceparts "-";' \
      'Dir::State::lists "/snapshot/var/lib/apt/lists";' \
      'Acquire::https::CaInfo "/snapshot/etc/ssl/certs/ca-certificates.crt";' > /apt.conf

FROM rust:1.95-bookworm@sha256:6258907abe69656e41cd992e0b705cdcfabcbbe3db374f92ed2d47121282d4a1 AS rust-builder
ARG TARGETPLATFORM
WORKDIR /work

RUN --mount=type=bind,from=bookworm-index,target=/snapshot \
    apt-get -c /snapshot/apt.conf install -y --no-install-recommends \
      clang \
      libclang-dev \
      libdbus-1-dev \
      pkg-config \
    && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates

RUN --mount=type=cache,id=iris-drive-umbrel-cargo-registry-${TARGETPLATFORM},target=/usr/local/cargo/registry \
    --mount=type=cache,id=iris-drive-umbrel-cargo-git-${TARGETPLATFORM},target=/usr/local/cargo/git \
    --mount=type=cache,id=iris-drive-umbrel-cargo-target-${TARGETPLATFORM},target=/work/target \
    cargo build --release --locked -p iris-drive-web \
    && mkdir -p /out \
    && cp /work/target/release/idrive-web /out/idrive-web

FROM --platform=$BUILDPLATFORM debian:bookworm-slim@sha256:99c0b25c46d0214d5a2091092e7908907dcaecd6a962cde0ac700acee222b6f3 AS cashu-amd64
ADD --checksum=sha256:888e99b1334fd16fda83a91cc292c1c083c54bd6fbf2d89ca4e7930555f22d28 \
    https://github.com/mmalmi/hashtree/releases/download/v0.5.31/hashtree-x86_64-unknown-linux-musl.tar.gz /tmp/hashtree.tar.gz

FROM --platform=$BUILDPLATFORM debian:bookworm-slim@sha256:99c0b25c46d0214d5a2091092e7908907dcaecd6a962cde0ac700acee222b6f3 AS cashu-arm64
ADD --checksum=sha256:d72e5b3207516080ded4e7f8740458ab9da4f14d4afd111728858314c0a9998a \
    https://github.com/mmalmi/hashtree/releases/download/v0.5.31/hashtree-aarch64-unknown-linux-musl.tar.gz /tmp/hashtree.tar.gz

FROM cashu-${TARGETARCH} AS cashu-bin
RUN mkdir -p /tmp/unpack /out \
    && tar -xzf /tmp/hashtree.tar.gz -C /tmp/unpack \
    && bin="$(find /tmp/unpack -type f -name htree-cashu | head -n 1)" \
    && test -n "$bin" \
    && install -m 0755 "$bin" /out/htree-cashu \
    && rm -rf /tmp/unpack /tmp/hashtree.tar.gz

FROM debian:bookworm-slim@sha256:99c0b25c46d0214d5a2091092e7908907dcaecd6a962cde0ac700acee222b6f3 AS runtime
LABEL org.opencontainers.image.source="https://github.com/mmalmi/iris-drive" \
      org.opencontainers.image.description="Iris Drive Umbrel app image" \
      org.opencontainers.image.licenses="MIT"

RUN --mount=type=bind,from=bookworm-index,target=/snapshot \
    apt-get -c /snapshot/apt.conf install -y --no-install-recommends \
      ca-certificates \
      libdbus-1-3 \
      procps \
    && rm -rf /var/lib/apt/lists/*

COPY --from=rust-builder /out/idrive-web /usr/local/bin/idrive-web
RUN ln -s /usr/local/bin/idrive-web /usr/local/bin/idrive
COPY --from=cashu-bin /out/htree-cashu /usr/local/bin/htree-cashu
COPY --from=web-builder /work/web/control-panel/dist /usr/share/iris-drive/web

ENV HOME=/data/home \
    XDG_CONFIG_HOME=/data/config \
    IRIS_DRIVE_CONFIG_DIR=/data/config/iris-drive \
    IDRIVE_CLI_PATH=/usr/local/bin/idrive \
    IDRIVE_WEB_STATIC_DIR=/usr/share/iris-drive/web \
    IDRIVE_DEFAULT_DEVICE_LABEL=Umbrel \
    RUST_LOG=info

EXPOSE 38190
VOLUME ["/data"]

ENTRYPOINT ["idrive-web"]
CMD ["--listen", "127.0.0.1:38190", "--data-dir", "/data/config/iris-drive"]
