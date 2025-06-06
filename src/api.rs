use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, extract::State};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{AppState, Error, database};

#[cfg(debug_assertions)]
use crate::debug;

pub fn mount(router: Router<AppState>) -> Router<AppState> {
    router
        .route("/api/health", get(health))
        .route("/api/invites", post(create_invite))
        .route("/api/invites", get(list_invites))
        .route("/api/emails", post(register_email))
        .route("/api/emails", get(list_emails))
}

/// Returns the error in JSON format; used in API endpoints.
struct JsonError(Error);

impl From<Error> for JsonError {
    fn from(inner: Error) -> Self {
        Self(inner)
    }
}

impl IntoResponse for JsonError {
    fn into_response(self) -> Response {
        let inner = self.0;
        let message = inner.to_string();
        log::warn!("{message}");
        let status = inner.status();
        (
            status,
            Json(json!({"status_code": status.as_u16(), "message": message})),
        )
            .into_response()
    }
}

async fn health() -> impl IntoResponse {
    (
        StatusCode::OK,
        [("Content-Type", "application/json")],
        Json(json!({"message":"alive"})),
    )
}

#[derive(Deserialize)]
struct CreateInvite {
    party: String,
}

#[derive(Serialize)]
struct Invite {
    code: String,
    party: String,
}

impl From<database::Invite> for Invite {
    fn from(invite: database::Invite) -> Self {
        Self {
            code: invite.code,
            party: invite.party,
        }
    }
}

async fn create_invite(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(invite): Json<CreateInvite>,
) -> Result<impl IntoResponse, JsonError> {
    authenticate(&state, &headers)?;
    state.db.create_invite(&invite.party).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_invites(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<Invite>>, JsonError> {
    authenticate(&state, &headers)?;
    let invites = state.db.list_invites().await?;
    let invites = invites.into_iter().map(Invite::from).collect();
    Ok(Json(invites))
}

#[derive(Debug, Deserialize)]
struct RegisterEmail {
    email: String,
    code: String,
}

/// Endpoint that registers emails for the form on the Save the Date page.
async fn register_email(
    State(state): State<AppState>,
    Form(RegisterEmail { email, code }): Form<RegisterEmail>,
) -> Result<impl IntoResponse, JsonError> {
    #[cfg(not(debug_assertions))]
    let valid_code = state.db.invite(&code).await?.is_some();

    #[cfg(debug_assertions)]
    let valid_code = match code.as_str() {
        debug::CODE => {
            state.db.debug_invite().await;
            true
        }
        code => state.db.invite(&code).await?.is_some(),
    };

    if !valid_code {
        log::warn!("call to register email provided invalid code: {code}");
        return Err(Error::Authorization.into());
    }

    state.db.register_email(&code, &email).await?;
    Ok(Redirect::to(&format!("/save-the-date?code={code}")))
}

async fn list_emails(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, JsonError> {
    authenticate(&state, &headers)?;
    let emails = state.db.list_emails().await?;
    Ok(Json(emails))
}

/// Ensure that the correct shared secret was provided in the request headers.
fn authenticate(state: &AppState, headers: &HeaderMap) -> Result<(), Error> {
    let Some(secret) = &state.secret else {
        return Err(Error::Configuration);
    };
    match headers.get("Authorization").map(|header| header.to_str()) {
        Some(Ok(authorization)) if authorization == format!("Bearer {secret}") => Ok(()),
        _ => Err(Error::Authorization),
    }
}
