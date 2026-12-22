# syntax=docker/dockerfile:1.7

FROM node:26-trixie-slim AS web

# The translations are pulled from Ownlate here, so the image carries them and git does not.
# I18N_CACHE_BUST keeps a cached layer from carrying stale translations: change it to pull them again.
ARG ASTRUM_OWNLATE_PROJECT=f1f93c0e-4902-434d-a551-e94ba7e1e304

ENV COREPACK_ENABLE_DOWNLOAD_PROMPT=0 \
    CI=true

RUN npm install --global corepack@0.37.0

WORKDIR /src/web
COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml ./
RUN --mount=type=cache,target=/root/.cache/node/corepack,sharing=locked \
    --mount=type=cache,target=/root/.local/share/pnpm/store,sharing=locked \
    corepack pnpm install --frozen-lockfile
COPY web ./
COPY tools/i18n /src/tools/i18n
ARG I18N_CACHE_BUST=""
RUN I18N_CACHE_BUST="${I18N_CACHE_BUST}" node /src/tools/i18n/i18n.mjs pull \
 && node /src/tools/i18n/i18n.mjs check
RUN --mount=type=cache,target=/root/.cache/node/corepack,sharing=locked \
    corepack pnpm build

FROM rust:1.100.1-trixie AS chef

RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    cargo install cargo-chef --locked --version 0.1.79

WORKDIR /src

FROM chef AS planner

COPY Cargo.toml Cargo.lock ./
COPY crates crates
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS build

ARG CARGO_PROFILE=release

COPY --from=planner /src/recipe.json recipe.json
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    cargo chef cook --profile "${CARGO_PROFILE}" --locked --recipe-path recipe.json --bin astrum --bin astrum-blob-agent

ARG GIT_REVISION=""

COPY Cargo.toml Cargo.lock ./
COPY crates crates

RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    ASTRUM_GIT_REVISION="${GIT_REVISION}" cargo build --profile "${CARGO_PROFILE}" --locked --bin astrum --bin astrum-blob-agent \
 && install -D -m 0755 target/${CARGO_PROFILE}/astrum /out/astrum \
 && install -D -m 0755 target/${CARGO_PROFILE}/astrum-blob-agent /out/astrum-blob-agent

FROM debian:trixie-slim

ARG VERSION=dev
ARG GIT_REVISION=unknown

LABEL org.opencontainers.image.title="Astrum Repository" \
      org.opencontainers.image.description="Artifact repository manager" \
      org.opencontainers.image.vendor="GlobalArt" \
      org.opencontainers.image.source="https://github.com/GlobalArtInc/astrum-repository" \
      org.opencontainers.image.version="${VERSION}" \
      org.opencontainers.image.revision="${GIT_REVISION}"

RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd --system --gid 200 astrum \
 && useradd --system --uid 200 --gid 200 --home-dir /astrum-data --no-create-home --shell /usr/sbin/nologin astrum \
 && mkdir -p /astrum-data /astrum-agent \
 && chown 200:200 /astrum-data /astrum-agent

COPY --from=build /out/astrum /usr/local/bin/astrum
COPY --from=build /out/astrum-blob-agent /usr/local/bin/astrum-blob-agent
COPY --from=web /src/web/dist /usr/share/astrum/web
COPY LICENSE.txt NOTICE.txt /usr/share/doc/astrum/

ENV ASTRUM_DATA_DIR=/astrum-data \
    ASTRUM_LISTEN=0.0.0.0:8081 \
    ASTRUM_WEB_DIR=/usr/share/astrum/web

WORKDIR /astrum-data
USER 200:200
VOLUME /astrum-data
EXPOSE 8081

HEALTHCHECK --interval=30s --timeout=15s --start-period=60s --retries=3 CMD ["astrum", "check"]

ENTRYPOINT ["astrum"]
CMD ["serve"]
