# Migrations are immutable

The runner ([`crates/db/src/migrate.rs`](../src/migrate.rs)) stores a **checksum of each migration's
whole file** in `ever_now_migrations` and verifies it on every run. Change one byte of a migration a
database has applied and that database refuses the build at boot:

```
MigrationChanged { schema: "core", version: 20260829200000, name: "seed_slot_preset" }
```

That refusal is correct. The recorded history no longer matches the files that claim to have produced
it, and nothing else would notice until a fresh environment built a different schema.

## The trap is a comment

Nobody edits the SQL of an applied migration by accident. A sweep across the repository that renames
a word or corrects a number also touches comments in this directory, and the checksum covers those
too.

- **A number in an applied migration may be out of date.** Leave it. The current value is in the
  code, the constitution or the [rulings](../../../docs/decisions/rulings.md).
- **A wrong schema, or a wrong `COMMENT ON` text?** Write a *new* migration that corrects it.
- **Not applied anywhere yet, including your local database?** Then editing is fine. "Not applied
  yet" is a claim about every environment, so check before you rely on it.

## Checking before you commit

```bash
cargo test -p ever-now-api --test migration_lock
```

[`crates/api/migrations.lock`](../../api/migrations.lock) holds one line for every migration of
every set (`schema version name checksum`), and that test compares the build with it. It fails with
**"an applied migration was edited: add a new migration instead"** when a line's checksum no longer
matches its file, or a line's migration is gone. Restore the file with
`git checkout <commit> -- <file>` rather than trying to make the database, or the lock, accept it.

A new migration adds its line (the command only adds; it refuses to change a line that is there):

```bash
EVER_NOW_WRITE_MIGRATION_LOCK=1 cargo test -p ever-now-api --test migration_lock
```

### Why a lock, when the runner already checks

The runner reports `MigrationChanged` only against a database that ran the file *before* the edit. CI
creates its databases fresh, so an edited migration applies cleanly there, every check is green, and
the first database to refuse it is a deployed one, at boot. The lock fails the pull request instead.

### Migrations whose comments were reworded

Some migrations had `--` comments reworded after they were applied. `REWORDED` in
[`crates/db/src/migrate.rs`](../src/migrate.rs) pins each one: schema, version, the checksum of the
earlier text and the checksum of the text in this directory. A database that recorded the earlier
checksum boots, and any other mismatch is still refused. The same earlier checksum is the fifth field
of the migration's line in the lock.

Only real SQL comments may ever be in that list. Text inside a dollar-quoted body, a string literal
or a `COMMENT ON` statement is part of the statement: Postgres stores it, so rewording it would make
a new database differ from an existing one.

A database first created by a build with the reworded text records the new checksum, so a build from
before the rewording refuses that database. Databases created earlier accept both builds.

### Will this database accept this build?

Compare what the database stores with the lock. Read-only, and worth doing before a promotion:

```bash
psql -At -F' ' -c "SELECT schema_name, version, checksum FROM ever_now_migrations
                    ORDER BY schema_name COLLATE \"C\", version"
grep -v '^#' crates/api/migrations.lock | awk '{print $1, $2, $4; if ($5) print $1, $2, $5}'
```

Every line the database prints must be in the second list. A migration with no line in the first list
is one the build will apply.

## The ledger's hash format

An entry's hash covers `platform_entity` and `rail`
(`20260830150000_ledger_entry_dimensions`). **Changing what the hash covers requires versioned
hashing**: entries record which format hashed them, because a production ledger cannot be restarted.
