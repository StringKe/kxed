> **kxed 专用发布包**：`kxed-sea-orm-migration` 是为 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架维护的专用发布包（基于上游 [SeaQL/sea-orm](https://github.com/SeaQL/sea-orm) `sea-orm-migration` `2.0.4`，保留上游 MIT OR Apache-2.0 许可与出处）。业务应用请直接使用主包 [`kxed`](https://crates.io/crates/kxed)（[官网](https://kxed.dev) | [源码仓库](https://github.com/StringKe/kxed) | [补丁说明](https://github.com/StringKe/kxed/blob/main/third_party/README.md)）。

---

# SeaORM CLI

Install and Usage: 

```sh
> cargo install sea-orm-cli 
> sea-orm-cli help // or sea
```

Getting Help:

```sh
cargo run -- -h
```

## Running Entity Generator:

```sh
# MySQL (`--database-schema` option is ignored)
cargo run -- generate entity -u mysql://sea:sea@localhost/bakery -o out

# SQLite (`--database-schema` option is ignored)
cargo run -- generate entity -u sqlite://bakery.db -o out

# PostgreSQL
cargo run -- generate entity -u postgres://sea:sea@localhost/bakery -s public -o out
```

## Running Migration:

- Initialize migration directory
    ```sh
    cargo run -- migrate init
    ```
- Apply all pending migrations
    ```sh
    cargo run -- migrate
    ```
    ```sh
    cargo run -- migrate up
    ```
- Apply first 10 pending migrations
    ```sh
    cargo run -- migrate up -n 10
    ```
- Rollback last applied migrations
    ```sh
    cargo run -- migrate down
    ```
- Rollback last 10 applied migrations
    ```sh
    cargo run -- migrate down -n 10
    ```
- Drop all tables from the database, then reapply all migrations
    ```sh
    cargo run -- migrate fresh
    ```
- Rollback all applied migrations, then reapply all migrations
    ```sh
    cargo run -- migrate refresh
    ```
- Rollback all applied migrations
    ```sh
    cargo run -- migrate reset
    ```
- Check the status of all migrations
    ```sh
    cargo run -- migrate status
    ```

