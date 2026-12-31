//! HTTP routes. Every operation in doc 04's graph API has a route here; MCP tools map onto
//! these 1:1 via `kodehub_core::tools`.

pub mod agent_tasks;
pub mod agents;
pub mod bugs;
pub mod c4;
pub mod deploy;
pub mod docs;
pub mod graph;
pub mod hub;
pub mod identity;
pub mod model_proxy;
pub mod oauth;
pub mod ontology;
pub mod ops;
pub mod project_init;
pub mod proposals;
pub mod queue;
pub mod repositories;
pub mod requirements;
pub mod runs;
pub mod settings;
pub mod sync;
pub mod templates;
pub mod terminal;
pub mod terminal_pod;
pub mod worker;
pub mod workflow;

use axum::handler::Handler;
use axum::routing::{delete, get, patch, post, put};
use axum::Router;

/// The largest artifact or backup entry one call carries (the gateway allows the same).
const BIG_BODY: usize = 512 * 1024 * 1024;

use crate::AppState;

pub fn api() -> Router<AppState> {
    Router::new()
        .route("/health", get(graph::health))
        // remote MCP behind OAuth 2.1 (spec §13A.2)
        .route(
            "/.well-known/oauth-protected-resource",
            get(oauth::protected_resource),
        )
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(oauth::protected_resource),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(oauth::authorization_server),
        )
        .route("/oauth/register", post(oauth::register))
        .route(
            "/oauth/authorize",
            get(oauth::authorize_page).post(oauth::authorize_submit),
        )
        .route("/oauth/token", post(oauth::token))
        .route("/api/ops/metrics", get(ops::metrics))
        .route("/api/ops/actions", get(ops::actions).post(ops::act))
        .route("/api/ops/status", get(ops::status))
        .route("/mcp", post(oauth::mcp))
        .route("/api/health", get(graph::health))
        // accounts, orgs, projects, agent users, tokens, settings, credentials, audit
        .route("/api/auth/status", get(identity::status))
        .route("/api/auth/register", post(identity::register))
        .route("/api/auth/login", post(identity::login))
        .route("/api/auth/logout", post(identity::logout))
        .route(
            "/api/me",
            get(identity::me)
                .delete(identity::delete_me)
                .patch(identity::patch_me),
        )
        .route("/api/me/password", post(identity::change_password))
        .route("/api/users", get(identity::users).post(identity::add_user))
        .route("/api/users/{user}/disabled", put(identity::set_disabled))
        .route("/api/users/{user}/admin", put(identity::set_admin))
        .route(
            "/api/projects",
            get(identity::list_projects).post(identity::create_project),
        )
        // a new project from a Git repository (D-191)
        .route(
            "/api/projects/from-repository/read",
            post(repositories::read).layer(axum::extract::DefaultBodyLimit::max(BIG_BODY)),
        )
        .route("/api/projects/from-repository", post(repositories::make))
        .route("/api/projects/contexts", get(graph::common_contexts))
        .route(
            "/api/projects/{id}",
            patch(identity::patch_project).delete(identity::delete_project),
        )
        .route("/api/projects/{id}/open", post(identity::open_project))
        // documentation (build spec A11, C6): the project page first
        .route("/api/projects/{id}/document", get(docs::project_document))
        .route(
            "/api/documents",
            get(docs::get)
                .post(docs::create)
                .put(docs::put)
                .delete(docs::retire),
        )
        .route("/api/documents/children", get(docs::children))
        .route("/api/documents/revisions", get(docs::revisions))
        .route("/api/documents/status", get(docs::status))
        .route("/api/documents/render", post(docs::render))
        .route("/api/documents/images", post(docs::upload_image))
        .route("/api/documents/images/{name}", get(docs::image))
        .route("/api/documents/proposals/decide", post(docs::decide))
        .route("/api/documents/refresh", post(docs::refresh))
        .route("/api/projects/{id}/kickoff", post(identity::kickoff))
        .route(
            "/api/projects/{id}/shares",
            get(identity::shares).put(identity::put_share),
        )
        .route(
            "/api/orgs",
            get(identity::list_orgs).post(identity::create_org),
        )
        .route("/api/orgs/{o}/members", get(identity::org_members))
        .route(
            "/api/orgs/{o}/members/{u}",
            put(identity::put_member).delete(identity::delete_member),
        )
        .route(
            "/api/agent-users",
            get(identity::list_agent_users).post(identity::create_agent_user),
        )
        .route(
            "/api/agent-users/{key}/disable",
            post(identity::disable_agent_user),
        )
        .route(
            "/api/tokens",
            get(identity::list_tokens).post(identity::create_token),
        )
        .route("/api/tokens/{id}", delete(identity::revoke_token))
        .route(
            "/api/scopes/{scope}/agent-types/{name}",
            get(queue::agent_layer).put(queue::put_agent_layer),
        )
        .route(
            "/api/scopes/{scope}/settings",
            get(identity::scope_settings),
        )
        .route(
            "/api/scopes/{scope}/settings/{key}",
            put(identity::put_setting).delete(identity::delete_setting),
        )
        .route(
            "/api/credentials",
            get(identity::list_credentials).post(identity::put_credential),
        )
        .route("/api/credentials/{id}", delete(identity::delete_credential))
        .route("/api/audit", get(identity::audit))
        // work queue, schedules, triggers, intents, spend
        .route("/api/work-items", get(queue::list).post(queue::create))
        .route("/api/work-items/{key}", get(queue::get))
        .route("/api/work-items/{key}/cancel", post(queue::cancel))
        .route("/api/queue/stats", get(queue::stats))
        // what an outside agent does (build spec A3.2, A3.3, A3.5, A4.5); the MCP workflow
        // tools map onto these
        .route(
            "/api/agent-sessions",
            get(workflow::sessions).post(workflow::start_session),
        )
        .route(
            "/api/agent-sessions/{key}/heartbeat",
            post(workflow::heartbeat),
        )
        .route("/api/agent-sessions/{key}/signal", post(workflow::signal))
        .route("/api/workflow/intro", get(workflow::intro))
        .route("/api/workflow/next", get(workflow::next_work))
        .route("/api/workflow/claim", post(workflow::claim))
        .route("/api/workflow/intent", post(workflow::declare_intent))
        .route(
            "/api/workflow/locks",
            get(workflow::locks).post(workflow::lock),
        )
        .route("/api/workflow/checkout", post(workflow::checkout))
        .route("/api/workflow/submit", post(workflow::submit))
        .route("/api/workflow/test-results", post(workflow::test_results))
        .route("/api/workflow/flags", post(workflow::flag))
        .route("/api/agent-profiles", get(workflow::profiles))
        .route("/api/agent-profiles/{name}", get(workflow::profile))
        .route(
            "/api/agent-users/{key}/profile",
            put(identity::set_agent_profile),
        )
        .route(
            "/api/agent-users/{key}/service-account",
            put(identity::set_service_account),
        )
        .route(
            "/api/schedules",
            get(queue::schedules).post(queue::create_schedule),
        )
        .route("/api/schedules/replan", post(queue::replan))
        .route(
            "/api/schedules/{key}/enabled",
            post(queue::schedule_enabled),
        )
        .route("/api/test-now", post(queue::test_now))
        .route("/api/intents", get(queue::intents))
        .route("/api/spend", get(queue::spend))
        .route("/api/usage", get(queue::metering))
        .route("/api/work-items/unblock", post(queue::unblock))
        .route("/api/approvals", get(queue::approvals))
        .route("/api/approvals/{key}/decide", post(queue::decide))
        .route("/api/notifications", get(queue::notifications))
        .route(
            "/api/notifications/{key}/read",
            post(queue::read_notification),
        )
        .route("/api/agent-types", get(queue::agent_types))
        .route(
            "/api/git/import",
            post(queue::git_import).layer(axum::extract::DefaultBodyLimit::max(BIG_BODY)),
        )
        .route("/api/git/export", post(queue::git_export))
        // the Git sync, run by the CLI (build spec A4.2 to A4.4)
        .route("/api/sync/plan", get(sync::plan))
        .route(
            "/api/sync/export",
            post(sync::export).layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        .route("/api/sync/record", post(sync::record))
        .route(
            "/api/sync/changes/{work_item}/decision",
            post(sync::decide_change),
        )
        .route(
            "/api/sync/pull",
            post(sync::pull).layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        .route(
            "/api/backups",
            get(queue::backup_status).post(queue::backup),
        )
        .route(
            "/api/transcribe",
            post(queue::transcribe).layer(axum::extract::DefaultBodyLimit::max(26 * 1024 * 1024)),
        )
        .route("/api/projects/restore", post(queue::restore))
        .route("/api/agent-types/{name}", put(queue::put_agent_type))
        .route(
            "/api/agent-types/{name}/prompt",
            get(queue::agent_type_prompt),
        )
        .route("/api/events", get(crate::events::ws_events))
        // the ontology, hubs and inherited properties (build spec A10)
        .route("/api/ontology", get(ontology::get))
        .route("/api/hubs", get(ontology::hubs).post(ontology::create_hub))
        .route("/api/hubs/{key}", patch(ontology::patch_hub))
        .route(
            "/api/hubs/{key}/members",
            get(ontology::hub_members).put(ontology::move_member),
        )
        .route("/api/cluster", get(ontology::cluster))
        .route("/api/cluster/defaults", put(ontology::put_cluster_defaults))
        .route(
            "/api/inherited",
            get(ontology::inherited).put(ontology::put_inherited),
        )
        .route(
            "/api/global/inherited",
            get(ontology::global_inherited).put(ontology::put_global_inherited),
        )
        // generic graph access
        .route("/api/node", get(graph::get_node))
        .route(
            "/api/nodes/{collection}",
            get(graph::list_nodes).post(graph::create_node),
        )
        .route(
            "/api/nodes/{collection}/{key}",
            get(graph::get_node_path).patch(graph::patch_node),
        )
        .route("/api/design/nodes", post(graph::create_design_node))
        .route("/api/design/nodes/expire", post(graph::expire_design_node))
        .route(
            "/api/design/nodes/restore",
            post(graph::restore_design_node),
        )
        .route("/api/design/nodes/delete-check", get(graph::delete_check))
        .route("/api/design/nodes/delete", post(graph::delete_design_node))
        .route("/api/design/nodes/move", post(graph::move_design_node))
        .route(
            "/api/templates",
            get(templates::search).post(templates::save),
        )
        .route("/api/templates/owners", get(templates::owners))
        .route("/api/templates/import", post(templates::import))
        .route("/api/templates/links", get(templates::links))
        .route(
            "/api/templates/links/{key}/version",
            post(templates::relink),
        )
        .route(
            "/api/templates/links/{key}/clone",
            post(templates::link_to_clone),
        )
        .route(
            "/api/templates/links/{key}",
            axum::routing::delete(templates::unlink),
        )
        .route(
            "/api/templates/{key}",
            get(templates::get_one).delete(templates::remove),
        )
        .route("/api/query", post(graph::query_nodes))
        .route("/api/traverse", post(graph::traverse))
        .route(
            "/api/edges/{collection}",
            post(graph::create_edge).delete(graph::delete_edge),
        )
        .route("/api/seed", post(graph::seed))
        .route("/api/invariants", get(graph::invariants))
        // code
        .route("/api/symbols", get(graph::list_symbols))
        .route("/api/symbols/{key}", get(graph::symbol_detail))
        .route("/api/versions/{hash}", get(graph::get_version))
        .route("/api/map", get(graph::map))
        .route("/api/timeline", get(graph::timeline))
        // traceability
        .route("/api/coverage", get(graph::coverage))
        .route("/api/orphans", get(graph::orphans))
        .route("/api/impact/{symbol}", get(graph::impact))
        .route("/api/duplicates", get(graph::duplicates))
        .route("/api/health/nodes", get(graph::node_health))
        // requirements & decisions
        .route("/api/missions", get(requirements::missions))
        .route(
            "/api/philosophy",
            get(c4::get_philosophy).put(c4::put_philosophy),
        )
        .route("/api/cascade", get(c4::cascade))
        .route("/api/requirements-by", get(c4::requirements_by))
        .route("/api/push-down", get(c4::push_down))
        .route("/api/lifecycle", get(c4::lifecycle))
        .route("/api/requirement-counts", get(c4::requirement_counts))
        .route("/api/node-versions", get(c4::versions))
        .route("/api/node-tests", get(c4::node_tests))
        .route(
            "/api/use-cases",
            get(c4::list_use_cases).post(c4::create_use_case),
        )
        .route(
            "/api/use-cases/{key}",
            get(c4::get_use_case).patch(c4::patch_use_case),
        )
        .route("/api/use-cases/{key}/links", post(c4::link_use_case))
        .route("/api/use-cases/{key}/state", post(c4::set_use_case_state))
        .route("/api/test-container-types", get(c4::test_container_types))
        .route(
            "/api/test-container-types/{name}",
            put(c4::put_test_container_type),
        )
        .route(
            "/api/requirements",
            get(requirements::list).post(requirements::create),
        )
        .route(
            "/api/requirements/{key}",
            get(requirements::get).patch(requirements::update),
        )
        .route(
            "/api/requirements/{key}/history",
            get(requirements::history),
        )
        .route(
            "/api/requirements/{key}/edge_cases",
            post(requirements::add_edge_case),
        )
        .route(
            "/api/requirements/{key}/examples",
            post(requirements::add_example),
        )
        .route(
            "/api/decisions",
            get(requirements::list_decisions).post(requirements::create_decision),
        )
        // work items carry their proposals (D-058)
        .route("/api/proposals", get(proposals::list).post(proposals::open))
        .route(
            "/api/work-items/{key}/proposal",
            get(proposals::get).post(proposals::open_on),
        )
        .route("/api/work-items/{key}/proposal/plan", post(proposals::plan))
        .route(
            "/api/work-items/{key}/proposal/approve",
            post(proposals::approve),
        )
        .route(
            "/api/work-items/{key}/proposal/versions",
            post(proposals::propose_version),
        )
        .route(
            "/api/work-items/{key}/proposal/edges",
            post(proposals::propose_edge),
        )
        .route(
            "/api/work-items/{key}/proposal/reviews",
            post(proposals::submit_review),
        )
        .route(
            "/api/work-items/{key}/proposal/transition",
            post(proposals::transition),
        )
        .route("/api/work-items/{key}/proposal/test", post(proposals::test))
        .route(
            "/api/work-items/{key}/proposal/checks",
            get(proposals::checks),
        )
        .route(
            "/api/work-items/{key}/proposal/accept",
            post(proposals::accept),
        )
        .route(
            "/api/work-items/{key}/proposal/reject",
            post(proposals::reject),
        )
        .route("/api/work-items/{key}/proposal/run", post(proposals::run))
        .route(
            "/api/work-items/{key}/proposal/resolve",
            post(proposals::resolve),
        )
        .route(
            "/api/work-items/{key}/proposal/replan",
            post(proposals::replan),
        )
        .route("/api/manual-edit", post(proposals::manual_edit))
        // agents
        .route("/api/agents", get(agents::status))
        .route("/api/chat", get(agents::history).post(agents::chat))
        .route("/api/chat/{key}/apply", post(agents::apply_chat))
        // tests & runs
        .route("/api/bugs", get(bugs::list).post(bugs::report))
        .route("/api/tests/review", post(bugs::review))
        .route("/api/tests/run", post(runs::run_tests))
        .route("/api/tests/results", get(runs::test_results))
        .route("/api/run", post(runs::run_now))
        .route("/api/runs", get(runs::list_runs))
        // releases are project-level snapshots; deployments carry them into environments
        .route(
            "/api/releases",
            get(deploy::list_releases).post(deploy::create_release),
        )
        .route("/api/releases/bisect", post(deploy::bisect))
        .route(
            "/api/releases/{key}",
            get(deploy::get_release).patch(deploy::patch_release),
        )
        .route("/api/releases/{key}/verify", get(deploy::verify_release))
        .route(
            "/api/releases/{key}/download",
            get(deploy::download_release),
        )
        .route(
            "/api/releases/{key}/contents",
            get(deploy::release_contents),
        )
        .route("/api/deployers/{key}", put(deploy::put_deployer))
        .route("/api/releases/{key}/source", get(deploy::release_source))
        .route("/api/releases/{key}/freeze", post(deploy::freeze_release))
        .route("/api/releases/{key}/approve", post(deploy::approve_release))
        .route("/api/releases/{key}/current", post(deploy::make_current))
        .route("/api/releases/{key}/hotfix", post(deploy::hotfix))
        .route("/api/releases/{key}/trace", get(deploy::trace))
        .route("/api/releases/{a}/diff/{b}", get(deploy::diff))
        .route(
            "/api/build-targets",
            get(deploy::get_build_targets).put(deploy::put_build_targets),
        )
        .route("/api/environments", get(deploy::environments))
        .route("/api/environments/{env}/rollback", post(deploy::rollback))
        .route(
            "/api/deployments",
            get(deploy::list_deployments).post(deploy::deploy),
        )
        .route("/api/deployments/{key}", get(deploy::get_deployment))
        .route("/api/deployments/{key}/approve", post(deploy::approve))
        .route("/api/deployments/{key}/retry", post(deploy::retry))
        .route("/api/deployments/{key}/take", post(deploy::take))
        .route("/api/deployments/{key}/report", post(deploy::report))
        .route("/api/deployments/{key}/cancel", post(deploy::cancel))
        .route(
            "/api/environments/{env}/scripts",
            post(deploy::propose_script),
        )
        .route(
            "/api/environments/{env}/scripts/{step}",
            axum::routing::delete(deploy::discard_script),
        )
        // whole-hub backup and restore (H-30): the administrator, through the API
        .route("/api/hub/dump", get(hub::dump_listing))
        .route(
            "/api/hub/dump/collections/{name}",
            get(hub::dump_collection),
        )
        .route("/api/hub/dump/object", get(hub::dump_object))
        .route("/api/hub/backup", post(hub::backup_now))
        .route("/api/hub/restore", post(hub::restore_begin))
        .route(
            "/api/hub/restore/{id}/entries",
            put(hub::restore_entry.layer(axum::extract::DefaultBodyLimit::max(BIG_BODY))),
        )
        .route("/api/hub/restore/{id}/apply", post(hub::restore_apply))
        // rollback, flag and retest (H-19, H-20); agent guardrails (H-23)
        .route("/api/rollbacks", get(hub::rollbacks).post(hub::rollback))
        .route("/api/guardrails", get(hub::guardrails))
        .route("/api/guardrails/resume", post(hub::resume_agent))
        // early negotiation over a locked node (H-11 to H-13)
        .route(
            "/api/workflow/negotiations",
            get(hub::negotiations).post(hub::open_negotiation),
        )
        .route("/api/workflow/negotiations/{key}", get(hub::negotiation))
        .route(
            "/api/workflow/negotiations/{key}/respond",
            post(hub::respond),
        )
        .route("/api/agent-users/{key}/worker", put(identity::set_worker))
        // workers: build and test work through the API only (O-4, O-7, O-8)
        .route("/api/worker/claim", post(worker::claim))
        .route(
            "/api/worker/artifacts/{hash}",
            get(worker::get_artifact)
                .put(worker::put_artifact.layer(axum::extract::DefaultBodyLimit::max(BIG_BODY))),
        )
        .route("/api/worker/heartbeat", post(worker::heartbeat))
        .route("/api/worker/complete", post(worker::complete))
        .route("/api/worker/fail", post(worker::fail))
        .route("/api/test-results", post(worker::external_results))
        // Kodehub's own agents take their task and answer it through the API (F-2)
        .route("/api/agent-tasks/{id}", get(agent_tasks::take))
        .route(
            "/api/agent-tasks/{id}/result",
            post(agent_tasks::answer.layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024))),
        )
        // embedded terminal
        .route("/api/terminal", get(terminal::ws))
        .route("/api/terminal/mcp-command", get(terminal::mcp_command))
        .route("/api/terminal/model-key", get(terminal::model_key))
        // settings
        .route("/api/settings", get(settings::get).put(settings::put))
        .route("/api/settings/agents", patch(settings::patch_agents))
        .route(
            "/api/object-store",
            get(settings::object_store).put(settings::put_object_store),
        )
}
