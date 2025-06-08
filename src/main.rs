use std::borrow::Cow;
use std::sync::Arc;
use std::{env, fmt};

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::http::StatusCode;
use tower_http::services::ServeDir;

use crate::database::Database;

mod api;
mod database;
mod html;

#[cfg(debug_assertions)]
mod debug;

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

#[derive(thiserror::Error, Debug)]
enum Error {
    #[error("{0}")]
    Custom(Custom),
    #[error(transparent)]
    Render(#[from] askama::Error),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Query(#[from] QueryRejection),
}

impl Error {
    /// Create an error with the given status code and its default message.
    fn status(status: StatusCode) -> Self {
        Self::Custom(Custom {
            status,
            message: None,
        })
    }

    #[expect(unused)]
    /// Create an error with the given status code and message.
    fn custom(status: StatusCode, message: impl Into<Cow<'static, str>>) -> Self {
        Self::Custom(Custom {
            status,
            message: Some(message.into()),
        })
    }

    fn get_status(&self) -> StatusCode {
        match self {
            Self::Custom(error) => error.status,
            Self::Database(sqlx::Error::RowNotFound) => StatusCode::NOT_FOUND,
            Self::Query(_) => StatusCode::BAD_REQUEST,
            Self::Render(_) | Self::Database(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

#[derive(Debug)]
struct Custom {
    status: StatusCode,
    message: Option<Cow<'static, str>>,
}

impl fmt::Display for Custom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.message {
            Some(message) => write!(f, "{message}"),
            None => write!(f, "{}", self.status),
        }
    }
}

async fn init() -> (Router, AppState) {
    let state = AppState::new().await;
    let mut router = Router::new().fallback_service(ServeDir::new("assets"));
    router = router.merge(html::router());
    router = router.nest("/api", api::router(&state));
    (router.with_state(state.clone()), state)
}

#[tokio::main]
async fn main() {
    let filter = env_logger::Env::default().default_filter_or("info");
    env_logger::Builder::from_env(filter).init();

    let port: u16 = match env::var("PORT") {
        Ok(port) => port.parse().unwrap(),
        Err(env::VarError::NotPresent) => 8080,
        Err(error) => panic!("{error}"),
    };

    let (app, _) = init().await;
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port))
        .await
        .unwrap();

    log::info!("the-horners server listening on port: {port}");
    axum::serve(listener, app).await.unwrap();
}
