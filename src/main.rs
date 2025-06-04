use std::env;
use std::path::Path;
use std::sync::Arc;

use askama::Template;
use axum::extract::rejection::QueryRejection;
use axum::extract::{FromRequestParts, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use rand::Rng;
use rand::distr::Alphanumeric;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::migrate::{MigrateDatabase, Migrator};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{Sqlite, SqlitePool};

/// Global Axum state that is passed to route handlers.
#[derive(Clone)]
struct AppState {
    db: Database,

    /// Shared secret to authenticate API requests for administrative actions
    /// (such as creating invites).
    secret: Option<Arc<String>>,
}

impl AppState {
    async fn new() -> Self {
        let secret = match std::env::var("SECRET") {
            Ok(secret) => Some(Arc::new(secret)),
            Err(std::env::VarError::NotPresent) => None,
            Err(error) => panic!("failed to read SECRET: {error}"),
        };
        Self {
            db: Database::new().await,
            secret,
        }
    }
}

#[derive(Clone)]
struct Database {
    pool: SqlitePool,
}

impl Database {
    async fn new() -> Self {
        const DB_FILE: &str = "/var/lib/horners.db";

        if !Sqlite::database_exists(DB_FILE).await.unwrap() {
            Sqlite::create_database(DB_FILE)
                .await
                .expect("failed to create database");

            log::info!("created database");
        } else {
            log::info!("database already exists");
        }

        let options = SqliteConnectOptions::new()
            .filename(DB_FILE)
            .foreign_keys(true);

        let pool = SqlitePool::connect_with(options)
            .await
            .expect("failed to connect to database");

        Migrator::new(Path::new("./migrations"))
            .await
            .unwrap()
            .run(&pool)
            .await
            .expect("failed to run migrations");

        Self { pool }
    }
}

impl Database {
    /// Gets the "party" (which is essentially the display name) for an invite.
    async fn party(&self, code: &str) -> Result<String, Error> {
        sqlx::query_scalar("SELECT party FROM invites WHERE UPPER(code) = $1")
            .bind(code.to_uppercase())
            .fetch_one(&self.pool)
            .await
            .map_err(Error::Database)
    }

    async fn create_invite(&self, invite: &CreateInvite) -> Result<(), Error> {
        let code = generate_code();
        sqlx::query("INSERT INTO invites (code, party) VALUES ($1, $2)")
            .bind(code)
            .bind(&invite.party)
            .execute(&self.pool)
            .await?;

        Ok(())
    }

    async fn list_invites(&self) -> Result<Vec<Invite>, Error> {
        let invites = sqlx::query_as("SELECT * FROM invites")
            .fetch_all(&self.pool)
            .await?;

        Ok(invites)
    }

    async fn invite(&self, code: &str) -> Result<Option<Invite>, Error> {
        let invite = sqlx::query_as("SELECT * FROM invites WHERE code = $1")
            .bind(code)
            .fetch_optional(&self.pool)
            .await?;

        Ok(invite)
    }

    async fn register_email(&self, code: &str, email: &str) -> Result<(), Error> {
        sqlx::query("INSERT INTO emails (code, email) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(code)
            .bind(email)
            .execute(&self.pool)
            .await?;

        Ok(())
    }
}

/// Generate a randomized 4-character alphanumeric code for invites.
///
/// This scheme provides enough randomization to make collisions and
/// brute-forcing of codes acceptably difficult, while still keeping
/// the codes short enough to be user friendly.
fn generate_code() -> String {
    rand::rng()
        .sample_iter(Alphanumeric)
        .take(4)
        .map(char::from)
        .collect::<String>()
        .to_uppercase()
}

#[derive(thiserror::Error, Debug)]
enum Error {
    #[error("unauthorized")]
    Authorization,
    #[error("not configured")]
    Configuration,
    #[error(transparent)]
    Render(#[from] askama::Error),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Query(#[from] QueryRejection),
}

impl Error {
    fn status(&self) -> StatusCode {
        match self {
            Self::Authorization => StatusCode::UNAUTHORIZED,
            Self::Configuration => StatusCode::NOT_IMPLEMENTED,
            Self::Database(sqlx::Error::RowNotFound) => StatusCode::NOT_FOUND,
            Self::Query(_) => StatusCode::BAD_REQUEST,
            Self::Render(_) | Self::Database(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

/// Returns the error in JSON format; used in API endpoints.
struct JsonError(Error);

impl From<Error> for JsonError {
    fn from(inner: Error) -> Self {
        Self(inner)
    }
}

/// Returns the error in HTML format; used in HTML page router handlers.
struct HtmlError(Error);

impl From<Error> for HtmlError {
    fn from(inner: Error) -> Self {
        Self(inner)
    }
}

#[derive(Template)]
#[template(path = "error.html")]
struct ErrorPage {
    status_code: u16,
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

impl IntoResponse for HtmlError {
    fn into_response(self) -> Response {
        let inner = self.0;
        let status = inner.status();
        let template = ErrorPage {
            status_code: status.as_u16(),
        };
        let Ok(template) = template.render() else {
            return status.into_response();
        };
        (status, Html(template)).into_response()
    }
}

#[derive(Template)]
#[template(path = "home.html")]
struct Home;

async fn home() -> Result<impl IntoResponse, HtmlError> {
    let html = Home.render().map_err(Error::from)?;
    Ok(Html(html))
}

#[derive(Template)]
#[template(path = "save-the-date.html")]
struct SaveTheDate {
    party: String,
    code: String,
}

#[derive(Deserialize)]
struct InviteCodeQuery {
    code: String,
}

async fn save_the_date(
    State(state): State<AppState>,
    request: Request,
) -> Result<impl IntoResponse, HtmlError> {
    let (mut parts, _) = request.into_parts();
    let query = <Query<InviteCodeQuery> as FromRequestParts<AppState>>::from_request_parts(
        &mut parts, &state,
    )
    .await
    .map_err(Error::from)?;

    #[cfg(not(debug_assertions))]
    let party = state.db.party(&query.code).await?;

    #[cfg(debug_assertions)]
    let party = match query.code.as_str() {
        debug::CODE => debug::NAME.to_owned(),
        code => state.db.party(code).await?,
    };

    let template = SaveTheDate {
        party,
        code: query.code.clone(),
    };
    Ok(Html(template.render().map_err(Error::from)?))
}

/// Handler that provides the static CSS file for the site.
async fn style() -> impl IntoResponse {
    #[cfg(not(debug_assertions))]
    let css = include_str!("../assets/style.css");

    #[cfg(debug_assertions)]
    let css = std::fs::read_to_string("assets/style.css").unwrap();

    (StatusCode::OK, [("Content-Type", "text/css")], css)
}

#[derive(Deserialize)]
struct CreateInvite {
    party: String,
}

#[derive(sqlx::FromRow, Serialize)]
struct Invite {
    code: String,
    party: String,
}

async fn create_invite(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(invite): Json<CreateInvite>,
) -> Result<impl IntoResponse, JsonError> {
    authenticate(&state, &headers)?;
    state.db.create_invite(&invite).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_invites(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<Invite>>, JsonError> {
    authenticate(&state, &headers)?;
    let invites = state.db.list_invites().await?;
    Ok(Json(invites))
}

async fn health() -> impl IntoResponse {
    (
        StatusCode::OK,
        [("Content-Type", "application/json")],
        Json(json!({"message":"alive"})),
    )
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

#[cfg(debug_assertions)]
mod debug {
    use super::*;

    /// Code used in debug scenarios to avoid data setup.
    pub const CODE: &str = "0000";

    /// Name used in debug scenarios to avoid data setup.
    pub const NAME: &str = "Joe Smith";

    impl Database {
        pub async fn debug_invite(&self) {
            sqlx::query("INSERT INTO invites (code, party) VALUES ($1, $2) ON CONFLICT DO NOTHING")
                .bind(CODE)
                .bind(NAME)
                .execute(&self.pool)
                .await
                .unwrap();
        }
    }
}

#[tokio::main]
async fn main() {
    env_logger::init();

    let port: u16 = match env::var("PORT") {
        Ok(port) => port.parse().unwrap(),
        Err(env::VarError::NotPresent) => 8080,
        Err(error) => panic!("{error}"),
    };

    let state = AppState::new().await;
    let app = Router::new()
        .route("/", get(home))
        .route("/save-the-date", get(save_the_date))
        .route("/style.css", get(style))
        .route("/api/invites", post(create_invite))
        .route("/api/invites", get(list_invites))
        .route("/api/health", get(health))
        .route("/api/register-email", post(register_email))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port))
        .await
        .unwrap();

    log::info!("the-horners server listening on port: {port}");
    axum::serve(listener, app).await.unwrap();
}
