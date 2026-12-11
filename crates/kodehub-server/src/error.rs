use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use kodehub_runner::RunnerError;
use kodehub_store::StoreError;
use serde_json::json;

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub kind: &'static str,
    pub message: String,
}

impl ApiError {
    pub fn bad_request(m: impl Into<String>) -> Self {
        ApiError {
            status: StatusCode::BAD_REQUEST,
            kind: "invalid",
            message: m.into(),
        }
    }
    pub fn forbidden(m: impl Into<String>) -> Self {
        ApiError {
            status: StatusCode::FORBIDDEN,
            kind: "forbidden",
            message: m.into(),
        }
    }
    pub fn not_found(m: impl Into<String>) -> Self {
        ApiError {
            status: StatusCode::NOT_FOUND,
            kind: "not_found",
            message: m.into(),
        }
    }
    pub fn conflict(m: impl Into<String>) -> Self {
        ApiError {
            status: StatusCode::CONFLICT,
            kind: "conflict",
            message: m.into(),
        }
    }
    /// Something the hub used to do and no longer does.
    pub fn gone(m: impl Into<String>) -> Self {
        ApiError {
            status: StatusCode::GONE,
            kind: "gone",
            message: m.into(),
        }
    }
    /// The refusal of a claim, lock, checkout or submission from a session the Kodehub CLI
    /// did not start (build spec C-28).
    pub fn wrap_required() -> Self {
        ApiError {
            status: StatusCode::FORBIDDEN,
            kind: "cli_wrap_required",
            message: kodehub_store::workflow::WRAP_REFUSAL.into(),
        }
    }
    pub fn internal(m: impl Into<String>) -> Self {
        ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            kind: "internal",
            message: m.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({"error": self.message, "kind": self.kind})),
        )
            .into_response()
    }
}

impl From<StoreError> for ApiError {
    fn from(e: StoreError) -> Self {
        let (status, kind) = match &e {
            StoreError::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
            StoreError::Arango { num: 1202, .. } => (StatusCode::NOT_FOUND, "not_found"),
            // an unknown collection (e.g. a v0.1 name)
            StoreError::Arango { num: 1203, .. } => (StatusCode::NOT_FOUND, "not_found"),
            StoreError::Invalid(_) | StoreError::Seed(_) | StoreError::Graph(_) => {
                (StatusCode::BAD_REQUEST, "invalid")
            }
            // the collection's schema refused the document (ontology, N-2)
            StoreError::Arango { num: 1620, .. } => (StatusCode::BAD_REQUEST, "invalid"),
            StoreError::Immutable(_) => (StatusCode::CONFLICT, "immutable"),
            StoreError::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
            StoreError::Invariant(_) => (StatusCode::CONFLICT, "invariant"),
            StoreError::Arango { num: 1210, .. } => (StatusCode::CONFLICT, "conflict"),
            _ => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
        };
        ApiError {
            status,
            kind,
            message: e.to_string(),
        }
    }
}

impl From<RunnerError> for ApiError {
    fn from(e: RunnerError) -> Self {
        match e {
            RunnerError::Store(s) => s.into(),
            RunnerError::Render(r) => ApiError {
                status: StatusCode::BAD_REQUEST,
                kind: "not_runnable",
                message: r.to_string(),
            },
            RunnerError::Invalid(m) => ApiError::bad_request(m),
            RunnerError::Graph(g) => ApiError::bad_request(g.to_string()),
            other => ApiError::internal(other.to_string()),
        }
    }
}

impl From<kodehub_core::GraphError> for ApiError {
    fn from(e: kodehub_core::GraphError) -> Self {
        ApiError::bad_request(e.to_string())
    }
}

pub type ApiResult<T> = Result<Json<T>, ApiError>;
