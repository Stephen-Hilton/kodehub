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
| `core-worker` | `kodehub/core-worker:dev` | The worker: it takes build and test work from the hub through the gateway, runs each step in a short-lived Job, and hands artifacts and results back through the API. It holds no database or object-store credential. | Its own Jobs only (ClusterIP, port 9100: the scratch space) |

The stock images (ArangoDB, SeaweedFS) keep their own names; they carry the layer label.
`core-scheduler` is a sixth Kodehub workload next to the five A7 names: it existed before the
core was named and was kept as it is (D-092).
`core-worker` is the seventh: the worker as its own service (build spec C-23, O-4; D-108).

## Started when there is work

These run as Kubernetes Jobs. `core-worker` starts the `build` and `test` Jobs of a test run;
the orchestrator starts the others (Git import and export, transcription, agents). A job is
named after its image family and its role, and carries `kodehub/layer` and `kodehub/role`.

| Image | Role (`kodehub/role`) | Built from |
| --- | --- | --- |
| `kodehub/core-worker:dev` | The base of every worker: Python and the `kodehub-worker` program, which is told its role when it starts (`build`, `test`, `deploy`, `transcribe`, or `serve` for the `core-worker` service). | `core.Dockerfile`, target `core-worker` |
| `kodehub/core-worker-build:dev` | `build`, `import`, `export`: the base plus the Rust and Python toolchains. | `core.Dockerfile`, target `core-worker-build` |
| `kodehub/core-worker-rust:dev` | `test`, for the `rust` test type. | `core-worker-rust.Dockerfile` |
| `kodehub/core-worker-python:dev` | `test`, for the `python` test type. | `core-worker-python.Dockerfile` |
| `kodehub/core-worker-browser:dev` | `test`, for the `browser` test type (Playwright). Built on request: `scripts/k8s.sh images-browser`. | `core-worker-browser.Dockerfile` |
| `kodehub/core-worker-transcribe:dev` | `transcribe`: speech to text. | `core-worker-transcribe.Dockerfile` |
| `kodehub/core-embedder:dev` | The hub's own embedding model (nomic-embed-text v1.5, 768 dimensions, 113 MB) behind llama.cpp's server, to find templates by idea (D-184). Not a generative model. | `core-embedder.Dockerfile` |
| `kodehub/hosted-agent:dev` | One agent in its own container, when Kodehub runs the agents: the `hosted-agent` program, started with its role (`hosted-agent --role <role> --task <id>`; label `kodehub/agent-role`). It is a client of the hub's API and is given no database or storage address. The only image that calls a model. | `hosted-agent.Dockerfile` (binaries from `core.Dockerfile`, target `hosted-bins`) |
| `kodehub/hosted-ops:dev` | Not a job: the hosted layer's own service. It switches the modules a customer chose, sets the budget cap, and reports usage per module, through the hub's API. | `hosted-ops.Dockerfile` (binaries from `core.Dockerfile`, target `hosted-bins`) |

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
    hosted-agent.Dockerfile          the one image of Kodehub's agents
    hosted-ops.Dockerfile            modules, metering, budgets
  k8s/
    core/                            the core layer: what Local applies
    hosted/                          the hosted layer, applied on top of core by Hosted only
  kind/cluster.yaml                  the local Kind cluster and its host ports
```

`deploy/k8s/hosted/` holds the hosted layer: the `hosted-modules` ConfigMap (which modules
Kodehub runs for this customer: `modules` or `bundle`, and optionally `scope` and
`budget_usd`) and the `hosted-ops` Deployment that keeps the hub in step with it. Local
applies none of it. The cluster smoke test applies the directory with `--dry-run=server` to
prove it is valid on top of the core, runs the `hosted-ops` image as a pod, and checks that
Local has deployed none of it. `make fresh-up` applies the directory for real in its
throwaway cluster, with the Secret `hosted-ops` a customer's set-up creates: `hosted-ops`
comes up, switches the hub to the ConfigMap's modules and follows a change of them, and the
files are taken away again (D-139).

## The hosted service layer

Hosted is the same software with other settings (build spec A5, A6).

- **A customer's own cluster in front of a hosted core.** Start its gateway with
  `core-gateway --forward https://<the core's gateway>` (or `KODEHUB_FORWARD_URL`) in place
  of `--orchestrator`. It needs no database and no secret: the core's gateway authenticates
  every call. When the core cannot be reached the caller gets 502 `core_unreachable`.
- **The orchestration agent** runs inside `core-orchestrator`. It signs in with
  `KODEHUB_ORCHESTRATION_TOKEN` (Secret key `orchestration-token`, given to the orchestrator
  and the gateway), looks every `KODEHUB_OPS_SECS` seconds, and may list the namespace's
  pods and delete one to restart it. Its token opens `/api/ops/` only.
- **Modules.** Edit the `hosted-modules` ConfigMap, or run
  `hosted-ops apply --scope <scope> --bundle <bundle>`. `hosted-ops` signs in as the
  operator's account (Secret `hosted-ops`, keys `username` and `password`), an
  administrator of the customer's core.
  `kubectl -n kodehub create secret generic hosted-ops --from-literal=username=… --from-literal=password=…`
  creates it; then `kubectl apply -f deploy/k8s/hosted/`.
- **Compute.** `hosted-ops compute --project <id> --role <role> --level large` (or `--cpu`
  and `--memory`) sets the Kubernetes resources of that role's `hosted-agent` Jobs.
- **A CLI inside the cluster** (build spec C-25) reaches the gateway by its service name and
  signs in with its pod's service-account token; the gateway and the orchestrator verify it
  with the cluster (ClusterRole `kodehub-token-review`). Bind the account to an agent user
  first: `PUT /api/agent-users/{key}/service-account`.
- **Agents.** The hub starts one `hosted-agent` Job per agent step, for the roles the
  customer handed over. The model credential is the customer's, stored encrypted and given
  to that Job for its run.

## The database

The core brings its own ArangoDB server (`arangodb`, above), and the hub's services use it
as `root`. The hub can instead keep its graph in an ArangoDB system that already exists, a
cluster included (D-168). The three services that read the graph (`core-gateway`,
`core-orchestrator`, `core-scheduler`) take:

| Variable | What it is |
| --- | --- |
| `KODEHUB_ARANGO_URL` | The system's address |
| `KODEHUB_ARANGO_USER`, `KODEHUB_ARANGO_PASSWORD` | The one user the hub signs in as. It needs rights on its database only |
| `KODEHUB_DB` | The database (default `kodehub`) |
| `KODEHUB_ARANGO_CA_FILE` | A PEM file with the certificate authority of a system that serves TLS with its own |

Whoever installs the hub creates the database and the user first: a user without rights on
`_system` cannot create a database, and the hub does not need it to. In a cluster the
database must keep everything in one shard (`sharding: single`), with the replication factor
and write concern you want.

## Images from a registry

By default every image is `kodehub/<name>:dev` and is never fetched (`imagePullPolicy: Never`):
`scripts/k8s.sh images` loads them into the Kind node. A cluster whose nodes fetch from a
registry changes three things, in two places.

The jobs (`core-worker` and `core-orchestrator` start them) read the ConfigMap `kodehub-images`.
Each key is optional, and so is the ConfigMap:

| Key | Setting | Default | Meaning |
| --- | --- | --- | --- |
| `prefix` | `KODEHUB_IMAGE_PREFIX` | `kodehub/` | Everything before the image's own name, with its last `/`: `ghcr.io/example/kodehub/`, `registry.example:5000/kodehub/`. |
| `tag` | `KODEHUB_IMAGE_TAG` | `dev` | The tag of every image. |
| `pull-policy` | `KODEHUB_IMAGE_PULL_POLICY` | `Never` | `Never`, `IfNotPresent` or `Always`. Anything else stops the start. |

```sh
kubectl -n kodehub create configmap kodehub-images \
  --from-literal=prefix=ghcr.io/example/kodehub/ --from-literal=tag=1.4.0 \
  --from-literal=pull-policy=IfNotPresent
```

The two services read it when they start, so restart them after a change. One image can
still be named in full with `KODEHUB_BUILD_IMAGE`, `KODEHUB_AGENT_IMAGE`,
`KODEHUB_TRANSCRIBE_IMAGE`, or `KODEHUB_TEST_IMAGE_PREFIX` (the test images).

The services in `k8s/core/` name their image in the manifest. Change them with a Kustomize
overlay, one `images` entry per image and one patch for the pull policy:

```yaml
resources: [core]          # a copy of deploy/k8s/core with a kustomization.yaml listing its files
images:
  - { name: kodehub/core-gateway, newName: ghcr.io/example/kodehub/core-gateway, newTag: 1.4.0 }
  # ... one for each image in "The persistent core"
patches:
  - target: { kind: Deployment, labelSelector: kodehub/layer=core }
    patch: |
      - { op: replace, path: /spec/template/spec/containers/0/imagePullPolicy, value: IfNotPresent }
```

With a moving tag such as `dev`, use `Always`, or the nodes keep the image they fetched first.
For a registry that needs a sign-in, add the pull secret to the namespace's service accounts
(`default` runs the jobs): the jobs name no pull secret themselves. The image names recorded
in a project's container images (`kodehub/core-worker-rust:dev` and the others) are labels
shown to people; the jobs take their image from the settings above.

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

## The worker

`core-worker` runs `kodehub-worker serve`. All it is given is the hub's address
(`KODEHUB_HUB_URL`, the gateway) and its own token (`KODEHUB_WORKER_TOKEN`, the key
`worker-token` of `kodehub-secrets`, which the gateway holds too). It refuses to start when it
finds a database or object-store variable in its environment. The gateway treats that token as
the installation's own worker, `internal/core-worker`, which may call the worker routes
(`/api/worker/…`, `POST /api/test-results`) and nothing else.

For each test run it claims, the worker builds each test bundle in a `build` Job, or fetches
it from the hub by its closure hash when it was built before; uploads what it built; runs the
tests in `test` Jobs; and reports the results. The Jobs read and write the worker's scratch
space (port 9100, a token made anew each time the worker starts, given to each Job in its own
short-lived Secret); they are never given the hub's storage address or token, and never a
model credential. Every result and artifact records the worker, the platform and the closure
hash.

The orchestrator has `KODEHUB_BUILDS=worker`, so it leaves test runs to the worker. Without
that variable (`make dev`, the tests) the hub runs them itself.

A worker outside the cluster is the same program: make an agent user on the External agents
node of the Configuration graph, tick **Worker**, give it a token, and start

```sh
KODEHUB_HUB_URL=https://hub.example.com KODEHUB_WORKER_TOKEN=… kodehub-worker serve
```

### Platforms

Every test result carries the platform it ran on, and a release target passes only with a
passing result from its own platform. A release whose targets are linux and macos is complete
only after a passing result from each.

- This cluster (Kind) runs Linux containers only. `core-worker` here is a Linux worker.
- Windows tests need a Windows node in the cluster, with a worker on it.
- macOS results are reported from outside: a worker or a CI job on a Mac posts them with its
  token (`POST /api/test-results` with `platform` and the results).

A project can name a **required worker** (External agents node). A release is then deployed
beyond the lowest environment only when every test in it has a passing result reported by
that worker.

## Backup and restore

`kodehub backup --to <folder | s3://bucket/prefix> --user <admin>` writes the whole database
and the object store; `kodehub restore --from … --user <admin>` loads a backup into an empty
hub and refuses one that is not empty. The password is read from `KODEHUB_PASSWORD` or
standard input; S3 keys from `KODEHUB_BACKUP_S3_ACCESS_KEY` and `KODEHUB_BACKUP_S3_SECRET_KEY`
(endpoint: `--s3-endpoint`). The hub can also write the same backup on its backup schedule:
choose where on the Backups node of the Configuration graph (a folder on the hub or an
S3-compatible store). Stored credentials stay encrypted in a backup with the hub's
`KODEHUB_SECRET_KEY`; a restored hub needs the same key to use them.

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
On a hub nobody has signed up to, the smoke test's account is the first one and so the system
admin; it still deletes itself, and the hub is left without an account, so the first person
to sign up afterwards is the admin (D-131).

### A second cluster

The cluster's name and host ports are variables, with the values above as defaults:

| Variable | Default | What it is |
| --- | --- | --- |
| `KODEHUB_KIND_CLUSTER` | `kodehub` | The Kind cluster's name |
| `KODEHUB_HUB_PORT` | `17878` | Host port of the gateway (API, MCP, web application) |
| `KODEHUB_ARANGO_HOST_PORT` | `18529` | Host port of ArangoDB |
| `KODEHUB_STORAGE_HOST_PORT` | `19000` | Host port of the storage service |

A cluster with another name keeps its secrets in `.kode/k8s-secrets-<name>.env`, and its
manifests are applied with the web application's origin on its own port. `make fresh-up` uses
this to prove `make up` from nothing: it creates `kodehub-fresh` on ports 27878, 28529 and
29000, runs `make up` against it, checks that the new hub has no account, and deletes the
cluster again (`KEEP=1 make fresh-up` keeps it). The cluster named `kodehub` is not touched
(D-130).
