use rand::Rng;
use rand::distr::Alphanumeric;
use sqlx::migrate::{MigrateDatabase, Migrator};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{Sqlite, SqlitePool};
use std::path::Path;

use crate::Error;

#[derive(sqlx::FromRow)]
pub struct Invite {
    pub code: String,
    pub party: String,
}

#[derive(sqlx::FromRow)]
pub struct Guest {
    pub code: String,
    pub full_name: String,
    pub attending: Option<i32>,
}

#[derive(Clone)]
pub struct Database {
    pub pool: SqlitePool,
}

impl Database {
    pub async fn new() -> Self {
        const DB_FILE: &str = "/var/lib/horners.db";

        if !Sqlite::database_exists(DB_FILE).await.unwrap() {
            Sqlite::create_database(DB_FILE).await.expect("failed to create database");
            log::info!("created database");
        } else {
            log::info!("database already exists");
        }

        let options = SqliteConnectOptions::new().filename(DB_FILE).foreign_keys(true);
        let pool = SqlitePool::connect_with(options).await.expect("failed to connect to database");

        Migrator::new(Path::new("./migrations"))
            .await
            .unwrap()
            .run(&pool)
            .await
            .expect("failed to run migrations");

        Self { pool }
    }

    /// Gets the "party" (which is essentially the display name) for an invite.
    pub async fn party(&self, code: &str) -> Result<String, Error> {
        sqlx::query_scalar("SELECT party FROM invites WHERE UPPER(code) = $1")
            .bind(code.to_uppercase())
            .fetch_one(&self.pool)
            .await
            .map_err(Error::Database)
    }

    pub async fn create_invite(&self, party: &str) -> Result<(), Error> {
        let code = generate_code();
        sqlx::query("INSERT INTO invites (code, party) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(code)
            .bind(party)
            .execute(&self.pool)
            .await?;

        Ok(())
    }

    pub async fn list_invites(&self) -> Result<Vec<Invite>, Error> {
        let invites = sqlx::query_as("SELECT * FROM invites").fetch_all(&self.pool).await?;

        Ok(invites)
    }

    pub async fn invite(&self, code: &str) -> Result<Option<Invite>, Error> {
        let invite = sqlx::query_as("SELECT * FROM invites WHERE code = $1")
            .bind(code)
            .fetch_optional(&self.pool)
            .await?;

        Ok(invite)
    }

    pub async fn create_guest(&self, code: &str, full_name: &str) -> Result<(), Error> {
        sqlx::query("INSERT INTO guests (code, full_name) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(code)
            .bind(full_name)
            .execute(&self.pool)
            .await?;

        Ok(())
    }

    pub async fn list_guests(&self) -> Result<Vec<Guest>, Error> {
        let guests = sqlx::query_as("SELECT code, full_name, attending FROM guests")
            .fetch_all(&self.pool)
            .await?;

        Ok(guests)
    }

    pub async fn register_email(&self, code: &str, email: &str) -> Result<(), Error> {
        sqlx::query("INSERT INTO emails (code, email) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(code)
            .bind(email)
            .execute(&self.pool)
            .await?;

        Ok(())
    }

    pub async fn list_emails(&self) -> Result<Vec<String>, Error> {
        sqlx::query_scalar("SELECT email FROM emails")
            .fetch_all(&self.pool)
            .await
            .map_err(Error::Database)
    }

    pub async fn list_missing_emails(&self) -> Result<Vec<String>, Error> {
        sqlx::query_scalar(
            r#"
            SELECT party FROM (
                SELECT invites.code, party, COUNT(*) as "count"
                FROM invites
                JOIN emails ON emails.code = invites.code
                GROUP BY invites.code
            )
            WHERE count = 0
            "#,
        )
        .fetch_all(&self.pool)
        .await
        .inspect_err(|error| println!("{error:?}"))
        .map_err(Error::Database)
    }

    pub async fn email_provided(&self, code: &str) -> Result<bool, Error> {
        let email_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM emails WHERE code = $1")
            .bind(code)
            .fetch_one(&self.pool)
            .await?;

        Ok(email_count > 0)
    }
}

/// Generate a randomized 4-character alphanumeric code for invites.
///
/// This scheme provides enough randomization to make collisions and
/// brute-forcing of codes acceptably difficult, while still keeping
/// the codes short enough to be user friendly.
pub fn generate_code() -> String {
    let chars = rand::rng().sample_iter(Alphanumeric).take(4).map(char::from);
    chars.collect::<String>().to_uppercase()
}
