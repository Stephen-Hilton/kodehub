# syntax=docker/dockerfile:1.7
# The core images (build spec A7), one build stage and one target per image:
#
#   core-gateway       the single entry point: API and MCP, authentication and authorization
#   core-orchestrator  the API behind the gateway, the work queue, coordination
#   core-storage       the object storage service
#   core-web           the admin web application (static files)
#   core-scheduler     the test scheduler
#   core-worker        the one small base image of every ephemeral container; the role is the
#                      command's argument (`kodehub-worker <role>`)
#   core-worker-build  core-worker plus the toolchains: the build role
#
# Build one with `docker build -f deploy/images/core.Dockerfile --target <name> .`
# (scripts/k8s.sh images builds them all). The names, and which workload runs which image, are
# listed in deploy/README.md.
FROM rust:1-bullseye AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/cargo-target \
    CARGO_TARGET_DIR=/cargo-target cargo build --release --bins --locked \
 && mkdir -p /out \
 && for b in kodehub-server core-gateway core-web kodehub kodehub-storage kodehub-scheduler kodehub-worker hosted-agent hosted-ops; do \
      cp /cargo-target/release/$b /out/; done

# ---- what the hosted images take from this build (deploy/images/hosted-*.Dockerfile). No
# core image copies from here: the hub's images hold no program that calls a model.
FROM scratch AS hosted-bins
COPY --from=build /out/hosted-agent /out/hosted-ops /out/kodehub /

FROM rust:1-bullseye AS toolchain

# ---- the persistent services that need nothing but their binary
FROM debian:trixie-slim AS service
RUN useradd -m -u 10001 kodehub && mkdir -p /data && chown kodehub /data
USER kodehub
WORKDIR /data

FROM service AS core-gateway
COPY --from=build /out/core-gateway /usr/local/bin/
ENV KODEHUB_GATEWAY_BIND=0.0.0.0:7878
EXPOSE 7878
CMD ["core-gateway"]

FROM service AS core-storage
COPY --from=build /out/kodehub-storage /usr/local/bin/
EXPOSE 9000
CMD ["kodehub-storage"]

FROM service AS core-scheduler
COPY --from=build /out/kodehub-scheduler /usr/local/bin/
EXPOSE 8080
CMD ["kodehub-scheduler"]

FROM service AS core-web
COPY --from=build /out/core-web /usr/local/bin/
COPY app/dist /app/dist
ENV KODEHUB_STATIC_DIR=/app/dist KODEHUB_WEB_BIND=0.0.0.0:8080
EXPOSE 8080
CMD ["core-web"]

# ---- the ephemeral side: one small base image, started with a role (spec §5.4.1, A7).
# A small Debian userland with a shell, Python and the kodehub-worker entrypoint. Rust test
# bundles need nothing more (they carry their compiled binary); Python bundles carry their
# package and vendored dependencies, so the interpreter here is the only Python they need.
FROM python:3.12-slim AS core-worker
COPY --from=build /out/kodehub-worker /usr/local/bin/kodehub-worker
RUN useradd -m -u 10001 kodehub
USER kodehub
WORKDIR /work
ENV KODEHUB_HOME=/work/kode
ENTRYPOINT []

# the build role: a C toolchain, Rust, uv and git for building user code (Rust crates, PyO3
# extensions; git is there for dependencies fetched from Git, and to read a repository once
# for a new project, D-191). The Git sync is run by the CLI on the customer's side (D-116)
FROM core-worker AS core-worker-build
USER root
RUN apt-get update \
 && apt-get install -y --no-install-recommends gcc libc6-dev git ca-certificates curl \
 && rm -rf /var/lib/apt/lists/* \
 && pip install --no-cache-dir uv==0.8.17
COPY --from=toolchain /usr/local/cargo /usr/local/cargo
COPY --from=toolchain /usr/local/rustup /usr/local/rustup
ENV CARGO_HOME=/usr/local/cargo RUSTUP_HOME=/usr/local/rustup PATH=/usr/local/cargo/bin:$PATH
USER kodehub

# ---- the orchestrator: the same toolchains (it renders and checks code), the server, the CLI
# (the agents' MCP server), the example project, prompts and recordings
FROM core-worker-build AS core-orchestrator
USER root
COPY --from=build /out/kodehub-server /out/kodehub /usr/local/bin/
COPY examples /app/examples
COPY crates/kodehub-agents/prompts /app/prompts
COPY crates/kodehub-agents/recordings /app/recordings
COPY scripts /app/scripts
RUN mkdir -p /data && chown kodehub /data
USER kodehub
ENV KODEHUB_HOME=/data/kode KODEHUB_BIND=0.0.0.0:7878
WORKDIR /data
EXPOSE 7878
CMD ["kodehub-server"]
