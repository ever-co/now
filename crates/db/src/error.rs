// SPDX-License-Identifier: Apache-2.0
//! Database-layer errors.

/// Result type for database operations.
pub type DbResult<T> = core::result::Result<T, DbError>;

/// A failure in the database layer.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DbError {
    /// The database rejected the operation.
    #[error("database: {0}")]
    Sql(String),

    /// A migration that has already been applied no longer matches its source.
    ///
    /// The database and the code now disagree about the schema, and every fresh environment will
    /// build something different from the running one. Failing loudly here is the whole point.
    #[error(
        "migration {version} `{name}` in schema `{schema}` changed after it was applied; \
         migrations are immutable — add a new one instead"
    )]
    MigrationChanged {
        /// The owning schema.
        schema: String,
        /// The version that changed.
        version: i64,
        /// Its recorded name.
        name: String,
    },

    /// A migration set's versions are not strictly ascending.
    #[error("migration set for schema `{schema}` has duplicate or out-of-order versions")]
    MigrationOutOfOrder {
        /// The owning schema.
        schema: String,
    },
}

impl DbError {
    /// Wraps a `sqlx` failure.
    pub fn sql(error: impl core::fmt::Display) -> Self {
        Self::Sql(error.to_string())
    }
}
