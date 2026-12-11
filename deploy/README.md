# Deploying Kodehub: the containers and their layers

This is the real container list (build spec A7, P-5 and P-6). Every image and workload Kodehub
builds is named `core-…` or `hosted-…`, and every workload carries the label
`kodehub/layer: core` or `kodehub/layer: hosted`. **Core** is what every offering needs.
**Hosted** is what exists only when Kodehub runs parts for a customer. Local deploys the core
and nothing else.

Two checks in `make check` keep this true:

- `scripts/check-packaging.sh` reads the manifests, the Dockerfiles and every image name in
  the scripts and the code, and fails on a name, label or directory that breaks the rule.
- `scripts/check-layers.sh` fails when a core crate depends on a hosted crate, or a core
  manifest starts a hosted image. Each crate names its layer in its `Cargo.toml`
  (`[package.metadata.kodehub] layer = "core"`).

## The persistent core

These run all the time. `kubectl apply -f deploy/k8s/core/` creates them (in the namespace
`kodehub`); `scripts/k8s.sh deploy` does that in the right order.

| Workload | Image | What it does | Reached from |
| --- | --- | --- | --- |
| `core-gateway` | `kodehub/core-gateway:dev` | The one way in for the API, MCP and the web application. It checks who is calling (session, token, agent permissions) and what they may do, then passes the call on. | Outside the cluster: NodePort 30878, host `127.0.0.1:17878` |
| `core-orchestrator` | `kodehub/core-orchestrator:dev` | The hub: the API behind the gateway, the work queue, releases, deployments, and the only reader and writer of the graph. It serves only calls that came through the gateway. | Inside the cluster only (ClusterIP) |
| `arangodb` | `arangodb:3.12` (stock) | The graph database. | Inside the cluster; host `127.0.0.1:18529` for development and tests |
| `core-storage` | `kodehub/core-storage:dev` | Objects behind an S3-style API: build artifacts, backups, large source bodies. Where it keeps them is a setting (below). | Inside the cluster; host `127.0.0.1:19000` for development and tests |
| `seaweedfs` | `chrislusf/seaweedfs:3.97` (stock) | The object store in the cluster (S3). Only `core-storage` talks to it. | Inside the cluster only |
| `core-web` | `kodehub/core-web:dev` | The web application, as static files. | Through the gateway |
| `core-scheduler` | `kodehub/core-scheduler:dev` | Timers and triggers: it puts work that is due on the queue. Two replicas. | Nothing calls it |

The stock images (ArangoDB, SeaweedFS) keep their own names; they carry the layer label.
`core-scheduler` is a sixth Kodehub workload next to the five A7 names: it existed before the
core was named and was kept as it is (D-092).

## Started when there is work

The orchestrator starts these as Kubernetes Jobs. A job is named after its image family and
its role, and carries `kodehub/layer` and `kodehub/role`.

| Image | Role (`kodehub/role`) | Built from |
| --- | --- | --- |
| `kodehub/core-worker:dev` | The base of every worker: Python and the `kodehub-worker` program, which is told its role when it starts (`build`, `test`, `import`, `export`, `transcribe`, `agent`). Not run on its own. | `core.Dockerfile`, target `core-worker` |
| `kodehub/core-worker-build:dev` | `build`, `import`, `export`: the base plus the Rust and Python toolchains. | `core.Dockerfile`, target `core-worker-build` |
| `kodehub/core-worker-rust:dev` | `test`, for the `rust` test type. | `core-worker-rust.Dockerfile` |
| `kodehub/core-worker-python:dev` | `test`, for the `python` test type. | `core-worker-python.Dockerfile` |
| `kodehub/core-worker-browser:dev` | `test`, for the `browser` test type (Playwright). Built on request: `scripts/k8s.sh images-browser`. | `core-worker-browser.Dockerfile` |
| `kodehub/core-worker-transcribe:dev` | `transcribe`: speech to text. | `core-worker-transcribe.Dockerfile` |
| `kodehub/hosted-agent:dev` | `agent`: one coding agent in its own container, when Kodehub runs the agents. | `hosted-agent.Dockerfile` |

Jobs are named `core-worker-<role>-…` and `hosted-agent-…`. A project can add its own test
container images; those keep the names the project gives them.

## Built for the customer's machine

- `kodehub` (crate `kodehub-cli`): the command line and `kodehub mcp`. A core artefact, built
  by `cargo build --bins` and also placed in `core-orchestrator` and `hosted-agent`.
- `kodehub-worker` (crate `kodehub-worker`): the worker program inside every `core-worker`
  image. A core artefact.

## The files

```
deploy/
  images/
    core.Dockerfile                  one build, one target per core image
    core-worker-*.Dockerfile         the worker base plus what one role needs
    hosted-agent.Dockerfile
  k8s/
    core/                            the core layer: what Local applies
    hosted/                          the hosted layer, applied on top of core by Hosted only
  kind/cluster.yaml                  the local Kind cluster and its host ports
```

`deploy/k8s/hosted/` holds one ConfigMap today, which lists the hosted modules that are on
(none). The hosted workloads arrive with the Hosted offering (plan step S9). The cluster smoke
test applies the directory with `--dry-run=server` to prove it is valid on top of the core,
and checks that Local has deployed none of it.

## Where objects are kept

This is a setting, not a deployment choice: Configuration → Object store in the web
application (the system admin changes it; everyone can see it).

- **This hub's own disk** (the default): the volume of `core-storage`.
- **The object store in this cluster**: SeaweedFS, above.
- **Your own S3 bucket**: an endpoint, a bucket, a region and keys. The secret is stored
  encrypted and is never shown again.

The change takes effect at once, without a restart or a redeploy. Objects already written are
not moved; `core-storage` still reads them from where they are.

Source bodies larger than the project setting `source_inline_max_bytes` (default 262144 bytes)
are kept in the object store; the graph keeps the hash, the size and the location, and every
read of a version gives the body back unchanged (the list of proposals and backups keep the
stored form; see D-094). A body that cannot be fetched, or does not match its hash, fails the
read.

## The secret between the gateway and the orchestrator

`core-gateway` and `core-orchestrator` share one generated secret (`gateway-secret` in the
Kubernetes secret `kodehub-secrets`). The orchestrator refuses any call that does not carry
it, so a caller inside the cluster cannot go around the gateway, with or without a valid
session. Only `GET /health` is answered without it (the cluster's own probes).

## Commands

```sh
scripts/k8s.sh up        # the Kind cluster, secrets, ArangoDB
scripts/k8s.sh images    # build every image above and load it into Kind
scripts/k8s.sh deploy    # apply deploy/k8s/core/ and wait
scripts/k8s.sh smoke     # the gateway, the layers, the object store, an end-to-end run
make up                  # all of the above
```

The smoke test registers a user and a project, and deletes both when it ends (also when it
fails).
