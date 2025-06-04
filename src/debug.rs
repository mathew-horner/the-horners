use crate::database::Database;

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
