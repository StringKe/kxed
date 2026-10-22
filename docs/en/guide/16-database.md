# Relational database: create, read, update, delete

This page writes a set of note endpoints with SeaORM and SQLite: a table migration, a paginated list, show, create, update and delete, with writes reserved for the editor role.

## Write the code

Create `Cargo.toml` with the SQLite driver, the migration framework, authentication and request body validation features. The `garde` derive expands to `::garde`, so the application depends on it directly, with the version following `[workspace.dependencies]` in the kxed root `Cargo.toml`:

```toml
[package]
name = "guide-database"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["seaorm-sqlite", "seaorm-migration", "auth", "validate"] }
garde = { version = "0.23", features = ["derive"] }
```

Create `config/database.toml`; `SeaOrmPlugin` connects to the business database at its `url`:

```toml
url = "sqlite://notes.sqlite?mode=rwc"
```

Create `config/auth.toml`. Reads are public and writes require a role on the route, so the default authentication policy becomes anonymous:

```toml
default_policy = "anonymous"
```

Create `src/note.rs` with the entity and the table migration:

```rust
use kxed::plugins::seaorm::async_trait;
use kxed::plugins::seaorm::sea_orm::entity::prelude::*;
use kxed::plugins::seaorm::sea_orm::sea_query::Table;
use kxed::plugins::seaorm::sea_orm::{self, DbErr, Schema};
use kxed::plugins::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait, SchemaManager};

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "notes")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub title: String,
    pub body: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

impl kxed::plugins::seaorm::RouteBinding for Entity {}

pub(crate) struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateNotes)]
    }
}

struct CreateNotes;

impl MigrationName for CreateNotes {
    fn name(&self) -> &str {
        "m20261013_000001_create_notes"
    }
}

#[async_trait]
impl MigrationTrait for CreateNotes {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let schema = Schema::new(manager.get_database_backend());
        manager.create_table(schema.create_table_from_entity(Entity)).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(Entity).to_owned()).await
    }
}
```

`use ..::sea_orm::{self, ..}` brings the name `sea_orm` into the module: `DeriveEntityModel` and the other derives expand to `sea_orm::..` paths, and without a direct sea-orm dependency this line is what resolves them; leaving it out fails because `sea_orm` cannot be resolved. The migration name is written by hand in `MigrationName` as `m<date>_<sequence>_<action>`, so the order follows the name. When `garde` differs from the version kxed uses, compilation fails with a garde trait mismatch; use the version in kxed's root `Cargo.toml`.

Create `src/notes.rs` with five handlers:

```rust
use crate::note;
use kxed::http::extract::Valid;
use kxed::plugins::seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, QueryOrder};
use kxed::plugins::seaorm::Found;
use kxed::prelude::*;

#[derive(Serialize)]
pub(crate) struct NoteView {
    id: i64,
    title: String,
    body: String,
}

impl From<note::Model> for NoteView {
    fn from(model: note::Model) -> Self {
        Self { id: model.id, title: model.title, body: model.body }
    }
}

#[derive(Deserialize, garde::Validate)]
pub(crate) struct NoteInput {
    #[garde(length(min = 1, max = 200))]
    title: String,
    #[garde(length(max = 10000))]
    body: String,
}

pub(crate) async fn index(ctx: AppCtx, page: PageQuery) -> Result<Collection<NoteView>, AppErr> {
    let db = ctx.db()?;
    let notes = note::Entity::find().order_by_asc(note::Column::Id);
    Ok(notes.paginate_json(&db, &page).await?.map(NoteView::from))
}

pub(crate) async fn show(Found(current): Found<note::Entity>) -> Json<NoteView> {
    Json(current.into())
}

pub(crate) async fn store(ctx: AppCtx, Valid(Json(input)): Valid<Json<NoteInput>>) -> Result<(StatusCode, Json<NoteView>), AppErr> {
    let db = ctx.db()?;
    let created = note::ActiveModel {
        title: Set(input.title),
        body: Set(input.body),
        ..Default::default()
    }
    .insert(&*db)
    .await?;
    Ok((StatusCode::CREATED, Json(created.into())))
}

pub(crate) async fn update(ctx: AppCtx, Found(current): Found<note::Entity>, Valid(Json(input)): Valid<Json<NoteInput>>) -> Result<Json<NoteView>, AppErr> {
    let mut changes = note::ActiveModel::from(current);
    changes.title = Set(input.title);
    changes.body = Set(input.body);
    let db = ctx.db()?;
    Ok(Json(changes.update(&*db).await?.into()))
}

pub(crate) async fn destroy(ctx: AppCtx, Path(id): Path<i64>) -> Result<StatusCode, AppErr> {
    let db = ctx.db()?;
    let deleted = note::Entity::delete_by_id(id).exec(&*db).await?;
    if deleted.rows_affected == 0 {
        return Err(AppErr::not_found());
    }
    Ok(StatusCode::NO_CONTENT)
}
```

kxed's own entries that take a connection (`paginate_json`, `cursor_json`, the methods generated for tenant entities and `#[kxed::lock_version]`, `audit::soft_delete` and so on) take `&impl AsConnection`, so the `Arc` returned by `ctx.db()?` is passed as `&db`; SeaORM's own `.insert`, `.update`, `.all` and `.exec` are generic over `ConnectionTrait` and need `&*db` to reach the connection.

Create `src/auth.rs` with the login and the role source:

```rust
use kxed::access::{AccessError, Grants, GuardAccess};
use kxed::config::SecretString;
use kxed::identity::Identity;
use kxed::plugins::auth::{AuthError, AuthPrincipal, AuthSessionValidator, LoginOptions, StoredAuthSession};
use kxed::prelude::*;

/// Both demo accounts use the password `correct horse battery`. A real application keeps accounts, Argon2id hashes and roles in the database.
const PASSWORD_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$mJfhhg2fcfZQEdxdBPkEWg$KVeOODDsOGTKIEa8avz/Q0fvdUhm+Yc5+gHIYc1ZpRw";

const ACCOUNTS: [(&str, &str); 2] = [("1", "alice"), ("2", "bob")];

pub(crate) struct Accounts;

impl AuthSessionValidator for Accounts {
    async fn is_valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(ACCOUNTS.iter().any(|(id, _)| *id == session.principal.subject))
    }
}

/// alice is an editor, bob has no role.
pub(crate) struct Roles;

impl GuardAccess for Roles {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        Ok(Grants::roles_only((identity.subject() == "1").then_some("editor"))?)
    }
}

#[derive(Deserialize)]
pub(crate) struct Login {
    name: String,
    password: SecretString,
}

pub(crate) async fn login(ctx: AppCtx, Json(login): Json<Login>) -> Result<String, AppErr> {
    let account = ACCOUNTS.iter().find(|(_, name)| *name == login.name);
    let hash = account.map(|_| PASSWORD_HASH.to_owned());
    let matched = ctx
        .password_verifier()?
        .verify_and_upgrade(login.password, hash)
        .await?
        .is_valid();
    let Some((id, _)) = account.filter(|_| matched) else {
        return Err(AppErr::new(StatusCode::UNAUTHORIZED, "invalid credentials").with_code("invalid_credentials"));
    };
    let issued = ctx
        .auth_sessions()?
        .issue_token(AuthPrincipal::new(*id), LoginOptions::default())
        .await?;
    Ok(issued.token.expose_secret().to_owned())
}
```

`src/main.rs`:

```rust
mod auth;
mod note;
mod notes;

use kxed::plugins::auth::{AuthPlugin, MemoryAuthStore};
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SeaOrmPlugin::new().migrate::<note::Migrator>(MigrationLock::new("notes.migrations")))
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(1024)?, auth::Accounts)
                .with_access(auth::Roles),
        )
        .routes(|router| {
            router
                .route("/login", post(auth::login))
                .route("/notes", get(notes::index))
                .route("/notes/{id}", get(notes::show))
                .group("/admin", |admin| {
                    admin
                        .layer(require_role("editor"))
                        .route("/notes", post(notes::store))
                        .route("/notes/{id}", put(notes::update).delete(notes::destroy));
                });
        })
        .run()
        .await
}
```

`SeaOrmPlugin::migrate` runs `Migrator` before publishing the connection, and a failed migration fails startup. The three write routes in the `/admin` group all pass through `require_role("editor")`; the public read routes do not. Add `notes.sqlite` in the working directory and its `-wal` and `-shm` files to `.gitignore`.

The demo accounts are constants, so `login` only takes `is_valid()`, which drops the new hash a `Rehashed` carries; when accounts live in a table, match `Rehashed` and write it back, see [upgrading hashes at login in the auth README](../../../plugins/auth/README.md#登录时升级哈希).

## Verification

Start from a fresh `notes.sqlite`. First check the three gates of the write endpoints: not signed in, signed in without the editor role, and an invalid request body. Then alice creates three notes:

```bash exec
ALICE=$(curl --fail --silent -H 'content-type: application/json' -d '{"name":"alice","password":"correct horse battery"}' http://127.0.0.1:8080/login)
BOB=$(curl --fail --silent -H 'content-type: application/json' -d '{"name":"bob","password":"correct horse battery"}' http://127.0.0.1:8080/login)
curl --silent --output /dev/null --write-out '%{http_code}\n' -H 'content-type: application/json' -d '{"title":"Plan","body":"Plan the release."}' http://127.0.0.1:8080/admin/notes
curl --silent --output /dev/null --write-out '%{http_code}\n' -H "authorization: Bearer $BOB" -H 'content-type: application/json' -d '{"title":"Plan","body":"Plan the release."}' http://127.0.0.1:8080/admin/notes
curl --silent --output /dev/null --write-out '%{http_code}\n' -H "authorization: Bearer $ALICE" -H 'content-type: application/json' -d '{"title":"","body":""}' http://127.0.0.1:8080/admin/notes
curl --fail --silent -H "authorization: Bearer $ALICE" -H 'content-type: application/json' -d '{"title":"Plan","body":"Plan the release."}' http://127.0.0.1:8080/admin/notes; echo
curl --fail --silent -H "authorization: Bearer $ALICE" -H 'content-type: application/json' -d '{"title":"Build","body":"Build the release."}' http://127.0.0.1:8080/admin/notes; echo
curl --fail --silent -H "authorization: Bearer $ALICE" -H 'content-type: application/json' -d '{"title":"Ship","body":"Ship the release."}' http://127.0.0.1:8080/admin/notes; echo
```

Expected output, in order: not signed in, bob without the editor role, an empty title, then the three new notes:

```text output
401
403
422
{"id":1,"title":"Plan","body":"Plan the release."}
{"id":2,"title":"Build","body":"Build the release."}
{"id":3,"title":"Ship","body":"Ship the release."}
```

Reads need no login: two pages of two notes each, one note shown, and finally a page size out of range:

```bash exec
curl --fail --silent 'http://127.0.0.1:8080/notes?per_page=2'; echo
curl --fail --silent 'http://127.0.0.1:8080/notes?page=2&per_page=2'; echo
curl --fail --silent http://127.0.0.1:8080/notes/2; echo
curl --silent --output /dev/null --write-out '%{http_code}\n' 'http://127.0.0.1:8080/notes?per_page=500'
```

Expected output:

```text output
{"data":[{"id":1,"title":"Plan","body":"Plan the release."},{"id":2,"title":"Build","body":"Build the release."}],"meta":{"page":1,"per_page":2,"total":3,"last_page":2},"links":{"first":"/notes?per_page=2&page=1","last":"/notes?per_page=2&page=2","prev":null,"next":"/notes?per_page=2&page=2"}}
{"data":[{"id":3,"title":"Ship","body":"Ship the release."}],"meta":{"page":2,"per_page":2,"total":3,"last_page":2},"links":{"first":"/notes?per_page=2&page=1","last":"/notes?per_page=2&page=2","prev":"/notes?per_page=2&page=1","next":null}}
{"id":2,"title":"Build","body":"Build the release."}
400
```

Update note 3, delete note 1, then show and delete the same note again:

```bash exec
ALICE=$(curl --fail --silent -H 'content-type: application/json' -d '{"name":"alice","password":"correct horse battery"}' http://127.0.0.1:8080/login)
curl --fail --silent -X PUT -H "authorization: Bearer $ALICE" -H 'content-type: application/json' -d '{"title":"Ship","body":"Ship on Friday."}' http://127.0.0.1:8080/admin/notes/3; echo
curl --silent --output /dev/null --write-out '%{http_code}\n' -X DELETE -H "authorization: Bearer $ALICE" http://127.0.0.1:8080/admin/notes/1
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/notes/1
curl --silent --output /dev/null --write-out '%{http_code}\n' -X DELETE -H "authorization: Bearer $ALICE" http://127.0.0.1:8080/admin/notes/1
```

Expected output:

```text output
{"id":3,"title":"Ship","body":"Ship on Friday."}
204
404
404
```

## Coming from Laravel

| Laravel | kxed |
|---|---|
| Eloquent model | a `DeriveEntityModel` entity, written through `ActiveModel` |
| `Note::paginate(10)`, `cursorPaginate(10)` | take a `PageQuery` or `CursorQuery` parameter and end the `find()` chain with `.paginate_json(&db, &page)` or `.cursor_json(&db, &query, [..])` to get a `Collection` |
| Route model binding `fn show(Note $note)` | write the handler parameter `Found(note): Found<note::Entity>` and `impl RouteBinding for Entity {}` on the entity; `withTrashed()` is `FoundWithTrashed<E>`, and nested routes do not constrain the parent the way `scopeBindings()` does, so check it in the handler |
| `Note::findOrFail($id)` | `find_by_id(id).one(..)` gives an `Option`; return `AppErr::not_found()` on `None` (404 `not_found`, the same response as an object a Policy hides) |
| `$request->validate([...])` | `#[garde(..)]` rules on the request body type, with the parameter written as `Valid<Json<T>>` |
| API Resource | a `#[derive(Serialize)]` struct such as `NoteView` that outputs only the fields meant to be public |
| `Route::prefix('admin')->middleware(..)->group(..)` | `group("/admin", \|admin\| { admin.layer(require_role("editor")) .. })` |
| A global scope on `tenant_id` (such as a `BelongsToTenant` trait) | `#[kxed::tenant]` on the entity (the tenant column defaults to `tenant_id`); read with `Entity::find(&ctx)?`, write with `model.insert(&ctx, &db)`, `update`, `delete`; leaving out the tenant does not compile |
| `upsert` and `insertOrIgnore` on a tenant table | `Entity::insert(&ctx, model)?.on_conflict_update([..], [..])?` and `.on_conflict_do_nothing()`; a conflicting row of another tenant is not written; `on_conflict_do_nothing` ignores only a primary key conflict, and on PostgreSQL and SQLite a conflict on any other unique key is 409. To learn whether the row was skipped, read the 409 of `exec` or the 0 of `exec_without_returning` on PostgreSQL and SQLite; MySQL and TiDB run both conflict clauses but count a skipped row as 1, so there, inside a transaction, read with `find_by_id` first and then `update` or `insert`, see [Isolating data by tenant](#isolating-data-by-tenant) and [conflict outcomes](../../../plugins/seaorm/README.md#冲突结局) |
| `DB::transaction(fn, 3)` | `ctx.transaction(3, \|txn\| async move { .. })`, replayed as a whole on conflict |
| `DB::connection('analytics')` | `ctx.db_of("analytics")?` |
| `SoftDeletes` and columns like `created_by` | `#[kxed::audit]` on the entity, see [Audit columns and soft delete](#audit-columns-and-soft-delete) |
| Optimistic locking (a version column, so concurrent edits do not overwrite each other) | `#[kxed::lock_version]` on the entity and `model.update_checked(&db)` for the update, `model.update_checked(&ctx, &db)` on a tenant entity; a stale version returns 409 `database_version_conflict`; these three rows are in [Transactions, a second database and optimistic locking](#transactions-a-second-database-and-optimistic-locking) |

## Entity and migration

`Model` in `src/note.rs` is one note row. `DeriveEntityModel` generates `Entity`, `Column`, `ActiveModel` and the other types from it, and the create-table statement is derived from it as well. The primary key `id` is an auto-increment integer.

`Migrator` lists every migration, and the serving process runs them at startup under the migration lock `notes.migrations`. How to write migrations, the `migrate` commands, demo data and test data are in [Migrations and demo data](20-migrations.md).

To switch to PostgreSQL or MySQL, replace the feature `seaorm-sqlite` with `seaorm-postgres` or `seaorm-mysql` and `database.url` with the matching connection string; the code stays the same. Those two features need the README [dependency patches](../../../README.md#依赖补丁) copied into `Cargo.toml`, or the build fails; for a multi-process deployment every process connects to the same database, see the [scaling guide](../../SCALING.md).

## CRUD and pagination

A handler takes the connection with `ctx.db()?`, and SeaORM's `DbErr` converts to `AppErr` with `?`: a missing connection is a 503, and the raw database error only goes to the log.

- The `Found<note::Entity>` parameter of show and update fetches the row named by `{id}` in the path, or answers 404 `not_found`, and 400 `invalid_path` when `id` is not an integer; `impl RouteBinding for Entity {}` on the entity allows this binding, while `#[kxed::tenant]` and `#[kxed::audit]` (audit columns and soft delete, see [below](#audit-columns-and-soft-delete)) entities do not write that line because the macro brings a version that only fetches rows of the current tenant and skips soft-deleted rows. A route with several parameters has to name the one holding the key (`const PARAM: Option<&'static str> = Some("note");`, or `#[kxed::tenant(param = "note")]` on a macro entity); without it, or when the named parameter is not in the route, the answer is 500 `invalid_path`; a route with one parameter still uses that parameter, so `/notes/{id}` keeps working after `PARAM` is added. The binding does no authorization: the note fetched by `/teams/{team}/notes/{note}` does not necessarily belong to the team, so check the parent key in the handler or call `ctx.authorize`, see [route model binding](../../../plugins/seaorm/README.md#路由模型绑定). update turns the fetched row into an `ActiveModel` and only writes the columns that were `Set`.
- `destroy` uses the affected row count to tell whether the row existed, so a second delete gets 404.
- The `PageQuery` parameter of `index` reads `?page=&per_page=`; `per_page` defaults to 15 with a ceiling of 100, and out-of-range values are 400 `invalid_page`. `paginate_json` counts the rows under the same conditions, fetches the page and returns a `Collection` of `{data, meta, links}`, and `map` turns entities into `NoteView`. The query must carry its own `order_by`.

Responses use `NoteView` instead of serializing the entity, so an internal column added to the table does not leak into the API. Deep pages on a large table make `OFFSET` slow; change the parameter to `CursorQuery` and end the chain with `.cursor_json_desc(&db, &query, [note::Column::Id])`. It paginates by keyset on the given columns, whose combination must be unique, usually the sort column plus the primary key; see [pagination in the SeaORM plugin](../../../plugins/seaorm/README.md#分页).

## Request body validation

`Valid<Json<NoteInput>>` parses the JSON first and then runs the `#[garde(..)]` rules. When they fail the handler does not run, the response is 422 with `error` set to `validation_failed`, and `fields` lists the failures per field. Every field needs a rule; mark a field that needs no validation with `#[garde(skip)]`.

Query string and path parameter parse failures are 400 `invalid_query` and `invalid_path`; the full table of error forms is in [Returning errors in HTTP routes](02-http.md#returning-errors).

## Protecting writes by role

`require_role("editor")` is a plain tower layer with the same decision as `ctx.require_role("editor").await?` in a handler: no identity is 401, a missing role is 403 `forbidden`, and the request is rejected before its body is parsed. To allow by permission, write `require_permission("note.write")`.

The roles come from `Roles` in `src/auth.rs`: it implements `GuardAccess`, returns `Grants` for an identity, and is registered with `with_access` on `AuthPlugin`. Login, revocation, rate limiting and storing tokens in a shared database are in [Authentication](13-auth.md); `MemoryAuthStore` only suits a single process.

## Isolating data by tenant

When several tenants share the `notes` table, put `#[kxed::tenant]` on the entity (it takes the `tenant_id` column). From then on every query and write on it takes the tenant first: `note::Entity::find(&ctx)?`, `note::Entity::find_by_id(&ctx, id)?`, `model.insert(&ctx, &db)`, `model.update(&ctx, &db)`, `model.delete(&ctx, &db)`; forgetting it does not compile. The tenant comes from `Identity::tenant()` of the signed-in identity, so a `tenant_id` in the request body is overwritten; rows of another tenant are not found, and updating or deleting them is 404.

`note::Entity::insert(&ctx, model)?`, `insert_many` and `update_many` return `TenantInsert`, `TenantInsertMany` and `TenantUpdateMany`, which can only be executed; SeaORM's `on_conflict` cannot follow them. An upsert is written `.on_conflict_update([note::Column::Id], [note::Column::Title])?`, and a conflicting row of another tenant is not rewritten.

On MySQL and TiDB `exec` and `exec_without_returning` cannot tell a write from a skip, and `exec_with_returning` with a conflict clause is 500 `database_backend_unsupported` without sending a statement. To learn whether the row was written, insert without a conflict clause and match the 409, or inside `ctx.transaction(3, |txn| ..)` read the existing row with `note::Entity::find_by_id(&ctx, id)?.one(&txn).await?` first, then call `model.update(&ctx, &txn)` or `model.insert(&ctx, &txn)`. The outcome of each exec method on each backend is in [冲突结局](../../../plugins/seaorm/README.md#冲突结局).

A route group shaped like `/tenants/{tenant}/notes` also takes `tenant_route("tenant")`: a tenant in the path that differs from the identity is 403 `tenant_mismatch`. The list of calls that carry no tenant condition, and the usage inside a Task, are in the [SeaORM plugin](../../../plugins/seaorm/README.md#多租户作用域).

## Audit columns and soft delete

To record who created, changed and deleted each row and when, add `#[kxed::audit]` to the entity: the macro injects `created_at`, `created_by_id`, `created_by_type`, the three matching `updated_*` fields and the three nullable `deleted_*` fields, and `insert` and `update` on the `ActiveModel` fill them with the current actor, overwriting whatever the caller set. The actor is the signed-in identity, the submitter inside a Task, and `system` when there is no identity. To log every change, write `#[kxed::audit(history)]`; see [change history](../../AUDIT.md#变更历史).

`ActiveModel::delete` returns an error; to delete, `audit::soft_delete::<E>(&db, condition)` writes `deleted_*` and updates `updated_*` to the current actor in the same statement, and deleting an already deleted row again keeps the first deleter; `audit::restore` brings the row back and `audit::force_delete` removes it physically. `E::find()` does not filter deleted rows, so read the visible ones with `audit::find_visible::<E>()`. Column types, where the actor comes from and how to purge soft-deleted rows periodically are in [audit columns](../../AUDIT.md); table creation and batch writes are in [audit entities in the SeaORM plugin](../../../plugins/seaorm/README.md#审计实体).

## Transactions, a second database and optimistic locking

`ctx.transaction(3, |txn| async move { .. })` rolls back on a deadlock, a serialization conflict, a lock wait timeout or SQLite BUSY (503 `database_busy`) and replays the whole closure from the start, at most 3 times. The closure is `FnMut`, so clone captured values inside it before moving them into the `async` block: `|txn| { let title = title.clone(); async move { .. } }`. Send messages and call external services after it returns; see [事务与冲突重试](../../../plugins/seaorm/README.md#事务与冲突重试).

A second database, such as a reporting database, goes under `database.connections.<name>`; a handler takes its pool with `ctx.db_of("analytics")?`, and a name that is not configured is 500 `database_connection_missing`. A replayed transaction on it is `ctx.transaction_of("analytics", 3, work)`, the same shape as `ctx.transaction(3, work)` on the default connection; see [具名连接](../../../plugins/seaorm/README.md#具名连接). Configure a read replica as a named connection and set `database.read_connection`, then run read-only queries on `ctx.read_db()?`; see [读写分离](../../../plugins/seaorm/README.md#读写分离).

For concurrent edits of one record, add `#[kxed::lock_version]` and a `lock_version: i64` column to the entity, send the read version along with the form, and update with the generated `model.update_checked(&db)` on submit: a stale version returns 409 `database_version_conflict` and writes nothing, and the client reads the record again and resubmits. When the entity also has `#[kxed::tenant]`, the method is `model.update_checked(&ctx, &db)`; like `insert` and `update`, leaving out the tenant does not compile, and a row of another tenant gets 409 as well. The rules are in [乐观锁](../../../plugins/seaorm/README.md#乐观锁), and the three calls of this section run with tests in the [plugin-stack example](../../../examples/plugin-stack/README.md#审计业务表).

The plugin-stack example depends on each plugin crate directly, so it writes `#[kxed_plugin_seaorm::lock_version]` and `kxed_plugin_seaorm::AppCtxDatabase`; an application that depends only on the facade writes `#[kxed::lock_version]` and `kxed::plugins::seaorm::AppCtxDatabase`, the same implementation.

## Reference

- [Migrations and demo data](20-migrations.md): the `migrate` commands, seeders and test data
- [SeaORM plugin](../../../plugins/seaorm/README.md): connection pool, health probe and business table migrations
- [plugin-stack example](../../../examples/plugin-stack/README.md): CRUD with audit columns and tests
