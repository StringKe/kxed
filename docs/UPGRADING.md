# 升级指南

本文列出 0.1.0 发布前的破坏性变化与迁移步骤，小节按引入时间追加，下表按主题索引。每个小节给出引入它的提交、受影响的写法、改法与在应用仓库里定位旧写法的 `rg` 搜索式。[CHANGELOG](../CHANGELOG.md) 的「破坏性变化」逐条链接到这里的小节，小节标题即锚点，不随版本改名。

仓库不打版本 tag，应用按 rev 固定依赖。每个小节第一段的「引入提交」列出带来这些变化的提交与日期：在本仓库的克隆里运行 `git merge-base --is-ancestor <提交> <应用固定的 rev>`，返回 0 表示该提交已经包含在这个 rev 里。升级时只需处理列出的提交里至少有一个不在旧 rev 里的小节，`cargo xtask upgrading --since <应用固定的 rev>` 按这条规则一次列出它们，已并入别的小节的列在它并入的小节之下。

搜索式在应用仓库根目录运行，`-g '*.rs'` 只查 Rust 源码，`-g '*.toml'` 查 Cargo 与配置文件，部署清单按需加 `-g '*.yaml' -g '*.env'`。

下表按主题列出全部小节，`docs-check` 要求每个小节都在表里：

| 主题 | 小节 |
|---|---|
| 依赖与 feature | [dependency-patches](#dependency-patches)、[fly-sqlx-patch-marker](#fly-sqlx-patch-marker)、[feature-names](#feature-names)、[seaorm-feature-auth-storage](#seaorm-feature-auth-storage)、[cache-security-storage-features](#cache-security-storage-features)、[fly-storage-features](#fly-storage-features) |
| 本次结构重构（先读） | [facade-paths](#facade-paths)、[context-access](#context-access)、[failure-classes](#failure-classes)、[payload-codec](#payload-codec)、[declaration-names](#declaration-names)、[dev-storage-rebuild](#dev-storage-rebuild)、[app-entry](#app-entry)、[config-section-derive](#config-section-derive) |
| 运维命令 | [commands](#commands)、[seaorm-command-process](#seaorm-command-process)、[method-route](#method-route)、[command-output](#command-output)、[command-exit](#command-exit)、[task-commands-storage](#task-commands-storage)、[command-non-exhaustive](#command-non-exhaustive)、[dead-letter-commands-bounded](#dead-letter-commands-bounded)、[command-process-refusals](#command-process-refusals)、[command-process-local-database](#command-process-local-database)、[command-check](#command-check)、[command-target](#command-target)、[command-target-write-back](#command-target-write-back)、[serve-global-options](#serve-global-options)、[command-run-context-by-reference](#command-run-context-by-reference)、[plugin-configuration-exit-78](#plugin-configuration-exit-78)、[migrate-down-rollback-error](#migrate-down-rollback-error)、[search-dead-retry-bounded](#search-dead-retry-bounded)、[migrate-command-refusals](#migrate-command-refusals)、[command-paging-convention](#command-paging-convention)、[plugin-preflight-before-build](#plugin-preflight-before-build)、[undispatched-command-exit](#undispatched-command-exit)、[command-registration-codes](#command-registration-codes)、[command-relative-sqlite](#command-relative-sqlite)、[auth-prune-limit](#auth-prune-limit)、[maintenance-scope](#maintenance-scope)、[maintenance-business-database](#maintenance-business-database)、[fly-member-role-option](#fly-member-role-option)、[account-commands-and-keys](#account-commands-and-keys)、[mailer-token-issue](#mailer-token-issue)、[command-registration-name](#command-registration-name)、[username-or-id-command](#username-or-id-command)、[maintenance-bypass-secret](#maintenance-bypass-secret)、[fly-command-result-fields](#fly-command-result-fields)；已并入 command-paging-convention 的 [cron-list-paged](#cron-list-paged)、[search-dead-list-paged](#search-dead-list-paged)、[task-paging-next](#task-paging-next)；已并入 plugin-preflight-before-build 的 [preflight-without-config-repository](#preflight-without-config-repository)、[task-cancel-destructive](#task-cancel-destructive)；已并入 commands 的 [config-check-value](#config-check-value) |
| 配置、进程内实现与部署 | [auth-jwt-secret](#auth-jwt-secret)、[task-queues-default](#task-queues-default)、[config-format](#config-format)、[config-check](#config-check)、[config-check-required-sections](#config-check-required-sections)、[config-check-plugin-graph](#config-check-plugin-graph)、[config-check-identities](#config-check-identities)、[durable-identity](#durable-identity)、[plugin-backends](#plugin-backends)、[process-local](#process-local)、[auth-process-local](#auth-process-local)、[object-store-process-local](#object-store-process-local)、[trusted-proxy](#trusted-proxy)、[client-ip-source](#client-ip-source)、[forwarded-header-order](#forwarded-header-order)、[real-ip-inside-cidrs](#real-ip-inside-cidrs)、[second-factor-process-local](#second-factor-process-local)、[rate-limit-source-prefix](#rate-limit-source-prefix)、[logging](#logging)、[metrics](#metrics)、[notify-pending-gauge-cap](#notify-pending-gauge-cap)、[trace-field-names](#trace-field-names)、[log-error-fields](#log-error-fields)、[observability-names](#observability-names)、[observability-vocabulary](#observability-vocabulary)、[deploy](#deploy)、[k8s-http-ingress-label](#k8s-http-ingress-label)、[proxy-exempt-sources](#proxy-exempt-sources)、[full-backend-local-loopback](#full-backend-local-loopback)、[runtime-shutdown-grace](#runtime-shutdown-grace)、[uses-config](#uses-config)、[deploy-template](#deploy-template)、[deploy-template-security](#deploy-template-security)、[implicit-environment-overlay](#implicit-environment-overlay)、[declared-names-report](#declared-names-report)、[seaorm-from-connection-identity](#seaorm-from-connection-identity)、[seaorm-server-identity](#seaorm-server-identity)、[logging-layer](#logging-layer)、[app-namespace](#app-namespace)、[database-config-non-exhaustive](#database-config-non-exhaustive)、[compose-app-key](#compose-app-key)、[example-binary-names](#example-binary-names)、[benchmark-and-xtask-names](#benchmark-and-xtask-names)、[host-variable-names](#host-variable-names)、[bench-variable-names](#bench-variable-names)、[k8s-template-labels](#k8s-template-labels)、[connection-metric-names](#connection-metric-names)、[time-word-config-keys](#time-word-config-keys)、[credential-lifetime-names](#credential-lifetime-names)、[object-count-gauges](#object-count-gauges)、[count-gauge-endings](#count-gauge-endings)、[stat-count-fields](#stat-count-fields)、[stat-total-keys](#stat-total-keys)、[snapshot-counter-fields](#snapshot-counter-fields)、[seaorm-keep-database-variable](#seaorm-keep-database-variable)、[test-child-variables](#test-child-variables)、[search-sync-operations-total](#search-sync-operations-total)、[miss-metric-names](#miss-metric-names)、[counter-getter-names](#counter-getter-names)、[shell-variable-names](#shell-variable-names)、[caddy-site-address](#caddy-site-address)、[otlp-metrics-full-registry](#otlp-metrics-full-registry)、[config-structs-non-exhaustive](#config-structs-non-exhaustive)；已并入 deploy-template-security 的 [deploy-template-allow-without-security](#deploy-template-allow-without-security)；已并入 implicit-environment-overlay 的 [implicit-environment-release](#implicit-environment-release) |
| HTTP、WebSocket 与监听 | [listeners](#listeners)、[http](#http)、[long-response-quota](#long-response-quota)、[long-response-client-ip](#long-response-client-ip)、[http-body-budget](#http-body-budget)、[csp](#csp)、[html](#html)、[templates-rendered](#templates-rendered)、[valid-rejection](#valid-rejection)、[validation-rejection-new-localized](#validation-rejection-new-localized)、[state-extractor](#state-extractor)、[http-route-conflict](#http-route-conflict)、[http-extractors](#http-extractors)、[multipart-extractor](#multipart-extractor)、[multipart-next-file](#multipart-next-file)、[idempotency-key-scope](#idempotency-key-scope)、[prelude-form](#prelude-form)、[router-layer](#router-layer)、[outbound-receive-redirect](#outbound-receive-redirect)、[outbound-public-targets](#outbound-public-targets)、[app-cookie-expiry](#app-cookie-expiry)、[channels-revalidation](#channels-revalidation)、[openapi-routes-one-path](#openapi-routes-one-path)、[openapi-route-docs](#openapi-route-docs)、[prelude-source-prefix](#prelude-source-prefix)、[h2-send-buffer-bytes](#h2-send-buffer-bytes)、[http-access-log-default-on](#http-access-log-default-on)、[ws-message-too-big-1009](#ws-message-too-big-1009)、[route-url-one-segment](#route-url-one-segment)、[axum-router-fallback](#axum-router-fallback)、[http-stage-error-pages](#http-stage-error-pages)；已并入 csp 的 [csp-form-action](#csp-form-action)；已并入 idempotency-key-scope 的 [idempotency-key-anonymous-scope](#idempotency-key-anonymous-scope)；已并入 router-layer 的 [route-group-layer](#route-group-layer)、[method-route-layer-all-methods](#method-route-layer-all-methods) |
| 上下文、错误与改名 | [database-errors](#database-errors)、[session-handle](#session-handle)、[context-calls](#context-calls)、[errors](#errors)、[app-err-failure-class](#app-err-failure-class)、[app-err-violations](#app-err-violations)、[business-failure-class](#business-failure-class)、[config-repository-config](#config-repository-config)、[non-exhaustive-plugin-errors](#non-exhaustive-plugin-errors)、[non-exhaustive-error-structs](#non-exhaustive-error-structs)、[renames](#renames)、[database-log-kinds](#database-log-kinds)、[after-side-effect-failure](#after-side-effect-failure)、[testing-submissions](#testing-submissions)、[testing-requests](#testing-requests)、[app-err-not-found](#app-err-not-found)、[same-names](#same-names)、[core-method-names](#core-method-names)、[error-code-names](#error-code-names)、[error-code-domains](#error-code-domains)、[task-resident-names](#task-resident-names)、[seaorm-redis-names](#seaorm-redis-names)、[session-names](#session-names)、[cache-generation-refresh-interval](#cache-generation-refresh-interval)、[object-store-names](#object-store-names)、[http-client-names](#http-client-names)、[http-client-decode-status](#http-client-decode-status)、[search-notify-names](#search-notify-names)、[security-names](#security-names)、[metrics-snapshot-names](#metrics-snapshot-names)、[search-engine-names](#search-engine-names)、[predicate-names](#predicate-names)、[ctx-trait-names](#ctx-trait-names)、[lookup-get-names](#lookup-get-names)、[plugin-setter-names](#plugin-setter-names)、[bool-method-names](#bool-method-names)、[error-type-names](#error-type-names)、[event-fanout-trait](#event-fanout-trait)、[bool-predicate-check](#bool-predicate-check)、[error-code-domain-objects](#error-code-domain-objects)、[builder-and-error-names](#builder-and-error-names)、[time-limited-variants](#time-limited-variants)、[service-store-setters](#service-store-setters)、[select-by-name-of](#select-by-name-of)、[error-mapping-direction](#error-mapping-direction)、[borrowing-with-names](#borrowing-with-names)、[pure-predicate-names](#pure-predicate-names)、[into-error-mappings](#into-error-mappings)、[cache-try-lock](#cache-try-lock)、[cache-lock-store](#cache-lock-store)、[trait-bool-guard-code](#trait-bool-guard-code)、[wiring-settled-codes](#wiring-settled-codes)、[wiring-usage-errors](#wiring-usage-errors)、[config-error-settled](#config-error-settled)、[database-backend-unsupported](#database-backend-unsupported)、[online-local-shared-names](#online-local-shared-names)、[cache-memory-usage](#cache-memory-usage)、[topic-connection-count](#topic-connection-count) |
| 宏与 Plugin API | [task-impl-block](#task-impl-block)、[macros](#macros)、[plugin-api](#plugin-api)、[async-handlers](#async-handlers)、[duplicate-capability-composite](#duplicate-capability-composite)、[seaorm-tenant-defaults](#seaorm-tenant-defaults)、[seaorm-cursor-columns](#seaorm-cursor-columns)、[found-binding](#found-binding)、[seaorm-as-connection](#seaorm-as-connection)、[seaorm-tenant-write-builders](#seaorm-tenant-write-builders)、[config-section-owners](#config-section-owners)、[command-owners](#command-owners)、[route-info-non-exhaustive](#route-info-non-exhaustive) |
| Task 与 Cron | [task-submit](#task-submit)、[task-output](#task-output)、[retry-idempotency](#retry-idempotency)、[payload-limits-default](#payload-limits-default)、[task-storage](#task-storage)、[task-input-errors](#task-input-errors)、[task-error-inherent-methods](#task-error-inherent-methods)、[task-forbidden-origin](#task-forbidden-origin)、[cron-time-zone](#cron-time-zone)、[cron-numeric-weekday](#cron-numeric-weekday)、[cron-named](#cron-named)、[cron-preflight](#cron-preflight)、[cron-reconcile](#cron-reconcile)、[cron-generation](#cron-generation)、[cron-list-index](#cron-list-index)、[cron-policy-store](#cron-policy-store)、[task-backlog-status](#task-backlog-status)、[task-name-fields](#task-name-fields)、[task-retry-call-failure](#task-retry-call-failure)、[task-limit-errors](#task-limit-errors)、[task-retry-child-error](#task-retry-child-error)、[dead-letter-failure](#dead-letter-failure)、[cron-reconcile-error](#cron-reconcile-error)、[task-transaction-unsupported](#task-transaction-unsupported)、[task-transaction-wrong-database](#task-transaction-wrong-database)、[task-storage-open](#task-storage-open)、[dead-letter-replay](#dead-letter-replay)、[task-id-text](#task-id-text)、[task-spec-name](#task-spec-name)、[cron-read-error-not-copy](#cron-read-error-not-copy)、[dead-purge-bounded](#dead-purge-bounded)、[task-storage-database-default](#task-storage-database-default)、[cron-misfire-latest](#cron-misfire-latest)、[cron-catalog](#cron-catalog)、[task-control-plane](#task-control-plane)、[task-observability](#task-observability)、[maintenance-error](#maintenance-error)、[task-followers](#task-followers)、[task-unique-limits](#task-unique-limits)、[task-storage-declarations](#task-storage-declarations)、[task-envelope-request-id](#task-envelope-request-id)、[task-envelope-foreign-format](#task-envelope-foreign-format)、[task-unique-method](#task-unique-method)、[task-exclusive-method](#task-exclusive-method)、[task-envelope-previous-format](#task-envelope-previous-format)、[task-submit-key-only](#task-submit-key-only)、[within-table-identity](#within-table-identity)、[task-settings-fields](#task-settings-fields)、[task-error-codes](#task-error-codes)、[task-postgres-index-key](#task-postgres-index-key)、[task-registration-names](#task-registration-names)、[dead-letter-shapes](#dead-letter-shapes)、[task-storage-name-column](#task-storage-name-column)、[duration-suffixes](#duration-suffixes)、[task-retry-steps](#task-retry-steps)、[task-checkpoint-progress](#task-checkpoint-progress)、[task-encrypted-input](#task-encrypted-input)、[task-forwarded-checkpoint](#task-forwarded-checkpoint)；已并入 task-id-text 的 [lookup-schedule-str](#lookup-schedule-str)；已并入 task-transaction-wrong-database 的 [task-transaction-identity](#task-transaction-identity)、[task-admit-within](#task-admit-within)、[task-declared-name-fields](#task-declared-name-fields)；已并入 dead-letter-replay 的 [dead-letter-replay-interrupted](#dead-letter-replay-interrupted)；已并入 cron-catalog 的 [cron-list-undeclared](#cron-list-undeclared) |
| Event | [events](#events)、[event-on-default](#event-on-default)、[emit-local-busy](#emit-local-busy)、[durable-handler-missing](#durable-handler-missing)、[event-fanout-names](#event-fanout-names)；已并入 events 的 [durable-emit](#durable-emit)、[durable-payload-limit](#durable-payload-limit)、[emit-durable-fanout](#emit-durable-fanout)、[emit-unified](#emit-unified)、[command-process-emit](#command-process-emit)；分别并入 events 与 broadcast-error 的 [event-publishing](#event-publishing) |
| dispatch、push 与 broadcast | [dispatch-no-executor](#dispatch-no-executor)、[call-retry-run](#call-retry-run)、[push](#push)、[broadcast-error](#broadcast-error)、[connection-uid-guard](#connection-uid-guard)、[notify-recipient-entity](#notify-recipient-entity)、[notify-legacy-push](#notify-legacy-push)、[push-invalid-guard](#push-invalid-guard)、[disconnect-user-invalid-guard](#disconnect-user-invalid-guard)、[notify-channels-not-copy](#notify-channels-not-copy)；已并入 push 的 [push-offline](#push-offline) |
| Resident | [resident-ref](#resident-ref)、[resident-service-resident](#resident-service-resident)、[resident-call-future](#resident-call-future)、[resident-not-registered](#resident-not-registered)、[resident-activate-class](#resident-activate-class)、[resident-error-inherent-methods](#resident-error-inherent-methods)、[resident-not-declared](#resident-not-declared)、[resident-deactivate-ctx](#resident-deactivate-ctx)、[resident-result-alias](#resident-result-alias)、[resident-interrupted](#resident-interrupted)、[resident-config-keys](#resident-config-keys)、[resident-snapshot-counter-fields](#resident-snapshot-counter-fields)、[resident-deactivate-panic-total](#resident-deactivate-panic-total) |
| Presence | [topic-members-busy](#topic-members-busy)、[channel-rules](#channel-rules)、[presence-tracking](#presence-tracking)、[presence-diff](#presence-diff)、[presence-resync](#presence-resync) |
| i18n | [i18n-shared-catalog](#i18n-shared-catalog)、[request-language](#request-language)、[fluent-number-grouping](#fluent-number-grouping)、[locale-tag-characters](#locale-tag-characters) |
| Fabric | [fabric-wire](#fabric-wire)、[fabric-cluster-bind](#fabric-cluster-bind)、[fabric-standalone-key](#fabric-standalone-key)、[node-stat-kind](#node-stat-kind)、[fabric-config-names](#fabric-config-names)、[cluster-consistent-gossip](#cluster-consistent-gossip)、[fabric-ack-peer-busy](#fabric-ack-peer-busy) |
| Security、认证与对象存储 | [security-auth](#security-auth)、[security-plugin](#security-plugin)、[security-config-non-exhaustive](#security-config-non-exhaustive)、[auth-record-fields](#auth-record-fields)、[auth-json-rejections](#auth-json-rejections)、[object-store-errors](#object-store-errors)、[cache-indeterminate-writes](#cache-indeterminate-writes)、[rate-quota-period](#rate-quota-period)、[session-backend-constructor](#session-backend-constructor)、[auth-builder-impl-trait](#auth-builder-impl-trait)、[authz-authorize-result](#authz-authorize-result)、[guard-access-async](#guard-access-async)、[require-identity-async](#require-identity-async)、[auth-store-async](#auth-store-async)、[session-backend-async](#session-backend-async)、[backend-explicit](#backend-explicit)、[session-database-one-way](#session-database-one-way)、[session-key-digest](#session-key-digest)、[auth-token-default-abilities](#auth-token-default-abilities)、[authz-path-methods](#authz-path-methods)、[session-cookie-app-key](#session-cookie-app-key)、[auth-remember-hash](#auth-remember-hash)、[webhook-schemes](#webhook-schemes)、[task-identity](#task-identity)、[totp-verify-last-step](#totp-verify-last-step)、[webhook-once](#webhook-once)、[webhook-scheme-registration](#webhook-scheme-registration)、[task-identity-payload-only](#task-identity-payload-only)、[second-factor-security-stamp](#second-factor-security-stamp)、[pending-login-verify](#pending-login-verify)、[object-store-list-download](#object-store-list-download)、[login-verify-and-upgrade](#login-verify-and-upgrade)、[recent-auth-confirm-password](#recent-auth-confirm-password)、[auth-accounts-handle](#auth-accounts-handle)、[auth-accounts-login-source](#auth-accounts-login-source)、[auth-accounts-app-err](#auth-accounts-app-err)、[object-store-read-buffer-builder](#object-store-read-buffer-builder)、[auth-accounts-identity](#auth-accounts-identity)、[account-by-id](#account-by-id)、[account-method-names](#account-method-names)、[account-error-codes](#account-error-codes)、[auth-login-page](#auth-login-page)、[login-page-intended](#login-page-intended)、[login-page-registration](#login-page-registration)、[crypto-purpose](#crypto-purpose)、[login-page-auto-intended](#login-page-auto-intended)、[crypto-ciphertext-limit](#crypto-ciphertext-limit)、[object-store-csp-sandbox](#object-store-csp-sandbox)、[guard-name-constructors](#guard-name-constructors)、[json-login-step](#json-login-step)、[access-diagnostic-error](#access-diagnostic-error)、[signed-url-repeated-parameters](#signed-url-repeated-parameters)、[session-block-leases](#session-block-leases)、[auth-session-source](#auth-session-source)、[security-body-limit-on-read](#security-body-limit-on-read)；已并入 require-identity-async 的 [ws-identity-revalidation](#ws-identity-revalidation)、[identity-revalidation-initiator](#identity-revalidation-initiator)；已并入 session-database-one-way 的 [session-backend-database](#session-backend-database) |
| Livecell、SDUI 与 Fly | [fly-resource-async](#fly-resource-async)、[livecell](#livecell)、[sdui-fly](#sdui-fly)、[fly-i18n-config](#fly-i18n-config)、[fly-account-public-paths](#fly-account-public-paths)、[livecell-upload-token](#livecell-upload-token)、[livecell-upload-detected-type](#livecell-upload-detected-type)、[livecell-command-deadline](#livecell-command-deadline)、[fly-livecell-wiring](#fly-livecell-wiring)、[mount-error-non-exhaustive](#mount-error-non-exhaustive)、[notification-renderer-locale](#notification-renderer-locale)、[markdown-footnote-ids](#markdown-footnote-ids)、[panel-access-async](#panel-access-async)、[livecell-page-call](#livecell-page-call)、[fly-account-database](#fly-account-database)、[fly-database-plugin-type](#fly-database-plugin-type)、[async-app-traits](#async-app-traits)、[livecell-navigation-async](#livecell-navigation-async)、[fly-new-account-path](#fly-new-account-path)、[fly-terminal-prompt](#fly-terminal-prompt)、[livecell-forward-command-process](#livecell-forward-command-process)、[account-admin-async](#account-admin-async)、[fly-admin](#fly-admin)、[account-error-variants](#account-error-variants)、[fly-seaorm-entry](#fly-seaorm-entry)、[livecell-one-way](#livecell-one-way)、[fly-totp-app-key](#fly-totp-app-key)、[livecell-upload-token-app-key](#livecell-upload-token-app-key)、[account-admin-rekey-totp](#account-admin-rekey-totp)、[fly-account-usernames](#fly-account-usernames)、[fly-account-transaction-database](#fly-account-transaction-database)、[fly-admin-delete-within](#fly-admin-delete-within)、[sdui-module-names](#sdui-module-names)、[livecell-ctx-names](#livecell-ctx-names)、[livecell-config-names](#livecell-config-names)、[fly-admin-ref](#fly-admin-ref)、[sdui-size-and-default-color](#sdui-size-and-default-color)、[sdui-component-markup](#sdui-component-markup)、[fly-panel-tools-render-ctx](#fly-panel-tools-render-ctx)、[fly-admin-unsupported](#fly-admin-unsupported)、[sdui-active-attribute](#sdui-active-attribute)、[sdui-size-vocabulary](#sdui-size-vocabulary)、[sdui-fly-messages-inputs](#sdui-fly-messages-inputs)、[fly-panel-tools-profile](#fly-panel-tools-profile)、[fly-record-label-locale](#fly-record-label-locale)、[sdui-link-button](#sdui-link-button)、[fly-store-find-option](#fly-store-find-option)、[account-error-not-found](#account-error-not-found)、[fly-page-make](#fly-page-make)、[sdui-forbidden-names](#sdui-forbidden-names)、[livecell-log-target](#livecell-log-target)、[livecell-plugin-setters](#livecell-plugin-setters)、[viewer-profile-single-source](#viewer-profile-single-source)、[livecell-plugin-with-limits](#livecell-plugin-with-limits)、[table-filters-expanded](#table-filters-expanded)、[notification-level-danger](#notification-level-danger)、[sdui-size-closures](#sdui-size-closures)、[fly-account-signed-out](#fly-account-signed-out)、[livecell-runtime-notice-copy](#livecell-runtime-notice-copy)、[table-filters-open](#table-filters-open)、[livecell-runtime-installers](#livecell-runtime-installers)、[livecell-leave-names](#livecell-leave-names)、[livecell-notice-catalog](#livecell-notice-catalog)、[sdui-offline-notice](#sdui-offline-notice)、[fly-panel-account-menu](#fly-panel-account-menu)、[fly-account-challenge-expired](#fly-account-challenge-expired)、[livecell-builtin-copy-lookup](#livecell-builtin-copy-lookup)、[fly-account-challenge-invalid](#fly-account-challenge-invalid)、[fly-panel-account-links](#fly-panel-account-links)、[fly-account-landing](#fly-account-landing)、[fly-topbar-ctx](#fly-topbar-ctx)、[livecell-page-language](#livecell-page-language)、[livecell-language-carrier](#livecell-language-carrier)、[livecell-request-language](#livecell-request-language)、[sdui-count-messages](#sdui-count-messages)、[sdui-richtext-indent-icons](#sdui-richtext-indent-icons)、[livecell-recipient-notify](#livecell-recipient-notify)、[livecell-runtime-error-class](#livecell-runtime-error-class)、[sdui-pin-cell-label](#sdui-pin-cell-label)、[sdui-summarize-with](#sdui-summarize-with)、[fly-password-concurrency](#fly-password-concurrency)、[fly-two-factor-guard](#fly-two-factor-guard)、[sdui-overlay-size-attribute](#sdui-overlay-size-attribute)、[sdui-hover-tooltips](#sdui-hover-tooltips)、[livecell-handle-addressing](#livecell-handle-addressing)、[fly-dashboard-widget-data](#fly-dashboard-widget-data)、[sdui-date-column-datetime](#sdui-date-column-datetime)、[sdui-tooltip-only](#sdui-tooltip-only)、[sdui-arguments-closure](#sdui-arguments-closure)、[sdui-wrap-tooltip](#sdui-wrap-tooltip)、[livecell-runtime-addressing](#livecell-runtime-addressing)、[fly-json-login-entry](#fly-json-login-entry)、[fly-dashboard-updated-time](#fly-dashboard-updated-time)、[fly-panel-label-language](#fly-panel-label-language)、[sdui-widget-time](#sdui-widget-time)、[fly-contract-names](#fly-contract-names)、[sdui-condition-setters](#sdui-condition-setters)、[file-upload-verify-default](#file-upload-verify-default)、[fly-resource-error-path](#fly-resource-error-path)、[fly-account-members](#fly-account-members)、[sdui-choice-shells](#sdui-choice-shells)、[sdui-switch-shapes](#sdui-switch-shapes)、[sdui-part-switches](#sdui-part-switches)、[sdui-picker-chips](#sdui-picker-chips)、[fly-panel-resource-instance](#fly-panel-resource-instance)、[fly-resource-pages-follow-access](#fly-resource-pages-follow-access)、[fly-account-roles](#fly-account-roles)、[sdui-tag-list](#sdui-tag-list)、[sdui-locked-collections](#sdui-locked-collections)、[fly-users-page](#fly-users-page)、[sdui-readonly-locked](#sdui-readonly-locked)、[fly-member-guard](#fly-member-guard)、[fly-role-registration](#fly-role-registration)、[sdui-readonly-choice](#sdui-readonly-choice)、[fly-accounts-naming](#fly-accounts-naming)、[fly-accounts-actor](#fly-accounts-actor)、[fly-accounts-operator-scope](#fly-accounts-operator-scope)、[livecell-snapshot-timeout-fields](#livecell-snapshot-timeout-fields)、[livecell-snapshot-upload-fields](#livecell-snapshot-upload-fields)、[livecell-switch-mode](#livecell-switch-mode)、[livecell-snapshot-nanos](#livecell-snapshot-nanos)、[fly-accounts-entry](#fly-accounts-entry)、[sdui-navigation-closures](#sdui-navigation-closures)、[sdui-select-placeholder](#sdui-select-placeholder)、[sdui-size-token-md](#sdui-size-token-md)、[fly-manager-actor](#fly-manager-actor)、[fly-two-factor-shared-count](#fly-two-factor-shared-count)、[fly-actor-trusted-unchecked](#fly-actor-trusted-unchecked)、[fly-account-links-stop-impersonating](#fly-account-links-stop-impersonating)、[fly-constructor-plugin-error](#fly-constructor-plugin-error)、[livecell-reserved-effect-kinds](#livecell-reserved-effect-kinds)、[livecell-empty-topic](#livecell-empty-topic)、[livecell-topic-authorizer-async](#livecell-topic-authorizer-async)、[fly-resource-restore](#fly-resource-restore)、[livecell-upload-signed-download-attachment](#livecell-upload-signed-download-attachment)、[fly-account-service-contract](#fly-account-service-contract)、[fly-panel-notification-text](#fly-panel-notification-text)、[fly-operators-labels](#fly-operators-labels)；已并入 account-admin-async 的 [account-admin-set-password](#account-admin-set-password)、[account-admin-roster](#account-admin-roster)；已并入 fly-admin 的 [fly-member-role](#fly-member-role)、[fly-admin-outcomes](#fly-admin-outcomes)、[fly-admin-name-rules](#fly-admin-name-rules)、[fly-require-admin](#fly-require-admin)、[sdui-disabled-wording](#sdui-disabled-wording)；已并入 livecell-recipient-notify 的 [livecell-session-notify](#livecell-session-notify) |

## dependency-patches

引入提交：`a866bd46`（2026-10-03）、`4d5d30a2`（2026-10-06）、`19f3aa6c`（2026-10-06）

kxed 还没有发布到 crates.io，应用从 git 依赖它。`chitchat` 与 `fred` 的补丁副本改为 path 依赖 `kxed-chitchat`、`kxed-fred`，补丁表删掉这两项。启用 `task-postgres`、`task-mysql`、`seaorm-postgres`、`seaorm-mysql`、`auth-postgres`、`auth-mysql`、`session-postgres` 或 `session-mysql` 的应用，根 `Cargo.toml` 必须照抄 README「依赖补丁」的 `sqlx-core` 一项；sqlx-core 副本导出编译期标记 `REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML`，漏掉时编译直接失败，不会静默用上游原版。默认组合与 SQLite 不需要补丁表。session 的单独 feature 已删除，现行写法见 [session-database-one-way](#session-database-one-way)。

```bash
rg -n 'patch.crates-io' -g 'Cargo.toml'
```

改前：

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }

[patch.crates-io]
fred = { git = "https://github.com/StringKe/kxed.git" }
sqlx-core = { git = "https://github.com/StringKe/kxed.git" }
```

改后：

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["task-postgres"] }

[patch.crates-io]
sqlx-core = { git = "https://github.com/StringKe/kxed.git" }
```

不开 PostgreSQL 或 MySQL feature 的应用删掉整个 `[patch.crates-io]` 表。

facade 再导出的 `kxed::tower_http` 为 tower-http 0.7，`kxed_plugin_session::tower_sessions` 为 tower-sessions 0.15，直接使用这两个再导出的代码按上游变更调整。

## feature-names

引入提交：`80b43a08`（2026-10-06）、`cc6e97fc`（2026-10-06）

facade feature `session-memory` 改名为 `session`；`kxed-plugin-session` 删除 `memory-store` feature，进程内 `MokaStore` 总是编入（现名 `MemorySessionStore`，见 [session-names](#session-names)）。`auth-session`、`session-redis` 与 `livecell-fly` 都隐含 `session`。

```bash
rg -n 'session-memory|memory-store' -g '*.toml'
```

改前与改后：

```diff
-kxed = { git = "https://github.com/StringKe/kxed.git", features = ["session-memory"] }
+kxed = { git = "https://github.com/StringKe/kxed.git", features = ["session"] }
```

## plugin-backends

引入提交：`516524d3`（2026-10-05）、`80b43a08`（2026-10-06）、`a4d38fec`（2026-10-06）、`f1cc5f5c`（2026-10-06）

`SessionPlugin::redis()`、`CachePlugin::redis()` 与 `SecurityPlugin::redis()` 删除。三个 plugin 只剩 `new()`，后端由配置键 `session.backend`、`cache.backend`、`security.rate_limit.backend` 选择，取值 `auto`、`memory`、`redis`，默认 `auto`：`RedisPlugin` 提供连接池时选 Redis，否则选进程内实现。`redis` 缺连接池时启动失败，报 `<键> = "redis" requires redis.url`。`redis.url` 为空串表示不使用 Redis，`RedisPlugin` 照常启动但不提供连接池。三个 plugin 对 `RedisPlugin` 只保留排序软边，不再要求 `RedisCapability`。

`CachePlugin` 发布的是 `Cache` 句柄，`get`、`insert`、`invalidate`、`invalidate_all` 返回 `Result<_, CacheError>`；`kxed::plugins::cache::moka` 再导出删除。

```bash
rg -n 'Plugin::redis\(\)|LocalCache|cache::moka' -g '*.rs'
```

改前：

```rust
App::new()
    .plugin(RedisPlugin::new())
    .plugin(SessionPlugin::redis())
    .plugin(CachePlugin::redis())
    .plugin(SecurityPlugin::redis());
```

改后：

```rust
App::new()
    .plugin(RedisPlugin::new())
    .plugin(SessionPlugin::new())
    .plugin(CachePlugin::new())
    .plugin(SecurityPlugin::new());
```

集群部署确认 `redis.url` 非空，并按 [backend-explicit](#backend-explicit) 把三项 backend 写成 `redis`；数据库 session 的写法以 [session-database-one-way](#session-database-one-way) 为准。

## process-local

引入提交：`1aff51b8`（2026-10-06）

进程内实现的集群承认键合并为一个 `fabric.allow_process_local`，取值是名字列表或逗号文本，未知名字启动失败；当前的合法名字以 [CONFIGURATION 的 `fabric.allow_process_local`](CONFIGURATION.md) 为准，该提交时为 `session`、`cache`、`rate_limit`、`task_storage` 与 `search`，之后 [auth-process-local](#auth-process-local) 加入 `auth`，[object-store-process-local](#object-store-process-local) 加入 `object_store`。删除的键现在按未知字段拒绝：

| 删除的键 | 改为在 `fabric.allow_process_local` 里列出 |
|---|---|
| `session.allow_process_local_in_cluster` | `session` |
| `cache.allow_process_local_in_cluster` | `cache` |
| `security.rate_limit.per_process_in_cluster` | `rate_limit` |
| `tasks.storage.allow_process_local_in_cluster` | `task_storage` |
| `search.allow_process_local_in_cluster` | `search` |

```bash
rg -n 'ALLOW_PROCESS_LOCAL_IN_CLUSTER|allow_process_local_in_cluster|PER_PROCESS_IN_CLUSTER|per_process_in_cluster'
```

改前：

```bash
KXED__CACHE__ALLOW_PROCESS_LOCAL_IN_CLUSTER=true
KXED__SESSION__ALLOW_PROCESS_LOCAL_IN_CLUSTER=true
KXED__SECURITY__RATE_LIMIT__PER_PROCESS_IN_CLUSTER=true
```

改后：

```bash
KXED__FABRIC__ALLOW_PROCESS_LOCAL=cache,session,rate_limit
```

配置了 `fabric.seeds` 的进程使用未承认的进程内实现时启动失败；单进程启动后才被加入集群的进程只写 warn，并把对应的 degraded gauge 置 1。

## auth-process-local

引入提交：`61a9dc5f`（2026-10-07）

认证存储进入同一道进程内数据门。`MemoryAuthStore` 与连到内存 SQLite 的 `SqlAuthStore` 按进程各存一份记录：进程启动时已在集群中（配置了 `fabric.seeds`）而 `fabric.allow_process_local` 没有列出 `auth` 时，`AuthPlugin` start 失败；运行期才被加入集群时只写一次 warn，没有 gauge。`kxed_core::ProcessLocalSurface` 新增变体 `Auth`（配置值 `auth`），`ProcessLocalSurface::ALL` 从 `[Self; 5]` 变为 `[Self; 6]`。`AuthStore` 新增带默认实现的 `is_process_local()`（默认 `false`），自定义 store 不受影响。直接用 `PluginManager` 自建 host、又挂进程内认证存储时，要用 `provide_framework_state` 注入 `ProcessTopology`，否则 start 因缺 state 失败。

```bash
rg -n 'MemoryAuthStore|ProcessLocalSurface|ALLOW_PROCESS_LOCAL|allow_process_local' -g '*.rs' -g '*.toml' -g '*.yaml' -g '*.env'
```

改前，三进程部署各自用 `MemoryAuthStore`：

```rust
AuthPlugin::new().with_store(Arc::new(MemoryAuthStore::new(1024)?), validator)
```

改后，换成共享数据库上的 `SqlAuthStore`：

```rust
// id 类型取自 audit.actor_id_type，与审计列和账户主键一致
SqlAuthStore::migrate(&database, config.config::<AuditConfig>()?.actor_id_kind()).await?;
let store = SqlAuthStore::new(database.clone(), "app").await?;
AuthPlugin::new().with_store(Arc::new(store), validator)
```

确实要按进程分裂时写 `KXED__FABRIC__ALLOW_PROCESS_LOCAL=auth`：在 A 上签发的 token 到 B 上认不出来，行为不变。对 `ProcessLocalSurface` 做穷尽 `match` 的代码补上 `Auth` 分支。

## trusted-proxy

引入提交：`f1cc5f5c`（2026-10-06）、`9e94c17a`（2026-10-06）、`823cac83`（2026-10-06）

`security.trusted_proxy.policy` 的取值改为 `unset`、`peer`、`forwarded_headers`，默认 `unset`。原 `disabled` 改名 `peer`，写 `disabled` 启动失败并列出合法值。注册了 SecurityPlugin、业务端口绑定在回环之外且取值仍为 `unset` 时启动失败。`unset` 与 `peer` 都按连接对端计 key，带 `X-Forwarded-For`、`X-Real-IP` 或 `Forwarded` 的请求计入 `kxed_security_forwarded_header_ignore_total`。

`livecell.forward.trusted_proxy` 与 `fly.accounts.trusted_proxy` 的取值改为 `inherit`、`peer`、`forwarded_headers`，默认 `inherit`，在 start 期跟随 Security 的取值，未装载 Security 时按连接对端；写 `disabled` 启动失败。这两个键后来删除，现行写法只配 `security.trusted_proxy`，见 [client-ip-source](#client-ip-source)。

```bash
rg -n 'trusted_proxy|TRUSTED_PROXY'
```

改前：

```toml
[trusted_proxy]
policy = "disabled"
```

改后，客户端直连：

```toml
[trusted_proxy]
policy = "peer"
```

入口代理覆盖写入 `X-Forwarded-For` 时写 `policy = "forwarded_headers"`，取最右一项，只支持单层可信代理。设了 Security 取值的部署可以删掉 Livecell 与 Fly 的同名键。

## rate-limit-source-prefix

引入提交：`ed7796f2`（2026-10-07）

按来源 IP 计数的地方统一按 `kxed_core::source_prefix` 聚合：IPv4 按单个地址，IPv6 按 /64 前缀，IPv4-mapped IPv6 按其 IPv4 地址，与 `server.connections.max_per_source` 的口径一致。覆盖 Security 的全局与分档限流（进程内与 Redis 后端）、Livecell 转发准入和 Fly `SeaOrmAccountService` 的登录失败计数。同一 /64 后面的多台设备共用一份额度。

| 改动 | 迁移 |
|---|---|
| Redis 限流 key `kxed:security:rate:{<来源>}:<档>` 的 IPv6 来源由完整地址改为 /64 前缀的地址文本 | 不需要迁移；滚动升级期间新旧 binary 对同一 IPv6 来源扣不同的 key，旧 key 过窗口期后过期 |
| Fly `login_limit.bucket` 的 IPv6 来源由 `source:<完整地址>` 改为 `source:<前缀>/64` | 不需要迁移；旧行过窗口期后由 prune 删除 |
| 自行实现 `AccountService` 或自定义限流 key 的应用 | 按同一口径聚合来源：facade 应用调用 `kxed::http::source_prefix`（prelude 已引入），只依赖 `kxed-core` 的调用 `kxed_core::source_prefix` |

```bash
rg -n 'source_prefix|address_key|source_bucket|rate_limit_key' -g '*.rs'
```

改前，Fly 登录失败计数的来源 bucket：

```text
source:2001:db8:1:2::7
```

改后：

```text
source:2001:db8:1:2::/64
```

## csp

引入提交：`f1cc5f5c`（2026-10-06）、`9e94c17a`（2026-10-06）、`9c39831c`（2026-10-08）

`security.headers.content_security_policy` 只在响应没有 `Content-Security-Policy` 时补上，路由自带的值优先。Livecell 页面改由 `livecell.content_security_policy`（默认 `REQUIRED_CSP`）在 Livecell 与 Fly 账户路由上下发，不再与 Security 的全站 CSP 交叉校验。

该键封死 Livecell 或过宽时启动失败：script 的生效值（`script-src-elem`、`script-src-attr` 的回落链）含 `'unsafe-eval'`、`'unsafe-inline'`、`*`、`data:`、`blob:`、`http:`、`https:` 或 host 为 `*` 的来源（`https://*`、`*:443`、`wss://*/x`），或缺 `base-uri`、`frame-ancestors`，报错形如 `livecell.content_security_policy is too permissive (script-src https://*)`。`https://*.example.com` 这类子域通配与 `host:*` 不算过宽；自定义策略缺 `form-action` 不判过宽。

`REQUIRED_CSP` 的 `script-src` 不含 `'unsafe-eval'` 与 `'unsafe-inline'`，`connect-src` 为 `'self'`，并带 `form-action 'self'`：Livecell 与 Fly 账户页面上的表单只能提交回本站；`form-action` 不回落 `default-src`，原默认值不限制表单目标。

改前 `REQUIRED_CSP`：

```text
default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'
```

改后：

```text
default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'
```

```bash
rg -n 'content_security_policy|CONTENT_SECURITY_POLICY|REQUIRED_CSP'
rg -n -F '://*'
```

迁移：为 Livecell 改写过全站 CSP 的应用，把 `security.headers.content_security_policy` 恢复为默认值；要给 Livecell 页面单独放行资源时改 `livecell.content_security_policy`。页面要向其他站点提交表单时自定义策略，写 `form-action 'self' https://pay.example.com`；按字面比对默认 CSP 响应头的测试换成上面的新值；把 script 来源里的 `https://*` 换成具体 host 或 `https://*.example.com`。

## csp-form-action

引入提交：`9c39831c`（2026-10-08）

已并入 [csp](#csp)，`REQUIRED_CSP` 的 `form-action 'self'` 与 host 为 `*` 的 script 来源按该节改。

## listeners

引入提交：`d6384b06`（2026-10-05）、`c72637c0`（2026-10-06）

业务 TCP 与 UDP 改为具名监听：`App::tcp(name, TcpService)`、`App::udp(name, UdpService)`。删除 `ConnCtx`、`UdpCtx`、`TcpFramer`、`TcpDecoder`、`LengthPrefixTcpFramer`、`App::on_tcp`、`on_udp`、`tcp_framer`、`tcp_bind`、`udp_bind`。TCP handler 收到一条连接的 `Tcp`，UDP handler 收到一个数据报的 `Udp`，两者都有 `app()` 并实现 `AsRef<AppCtx>`。默认分帧是 4 字节 little-endian 长度前缀，自定义分帧用 `TcpService::codec` 接 tokio-util 编解码器（现行写法见 [service-store-setters](#service-store-setters)），名字在 `kxed::net::codec`。WebSocket handler 的签名由 `Fn(Ws, ConnCtx)` 改为 `Fn(Ws)`。

监听地址的键改为 `server.tcp.listeners.<name>.bind` 与 `server.udp.listeners.<name>.bind`，名字只能用 `[a-z0-9_]`，长度 1 到 64。`server.tcp.bind`、`server.udp.bind` 仍是全部监听的缺省地址。配置了却没有注册的名字启动失败；`Running::tcp_addr(name)`、`udp_addr(name)` 读回实际地址；tcp 日志的 `handler` 字段由 `framer` 改为 `codec`。

```bash
rg -n 'ConnCtx|UdpCtx|TcpFramer|TcpDecoder|on_tcp|on_udp|tcp_framer|tcp_bind|udp_bind|TCP__BIND|UDP__BIND'
```

改前：

```rust
App::new()
    .tcp_framer(NewlineFramer)
    .on_tcp(echo)
    .ws("/ws", chat);

async fn echo(mut socket: Tcp, _ctx: ConnCtx) -> Result<(), AppErr> {
    while let Some(frame) = socket.recv().await? {
        socket.send_bytes(frame)?;
    }
    Ok(())
}

async fn chat(mut socket: Ws, ctx: ConnCtx) -> Result<(), AppErr> {
    ctx.broadcast("lobby", Joined)?;
    Ok(())
}
```

改后：

```rust
App::new()
    .tcp("lines", TcpService::new(echo).with_codec(NewlineCodec::default))
    .ws("/ws", chat);

async fn echo(mut socket: Tcp) -> Result<(), AppErr> {
    while let Some(frame) = socket.recv().await? {
        socket.send_bytes(frame)?;
    }
    Ok(())
}

async fn chat(mut socket: Ws) -> Result<(), AppErr> {
    socket.broadcast("lobby", Joined)?;
    Ok(())
}
```

`App` 的单值 setter（`metrics_renderer`、`config`、`task_store`、`version`、`http_bind`、`ws_bind`、`management_bind`、`task_concurrency`、`udp_idle_timeout`）重复调用时 `start` 报 `App::<方法> was called more than once`；同名监听注册两次在绑定端口之前报错，给出两处调用位置。测试客户端 `TestApp::tcp()` 改为 `tcp(name)`，返回 `TestTcp`，另有 `udp(name)`。

## context-calls

引入提交：`9e09c79a`（2026-10-04）、`889004d4`（2026-10-04）、`aa7eaf06`（2026-10-05）、`b797d009`（2026-10-06）、`ffc30b0a`（2026-10-06）

跨能力调用统一从上下文发起，入口是 prelude 匿名引入的扩展 trait：`AppCtxTasks`（`submit`、`schedule_cron`，提交的写法见 [task-submit](#task-submit)）、`AppCtxEvents::emit`（现行写法见 [events](#events)，`AppCtxDurableEvents` 已并入它，trait 后来改名 `AppCtxEvent`，见 [ctx-trait-names](#ctx-trait-names)）、`AppCtxResidents::resident` 与 `AppCtxPush`（`push`、`broadcast`）。Task 的上下文改名为 `TaskCtx`、`MapCtx`、`ReduceCtx`，按引用传给 handler；它们与 `AppCtx`、`Ws`、`Tcp`、`Udp`、`ResidentCtx` 一样直接调用这些方法，`state`、`require_state` 与 `config` 由 [context-access](#context-access) 的 `AppCtxAccess` 统一提供。`MapCtx` 产出 child 的方法是 `emit_child` 与 `emit_children`。删除 `JobCtx`、`ResidentCtxExt`、`kxed::resident` 自由函数、`ResidentRef::new`、`Event::emit` 与宏生成的 `emit`、`submit`、`schedule_cron`。`Running::app_ctx()` 改为 `app()`。

```bash
rg -n 'TaskContext|MapContext|ReduceContext|JobCtx|ResidentCtxExt|::submit\(|\.emit\(\)|kxed::resident::<|app_ctx\(\)' -g '*.rs'
```

改前：

```rust
impl NormalTask for Notify {
    async fn run(self, ctx: TaskContext) -> Result<(), String> {
        let mailer = ctx.state::<Mailer>();
        Report::submit(&service, TaskOptions::default()).await?;
        Ok(())
    }
}
```

改后：

```rust
impl NormalTask for Notify {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let mailer = ctx.require_state::<Mailer>()?;
        ctx.submit(Report).await?;
        Ok(())
    }
}
```

## push

引入提交：`5f22a285`（2026-10-06）、`205a0f40`（2026-10-06）、`72fac66c`（2026-10-10）、`48868307`（2026-10-10）

本节是 push 的全部变化，按现行写法给出改法。`AppCtxPush::push` 改为 async，返回 `Result<bool, PushError>`：`Ok(true)` 是帧已交给对方连接所在进程，`Ok(false)` 是该 uid 此刻没有在线连接，离线不是错误。旧 rev 上它是同步的；中间一段 async 版本返回 `Result<(), PushError>`，离线是 `Err(PushError::Rejected(Reject::NoRoute))`，handler 里的 `?` 把它变成 404，通知类推送会让已完成的请求失败。多进程时只有收敛期才等 uid 所在进程确认：`PushError::Unconfirmed` 表示帧可能已经送达，code 为 `push_unconfirmed`，HTTP 504，调用方不能原样重发；`PushError::Rejected(Reject)` 表示确定没有送达（`Busy`、`TooLarge`、`Closed`）。单进程对离线 uid 的 push 不计入扇出窗口，原来同一 uid 1 秒内第 5 次起返回 `Rejected(Busy)`（503、带 `Retry-After`），现在每次都是 `Ok(false)`。`broadcast` 的返回值见 [broadcast-error](#broadcast-error)。

```bash
rg -n '\.push\(|PushError::Rejected\(Reject::NoRoute\)' -g '*.rs'
```

改前：

```rust,ignore
ctx.push(uid, ReportReady { id })?;
if let Err(PushError::Rejected(Reject::NoRoute)) = ctx.push(uid, ReportReady { id }).await {
    notify_by_mail(uid).await?;
}
```

改后：

```rust,ignore
ctx.push(uid, ReportReady { id }).await?;
if !ctx.push(uid, ReportReady { id }).await? {
    notify_by_mail(uid).await?;
}
```

迁移：通知类推送写 `ctx.push(uid, event).await?;`，离线时请求照常成功；要把离线报给调用方的接口写 `if !ctx.push(uid, event).await? { return Err(Reject::NoRoute.into()); }`；匹配 `Err(PushError::Rejected(Reject::NoRoute))` 的分支改为匹配 `Ok(false)`。

直接用 Fabric 的代码：`FabricHandle::push_user` 返回 `Result<(), UserPushError>`，离线仍是 `NoRoute`；未 ack 的 `tell(Dest::User)` 在收敛扇出中任一候选接纳即返回 `Ok`，同一 uid 扇出被抑制且没有否定确认、或有成员却没有可投递候选时返回 `Busy`（原为 `NoRoute`）。

## errors

引入提交：`634ab475`（2026-10-03）、`3362a520`（2026-10-03）、`ad067439`（2026-10-05）、`715f6ab9`（2026-10-05）、`efe29e85`（2026-10-06）、`ed7796f2`（2026-10-07）

错误分类由 `CallFailure` 推导 HTTP 状态：确定没有执行的（`NotExecuted`）一律 503，可能已执行的（`Indeterminate`）是 504、502 或 500，结局已定的（`Settled`）用各自的固定状态码。

| 改动 | 迁移 |
|---|---|
| `AppErr::message` 改名为 `AppErr::internal(detail)`，响应体固定为 `internal error`，`detail` 只进日志；`From<String>` 与 `From<&str>` 同样不把文本写进响应 | 要把文案给客户端的 500 写 `AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, msg)` |
| `AppErr::from(Reject)` 的响应体改为 JSON `{"error":"<code>","message":"<说明>"}` | 按文本判断的客户端改读 `error` 字段 |
| `AppErr` 增加字段级错误 `fields`，dispatch 与 Resident 业务错误的 wire 形状随之变化 | N>1 滚动升级时整批替换 binary |
| `TaskStoreError::Overloaded` 的 code 由 `task_storage_unavailable` 改为 `task_storage_overloaded` | 按 code 分支的客户端补上新值 |
| `TaskControlError::Timeout` 不再可重试（504）；`Closed`、`CronScheduleError::NoExecutor` 等改为可重试（503） | 按 `class()` 或状态码重试的代码复核分支 |
| `#[dispatch]` 的框架错误改为 `kxed::dispatch::DispatchError`，函数错误类型需要 `From<DispatchError>` | 自定义错误枚举加一个 `Dispatch(DispatchError)` 变体 |
| 面向应用的公开错误枚举是 `#[non_exhaustive]`，清单与豁免见 [DESIGN 第 3 节](DESIGN.md#3-facade-和-prelude) | 跨 crate 的 `match` 加通配臂 |
| `Valid<Json<T>>` 与 `Valid<Form<T>>` 读请求体失败（超过 body 上限的 413 等）改为带 code `invalid_body` 的 JSON 响应，原为 `text/plain` 原文 | 按响应体文本判断的客户端改读 `error` 字段 |

```bash
rg -n 'AppErr::message|From<AppErr> for|task_storage_unavailable' -g '*.rs'
```

改前：

```rust
return Err(AppErr::message(format!("upstream failed: {error}")));
```

改后：

```rust
return Err(AppErr::internal(format!("upstream failed: {error}")));
```

本节的 `task_storage_overloaded` 后来改名，现行写法见 [error-code-domains](#error-code-domains)。

## app-err-failure-class

引入提交：`effb70f4`（2026-10-08）

由框架错误转来的 `AppErr`（`app_err_of`，现名见 [error-mapping-direction](#error-mapping-direction)，与各 `From<..> for AppErr`）经 `AppErr::with_failure` 记下来源的 `class()` 与 `may_have_executed()`，`CallFailure for AppErr` 优先用记下的值，不再只按状态码推导。

| 改动 | 迁移 |
|---|---|
| `dispatch_panic`、`dispatch_reply_encode`、`dispatch_failed`、`resident_panic` 等 500 由 `Settled` 改为 `Indeterminate`，idempotent 档的 `CallRetry`（现行写法 `CallRetry::new(n).idempotent()`）会重发；`TaskFailure::Panic` 等已执行的结局转成 `AppErr` 后 `may_have_executed()` 为真 | 按 `class()` 或 `may_have_executed()` 分支处理 500 的代码复核是否允许重发；错误码现名见 [error-code-names](#error-code-names) |
| `AppErr` 的 wire 形状增加第 7 元素 `failure`（`Option<(FailureClass, bool)>`），与状态码矛盾时解码失败；dispatch 应答与 Resident 业务错误的 wire 随之变化 | N>1 滚动升级时整批替换 binary |
| 手写 `CallFailure` 的业务错误枚举 | 可以改用 `#[derive(kxed::CallFailure)]`，属性表见 [SPEC 第 7.8 节](SPEC.md#78-result-dispatch) |

```bash
rg -n 'CallFailure::class|may_have_executed|FailureClass::Settled' -g '*.rs'
```

改前，`dispatch_panic` 被当成不可能重发的结局：

```rust
assert_eq!(CallFailure::class(&AppErr::from(DispatchError::Panic)), FailureClass::Settled);
```

改后：

```rust
assert_eq!(CallFailure::class(&AppErr::from(DispatchError::Panic)), FailureClass::Indeterminate);
```

## non-exhaustive-plugin-errors

引入提交：`ed7796f2`（2026-10-07）

官方 plugin、capability 与 Livecell 面向应用的错误枚举补上 `#[non_exhaustive]`，以后新增变体不再是破坏性变化。

| 改动 | 迁移 |
|---|---|
| `ObjectStoreError`、`AuthError`、`PasswordVerifyError`、`AuthorizationError`、`CsrfError`、`AccountError`、Fly 的 `StoreError`、`EventJsonError`、`PresenceStartError`、`PresenceShutdownError`、`DocumentError`、`I18nError`、`AssetDirError` 加 `#[non_exhaustive]` | 跨 crate 的 `match` 加通配臂 |
| `CsrfError::Unavailable` 转出的 503 带 code `csrf_unavailable`，原来不带 code | 按 code 分支的客户端补上新值 |

```bash
rg -n '(AuthError|AccountError|CsrfError|EventJsonError|ObjectStoreError|AuthorizationError|PasswordVerifyError|StoreError|PresenceStartError|PresenceShutdownError|DocumentError|I18nError|AssetDirError)::' -g '*.rs'
```

改前：

```rust
match error {
    AuthError::Unauthorized => StatusCode::UNAUTHORIZED,
    AuthError::Invalid => StatusCode::BAD_REQUEST,
    AuthError::Capacity => StatusCode::TOO_MANY_REQUESTS,
    AuthError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
}
```

改后：

```rust
match error {
    AuthError::Unauthorized => StatusCode::UNAUTHORIZED,
    AuthError::Invalid => StatusCode::BAD_REQUEST,
    AuthError::Capacity => StatusCode::TOO_MANY_REQUESTS,
    AuthError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    _ => StatusCode::INTERNAL_SERVER_ERROR,
}
```

## dispatch-no-executor

引入提交：`9bf08a25`（2026-10-07）

`DispatchError::NoRoute` 改名为 `DispatchError::NoExecutor`，与 `Reject::NoRoute`（目标 uid、连接或 kind 不存在，404）分开。它表示此刻集群里没有接纳新工作的执行进程：执行进程尚未加入、全部离开或在 drain，或改投候选用尽。执行进程加入后重发可成功。

| 改动 | 迁移 |
|---|---|
| Rust 变体 `DispatchError::NoRoute` 改名 `DispatchError::NoExecutor` | 按新名替换 |
| HTTP 响应的 code 由 `dispatch_no_route` 改为 `dispatch_no_executor`，message 改为 `no process accepts dispatch work`；状态码 503 带 `Retry-After: 1`，分类 `NotExecuted` | 按 code 分支的客户端改匹配 `dispatch_no_executor`，按 503 退避重发 |
| `DispatchError` 加 `#[non_exhaustive]` | 跨 crate 的 `match` 加通配臂，同 [errors](#errors) |

postcard 按变体序号编码，改名不改 wire。

```bash
rg -n 'DispatchError::NoRoute|dispatch_no_route' -g '*.rs' -g '*.ts' -g '*.js'
```

改前：

```rust
Err(DispatchError::NoRoute) => retry_later(),
```

改后：

```rust
Err(DispatchError::NoExecutor) => retry_later(),
```

## macros

引入提交：`0a2f8adf`（2026-10-03）、`a3ee2690`（2026-10-05）、`ce9bfb7f`（2026-10-05）、`71c66df6`（2026-10-06）、`b797d009`（2026-10-06）、`62fc073e`（2026-10-08）

| 宏 | 改动 | 迁移 |
|---|---|---|
| `#[task]` | `kind` 参数删除；新增 `aliases`；错误类型取自 impl 块里 `run`、`map`、`reduce` 返回的 `Result`，`error` 参数已删除 | 删掉 `kind = N`；宏位置与错误类型的现行写法见 [task-impl-block](#task-impl-block) |
| `#[resident]` | `messages`、`call`、`reply` 参数删除，每种消息的 `impl Handles<M>` 标 `#[handles]`；`error` 可省，缺省 `AppErr`；`kind` 删除；`activate` 按引用拿 `&ResidentCtx` | 见下面的改前改后；删掉 `kind = N`，wire 键由名字派生，改类型名时写 `name = "OldName"` 固定原名字（参数名见 [declaration-names](#declaration-names)），换名字等于换一类实体 |
| `#[dispatch]` | 首参必须是 `ctx: &AppCtx`；全部函数共用一个 wire kind，按名字派生的 64 位键区分；`kind` 删除 | `async fn f(x: T)` 改为 `async fn f(ctx: &AppCtx, x: T)`；删掉 `kind = N`，改函数名时写 `name = "old_name"` 固定原名字 |
| `#[on]` | 签名为 `(event)` 或 `(ctx: &AppCtx, event)`，返回 `()` 或 `Result<(), E>`；新增 `durable` | `async fn h(event: E, ctx: AppCtx)` 改为 `async fn h(ctx: &AppCtx, event: E)`；首参在宏里按 `#[dispatch]` 的同一规则校验，末段必须是 `AppCtx` 的不可变引用（`durable` 订阅另可写 `&TaskCtx`，见 [events](#events)），非 durable 订阅写 `&TaskCtx` 或写类型别名 `&Ctx` 都报 `#[on]` 签名错误，改写成 `&AppCtx` |
| `#[task]`、`#[event]`、`#[dispatch]` | 缺省名字不再带 `module_path!()` 前缀，现行规则见 [declaration-names](#declaration-names) | 已落库的持久 Task 写显式 `name`，或用 `#[task(aliases = [..])]` 认领旧名字；`#[event]` 与 `#[dispatch]` 没有 `aliases`，写显式 `name` 固定旧值 |
| `#[local]` | 删除 | 删掉该属性 |

`App::events` 与 `kxed::Events` 删除，`#[event]` 与 `#[on]` 声明即校验；`EventPlugin::new()` 不再接收参数。

```bash
rg -n 'messages = \[|kind = [0-9]|#\[local\]|\.events\(' -g '*.rs'
```

改前：

```rust
#[resident(messages = [Say => u64], error = String, max_call = 1024, max_reply = 1024)]
impl Resident for Room {
    async fn activate(ctx: ResidentCtx) -> Result<Self, String> {
        Ok(Room::default())
    }
}

impl Handles<Say> for Room {
    type Reply = u64;

    async fn handle(&mut self, Say(text): Say, _ctx: &ResidentCtx) -> Result<u64, String> {
        Ok(self.append(text))
    }
}
```

改后：

```rust
#[resident(max_call = 1024, max_reply = 1024)]
impl Resident for Room {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(Room::default())
    }
}

#[handles]
impl Handles<Say> for Room {
    type Reply = u64;

    async fn handle(&mut self, Say(text): Say, _ctx: &ResidentCtx) -> Result<u64, AppErr> {
        Ok(self.append(text))
    }
}
```

## plugin-api

引入提交：`7bc03d0a`（2026-10-03）、`17ed30c5`（2026-10-03）、`13e7bcaf`（2026-10-05）、`7eafd1f2`（2026-10-06）

本节提到的预检现在是 `./app config check`，见 [commands](#commands)。

`Plugin` 收敛为 7 个 lifecycle hook 与 3 种上下文，另有 `process_local_surfaces`、`check_config`、`check_type_config` 三个只读配置的判定方法，后两者让 `KXED_CONFIG_CHECK` 预检与 `start` 给出同一结论。`dependencies(&mut PluginDependencies)` 与 `cleanup_barrier()` 合并为 `declare(&mut PluginDeclaration)`；`start` 与 `ready` 共用 `PluginRun`，`begin_drain`、`drain` 与 `shutdown` 共用 `PluginStop`，`build` 拿 `&mut PluginBuild`。`PluginStart`、`PluginReady`、`PluginDrain`、`PluginShutdown` 删除。hook 写 `async fn`，`PluginFuture` 删除；上下文的 `state::<T>()` 改名 `require_state::<T>()`，返回 `PluginResult<Arc<T>>`。`provide` 与 `seal_http_pipeline` 在错误阶段返回 `PluginError::WrongPhase`。停止阶段超时先取消 `stop_token()`，宽限后丢弃 future，被丢弃的阶段经 `shutdown` 里的 `ctx.abandoned()` 报告。`kxed::PluginRoutes` 删除，统一用 `kxed::net::WsRoutes`。

```bash
rg -n 'PluginDependencies|PluginStart|PluginReady|PluginDrain|PluginShutdown|PluginFuture|fn dependencies|fn cleanup_barrier|\.state::<' -g '*.rs'
```

改前：

```rust
impl Plugin for ArchivePlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<SearchPlugin>();
    }

    async fn start(&mut self, ctx: PluginStart) -> PluginResult {
        let db = ctx.state::<DatabaseConnection>()?;
        Ok(())
    }
}
```

改后：

```rust
impl Plugin for ArchivePlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require::<SearchPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let db = ctx.require_state::<DatabaseConnection>()?;
        Ok(())
    }
}
```

## async-handlers

引入提交：`c9f4b2e8`（2026-10-03）

Task 与 Resident handler 改为 `async fn`：`NormalTask::run`、`MapTask::map`、`MapReduceTask::{map, reduce}` 与 `Resident::{activate, handle, tick, deactivate}` 返回 `impl Future + Send`，不再手写 `Box::pin` 与显式生命周期。`MapReduceTask::reduce` 由 `&mut self` 改为 `self`；`ResidentFuture` 不再公开，`TaskFuture` 移出 prelude。

```bash
rg -n 'TaskFuture|ResidentFuture|Box::pin\(async move' -g '*.rs'
```

改前：

```rust
fn run(self, ctx: TaskContext) -> TaskFuture<'static, Result<u32, AppErr>> {
    Box::pin(async move { Ok(self.count()) })
}
```

改后：

```rust
async fn run(self, _ctx: &TaskCtx) -> Result<u32, AppErr> {
    Ok(self.count())
}
```

## task-storage

引入提交：`53f9a027`（2026-10-03）、`54efbeba`（2026-10-04）、`ff0b1347`（2026-10-04）、`da0fd602`（2026-10-05）、`de53490d`（2026-10-05）、`710feada`（2026-10-06）、`f7cb4634`（2026-10-10）

自定义 `TaskStore` 与测试包装 store 要跟上 trait 的变化，持久数据由框架在启动时补列，不需要手工迁移，但滚动升级要整批替换。

| 改动 | 迁移 |
|---|---|
| `TaskStore::inspect` 返回 `Inspection::{Found, Expired, Absent}`，`prune` 新增 `grace` 参数 | 同步两个签名 |
| 新增必需方法 `hold_unexplained`、`clock`、`identity_census`（之后改名 `name_census`，见 [declared-names-report](#declared-names-report)），以及 supertrait `DeadLetterStore` | 自定义 store 补实现 |
| 新增必需方法 `status_census`，见 [task-backlog-status](#task-backlog-status) | 自定义 store 补实现，包装 store 转发 |
| `TaskAdmission` 新增 `priority` 与 `trace: Option<TraceContext>` | 结构体字面量补这两个字段 |
| `TaskStatus` 新增 `Dead` | 穷举匹配补分支 |
| `ClaimedTasks` 新增 `contended: bool`：有仍可推进的任务因其他事务持锁被跳过而没有领到时为 `true`，dispatcher 据此按存储退避重领 | 结构体字面量补 `contended`；用行锁跳过的自定义 store 如实填写，包装 store 转发内层的 `claim_rounds` |
| `TaskSettings::control_deadline` 与 `storage_poll_interval` 改为 `Option<Duration>`，读取改用同名方法；前者后来改名 `control_timeout`，见 [task-settings-fields](#task-settings-fields) | 赋值写 `Some(d)`，读取加 `()` |
| SQL 表 `kxed_task_records` 新增 `cp_generation`、`cp_attempt`、`cp_sequence`、`unexplained`、dead_unix_millis（现名 `dead_unix_ms`，见 [duration-suffixes](#duration-suffixes)）、`priority` 与 `trace_parent` 列 | 启动时自动补列；回退到旧 binary 前先清理死信 |
| Redis ready 集合改为每个（声明, 优先级）一个，脚本回复改为 `[nonce, reply]` | 升级前让待执行任务跑完，或换新 namespace |
| 带租约的远端执行帧版本由 3 升到 4，`REQUEST_ENVELOPE_OVERHEAD` 增加 26 字节 | 声明的最大输入随之减少 26 字节 |
| 终态记录过了 `tasks.results.ttl` 后再留一个宽限期才删除，宽限期内读成 410 `task_result_expired` | 把 410 当作「结果已过期」处理 |

```bash
rg -n 'impl TaskStore for|TaskAdmission \{|ClaimedTasks \{|control_deadline|storage_poll_interval|TaskStatus::' -g '*.rs'
```

改前：

```rust
settings.control_deadline = Duration::from_secs(1);
let wait = settings.storage_poll_interval;
```

改后：

```rust
settings.control_timeout = Some(Duration::from_secs(1));
let wait = settings.storage_poll_interval();
```

## cron-time-zone

引入提交：`ed7796f2`（2026-10-07）

`CronSchedule::parse` 接受首个 token `CRON_TZ=<IANA 名>`，按该时区的本地墙钟排程，`CronSchedule::time_zone()` 返回规范名；不带前缀的计划按 UTC 解释，持久格式与 schedule id 不变。夏令时拨快跳过的本地时刻当天不触发，拨回重复的本地时刻只在较早的一次触发。

| 改动 | 迁移 |
|---|---|
| 带时区的计划写成持久模板 format 5；不支持时区的旧版本读到时在 `CronSchedule` 反序列化阶段按 `CorruptRecord` 拒绝，不会按 UTC 误触发 | 全部进程升级之后再注册带 `CRON_TZ=` 的计划；回滚到旧版本前先取消这些计划 |
| 显式内存模式下 `CronAdmitRequest.expression` 带 `CRON_TZ=` 前缀，旧对端解析失败后回 `Rejected`，HRW 选到旧进程时这条计划没有 owner | 同上，混合版本集群里不注册带时区的计划 |
| 原先在应用里把本地时间换算成 UTC 表达式的计划 | 可以改写成 `CRON_TZ=` 形式；改写后 schedule id 随时区变化，旧计划需先取消 |

```bash
rg -n 'CRON_TZ=|CronSchedule::parse|schedule_cron' -g '*.rs'
```

改前，按上海时间工作日 9 点手工换算成 UTC：

```rust
let schedule = CronSchedule::parse("0 1 * * 1-5")?;
```

改后：

```rust
let schedule = CronSchedule::parse("CRON_TZ=Asia/Shanghai 0 9 * * 1-5")?;
```

## cron-numeric-weekday

引入提交：`81d086a5`（2026-10-08）

`CronSchedule::parse`、`FromStr` 与 serde 反序列化对 6、7 字段中 day-of-week 任一逗号项在 `/` 之前含数字的写法返回 `TriggerError::CronSyntax`；`*`、`?`、`*/2` 与 `SUN`-`SAT` 名称照常接受。原因是 crontab 的 1 是周一，6、7 字段 cron 的 1 是周日，同一串数字随字段数换义。新增 `CronSchedule::parse_normalized`，读回 `normalized()` 的 7 字段引擎编号形式。`normalized()` 文本、内存计划 id、已落库计划与滚动升级期间旧节点交来的计划含义都不变。

```bash
rg -n --pcre2 '"(CRON_TZ=\S+ )?([0-9*/,?A-Za-z-]+ ){5}[^" /]*[0-9][^" ]*( [0-9*/,?-]+)?"' -g '*.rs' -g '*.toml' -g '*.yaml' -g '*.json'
rg -n 'normalized\(\)' -g '*.rs'
```

迁移有三种：按原引擎编号改写名称，保持原含义（1=SUN、2=MON、3=TUE、4=WED、5=THU、6=FRI、7=SAT）；改写成 5 字段 crontab 编号（1 是周一）；持久 Cron 的 id 由表达式字面派生，改写会得到新 id 并留下仍在触发的旧计划，需要沿用原 id 时改用 `CronSchedule::parse_normalized`：7 字段原样传入，6 字段先在末尾补 ` *`（与 `normalized()` 的字面展开相同），含义与 id 都不变。把 `normalized()` 结果交回 `parse` 的代码改用 `parse_normalized`。

改前：

```rust
let schedule = CronSchedule::parse("0 0 9 * * 2-6 *")?;
```

改后：

```rust
let schedule = CronSchedule::parse("0 0 9 * * MON-FRI *")?;
```

## events

引入提交：`71c66df6`（2026-10-06）、`da6d8008`（2026-10-07）、`e5eee870`（2026-10-08）、`977d90d9`（2026-10-09）、`afec546e`（2026-10-09）、`8dcb6060`（2026-10-09）、`e02bd4b7`（2026-10-10）、`48868307`（2026-10-10）、`2e64f699`（2026-10-10）、`204fda5e`（2026-10-12）、`2ec097eb`（2026-10-13）

本节是上列提交里 Event 发布的变化，按现行写法给出改法，不必逐个提交迁移；`broadcast` 改为 future 见 [broadcast-error](#broadcast-error)。发布只有一个入口 `ctx.emit(event)`，返回实现 `Future` 的 `Emit<'_, E>`，可链式 `.key(k)`、`.maybe_key(..)`、`.within(&txn)`，`.await` 后按订阅者种类投递：每个 `#[on(E, durable)]` 订阅者各接纳一条名为 `kxed.event.durable` 的持久 Task，缺省与 `every_process` 订阅者普通投递。不带 `.within` 立即派发；带 `.within(&txn)` 时全部订阅者在事务提交后才执行，回滚则一个都不执行，没有 durable 订阅者的事件也一样，并总要求 SQL Task 存储。不带 `.within` 且没有 durable 订阅者时不要求 Task 存储。给已上线的事件新增 durable 订阅者时发布写法不用改，发布结果的变化见 [Event 教程](guide/07-events.md#durable-订阅)。

旧 rev 上的写法与改法：

| 改前 | 改后 |
|---|---|
| 同步的 `ctx.emit(e)?`，返回 `Result<(), Reject>`，不执行 durable 订阅者（只计 `kxed_event_durable_skip_total`） | `ctx.emit(e).await?`，返回 `Result<(), EmitError>`，投递全部订阅者；所在函数必须是 async |
| `let _ = ctx.emit(e);` | `let _ = ctx.emit(e).await;`；旧写法现在被 clippy 的 `let_underscore_future` 指出，运行时丢弃 `Emit` 也写 warn，事件仍不发布 |
| `ctx.emit_durable(e)`、`ctx.emit_durable_with_key(key, e)` | `ctx.emit(e)`、`ctx.emit(e).key(key)` |
| `ctx.emit_durable_in(&txn, e)`（更早传连接）、`ctx.emit_durable_in_with_key(&txn, key, e)` | `ctx.emit(e).within(&txn)`、`ctx.emit(e).key(key).within(&txn)`，`txn` 由 `connection.begin().await?` 得到，之后 `txn.commit().await?` |
| `AppCtxDurableEvents`、`EmitDurable`、`EmitDurableError` | `AppCtxEvent`、`Emit`、`EmitError`（trait 名见 [ctx-trait-names](#ctx-trait-names)）；`EmitError::reject()` 取出 Event 自身的拒收，转成 `AppErr` 的状态码与 code 不变 |
| 按 `Err(Reject::Busy)` 匹配 emit 结果 | `error.reject() == Some(Reject::Busy)` |
| durable 订阅里 `ctx.durable_delivery_key()` 返回 `Option` | 订阅首参写 `ctx: &TaskCtx`，用 `ctx.delivery_key()` |
| 按 `Submit(TooLarge)` 判定载荷超限 | `Encode(Reject::TooLarge)`（413）：有 durable 订阅者或带 `.within` 时，每条投递记录在提交任何一条之前按 `kxed::limits::MAX_TASK_INPUT_BYTES`（63,001 bytes，`tasks.ready.bytes` 更小时取它）判定，有效载荷比 Event 帧小约 2.5 KiB |
| 带 `.within` 时缺省与 `every_process` 订阅者在 `.await` 时就派发，事务回滚后也已执行；没有 durable 订阅者时 `.within` 不起作用 | 全部订阅者在提交后执行；`.within` 总要求 SQL Task 存储，Redis、显式内存模式或没有打开的存储返回 500 `event_transaction_unsupported` |
| `use kxed::event::EventService`、`EventMetricsSnapshot` | facade 不再导出；读 Event 指标走 `/metrics`，自定义 assembly 直接依赖 `kxed-event` |

`.within` 的事务里除每个 durable 订阅者一条记录外，另写一条提交后派发缺省与 `every_process` 订阅者的 `kxed.event.durable` 记录；它没有一方接纳时以 `event_committed_not_accepted`（`NotExecuted`）退避重试，用尽后进死信。旧版本进程也会领取这条记录，按 `HandlerMissing` 失败并消耗重试次数，新旧版本混跑期间带 `.within` 的发布因此可能进死信、缺省与 `every_process` 订阅者不执行：升级完成后用 `TaskService::requeue_dead` 重新入队，或在升级窗口内先不写 `.within`。事务内某条记录接纳失败时错误保留单条 `Submit` 的分类，不报 `PartiallyAdmitted`，调用方回滚事务后已写的记录一起撤销。`.within` 只收 `&sea_orm::DatabaseTransaction`，传连接池或普通连接编译失败。key 的合法性在 `.await` 时判定，非法时返回 `EmitError::Submit(..)`。durable 订阅的首参可以是 `&AppCtx` 或 `&TaskCtx`，只有 durable 订阅能写 `&TaskCtx`。`#[on(E, every_process)]` 订阅里的 `ctx.emit(..)` 一律返回 `EmitError::Submit(TaskSubmitError::ForbiddenOrigin)`（500 `task_forbidden_origin`），事件没有 durable 订阅者、不带 `.within` 时也一样：由发出原事件的代码一并 emit，只为通知连接改用 `ctx.broadcast(..).await`，需要只执行一次时把订阅改成 `#[on(E)]` 或 `#[on(E, durable)]`。同一事件既调用旧的普通 emit 又调用 `emit_durable` 的发布方只留一个 `ctx.emit`，否则缺省订阅者执行两次。fanout 不为 durable 订阅者建队列，`kxed_event::EventService` 新增 `accept_traced`；任何链接 facade 的 binary 都带上 `kxed.event.durable` 这条 Task 声明，存在 durable 订阅者或其他 Task 声明，或 `tasks.storage.url` 指向缺省文件与内存 SQLite 以外的 SQL 库时，默认 assembly 打开 Task 存储（见 [task-storage-open](#task-storage-open)）。

命令进程里 `ctx.emit(event)` 不在命令进程本机执行缺省与 `every_process` 订阅者：

| 事件的订阅者 | 改前 | 改后 |
|---|---|---|
| 只有缺省或 `every_process` | 在命令进程里执行，返回 `Ok` | `EmitError::Emit(Reject::Closed)`，503、code `closed`，命令以 69 退出 |
| durable 与其余两类混合 | durable 由服务进程执行，其余在命令进程里执行 | durable 由服务进程执行，其余不执行，命令成功并写一条 warn |
| 只有 durable，或没有订阅者 | 不变 | 不变 |

命令里要让全部订阅者执行的发布写 `.within(&txn)`，由服务进程在提交后派发；或把订阅改成 `durable`；或提交一个 Task，在它的 `run` 里 `emit`。

```bash
rg -n 'emit_durable|EmitDurable|AppCtxDurableEvents|durable_delivery_key|kxed::event::Event(Service|MetricsSnapshot)|\.emit\(|Err\(Reject::|Submit\(TooLarge\)' -g '*.rs'
rg -n 'let _ = .*\.emit\(' -g '*.rs'
rg -n '#\[on\(|every_process' -g '*.rs'
```

改前：

```rust,ignore
#[on(Audited)]
async fn ledger(event: Audited, ctx: AppCtx) {
    record(&ctx, event).await;
}

ctx.emit(OrderPlaced { id })?;
let _ = ctx.emit(CacheInvalidated { id });
ctx.emit_durable(OrderPaid { id }).key(format!("order:{id}")).within(&txn).await?;
assert_eq!(ctx.emit(Notice), Err(Reject::Busy));

#[on(CacheInvalidated, every_process)]
async fn refresh(ctx: &AppCtx, event: CacheInvalidated) -> Result<(), AppErr> {
    ctx.emit(Refreshed { key: event.key }).await?;
    Ok(())
}
```

改后，要求至少一次执行时声明 `durable`：

```rust,ignore
#[on(Audited, durable)]
async fn ledger(ctx: &AppCtx, event: Audited) -> Result<(), AppErr> {
    record(ctx, event).await
}

ctx.emit(OrderPlaced { id }).await?;
let _ = ctx.emit(CacheInvalidated { id }).await;
ctx.emit(OrderPaid { id }).key(format!("order:{id}")).within(&txn).await?;
assert_eq!(ctx.emit(Notice).await.unwrap_err().reject(), Some(Reject::Busy));

#[on(CacheInvalidated, every_process)]
async fn refresh(_event: CacheInvalidated) {
    // 只做本进程内的事；需要通知其他订阅者时由发出 CacheInvalidated 的代码一并 emit Refreshed。
}
```

迁移：按上表改写；`ctx.emit(e).after_side_effect()?` 改为 `ctx.emit(e).await.after_side_effect()?`；用投递键去重的 durable 订阅把首参改成 `&TaskCtx`；穷举匹配 `EmitError` 的代码沿用 `_` 分支；依赖「带 `.within` 时缓存失效等订阅立即执行」的代码改为在提交后读取，或去掉 `.within`。

`#[on(E, durable)]` 返回 `Result<(), E2>` 时要求 `E2: CallFailure`：`String`、`anyhow::Error`、`Box<dyn Error>` 编译失败，报错位置在返回类型上，改成 `AppErr` 或 `#[derive(CallFailure)]` 的错误枚举。

`AppErr` 没有记录分类时，4xx 是 `Settled`，不再重试、直接进 `kxed.event.durable` 死信；5xx 按退避重试，`AppErr::internal(..)`、io 错误与 `String` 转来的 500 也重试。确定不可恢复的失败如果以 `AppErr::internal` 返回，会重试满 10 次才进死信，改成 4xx 或 `#[derive(CallFailure)]` 的 `Settled` 变体。

```bash
rg -n 'AppErr::internal' -g '*.rs'
```

改前：

```rust
return Err(AppErr::internal("order was deleted"));
```

改后：

```rust
return Err(AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, "order was deleted"));
```

缺省 `#[on(E)]` 与 `durable` 订阅里的 `ctx.submit`、`schedule_cron` 不返回 `ForbiddenOrigin`，只有 `#[on(E, every_process)]` 与由它里面的 `emit` 触发的订阅返回它（订阅缺省的变化见 [event-on-default](#event-on-default)）。原先为了绕开限制在发出 Event 一侧提交的 Task，可以改成在 durable 订阅里派生（outbox 写法）。`kxed_resident_call_from_event_total` 只统计这两种订阅里发起的 Resident 调用。

本节的 `task_forbidden_origin`、`event_committed_not_accepted` 后来改名，现行写法见 [error-code-domains](#error-code-domains)。

## templates-rendered

引入提交：`da6d8008`（2026-10-07）

`AppCtxTemplates::render_template` 与 `Templates::render` 的返回值从 `Html<String>` 改为 `Rendered`。`Rendered` 实现 `IntoResponse`，直接从 handler 返回的写法不用改；声明了 `Result<Html<String>, AppErr>` 返回类型或读 `.0` 取文本的代码编译失败。

转义与响应类型按模板名判定，判定前先去掉 `.j2`、`.jinja`、`.jinja2` 后缀：`.html` 与 `.htm` 按 HTML 转义并返回 `text/html`，`.xml` 按 HTML 转义并返回 `application/xml`，其余不转义并返回 `text/plain`。以前只有 `.html` 与 `.xml` 转义，且全部返回 `text/html`；`.htm` 与 `page.html.j2` 这类模板现在会转义变量，非 HTML 模板的 `Content-Type` 也随之变化。

```bash
rg -n 'render_template|Html<String>' -g '*.rs'
```

改前：

```rust
async fn home(ctx: AppCtx) -> Result<Html<String>, AppErr> {
    ctx.render_template("home.html", json!({ "user": "ada" }))
}
let text = ctx.render_template("mail.txt", context)?.0;
```

改后：

```rust
async fn home(ctx: AppCtx) -> Result<Rendered, AppErr> {
    ctx.render_template("home.html", json!({ "user": "ada" }))
}
let text = ctx.render_template("mail.txt", context)?.into_body();
```

## resident-call-future

引入提交：`da6d8008`（2026-10-07）、`7cb79ff8`（2026-10-10）

`ResidentRef::call`、`call_until` 与 `notify` 改为普通方法，返回 `ResidentCallFuture<'_, R, Reply>`、`ResidentNotifyFuture<'_, R>`，`.await` 之后才发出调用；消息是否登记在方法调用处检查，漏写 `#[handles]` 时报一条指向方法调用的 `` `{R}` does not handle `{M}` ``，不再出现「remove the `.await`」的建议。用 `#[resident]` 加 `#[handles]` 的代码不用改。手写 `impl Resident` 的 `type Call`、`type Reply` 要满足 `Send + Sync`，不能含 `Cell`、`RefCell`；把返回值写成具体 future 类型的地方改为 `ResidentCallFuture<'_, R, <M as ResidentMessage<R>>::Reply>` 与 `ResidentNotifyFuture<'_, R>`，第三个类型参数原来是消息类型 `M`，现在是 reply 类型。

```bash
rg -n 'type (Call|Reply) =' -g '*.rs'
rg -n 'impl Resident for' -g '*.rs'
```

改前：

```rust
impl Resident for Room {
    type Call = RoomCall;
    type Reply = RoomReply;
    // RoomCall 含 Cell<u32>
}
```

改后：

```rust
impl Resident for Room {
    type Call = RoomCall;
    type Reply = RoomReply;
    // RoomCall 改用 u32 或 AtomicU32
}
```

## resident-not-registered

引入提交：`7ca1bd4c`（2026-10-07）

`ResidentCallError::NotRegistered` 表示 owner 不认识这个 Resident 名字或消息名，滚动升级期新进程调用旧 owner 时出现，handler 没有执行。它的分类由 `Settled` 改为 `NotExecuted`：HTTP 由 500 改为 503 并带 `Retry-After: 1`，code 仍是 `resident_not_registered`。框架自动重试的集合不变，仍只有 `Unavailable` 与 `Busy`；`CallRetry` 会重发这类结局。本进程的 `ResidentError::NotRegistered`（本机未声明该类型）仍为 500，code 见 [resident-not-declared](#resident-not-declared)。

按状态码 500 或 `class() == FailureClass::Settled` 把 `resident_not_registered` 当永久失败的调用方，改为按 503 退避重发。

```bash
rg -n 'resident_not_registered|ResidentCallError::NotRegistered' -g '*.rs'
```

改前：

```rust
match error {
    ResidentCallError::NotRegistered => return Err(AppErr::internal(error)),
    other => return Err(other.into()),
}
```

改后：

```rust
// NotRegistered 与 Unavailable 同为 NotExecuted，按 503 退避重发
return Err(error.into());
```

## auth-json-rejections

引入提交：`ba194701`（2026-10-07）

框架的认证与授权拒绝从 `text/plain` 改为带 code 的 JSON，与其余框架错误同一形状。`Authenticated<G>` 提取器、`ctx.grants()` 与 `Grants::require_*`、`AuthPlugin` 与 `AuthorizationPlugin` 的中间件统一返回 401 `unauthorized`、403 `forbidden`、503 `authentication_unavailable` 或 `authorization_unavailable`；中间件的 400 改为 `ambiguous_request_path`、`conflicting_credentials`、`invalid_request_path`。所有 401 响应（包括业务自己构造的 401）都带 `WWW-Authenticate: Bearer realm="kxed"`。`RequestContext` 的提取器拒绝类型由 `(StatusCode, &'static str)` 改为 `AppErr`，取不到时返回 503 `request_context_unavailable`。新增构造 `AppErr::unauthorized()`、`forbidden()`、`authentication_unavailable()`、`authorization_unavailable()`，code 与方法同名。

按响应体原文 `unauthorized`、`forbidden` 判定的客户端改为读 JSON 的 `error` 字段；业务里手写的 401、403 改用新构造。

```bash
rg -n '"unauthorized"|"forbidden"|"authentication unavailable"|"authorization unavailable"|text/plain|Rejection = \(StatusCode' --glob '*.rs' --glob '*.ts'
```

改前：

```rust
let user = ctx.identity().ok_or_else(|| AppErr::new(StatusCode::UNAUTHORIZED, "unauthorized"))?;
```

改后：

```rust
let user = ctx.require_identity().await?;
```

本节的 `ambiguous_request_path`、`conflicting_credentials` 后来改名，现行写法见 [error-code-domains](#error-code-domains)。

## object-store-errors

引入提交：`ba194701`（2026-10-07）

`ObjectStoreError` 实现 `CallFailure`，转换后的响应改为带 code 的 JSON：暂不可用 503 `object_store_unavailable`，对象不存在 404 `object_store_not_found`，其余 500 `object_store_error`，响应文本固定，存储原文只进日志。plugin 未注册时 `object_stores()`、`render_template` 与 `CsrfToken` 等 Session 提取器返回 500 `state_missing`，与 `require_state` 一致，原为纯文本 `internal error`；错误码现名见 [error-code-names](#error-code-names)。

按纯文本响应体断言这几类错误的测试与客户端改为读 JSON 的 `error` 字段。错误码 `object_store_error` 与访问器 `object_stores()` 后来改名，现行写法见 [object-store-names](#object-store-names)。

```bash
rg -n 'object store is unavailable|object not found|object_stores\(\)|TemplatesPlugin is not installed|SessionPlugin is not installed' --glob '*.rs'
```

改前：

```rust
assert_eq!(body, "object store is unavailable");
```

改后：

```rust
assert_eq!(body, r#"{"error":"object_store_unavailable","message":"object store is unavailable"}"#);
```

## broadcast-error

引入提交：`ba194701`（2026-10-07）、`7cb79ff8`（2026-10-10）、`2ec097eb`（2026-10-13）

`broadcast(topic, event)` 在 `AppCtx`、`Ws`、`Tcp`、`Udp`、`TaskCtx`、`ResidentCtx` 等全部上下文上返回 future，与 `emit`、`push` 同一写法 `.await?`，`.await` 时才投递，不等远端确认。原来的同步写法 `ctx.broadcast(..)?;` 编译失败；`let _ = ctx.broadcast(..);` 能编译但不再投递（clippy 的 `let_underscore_future` 会指出），改成 `let _ = ctx.broadcast(..).await;`。

`AppCtxPush::broadcast` 的结果由 `Result<(), Reject>` 改为 `Result<(), BroadcastError>`（prelude 已引入）。`BroadcastError::Rejected(reject)` 是唯一的错误：本机连接与远程进程都没有接纳，分类、code 与状态码同内层 `Reject`。部分投递（已有目标接纳、其余路径被拒）与 `emit` 同一规则，返回 `Ok(())`，被拒的部分计入 `kxed_topic_partial_busy_total` 并写限频 warn；`ba194701` 里的 `PartiallyDelivered` 变体与 504 `broadcast_partially_delivered` 已删除。部分投递不能原样重发，否则已收到的连接会再收一次，返回 `Ok` 后调用方也不必重发。`?` 到 `AppErr` 的写法不用改；返回 `Result<_, Reject>` 并对 `broadcast` 使用 `?` 的函数，匹配 `Err(Reject::Busy)` 的代码，以及匹配 `PartiallyDelivered` 或 `broadcast_partially_delivered` 的代码与告警要改。

```bash
rg -n 'broadcast\(|PartiallyDelivered|broadcast_partially_delivered' --glob '*.rs' --glob '*.yaml'
```

改前：

```rust
match ctx.broadcast("room", event) {
    Ok(()) => {}
    Err(Reject::Busy) => retry_later(),
    Err(other) => return Err(other.into()),
}
```

改后：

```rust
match ctx.broadcast("room", event).await {
    Ok(()) => {}
    Err(BroadcastError::Rejected(Reject::Busy)) => retry_later(),
    Err(other) => return Err(other.into()),
}
```

迁移：每个 `broadcast(..)` 调用补 `.await`，所在函数改成 async；按上例改写错误匹配。

## fabric-wire

引入提交：`5e8be394`（2026-10-03）、`c37450f1`（2026-10-04）、`05399df0`（2026-10-04）、`a2a0321f`（2026-10-05）、`205a0f40`（2026-10-06）、`9d8d7479`（2026-10-08）

Fabric wire 不兼容旧版本，N>1 必须整批替换 binary。本节引入时 `HELLO_VERSION` 为 10（当前为 17，见 [app-err-violations](#app-err-violations)、[channel-rules](#channel-rules)、[presence-tracking](#presence-tracking)、[cluster-consistent-gossip](#cluster-consistent-gossip) 与 [task-forwarded-checkpoint](#task-forwarded-checkpoint)），旧版本进程在 preamble 阶段被拒并触发 `KxedFabricHelloVersionMismatch` 告警。版本 10 对应 `effb70f4` 把 `AppErr` 的 wire 布局从 6 元组改为 7 元组：那之后到版本 10 之前的 binary 仍自称 9，与 `effb70f4` 之前的 9 互相握手成功却解不开对方的 `AppErr`，这两段 rev 之间同样只能整批替换。TCP 先交换 5 字节明文 preamble，再做 `Noise_NNpsk0_25519_AESGCM_SHA256` 握手，gossip 每个 datagram 用 AES-256-GCM 封装加重放窗口；Tell 与 Ask 帧可带 25 字节 trace context，`kxed_fabric::Envelope` 新增 `trace: Option<[u8; 25]>`。

上文告警的现名见 [observability-vocabulary](#observability-vocabulary)。

| 改动 | 迁移 |
|---|---|
| 任一 bind 或 advertise 离开回环时必须配置 `fabric.psk`，至少 32 字节（`kxed_fabric::MIN_PSK_BYTES`） | 全部进程配置同一个随机值，例如 `openssl rand -hex 32` 的输出 |
| `FabricConfig::psk` 的类型改为 `Option<FabricPsk>`（类型现名 `FabricSettings`，见 [fabric-config-names](#fabric-config-names)） | direct assembly 写 `Some(FabricPsk::new(secret))` |
| `fabric.placement.quorum` 不再缺省为 1，`fabric.seeds` 非空时由 `fabric.placement.expected_nodes / 2 + 1` 推出 | 多进程部署写 `KXED__FABRIC__PLACEMENT__EXPECTED_NODES`，删掉 `PLACEMENT__QUORUM` |
| `Envelope` 结构体字面量 | 补 `trace: None` |
| `kxed_fabric::ConfigError` 改名 `FabricConfigError` | 按新名替换 |
| benchmark 删除 `KXED_BENCH_FABRIC_PSK` 与 `ORCH_CONFIG` 的 `psk` 字段 | 被测进程由 launcher 注入 PSK |

```bash
rg -n 'FABRIC__PSK|PLACEMENT__QUORUM|Envelope \{|FabricConfig \{'
```

改前：

```bash
KXED__FABRIC__SEEDS=10.0.0.2:7901,10.0.0.3:7901
KXED__FABRIC__PLACEMENT__QUORUM=2
```

改后：

```bash
KXED__FABRIC__SEEDS=10.0.0.2:7901,10.0.0.3:7901
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=3
KXED__FABRIC__PSK=<至少 32 字节的随机值>
```

## fabric-cluster-bind

引入提交：`ef5b58ce`（2026-10-07）

`fabric.cluster.bind` 的缺省值改为空：没有 `fabric.seeds` 时取 `127.0.0.1:0`，由内核分配端口，同机多个单进程应用不再争 7900/7901；有 seeds 时仍取 `127.0.0.1:7900`。`fabric.gossip.bind` 仍取 cluster bind 的同一 IP、端口加 1，cluster 端口为 0 时也取 0。显式配置的值照旧优先。

受影响的是两类部署：自己没有配置 seeds、却要被其他进程以固定地址（例如 `127.0.0.1:7901`）当作 seed 加入的进程；按固定 7900/7901 做探活或防火墙规则的单进程部署。两者都要显式设置 cluster bind，需要时再设 gossip bind。配置了 seeds 的多进程部署不受影响。

```bash
rg -n 'FABRIC__SEEDS|FABRIC__CLUSTER__BIND|7900|7901' -g '*.env' -g '*.yaml' -g '*.toml' -g '*.sh'
```

改前（首个进程不配 seeds，依赖缺省 7900/7901 被其他进程加入）：

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:8080 cargo run
```

改后：

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:8080 \
KXED__FABRIC__CLUSTER__BIND=127.0.0.1:7900 \
  cargo run
```

加入它的进程照旧写 `KXED__FABRIC__SEEDS=127.0.0.1:7901`。

## config-format

引入提交：`6d6616e2`（2026-10-03）、`a141bda4`（2026-10-03）、`e78c51a6`（2026-10-03）、`8c133aff`（2026-10-03）、`64b2669b`（2026-10-03）、`731a18a9`（2026-10-03）、`710feada`（2026-10-06）

本节提到的预检现在是 `./app config check`，见 [commands](#commands)。

| 改动 | 迁移 |
|---|---|
| 时长配置统一为 humantime 文本，键名去掉单位后缀，写整数或旧键名启动失败 | `backend_timeout_ms = 500` 改为 `backend_timeout = "500ms"`，环境变量同样去掉 `_MS`、`_SECS` |
| 没有任何 `ConfigSection` 认领的 namespace 让启动失败 | 改正拼错的键；应用与第三方 plugin 的配置段用 `#[derive(ConfigSection)]` 声明，见 [config-section-derive](#config-section-derive) |
| 显式选择的环境在 config 目录存在、但 `environments/<env>` 与 `.env.<env>` 都不存在时启动失败；`.env.<env>` 里写 `KXED_ENV` 或 `KXED_CONFIG_DIR` 启动失败 | 改正环境名或建出环境目录 |
| `server.http.max_body_bytes`（默认 2 MiB）约束全部 HTTP 路由的请求体；Livecell 上传上限默认改为 2 MiB，大于 `max_body_bytes` 时启动失败 | 接收大请求体的路由调大该值 |
| `presence.max_owner_routes` 取代写死的 Presence 上限，集群内必须一致 | 默认 8192，超过时显式配置 |
| `residents.call_timeout + residents.deactivate_timeout` 超过 9s 600ms 时启动失败 | 收紧其中一项 |
| `database.statement_timeout` 默认 `30s`，`kxed_plugin_seaorm::bound_release` 增加第三个参数 | 长查询显式调大或设 `null` |
| `tasks.control_timeout`、`tasks.storage.poll_interval` 与 `residents.deactivate_timeout` 缺省值改为按租期与停机窗口推导 | 显式配置过的部署不受影响 |

```bash
rg -n '_ms =|_secs =|_MS=|_SECS=' -g '*.toml' -g '*.env' -g '*.yaml'
```

改前：

```toml
[session]
backend_timeout_ms = 500
```

改后：

```toml
[session]
backend_timeout = "500ms"
```

上线前用 `KXED_CONFIG_CHECK=1` 运行 binary：它只加载并校验配置，通过退出 0，否则退出 78，一次列出全部错误，见 [配置参考](CONFIGURATION.md)。

## config-check

引入提交：`c25b4248`（2026-10-07）、`ed7796f2`（2026-10-07）、`da6d8008`（2026-10-07）、`6abe84c2`（2026-10-07）、`d7b352c0`（2026-10-08）、`3a3be0c5`（2026-10-09）、`b03ebd8e`（2026-10-10）、`7cb79ff8`（2026-10-10）

本节提到的预检现在是 `./app config check`，见 [commands](#commands)。

`KXED_CONFIG_CHECK=1` 预检与 `App::check_config()` 改用 `start` 的同一判定，下面几类配置原来预检 PASS、启动才失败，现在预检就以 78 退出：

| 预检新增的错误 | 处理 |
|---|---|
| 公开连接进程的业务端口离开回环时，缺 `SecurityPlugin`、`server.management.bind`，或注册了 `SecurityPlugin` 而 `security.trusted_proxy.policy` 为 `unset` | 注册 `SecurityPlugin`（经 `App::plugin`、`App::plugins` 注册或由 `App::plugins_with` 的闭包返回都计入）、配置 management 端口、写 `peer` 或 `forwarded_headers`，见 [trusted-proxy](#trusted-proxy) |
| 配置了 `fabric.seeds` 时，`session`、`cache`、`rate_limit`、`task_storage`、`search`、`auth` 或 `object_store` 选中进程内实现而没有列进 `fabric.allow_process_local` | 换成共享后端（注册 `RedisPlugin` 并设 `redis.url`，再把对应的 `session.backend`、`cache.backend`、`security.rate_limit.backend` 写成 `redis`；或共享数据库），或在 `fabric.allow_process_local` 列出这个名字 |
| `config.strict` 为 `true`（默认）时没有 schema 认领的 namespace | 改正拼错的键；应用自己的 section 用 `#[derive(ConfigSection)]` 声明 |
| 配了 section 却没注册读取它的 plugin，应用也没声明自用（`ConfigError::UnregisteredOwners`，报错以 `config sections are read by plugins this App does not register: <namespace> (<plugin>)` 开头，判定见 [section 的归属](CONFIGURATION.md#section-的归属)） | 用 `App::plugin` 注册这个 plugin，要连库才能构造时用 `App::plugins_with`；应用自己连库、直接用这段配置时写 `App::uses_config::<S>()`，见 [uses-config](#uses-config)；或删掉这段配置。不要为此关 `config.strict`，那样这段配置会被静默忽略 |
| `App::task_concurrency`、`App::udp_idle_timeout` 的取值越出 `tasks.concurrency`、`server.udp.idle_timeout` 的范围 | 改正传给 setter 的值 |
| `session.cookie.protection.key_base64`（现名 `session.cookie.protection.key`，见 [session-names](#session-names)）不是合法 base64 或解码后不足 64 字节 | 用 `openssl rand -base64 64 \| tr -d '\n'` 重新生成 |
| 注册了 `LivecellPlugin`、`livecell.forward.enabled = true` 而 `server.public.enabled = false` | 后台进程保持缺省 `auto` 或写 `false` |
| `static_files.mounts[*].dir` 不是可读目录、挂载前缀与 App 直接登记的路由冲突，或公开连接进程的 `server.tls.cert_path`、`key_path` 不可读、不是 PEM、不配对 | 改正目录、前缀或证书；证书只在运行时挂载的 image 不在构建期预检，改在启动前带上证书预检，见 [打包自有应用](../deploy/README.md#打包自有应用) |

`start` 的 section 认领随之改为同一规则（现行规则见 [config-section-derive](#config-section-derive)），并在任何 plugin 启动之前检查未认领。配了 `security`、`session` 等 section 却没注册 `SecurityPlugin`、`SessionPlugin` 时，即使别的 plugin 启动时顺带读过这段配置，`config.strict` 下启动也失败。第三方 plugin 的 section 用 `#[config(owners = [MyPlugin])]` 声明 owner（写法见 [config-section-owners](#config-section-owners)），只在 start 里读取不算认领；有进程内实现的第三方 plugin 实现 `Plugin::process_local_surfaces`，start 里用 `ProcessTopology::check_process_local` 判定。

在 `run()` 之前连库、迁移的应用，预检时这些步骤照常执行，所以把它们移出 `run()` 之前：不连外部服务就能构造的 plugin 直接注册，要连库才能构造的 plugin 交给 `App::plugins_with(|config| async { .. })`，闭包里连库、迁移后返回 plugin 元组（1 到 8 个）。预检不执行闭包，按元组类型认领 section 并执行 `Plugin::check_type_config`；`start` 在配置校验通过后、Fabric 启动前执行它，失败时不启动任何 plugin。闭包里的 plugin 在预检时没有实例，它的 `Plugin::check_config` 与进程内实现面由 `start` 判定。`App::declare_plugin::<P>()` 是更底层的按类型声明，声明过却没注册实例时 `start` 在启动 plugin 之前失败。`main` 不再在 `run()` 之前读配置：由配置构造的 state 用 `App::provide_with`，预检与 `start` 执行同一个闭包，见 [app-entry](#app-entry)。

`ConfigError` 新增 `UnregisteredOwners { sections }` 变体，每项写成 `<namespace> (<plugin>)`；`ConfigError` 是 `#[non_exhaustive]`，已有的 `match` 带通配分支，不需要改。

```bash
rg -n 'CONFIG_CHECK_VARIABLE|KXED_CONFIG_CHECK|impl ConfigSection for' -g '*.rs'
```

改前：

```rust
let runtime = RuntimeConfig::load()?;
let database = db::open(&*runtime.repository().config::<DatabaseConfig>()?).await?;
```

改后：

```rust
App::new()
    .uses_config::<DatabaseConfig>()
    .plugin(SecurityPlugin::new())
    .plugins_with(|config| async move {
        let database = db::open(&*config.config::<DatabaseConfig>()?).await?;
        SqlSessionStore::migrate(&database).await?;
        let sessions = SqlSessionStore::new(database).await?;
        Ok((SessionPlugin::sql(sessions),))
    })
    .run()
    .await
```

查找仍按预检分支双写的 `main`：

```bash
rg -n 'config_check_requested|declare_plugin' -g '*.rs'
```

## logging

引入提交：`bd69b9c6`（2026-10-06）

`run()` 与 `supervise()` 在启动前按 `RUST_LOG` 与 `KXED_LOG_FORMAT` 安装进程日志，进程已有全局 subscriber 时沿用；`start()` 不安装。`App::logging(Logging)` 替换默认设置，遇到已有 subscriber 时启动失败；`App::without_logging()` 不安装。示例与教程不再调用 `kxed::logging::init()`。默认安装的日志丢弃行数由 `/metrics` 的 `kxed_log_line_drop_total` 导出（现名，见 [observability-names](#observability-names)），只为暴露这个计数而自己调用 `init()` 并写 `.without_logging()` 的应用删掉这两处，改用 `run()` 的默认安装。

```bash
rg -n 'logging::init' -g '*.rs'
```

改前：

```rust
#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let _logs = kxed::logging::init()?;
    App::new().run().await
}
```

改后（入口宏见 [app-entry](#app-entry)）：

```rust
#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().run().await
}
```

自己先装了 subscriber 的应用保持原样即可，`run()` 会沿用它；要用 `Logging` builder 时改写成 `.logging(Logging::new().filter("info"))`。用 `App::config(loader)` 换了配置来源的 OTel 应用按 [配置参考的 OpenTelemetry 一段](CONFIGURATION.md#可选-feature-的配置) 安装日志，因为默认入口从 `ConfigLoader::new()` 读取 `telemetry` 段。

## html

引入提交：`71ed4d9b`（2026-10-06）

`Html::trusted` 改名为 `Html::dangerously_from_raw`，`Html::as_str` 删除。

```bash
rg -n 'Html::trusted|\.as_str\(\)' -g '*.rs'
rg -n 'Html::trusted' -g '*.md'
```

改前：

```rust
let markup = Html::trusted(sanitized);
let text = markup.as_str().to_owned();
```

改后：

```rust
let markup = Html::dangerously_from_raw(sanitized);
let text = markup.to_string();
```

`dangerously_from_raw` 原样输出参数，参数里的任何用户输入都是 XSS 入口；只传入经 `sanitize_html` 清洗过或完全由服务端常量构成的文本。

## livecell

引入提交：`e576d9ee`（2026-10-03）、`746c9c6f`（2026-10-04）、`247413a4`（2026-10-04）、`73fdce86`（2026-10-04）、`ec077847`（2026-10-04）、`df87dc3f`（2026-10-06）、`7da5e15b`（2026-10-06）

| 改动 | 迁移 |
|---|---|
| 组件错误改为类型化 `LiveError`，组件方法返回 `LiveResult`；wire 的 `component_error` 拆成 7 个 `component_*` code | `Err(String)` 按语义改成 `LiveError::invalid`、`forbidden`、`not_found` 或 `.or_unavailable()?`；`deny_access` 改成 `return Err(LiveError::forbidden(..))` |
| 跨节点转发 `LC_VERSION` 由 5 改为 6，`LcRender` 与 `LcMessage` 新增可选 `locale` | N>1 整批替换 |
| vendor 换成 Alpine CSP 构建，模板表达式只能用 CSP 子集；`window.$kxed` 在 `alpine:init` 时注册 | 第三方 before_alpine 脚本顶层不读 `window.$kxed` |
| 删除 `script!`/`style!(inline:)`、`AssetSource::Inline` 与 `prewarm_assets` | 一次性样式写成 crate 内的文件 |
| engine 的 `Notification` 改名 `NotificationRecord`；`NavigationAuthorizeRequest.reason` 改为 `AuthorizeReason` | 按新名替换 |
| 入站 Relay 只接受存活的非本机成员与本机认得的资产描述 | `remote:` 资产先在本机渲染或经 `style!`/`script!` 声明 |
| `MountedPage` 新增 `locale` 字段，首屏 `<html>` 带 `lang` | 构造 `MountedPage` 的测试补字段 |

```bash
rg -n 'component_error|deny_access|mark_unavailable|style!\(inline|script!|AssetSource::Inline|NotificationRenderer' -g '*.rs'
```

改前：

```rust
fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
    Box::pin(async move {
        if !allowed {
            context.deny_access();
        }
        Ok(())
    })
}
```

改后：

```rust
fn mount<'a>(&'a mut self, _ctx: &'a mut MountCtx<'_>) -> ComponentFuture<'a> {
    Box::pin(async move {
        if !allowed {
            return Err(LiveError::forbidden("not allowed"));
        }
        Ok(())
    })
}
```

## sdui-fly

引入提交：`7aa71e5b`（2026-10-03）、`6cb977d9`（2026-10-03）、`6b28d60a`（2026-10-03）、`8a07cbba`（2026-10-03）、`02e6d9d9`（2026-10-05）、`beb53d1c`（2026-10-06）、`68c8631f`（2026-10-06）

| 改动 | 迁移 |
|---|---|
| `TableState`、`ListState`、`PaginationState`、`FilterState` 的 `from_location` 改名 `read_location`；`DateRangeFilter::{from_key, to_key}` 改名 `{start_key, end_key}`；`ChartKind::from_baseline` 改名 `starts_at_baseline` | 按新名替换 |
| 树勾选 `CheckState` 改名 `TreeCheckState`，表格行三态改名 `RowCheckState`，全局搜索的 `SearchError` 改名 `GlobalSearchError` | 按新名替换 |
| `TextEntry::trusted_html()` 改名 `html()`，`Select::trusted_option_html()` 改名 `option_html()`，输出前经 `sanitize_html` 清洗 | 白名单外标签的展示内容用 `Html` 自行构造 |
| 内置文案改为目录 key（`sdui-*`、`fly-*`），默认英文，另有 `zh-CN`；`ResultStatus::default_title` 与 `ChartKind::label` 改收 `&ClosureCtx`；`RichTextTool::label`/`symbol` 改名 `label_key`/`symbol_key`；`JsonView` 文案字段改为 `Option<String>` | 按字符串比较默认文案的代码改为渲染后比较，或改用 key |
| `ResourceContract::Record` 要求 `Serialize` | 记录类型加 `#[derive(Serialize)]` |
| `RecordError::permanent` 映射为 `ResourceErrorKind::Invalid` | 按冲突处理的分支复核 |
| `AccountService::login` 新增 `source: Option<IpAddr>` | 自定义账户 service 补参数 |
| `CreatePage`/`EditPage` 的 `submit_label`、`cancel_label` 与 `ViewPage::edit_label` 改收 `impl Into<Text>` | `String` 与 `&str` 照常可用 |

```bash
rg -n 'from_location|from_query_string|from_key|to_key|from_baseline|CheckState|trusted_html|trusted_option_html|default_title|RichTextTool' -g '*.rs'
```

改前：

```rust
let state = TableState::from_location(&location);
let entry = TextEntry::make("bio").trusted_html();
```

改后：

```rust
let state = TableState::read_location(&location);
let entry = TextEntry::make("bio").html();
```

## security-auth

引入提交：`8ddebcdf`（2026-10-03）、`97c6c44c`（2026-10-03）、`117eccc9`（2026-10-03）、`b6e1addf`（2026-10-05）、`ba755d21`（2026-10-08）、`aaf24461`（2026-10-08）

| 改动 | 迁移 |
|---|---|
| `security.request_timeout_ms` 与 `SecurityReject::Timeout` 删除，handler 期限由 `server.http.handler_timeout`（默认 30s，到期 504）约束 | 把配置值换算到 `server.http.handler_timeout` |
| CSRF 与 WebSocket Origin 校验默认开启；`Origin` 与 `Sec-Fetch-Site` 都缺失且带 `Cookie` 的写请求返回 403 | 带 cookie 发写请求的脚本补发同源 `Origin`；部署入口保留原始 `Host` |
| 注册 SecurityPlugin 后 extractor 的请求体上限跟随 `security.body_limit_bytes` | 按需调大 |
| `security.body_limit_bytes` 默认值由 1MiB 放宽为 2MiB，与 `server.http.max_body_bytes` 和 Livecell 默认上传上限相同；仓库的 NGINX 模板 `client_max_body_size` 同步为 `2m` | 要保持原上限时在 `security` 段写 `max_body_bytes = 1048576`（键名现行写法见 [security-names](#security-names)），入口代理同步改回 `1m`；同时装 LivecellPlugin 时这个值不能小于 `max_upload_bytes` |
| `security.rate_limit.routes` 的分档改按解码后的路径匹配（与 auth、authz 同用 `canonical_path`），`/api/%61dmin` 与 `/api/admin` 扣同一档；`path_prefix` 含 `%XX` 百分号转义时启动失败 | 前缀改写成解码后的文本，例如 `/log%69n` 改为 `/login` |
| `SecurityPlugin` 用 `SecurityPlugin::new()` 构造，start 读取 framework state `ProcessTopology` | 直接用 `PluginManager` 的宿主提供 `ProcessTopology::single_process()` |
| 公开连接的 HTTP 或 WebSocket 绑定非回环地址时，没有 SecurityPlugin（且未设 `server.http.allow_without_security`）或没有 `server.management.bind` 都启动失败 | 注册 SecurityPlugin 并配置 management 端口 |
| `auth.default_policy` 默认 `required` | 公开入口写进 `auth.anonymous_paths`；Fly 账户路由由 `FlyAccountPlugin` 登记，见 [fly-account-public-paths](#fly-account-public-paths) |
| `AuthPlugin::with_store(store, validator)`，`with_validator` 删除，`AuthSessions::new` 增加 validator 参数 | 没有账户表的应用自己实现 `AuthSessionValidator` |
| `auth.stateful.token_lifetime` 默认 `7d`；HMAC key 至少 32、48、64 字节；受限 token 只拿 grants 与 abilities 的交集 | 需要更长有效期时显式调大 |

`SecurityReject` 与 `security.body_limit_bytes` 后来改名 `SecurityRejectReason` 与 `security.max_body_bytes`，见 [security-names](#security-names)。

```bash
rg -n 'request_timeout_ms|with_validator|SecurityPlugin\b|default_policy|body_limit_bytes|path_prefix' -g '*.rs' -g '*.toml'
```

改前：

```rust
AuthPlugin::new().with_store(store).with_validator(accounts)
```

改后：

```rust
AuthPlugin::new().with_store(store, accounts)
```

## security-plugin

引入提交：`7539b3be`（2026-10-07）

`SecurityPlugin` 由 unit struct 改为带私有字段的 struct，不再实现 `Copy`，保留 `Clone`、`Default` 与 `Debug`。把类型名直接当值表达式写的代码编译失败；依赖 `Copy` 的代码改为 `.clone()`。`SecurityPlugin::new()` 仍是 `const fn`，`PluginId::of::<SecurityPlugin>()` 不受影响。

新增的 `SecurityPlugin::new().rate_limit_key(f)` 让限流按应用给出的 key 计数：闭包收到请求 header，返回 `Some(key)` 时全局与分档限流都按这个 key 计数，返回 `None` 时回落到 `security.trusted_proxy.policy` 给出的来源 IP。Security 在认证之前运行，key 要来自本层能确认的值，例如入口网关写入的主体或验过签名的 token；客户端可以随意填写的 header 每换一个值就得到一份新额度。细节见 [Security](../plugins/security/README.md)。这个方法后来改名 `with_rate_limit_key`，见 [plugin-setter-names](#plugin-setter-names)。

```bash
rg -n 'plugin\(SecurityPlugin\)|SecurityPlugin[,)]|SecurityPlugin;' -g '*.rs'
```

改前：

```rust
App::new().plugin(SecurityPlugin)
```

改后：

```rust
App::new().plugin(SecurityPlugin::new())
```

## http

引入提交：`b61515b8`（2026-10-03）、`1b0c8066`（2026-10-03）、`c23e0fa7`（2026-10-06）、`002a5d55`（2026-10-06）、`823cac83`（2026-10-06）

| 改动 | 迁移 |
|---|---|
| `HttpDrainSignal` 在 Transport 的 drain 开始时取消（原为 begin_drain），公网连接同时收口：HTTP/2 发 GOAWAY，HTTP/1 不再 keep-alive | 长响应用 `ctx.state::<kxed::http::HttpDrainSignal>()` 或 `kxed::http::sse` 在 drain 时主动结束 |
| `server.http.grpc.streaming = true` 时流式 gRPC 不计累计 `max_body_bytes`，按 5 字节帧头逐条检查 `server.http.grpc.max_message_bytes`，超限回 `grpc-status: 8` | 按单条消息估算上限；开启要求 `server.http.h2.enabled = true` |
| `kxed_build_info` 新增 label `panic`，就绪日志 `kxed ready` 带同名字段 | 按全部 label 匹配的告警补上它 |
| request id 改为 `<node 8 位 hex>-<generation 8 位 hex>-<序号 16 位 hex>` | 解析 request id 的日志工具更新格式 |
| `Ws::with_read_pump` 新增读空闲期限参数，读泵返回 `ReadPumpExit` | 自建 `Ws` 的 plugin 补参数 |

```bash
rg -n 'HttpDrainSignal|with_read_pump|kxed_build_info' -g '*.rs' -g '*.yaml'
```

改前：

```rust
let drain = ctx.state::<kxed::HttpDrainSignal>();
// begin_drain 时结束长响应
```

改后：

```rust
let drain = ctx.state::<kxed::http::HttpDrainSignal>();
// Transport drain 开始时结束长响应；SSE 直接用 kxed::http::sse::Sse::new(&ctx, stream)
```

## metrics

引入提交：`b0e4007e`（2026-10-03）、`53f9a027`（2026-10-03）、`e576d9ee`（2026-10-03）、`f6ccd855`（2026-10-04）

改名与删除的 series 按「旧名 -> 新名」列出：

```text
kxed_task_duration_seconds_total           -> kxed_task_duration_seconds（直方图）
kxed_livecell_forward_micros_total         -> kxed_livecell_forward_seconds_total
kxed_livecell_forward_owner_micros_total   -> kxed_livecell_forward_owner_seconds_total
kxed_livecell_upload_handler_micros_total  -> kxed_livecell_upload_handler_seconds_total
kxed_fabric_psk_configured                 -> 删除，PSK 必填
告警 KxedFabricPskMissing                  -> 删除
```

`kxed_dispatch_schema_mismatch_total` 新增 label `reason`。

```bash
rg -n 'kxed_task_duration_seconds_total|_micros_total|kxed_fabric_psk_configured|KxedFabricPskMissing' -g '*.yaml' -g '*.json'
```

改前：

```yaml
expr: rate(kxed_livecell_forward_micros_total[5m]) / 1e6
```

改后：

```yaml
expr: rate(kxed_livecell_forward_seconds_total[5m])
```

## deploy

引入提交：`e1616c39`（2026-10-03）、`ff2ecc78`（2026-10-03）、`7fc3e4fe`（2026-10-05）、`1aff51b8`（2026-10-06）、`8386c2d5`（2026-10-06）、`cb509a50`（2026-10-06）、`0007e280`（2026-10-06）、`0af7d086`（2026-10-06）

| 改动 | 迁移 |
|---|---|
| 运维端点 `/healthz`、`/readyz`、`/metrics` 只在 `server.management.bind`（镜像默认 `0.0.0.0:9090`）上应答，业务端口对它们返回 404 | 探针、抓取与 target group 健康检查改打 9090 或代理的 `/readyz` |
| 示例的 `resources.mode`、`resources.toml` 与 `KXED__RESOURCES__MODE` 删除，`RedisPlugin` 总是注册 | 部署去掉该变量与挂载；要用 Redis 时设 `redis.url`，并把用到的 `session.backend`、`cache.backend`、`security.rate_limit.backend` 写成 `redis` |
| full-backend 的业务监听名为 `main`，部署清单改用 `KXED__SERVER__TCP__LISTENERS__MAIN__BIND` 与 `KXED__SERVER__UDP__LISTENERS__MAIN__BIND` | 自建清单同步改键 |
| 清单显式写 `KXED__SECURITY__TRUSTED_PROXY__POLICY`：直连拓扑 `peer`，代理拓扑与 k8s ingress、gateway-api overlay `forwarded_headers` | 见 [trusted-proxy](#trusted-proxy) |
| 多进程清单写单个 `KXED__FABRIC__ALLOW_PROCESS_LOCAL` | 见 [process-local](#process-local) |
| k8s base 新增 `kxed-egress` NetworkPolicy；app overlay 要求先创建 `kxed-fabric` Secret | 访问外部检索引擎、对象存储或 OTLP collector 的部署在 overlay 里补 egress |
| Compose 的 `prepare-secrets.sh` 改为 POSIX sh，只依赖 openssl，不再生成 `resources.toml` | 部署机不再需要 Rust 工具链 |
| Compose 的 PostgreSQL 18 数据卷挂到 `/var/lib/postgresql` | 旧卷数据不迁移 |

```bash
rg -n 'RESOURCES__MODE|resources.toml|TCP__BIND|UDP__BIND|:8080/(healthz|readyz|metrics)' -g '*.yaml' -g '*.env' -g '*.toml'
```

改前：

```yaml
env:
  - name: KXED__RESOURCES__MODE
    value: external
  - name: KXED__SERVER__TCP__BIND
    value: 0.0.0.0:9443
```

改后：

```yaml
env:
  - name: KXED__SERVER__TCP__LISTENERS__MAIN__BIND
    value: 0.0.0.0:9443
  - name: KXED__SECURITY__TRUSTED_PROXY__POLICY
    value: peer
```

## renames

引入提交：`5e8be394`（2026-10-03）、`6d6616e2`（2026-10-03）、`17ed30c5`（2026-10-03）、`c14a9082`（2026-10-03）、`899e6edb`（2026-10-03）、`64b2669b`（2026-10-03）、`2bd94f26`（2026-10-06）

| 旧名 | 新名 |
|---|---|
| `kxed_presence::EventJsonError` | `FrameJsonError` |
| `kxed::PluginRoutes` | `kxed::net::WsRoutes` |
| `UdpCtx::bind_addr(addr, uid)` | `Udp::bind(uid)`，只绑定本数据报的来源 |
| `ResidentError::StateMissing` | 删除，实体用 `ctx.require_state::<T>()?`（缺失时为 500 `state_missing` 的 `AppErr`，现名见 [error-code-names](#error-code-names)）或 `ctx.state::<T>()` 读 state |
| `ResidentSettingsError` 的形状 | `{ field, rule }`，新增 `ResidentSettingRule` 与 `ResidentSettingBound` |
| 9 个官方 plugin module 与 `kxed_fabric` 根部的通配再导出 | 显式再导出，plugin crate 新增的公开项不再自动出现在 facade |
| `RedisConfig` 与 `DatabaseConfig` 的 `startup_timeout()`、`health_check_interval()`、`health_check_timeout()` 方法 | 直接读同名 `Duration` 字段 |
| smoke binary 的 `/pid` 路由 | 删除，测试经地址文件或 `kxed::testing::TestCluster` 取进程信息 |

```bash
rg -n 'EventJsonError|PluginRoutes|bind_addr|StateMissing|startup_timeout\(\)|health_check_interval\(\)' -g '*.rs'
```

改前：

```rust
use kxed::PluginRoutes;
```

改后：

```rust
use kxed::net::WsRoutes;
```

## task-input-errors

引入提交：`2d121409`（2026-10-08）

由请求给出的值构造 Task 选项失败，经 `?` 得到的状态码由 500 `task_internal` 改为 400 与稳定 code，分类 `Settled`。代码里写死的选项违规仍是 500 `task_internal`。

| 来源 | 改前 | 改后 |
|---|---|---|
| `IdempotencyKey::new` 的空键或超长 | 500 `task_internal` | 400 `task_invalid_idempotency_key` |
| `TaskAffinity::new` 的空键、超长或非 UTF-8 | 500 `task_internal` | 400 `task_invalid_affinity_key` |
| 提交时截止时刻已过或早于触发时刻 | 500 `task_internal` | 400 `task_invalid_deadline` |
| `TaskSubmitError::InvalidOptions` 与 `CronScheduleError::InvalidOptions` 包着上面三类 | 500 `task_internal` | 同上三行 |
| `TriggerError` | 没有 `CallFailure` 与到 `AppErr` 的转换 | 400 `task_invalid_trigger` |
| `ParseTaskIdError`、`ParseCronScheduleIdError`、`ParseCronOccurrenceIdError` | 没有 `CallFailure` 与到 `AppErr` 的转换 | 400 `task_invalid_id` |

手写的 `.map_err(|e| AppErr::new(StatusCode::BAD_REQUEST, e.to_string()))` 可以改为直接 `?`；按 500 或 `task_internal` 匹配这些错误的客户端改按新 code 分支。

```bash
rg -n 'IdempotencyKey::new|TaskAffinity::new|CronSchedule::parse|InstanceTrigger::after|TaskId::from_str|CronScheduleId::from_str|CronOccurrenceId::from_str|task_internal' -g '*.rs' -g '*.ts' -g '*.js'
```

改前：

```rust
let key = IdempotencyKey::new(header)
    .map_err(|error| AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))?;
```

改后：

```rust
let key = IdempotencyKey::new(header)?;
```

## resident-activate-class

引入提交：`2d121409`（2026-10-08）

`ResidentCallError<E>` 只在 `E: CallFailure` 时实现 `CallFailure`，原来的约束是 `E: Debug + Display`。`Activate(E)` 的 `class()` 与 `may_have_executed()` 改取业务错误自己的分类，原来固定为 `Settled`：业务 503 为 `NotExecuted`，`CallRetry` 会重发到新 owner；502、504 为 `Indeterminate`。

错误类型是 `AppErr` 时无需改动。自定义 `Resident` 错误类型要用 `CallRetry` 或 `CallFailure::class()` 时，为它实现 `CallFailure`。为把 `Activate` 改成 503 而手写的 `map_err` 可以删除，改为在 `activate` 里返回 503 的 `AppErr`。

```bash
rg -n 'ResidentCallError::Activate|CallRetry|type Error = ' -g '*.rs'
```

改前：

```rust
counter.call(Add(1)).await.map_err(|error| match error {
    ResidentCallError::Activate(_) => AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "retry"),
    other => other.into(),
})?;
```

改后：

```rust
// activate 认领失败时返回 AppErr::new(StatusCode::SERVICE_UNAVAILABLE, ..)
counter.call(Add(1)).await?;
```

## livecell-upload-token

引入提交：`b837eea0`（2026-10-08）

本节的必填要求已由 [livecell-upload-token-app-key](#livecell-upload-token-app-key) 放宽：`token_key_base64` 不写时从 `app.key` 派生，不用再按下表生成密钥；token 格式与 API 改动照旧适用。键名与类型名的现行写法见 [livecell-config-names](#livecell-config-names)；开关现行写法是 `with_object_store_uploads()`，见 [livecell-plugin-setters](#livecell-plugin-setters)。

`ObjectStoreUploads` 返回给浏览器的 token 由对象 key 改为 `<对象 key>/<64 位 hex MAC>`。MAC 由 `kxed_livecell::UploadTokenKey` 以必填配置 `livecell.uploads.token_key_base64`（base64 解码后至少 32 字节，全集群一致、跨重启不变）派生，覆盖对象 key 与上传 viewer 的租户。

| 改动 | 迁移 |
|---|---|
| 开启 `LivecellPlugin::object_store_uploads()` 时必须配置 `livecell.uploads.token_key_base64`，缺失或过短时启动失败 | 用 `openssl rand -base64 32` 生成一次，全部进程共用 |
| `ObjectStoreUploads::get(token)`、`signed_url(token, ttl)` 改为 `get(token, viewer)`、`signed_url(token, viewer, ttl)`；未签名、被改动或其他租户的 token 返回 404 | 传入当前请求的可信 viewer |
| `ObjectStoreUploads::new(store, prefix)` 改为 `new(store, prefix, UploadTokenKey)` | 用同一份 secret 构造 `UploadTokenKey::from_secret` |
| `FileUpload::verify_token` 的回调由 `Fn(&str) -> bool` 改为 `Fn(&str, &Viewer) -> bool`，拿不到可信 viewer 的条目一律拒绝 | 回调加 viewer 参数；用 `ObjectStoreUploads` 时直接挂 `verify_token(uploads.verifier())` |
| 业务记录里已存的旧 token 就是对象 key，新版本验不过 | 一次性迁移：对每条记录用 `UploadTokenKey::from_secret(&secret).unwrap().sign(&old_token, &记录所属租户的 Viewer)` 重写 token，不用重传文件 |

```bash
rg -n 'ObjectStoreUploads|verify_token|uploads\.(get|signed_url)\(' -g '*.rs'
```

改前：

```rust
let bytes = uploads.get(&record.attachment).await?;
FileUpload::make("attachment").verify_token(|token| token.starts_with("uploads/"))
```

改后：

```rust
let bytes = uploads.get(&record.attachment, &viewer).await?;
FileUpload::make("attachment").verify_token(uploads.verifier())
```

## k8s-http-ingress-label

引入提交：`f023729d`（2026-10-08）、`7cb79ff8`（2026-10-10）

`deploy/k8s/forwarded-headers` component 把 `NetworkPolicy/kxed-ingress` 的 8080 收窄到带 `kxed.io/http-ingress=true` 标签的 namespace：信任 `X-Forwarded-For` 时，直连 Pod 的来源能自己写最右项伪造客户端地址。受影响的是 `deploy/k8s/ingress/app`、`ingress/split`、`gateway-api/app`、`gateway-api/split`、`rollback/ingress` 与 `rollback/gateway-api`；`app`、`split` 与 9443/9444 规则不变。

| 改动 | 迁移 |
|---|---|
| 经 controller 进入的 HTTP 只在入口 namespace 带标签时放行，不打标签时全部超时 | apply 前执行 `kubectl label namespace <ingress-namespace> kxed.io/http-ingress=true`：ingress-nginx 打 controller 所在 namespace，Envoy Gateway 打 Envoy proxy Pod 所在 namespace（默认 `envoy-gateway-system`） |
| controller 以 hostNetwork 运行时流量来源是节点地址，namespaceSelector 选不中 | 在自己的 overlay 里把 `kxed-ingress` 的 `spec.ingress[1].from` 改成节点网段的 `ipBlock` |
| base 的 8080 拆成独立规则，固定在 `spec.ingress` 下标 1 | 自有 overlay 按下标 patch `kxed-ingress` 的，核对下标 |
| 9443/9444 那条规则不再带 8080，也没有 `from` | 这条规则后来移出 base，只由 `deploy/k8s/full-backend` component 追加，见 [deploy-template](#deploy-template) |

```bash
rg -n 'kxed-ingress|spec/ingress/[0-9]' -g '*.yaml'
```

改前：

```bash
kubectl apply -k deploy/k8s/ingress/app
```

改后：

```bash
kubectl label namespace ingress-nginx kxed.io/http-ingress=true
kubectl apply -k deploy/k8s/ingress/app
```

## fly-i18n-config

引入提交：`3e9d54df`（2026-10-08）

Fly 删除 `Panel::locales` 与 `Panel::supported_locales`。可协商的语言与默认语言只由 `livecell.i18n.supported` 与 `livecell.i18n.default_locale` 声明；`Panel::build_catalog()` 装入 SDUI、Fly 内置的 `en`、`zh-CN` 与 `Panel::catalog` 追加的全部语言。原来 `locales` 的第一项从未决定默认语言，默认语言一直取配置。Panel 目录的两个方法后来删除，应用文案改由 `with_messages` 接入，见 [livecell-page-language](#livecell-page-language)；`livecell.i18n` 段后来并入 `i18n`，见 [request-language](#request-language)。

| 改动 | 迁移 |
|---|---|
| `.locales([..])` 编译失败 | 删掉调用，把这些语言写进 `i18n.supported`，`i18n.default_locale` 保持现有值，行为不变；原本就想让第一项成为默认语言时再改 `default_locale` |
| `supported` 里有目录缺的语言时启动失败 | 在交给 `LivecellPlugin::with_messages` 的应用 FTL 里补上该语言，或从 `supported` 删掉 |
| 目录里有而 `supported` 没列的语言不参与协商 | 需要提供的语言写进 `supported` |

```bash
rg -n '\.locales\(|supported_locales\(' -g '*.rs'
```

改前：

```rust
let panel = Panel::new("admin", "/admin", access).locales(["en", "zh-CN"]);
LivecellPlugin::new().catalog(panel.build_catalog()?)
```

改后：

```rust
let panel = Panel::new("admin", "/admin", access);
LivecellPlugin::new().with_messages(&MESSAGES)?
```

语言清单后来移到 `config/i18n.toml`，见 [request-language](#request-language)：

```toml
# config/i18n.toml
default_locale = "en"
supported = ["en", "zh-CN"]
```

## long-response-quota

引入提交：`f44105c8`（2026-10-08）

SSE 与流式 gRPC 和 WebSocket、业务 TCP 共用 `server.connections.max` 与 `server.connections.max_per_source`：每条长响应占一个全局名额和一个来源名额（IPv4 按地址，IPv6 按 /64，`server.connections.exempt_sources` 网段不计来源名额），随响应体结束释放，`kxed_connections_open` 也包含它们（这个指标后来改名 `kxed_connection_in_flight`，见 [connection-metric-names](#connection-metric-names)）。

| 情况 | SSE | 开启 `grpc.streaming` 后的全部 gRPC 请求 |
|---|---|---|
| 同一来源超过 `max_per_source`（默认 min(256, `connections.max`)） | 429，code `source_busy`，`Retry-After: 1` | `grpc-status: 8`（RESOURCE_EXHAUSTED） |
| 全局名额满或停止接纳 | 503，code `busy` 或 `closed` | `grpc-status: 14`（UNAVAILABLE） |

拒绝计入 `kxed_connection_admission_reject_total{protocol="sse"}` 与 `{protocol="grpc_stream"}`，`KxedAdmissionSaturated` 告警随之覆盖它们。开启 `server.http.grpc.streaming` 后，unary gRPC 调用也在进入 handler 前按流式 gRPC 取名额，持有到响应结束，所以同一来源的 unary 并发同样受 `max_per_source` 限制。受影响的是直接暴露、来源不在 `exempt_sources` 里、单个客户端或单个出口 IP 同时持有大量长流或并发 gRPC 调用的部署。迁移：经反向代理或 L4 负载均衡接入时，确认代理网段已写进 `server.connections.exempt_sources`，开启 `grpc.streaming` 的服务尤其如此，否则经同一出口 IP 的全部 gRPC 调用共用一个来源名额；单个客户端确实需要大量长流时调大 `server.connections.max_per_source`；连接数与长流合计超过 `server.connections.max` 时一并调大它。

上文告警的现名见 [observability-vocabulary](#observability-vocabulary)；来源的现行口径见 [long-response-client-ip](#long-response-client-ip)。

```bash
rg -n 'Sse::(new|from_topic)|grpc\.streaming|exempt_sources|max_per_source' -g '*.rs' -g '*.toml' -g '*.yaml' -g '*.env'
```

改后（经代理接入）：

```toml
# config/server.toml
[connections]
exempt_sources = ["10.0.0.0/8"]
```

## http-body-budget

引入提交：`f44105c8`（2026-10-08）

新增进程级请求体字节预算 `server.http.max_in_flight_body_bytes`（env `KXED__SERVER__HTTP__MAX_IN_FLIGHT_BODY_BYTES`）：全进程已读入、请求尚未结束的请求体字节合计，按 1KiB 计量，持有到请求体与 handler 都释放为止。未设置时取 max(64MiB, `server.http.max_body_bytes`, `server.http.grpc.max_message_bytes`)，超出时带请求体的新请求返回 503（code `request_body_budget_exhausted`，带 `Connection: close`），流式 gRPC 不计入。显式设置时范围 1..=64GiB，且不得小于 `max_body_bytes` 与 `grpc.max_message_bytes`（默认 4MiB），否则启动与预检失败。

受影响的是并发上传合计超过 64MiB 的应用：原来全部读入内存，现在超出部分收到 503。迁移：按「并发上传数 × `max_body_bytes`」显式设置，并按 [k8s 部署的内存预算](../deploy/k8s/README.md) 核对容器内存上限；不使用 gRPC 而想把预算设到 4MiB 以下时，先调小 `grpc.max_message_bytes`。

```bash
rg -n 'max_body_bytes|max_message_bytes|body_limit_bytes' -g '*.toml' -g '*.yaml' -g '*.env'
```

改后（同时 32 个 8MiB 上传）：

```toml
# config/server.toml
[http]
max_body_bytes = 8388608
max_in_flight_body_bytes = 268435456
```

本节的 `request_body_budget_exhausted` 后来改名，现行写法见 [error-code-domains](#error-code-domains)。

## fly-account-public-paths

引入提交：`311fcc95`（2026-10-08）、`f44105c8`（2026-10-08）、`3a3be0c5`（2026-10-09）、`7bda5753`（2026-10-09）

`FlyAccountPlugin` 在 build 期经 `kxed_plugin_auth::AnonymousPaths` 把它挂载的 9 个账户路由（`login`、`challenge`、`logout`、`profile`、`password`、`tenant`、`totp-start`、`totp-confirm`、`totp-disable`，都在 `FlyAccounts::new` 的账户前缀下）用 `register_exact` 逐条登记为精确匿名路径，应用不再需要写进 `auth.anonymous_paths`，已经写了的照常生效。登记的只是这 9 个路径本身，不含子路径与尾斜杠形式：账户前缀下应用自己挂的路由，以及挂在账户路由之下的应用路由（例如 `/account/profile/export`），都不随之匿名，`auth.default_policy = "required"` 时仍要求登录。精确路径先于全部前缀规则生效，`auth.required_paths` 写账户前缀本身合法，账户路由照常匿名。注册了实例时，预检与 start 在两种情况下失败：`auth.required_paths` 中某一条与某个账户路由同名；注册了 `AuthorizationPlugin`，而 `authorization.public_paths` 没有覆盖全部账户路由。`FlyAccounts::new` 拒绝 `home` 等于账户前缀或落在它之下。原来这类部署能启动，登录页返回 401。

| 报错 | 迁移 |
|---|---|
| `Fly account page <path> requires identity` | 删掉 `auth.required_paths` 里与该账户路由同名的条目 |
| `Fly account page <path> is not public under AuthorizationPlugin: add <路径列表> to authorization.public_paths` | 把账户前缀加进 `authorization.public_paths`；前缀下另挂了不该公开的应用路由时，逐条列出报错里的账户路由 |
| `Fly account home <home> must not be under the account base <base>` | 把登录后的首页移到账户前缀之外 |
| 账户前缀下或账户路由之下的应用路由在未登录时返回 401 或跳转登录 | 需要匿名访问的应用路由自己写进 `auth.anonymous_paths` |
| 调用 `AuthConfig::requires_identity(path, &["/portal"])` 编译失败 | `registered` 改为 `&[AnonymousRule]`：写 `&[AnonymousRule::Prefix("/portal")]`，精确路径写 `AnonymousRule::Exact("/portal/login")` |

```bash
rg -n 'requires_identity\(|AnonymousPaths|anonymous_paths|required_paths|public_paths|FlyAccounts::new|/account/' -g '*.rs' -g '*.toml'
```

改前：

```rust
let config = ConfigLoader::new()
    .with_override("auth.anonymous_paths", ["/account"])?
    .load()?;
```

改后，删掉这条覆盖，账户路由由 `FlyAccountPlugin` 登记；装了 `AuthorizationPlugin` 时另写：

```toml
# config/authorization.toml
public_paths = ["/account"]
```

## resident-error-inherent-methods

引入提交：`c558e69b`（2026-10-08）

`ResidentCallError` 删除 inherent 方法 `is_retryable()` 与 `may_have_executed()`，`ResidentError` 删除 inherent `is_retryable()`，判定改由 `CallFailure` trait 回答，这是唯一的判定入口；trait 上的判定方法见 [failure-classes](#failure-classes)。`Activate(E)` 原来恒判为不可重发，现在取业务错误自己的分类：业务 503 为 `NotExecuted`，与 `CallRetry` 和 `?` 转成的 `AppErr` 一致。

| 写法 | 迁移 |
|---|---|
| 调用 inherent `error.is_retryable()` | 改为 `error.class().can_retry(false)`；不用 prelude 时加 `use kxed::CallFailure;` |
| `ResidentCallError<String>` 这类业务错误没有实现 `CallFailure`，判定方法编译失败 | 业务错误改用 `AppErr` 或为它实现 `CallFailure`；临时判定时先 `AppErr::from(error)` |
| 依赖 `Activate(_)` 恒判为不可重发 | 按业务错误的分类处理：业务返回 503 的激活失败现在判为可重发 |

```bash
rg -n 'ResidentCallError|ResidentError' -g '*.rs'
```

改前：

```rust
type CallError = ResidentCallError<String>;
let retry = error.is_retryable();
```

改后：

```rust
use kxed::CallFailure;
type CallError = ResidentCallError<AppErr>;
let retry = error.class().can_retry(false);
```

## topic-members-busy

引入提交：`c558e69b`（2026-10-08）、`3a3be0c5`（2026-10-09）、`7bda5753`（2026-10-09）

`AppCtxPresence::topic_members` 每进程全部在途查询发往对端的 ask 合计至多 `MAX_CONCURRENT_TOPIC_MEMBER_QUERIES`（64）个，即全进程 1024 个 ask 槽的 1/16：每个要问对端的查询占 min(对端数, 64) 个名额作并发窗口，没有对端的查询只读本机、不占名额、不会 `Busy`，窗口小于对端数时分批询问；剩余名额少于 min(对端数, 8) 时不排队，返回新变体 `TopicMembersError::Busy`（`NotExecuted`，`?` 转为 503、code `presence_topic_members_busy`，查询没有发出）。`TopicMembersError` 是 `#[non_exhaustive]`，带通配臂的 `match` 照常编译；原来逐个请求都查成员的 HTTP 入口在高并发下会开始收到 503，对端多的集群里在途查询不满 64 个时也可能收到。

迁移：房间页等高频入口不要每个请求都查成员，缓存结果或改为按需查询；收到 `Busy` 时按 503 退避重试。

```bash
rg -n 'topic_members|TopicMembersError' -g '*.rs'
```

## config-check-required-sections

引入提交：`c558e69b`（2026-10-08）

本节提到的预检现在是 `./app config check`，见 [commands](#commands)；上传密钥的键名现为 `livecell.uploads.token_key`，见 [livecell-config-names](#livecell-config-names)。

`KXED_CONFIG_CHECK=1` 预检对下列整段漏配的必填值改为以 78 退出，原来预检以 0 通过，到 start 或 build 才失败：注册了 `SeaOrmPlugin`（含 `App::declare_plugin` 按类型声明）时的 `database.url`；`ObjectStorePlugin::new()` 实例的 `object_store.s3.bucket`；开启 `object_store_uploads()` 的 `LivecellPlugin` 实例的 `livecell.uploads.token_key_base64`。另外 `object_store.s3.endpoint` 以 `http://` 开头而 `allow_http = false` 时，section 校验在预检与 build 就失败，报 `endpoint uses http:// but allow_http is false`，原来到 ready 探测才以笼统的 `readiness probe failed` 失败。

| 写法 | 迁移 |
|---|---|
| Dockerfile 在构建期执行 `RUN KXED_CONFIG_CHECK=1 ...`，这些值只在部署时注入 | 删掉构建期预检，改为启动前用注入后的环境预检，见 [部署指南](../deploy/README.md) |
| 本地或内网的 MinIO、RustFS 用 `http://` endpoint | 设 `object_store.s3.allow_http = true`，或改用 `https://` |

```bash
rg -n 'KXED_CONFIG_CHECK|allow_http|endpoint' -g 'Dockerfile*' -g '*.toml' -g '*.yaml' -g '*.env'
```

## i18n-shared-catalog

引入提交：`c558e69b`（2026-10-08）

`kxed-livecell` 的 i18n 改由 `kxed-i18n` 提供：`Locale`、`Catalog`、`CatalogBuilder`、`MessageArg`、`I18nError` 与 `negotiate` 和普通 HTTP 的 `kxed-plugin-i18n` 是同一类型。下表的 `livecell.i18n.default_locale` 后来并入 `i18n.default_locale`，见 [request-language](#request-language)。

| 改动 | 迁移 |
|---|---|
| Livecell 目录缺 key 时先回退到 `livecell.i18n.default_locale`，再回退到 `en`，最后返回 key；原来直接回退到 `en` | 默认语言不是 `en` 的应用确认默认语言目录覆盖了想要的文案 |
| 缺 key 的 warn 改为每种语言第一次缺 key 写一条，target 从 `kxed::livecell` 改为 `kxed::i18n`，不再带 `suppressed` 字段 | 按 target 过滤日志的规则改成 `kxed::i18n` |
| `I18nError` 新增 `Io` 变体，`AlreadyInstalled` 的文案改为 `the i18n setup is already installed` | 穷尽 `match` 加通配臂；按文案匹配的测试改用变体 |
| `kxed_i18n::Catalog::message(locale, fallback, key, args)` 改为 `message(locale, key)` 与 `message_with(locale, key, args)`，回退语言由 `I18n::new` 绑定 | 改用两个新方法，或直接用 `I18n::t`、`t_with` |
| `Accept-Language` 按 q 值从高到低协商，`q=0` 的语言不用，q 值写错的条目丢弃；原来只按出现顺序 | 无需修改；依赖出现顺序的测试按 q 值重写请求头 |
| `I18nPlugin` 在 `i18n.dir` 下没有任何目录，或 `supported` 为空而默认语言没有目录时启动失败，预检给出同一条错误 | 为默认语言建 `<i18n.dir>/<default_locale>/*.ftl`，或把 `i18n.default_locale` 改成已有目录的语言 |

```bash
rg -n 'kxed_livecell::(Catalog|Locale|I18nError)|\.message\(|target.*kxed::livecell' -g '*.rs' -g '*.toml'
```

## config-check-plugin-graph

引入提交：`3a3be0c5`（2026-10-09）

本节提到的预检现在是 `./app config check`，见 [commands](#commands)。

`KXED_CONFIG_CHECK=1` 预检与 `App::check_config()` 新增 plugin 依赖图检查，与 `start` 用同一个图解析。下列注册错误原来预检 PASS、启动才失败，现在预检就记为 error 并以 78 退出：同一 plugin 注册两次（含与框架的 Presence、Event、Resident、Task plugin 重名）；`require` 的 plugin 未注册；`require_capability` 没有提供者，例如 `AuthPlugin::with_sessions` 而没有注册 `SessionPlugin`；同一 capability 有两个提供者；依赖成环。App 里还有只按类型声明（`App::plugins_with` 或 `App::declare_plugin`）的 plugin 时，缺依赖与缺 capability 不在预检范围，只报重复注册、重复 capability 与环。

迁移：按报错补注册缺的 plugin，或删掉重复注册。

```bash
rg -n '\.plugin\(|\.plugins\(|plugins_with|declare_plugin' -g '*.rs'
```

## valid-rejection

引入提交：`3a3be0c5`（2026-10-09）

`Valid<Json<T>>`、`Valid<Form<T>>`、`Valid<Query<T>>` 的 `Rejection` 由 `AppErr` 改为 `kxed::http::extract::ValidationRejection`。校验失败的 422 在 `fields` 之外多一个 `violations` 数组，每项是 `{field, rule, params, message}`，`rule` 是稳定的规则 code（`length_min`、`range_max`、`custom` 等）。注册了 `I18nPlugin` 时，`fields` 与 `violations[].message` 的文案按请求协商的语言查 Fluent key：`validation-` 加规则 code，规则 code 里的下划线换成连字符，例如 `length_min` 查 `validation-length-min`，查不到时保留 garde 英文。规则与 key 的对照见 [I18n 的校验文案](../plugins/i18n/README.md#校验文案)。

| 写法 | 迁移 |
|---|---|
| handler 参数写 `Result<Valid<Json<T>>, AppErr>` | 改为 `Result<Valid<Json<T>>, ValidationRejection>`，需要 `AppErr` 时写 `AppErr::from(rejection)` |
| 客户端按 `fields` 里的英文文案判断失败原因 | 改读 `violations[].rule` 与 `params`，文案会随语言变化 |

```bash
rg -n 'Valid<' -g '*.rs'
```

改前：

```rust
async fn signup(body: Result<Valid<Json<Signup>>, AppErr>) -> Result<String, AppErr> {
    let Valid(Json(body)) = body?;
    Ok(body.username)
}
```

改后：

```rust
async fn signup(body: Result<Valid<Json<Signup>>, ValidationRejection>) -> Result<String, AppErr> {
    let Valid(Json(body)) = body?;
    Ok(body.username)
}
```

## task-error-inherent-methods

引入提交：`3a3be0c5`（2026-10-09）

`TaskSubmitError`、`TaskStatusError`、`TaskControlError`、`ResultReadError`、`TaskLookupError`、`CronScheduleError`、`CronLookupError`、`CronControlError`、`CronReadError` 删除 inherent `is_retryable()`，`TaskSubmitError` 删除 inherent `may_have_executed()`，与 Resident 一致，判定只走 `CallFailure`，结论不变。`TaskStoreError` 的存储层方法保留。

迁移：`is_retryable()` 改为 `class().can_retry(false)`（见 [failure-classes](#failure-classes)），`may_have_executed()` 改由 trait 回答；不用 prelude 时加 `use kxed::CallFailure`。

```bash
rg -n '\.is_retryable\(\)|\.may_have_executed\(\)' -g '*.rs'
```

## task-forbidden-origin

引入提交：`3a3be0c5`（2026-10-09）

在每进程订阅 `#[on(E, every_process)]`（[event-on-default](#event-on-default) 之前写作缺省 `#[on(E)]`）里提交 Task 或建 Cron 计划得到的 `TaskSubmitError::ForbiddenOrigin` 与 `CronScheduleError::ForbiddenOrigin`，code 由 `task_internal` 改为 `task_forbidden_origin`，仍为 500 与 `Settled`。在 `every_process` 订阅与由它 emit 触发的订阅里都不能提交，改法是在缺省 `#[on(E)]`、`#[on(E, durable)]` 订阅或发出 Event 的一侧提交。

迁移：按 `task_internal` 匹配这类错误的告警与客户端改按 `task_forbidden_origin`。

```bash
rg -n 'task_internal|ForbiddenOrigin' -g '*.rs' -g '*.yaml' -g '*.ts'
```

本节的 `task_forbidden_origin` 后来改名，现行写法见 [error-code-domains](#error-code-domains)。

## emit-local-busy

引入提交：`3a3be0c5`（2026-10-09）

本机有订阅者却全部拒收（队列满）、也没有对端接纳时，`emit` 在单进程同样返回 `Reject::Busy`（503 `busy`），只有缺省 `#[on(E)]` 订阅者时同理；原来 N=1 返回 `Ok`，N>1 返回 `Busy`，结局随进程数变化。没有任何订阅者时仍是 `Ok`，本机至少一个订阅者接纳时也仍是 `Ok`。

迁移：`ctx.emit(e)?` 的 handler 在单进程压测下也可能得到 503，需要时按 `Busy` 退避，或给订阅声明 `durable`（现行写法见 [events](#events)）。

```bash
rg -n '\.emit\(' -g '*.rs'
```

## livecell-command-deadline

引入提交：`3a3be0c5`（2026-10-09）

Livecell 命令等页锁与执行共用一个截止时刻，单条命令在服务端的总耗时以 `command_timeout` 加 100 ms 为界，原来等锁与执行各有一段 `command_timeout`，最多约 2 × `command_timeout`。排在慢命令后面的命令拿到页锁时剩余时间不到 `command_timeout` 的一半就不执行（pagehide 的 Drop 除外），回 Busy 并计入 `command_lock_timeout_total`，page 不摘除，浏览器以同一 `event_id` 退避重发；余量够一半的命令照常执行，执行到期才摘除 page 并回 Busy。`handle`、`handle_encoded` 与 `decode_message` 的签名不变。

迁移：要让排队命令也有完整执行时间的应用，把 `livecell.command_timeout` 设为不小于「页锁上最长持有时间 + 自身执行时间」。

```bash
rg -n 'command_timeout' -g '*.toml' -g '*.rs'
```

## cron-named

引入提交：`7bda5753`（2026-10-09）、`ee838283`（2026-10-09）

本节提到的管理命令现在是 `#[derive(Command)]` 命令，见 [commands](#commands)。

`App::cron` 现在调用 `TaskService::declare_cron(T::NAME, ..)`。命名计划的 id 由 `(identity, VERSION, name)` 派生，与表达式和 payload 无关：改了内容后部署，启动时在同一个 id 上原子替换旧计划，替换前拿到的 handle 取消时返回 `Superseded`。原来改内容会得到一个新计划，旧计划继续触发。

迁移分三项：

1. 同一 Task 类型在一个 App 里登记多次的，改为 `App::cron_named(name, ..)`，名字 1..=256 字节（`MAX_CRON_NAME_BYTES`，与 Task identity 的上限相同，`CronScheduleError::InvalidName` 的文案随之改为 `1..=256`），同一 Task 类型下不能重复，否则 `start` 失败。
2. 升级前 `App::cron` 用内容 id 建的计划仍在数据库里，会与新的命名计划一起触发。全部进程升级后用一次性管理命令（`App::run_command`）清理没有名字的计划。这一步只适用于持久 Task 存储：显式内存模式没有数据库记录，但 N>1 滚动升级时旧进程会把内容计划重宣告给新进程，升级完成后在全部进程停掉后再启动一次即可清除。handler 里用 `schedule_cron` 建、仍需要的内容计划不要取消：

   ```rust
   for schedule in tasks.cron_schedules::<Report>(None, 256).await? {
       if schedule.name.is_none() {
           tasks.lookup_schedule::<Report>(schedule.id).await?.cancel().await?;
       }
   }
   ```

3. 滚动升级期间旧二进制仍按内容 id 排程，两条记录并存，直到第 2 步完成。旧二进制扫到命名记录时 id 校验不符，按损坏跳过，每个租期写一次 `Cron schedule skipped` error，不会误触发。

自定义 `CronStore` 实现要补 `list_cron(CronList) -> Vec<StoredCronSchedule>`：按 id 升序返回该声明下 state 为 Active 的记录，从 `after` 之后开始，`limit` 取 1..=256。

显式内存模式（`TaskService::new` 与独立注册的 `TaskPlugin`）的 `declare_cron` 也按名字替换，不再等同 `schedule_cron`：id 由内容与名字共同派生，名字与声明时刻随 `KIND_TASK_CRON_ADMIT` 宣告帧里 `CronAdmitRequest` 的新尾字段 `label` 发给其他 scheduling 成员；声明方发布新计划后取消同名旧计划，收到宣告的进程同名只留声明时刻最新的一条，`cron_schedules` 每行带上名字。替换前拿到的 handle 取消时返回 `AlreadyCancelled`，持久模式是 `Superseded`。旧版本节点读新帧时忽略 `label`，把它当内容计划落地，滚动发布期间同名新旧计划可能在旧节点上并存，全部进程升级后消失。

```bash
rg -n 'impl CronStore for|\.cron\(|declare_cron|MAX_CRON_NAME_BYTES' -g '*.rs'
```

## fly-livecell-wiring

引入提交：`7bda5753`（2026-10-09）、`7cb79ff8`（2026-10-10）

本节提到的预检现在是 `./app config check`，见 [commands](#commands)。

Fly 推荐接线把不连库的 `LivecellPlugin` 移出 `App::plugins_with` 的闭包，用 `App::plugin` 直接注册；Panel 在闭包里经 `LivecellPlugin::runtime()` 取得的 `LivecellRuntime` 注册，它与已注册的 plugin 共用同一张页面表。这样上传上限与 body 上限、`livecell.i18n.supported` 的语言目录、CSP 的判定都在 `KXED_CONFIG_CHECK` 预检里执行。照旧在闭包里构造 `LivecellPlugin` 的应用仍能启动，只是这几项错误要到正式启动才报出。目录用 `kxed_livecell_fly::i18n::catalog()` 构造，不需要 Panel 实例；现行写法是 `with_messages`，见 [livecell-page-language](#livecell-page-language)；语言清单现在是 `i18n.supported`，见 [request-language](#request-language)。`SqlAuthStore::migrate` 的审计 id 类型改为从闭包收到的配置读 `AuditConfig::actor_id_kind()`（`audit.actor_id_type`），不再写死 `ActorIdKind::BigInt`。

```bash
rg -n 'plugins_with|LivecellPlugin::new|ActorIdKind::BigInt' -g '*.rs'
```

改前：

```rust
App::new()
    .plugins_with(move |config| async move {
        let panel = connect_panel(&config).await?;
        let livecell = LivecellPlugin::new().catalog(panel.build_catalog()?);
        panel.register(&livecell.runtime())?;
        Ok((livecell, sessions, auth, accounts))
    })
```

改后：

```rust
let livecell = LivecellPlugin::new().with_messages(&MESSAGES)?;
let runtime = livecell.runtime();
App::new()
    .plugin(livecell)
    .plugins_with(move |config| async move {
        let panel = connect_panel(&config).await?;
        panel.register(&runtime)?;
        Ok((sessions, auth, accounts))
    })
```

闭包里自己连库、没有注册 `SeaOrmPlugin` 的应用，另写 `App::uses_config::<DatabaseConfig>()`，否则预检与启动以 `ConfigError::UnregisteredOwners` 失败，见 [config-check](#config-check)。

## cron-preflight

引入提交：`ee838283`（2026-10-09）

本节提到的预检现在是 `./app config check`，见 [commands](#commands)。

`App::cron` 与 `App::cron_named` 在登记时调用 `TaskService::check_cron_declaration`，判定计划名长度与计划表达式，记为启动错误。`KXED_CONFIG_CHECK=1` 预检与 `start` 报出同一条错误，预检以 78 退出。原来这些配置预检 PASS，正式启动时在全部 plugin ready 之后回滚；现在部署前的预检就失败。运行期的 `declare_cron` 入口调用同一个判定，结论不变。Cron 登记不再带提交选项，优先级、重试与上限都取 `#[task]` 声明，见 [task-submit](#task-submit)。

迁移：按预检报出的错误修改计划名或表达式；计划要的优先级写进 Task 声明的 `priority`。

```bash
rg -n '\.cron(_named)?\(' -g '*.rs'
```

## cron-reconcile

引入提交：`ee838283`（2026-10-09）

本节提到的管理命令现在是 `#[derive(Command)]` 命令，见 [commands](#commands)。

`App::cron` 与 `App::cron_named` 建的计划在模板里带 App 标记。具备 scheduling 资格的持久模式进程在声明完成后调用 `TaskService::retire_undeclared_app_crons`：遍历本进程注册的每个 Task 声明，取消带 App 标记、`(identity, 名字)` 不在本次声明集合里的命名计划，并写一条 info。原来删掉一行 `App::cron` 后，它建的计划在持久存储里继续触发。

- 运行期 `declare_cron` 与 `schedule_cron` 建的计划不带标记，不受影响；`App::run_command` 和关掉 `tasks.scheduling.enabled` 的进程不对账；显式内存模式不对账，N>1 时删掉的 `App::cron` 被仍在运行的进程重宣告而继续触发，要在全部进程停掉后再启动，或在服务进程内用 `cron_schedules` 列出后 `cancel`（[SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence)）。
- 对账失败（存储不可用、提交确认丢失）只写一条 warn，不回滚启动，下次启动再对账。
- 每次启动对每个已注册的 Task 声明各调用一次 `list_cron`，没有 `App::cron` 的应用也一样。
- 对账以本进程登记的 `App::cron` 为全集。两个不同的 binary 共用一个 Task 存储且都编入了同一 Task 类型时，会互相取消对方的计划，迁移前给它们配不同的 `tasks.storage.namespace`。
- 升级后第一次启动把 [cron-named](#cron-named) 建的命名计划换成带标记的新一代，只差这个标记的模板沿用原来的游标，停机期间的积压照常补跑。

迁移：确认全部共用 Task 存储的进程是同一个应用；仍要保留但已从代码删掉的计划，改在 handler 或管理命令里用 `declare_cron` 建。

```bash
rg -n '\.cron(_named)?\(|tasks\.storage\.namespace|TASKS__STORAGE__NAMESPACE' -g '*.rs' -g '*.toml' -g '*.yaml' -g '*.env'
```

## config-check-identities

引入提交：`ee838283`（2026-10-09）

预检报告的 `identity:` 段新增两类行：`resident <名字> explicit|derived` 列出每个 `#[resident]` 的名字，`message <Resident 名字>/<消息名>` 列出它 `#[handles]` 的每个消息名（版本号已随 [payload-codec](#payload-codec) 去掉，名字规则见 [declaration-names](#declaration-names)）。公开类型随之变化：`IdentityKind` 新增 `Resident` 与 `Message` 两个变体，`DeclaredIdentity` 新增 pub 字段 `owner: Option<&'static str>`（消息所属 Resident 的名字），`ConfigReport::identities` 的排序键改为 `(kind, owner, identity)`。这些名字的现名见 [declared-names-report](#declared-names-report)。

迁移：对 `IdentityKind` 做穷尽 `match` 的代码补上两个分支；构造 `DeclaredIdentity` 字面量的代码补 `owner`。按行比对预检输出的脚本会多出 resident 与 message 行，改类型名前后对比时一并检查它们。

```bash
rg -n 'IdentityKind|DeclaredIdentity|identity: ' -g '*.rs' -g '*.sh'
```

## object-store-process-local

引入提交：`3a3be0c5`（2026-10-09）

进程内存对象存储 `ObjectStores::memory()` 与 `ObjectStorePlugin::memory()` 进入同一道进程内数据门，判据与 [auth-process-local](#auth-process-local) 相同：配置了 `fabric.seeds` 的进程用它而 `fabric.allow_process_local` 没有列出 `object_store` 时，预检与 start 都失败；运行期才被加入集群时只写一次 warn，没有 gauge。`kxed_core::ProcessLocalSurface` 新增变体 `ObjectStore`（配置值 `object_store`），`ProcessLocalSurface::ALL` 从 `[Self; 6]` 变为 `[Self; 7]`。`ObjectStorePlugin::new()` 连 S3 兼容存储，不受影响。`ObjectStores` 后来改名 `ObjectStoreClient`，见 [object-store-names](#object-store-names)。

```bash
rg -n 'ProcessLocalSurface|ObjectStorePlugin::memory|ObjectStores::memory|allow_process_local|ALLOW_PROCESS_LOCAL' -g '*.rs' -g '*.toml' -g '*.yaml' -g '*.env'
```

迁移：对 `ProcessLocalSurface` 做穷尽 `match` 的代码补上 `ObjectStore` 分支，依赖 `ALL` 长度为 6 的代码改为 7。多进程部署换成 `ObjectStorePlugin::new()` 加共享的 S3 兼容存储；确实要按进程各存一份时写 `KXED__FABRIC__ALLOW_PROCESS_LOCAL=object_store`，一个进程写入的对象在其他进程读不到。

## mount-error-non-exhaustive

引入提交：`71e617b4`（2026-10-09）

`kxed_livecell::MountError` 加 `#[non_exhaustive]`：应用的页面注册、Fly 路由表与导航都返回它，按公开错误对待，以后新增变体不再是破坏性变化。`RuntimeError` 与 `ProtocolError` 仍是 runtime 与 host adapter 之间的内部合同，不加属性。

```bash
rg -n 'MountError' -g '*.rs'
```

迁移：跨 crate 对 `MountError` 做穷尽 `match` 的代码补一个通配臂；按单个变体判断的 `matches!` 与 `if let` 不受影响。

## cache-indeterminate-writes

引入提交：`fa97a435`（2026-10-09）

`CacheError` 新增变体 `Indeterminate`（`FailureClass::Indeterminate`，HTTP 504，code `cache_indeterminate`，`may_have_executed()` 为真）。Redis 后端的 `increment`（`MULTI`/`EXEC`）与 `insert_if_absent`（`SET NX PX`）在命令发出后超时、断连或读到协议错误时返回它；只有确定没有发出（连接已断时 fail-fast 拒绝、命令队列满、router 已关闭）仍返回 503 `Unavailable`。原来两种情况都是可重发的 503，`CallRetry` 或调用方重发会让计数多累加一次，或让已经拿到占位的调用方误以为没拿到。`get`、`insert`、`invalidate`、`invalidate_all` 失败时仍是 `Unavailable`；进程内后端不返回这两个变体。

`get_or_compute` 在读、条件写或读回遇到 `Unavailable` 或 `Indeterminate` 时改为返回本次算出的值，原因写进限频 warn；`KeyTooLarge`、`ValueTooLarge` 与 compute 自己的错误照常返回。条件写落败的调用方读回先写入的值，先写入的值在读回前已过期或被失效时返回自己算出的值，并发调用方不保证拿到同一个值。

```bash
rg -n 'CacheError::Unavailable|\.increment\(|insert_if_absent\(|get_or_compute\(' -g '*.rs'
```

迁移：对 `CacheError` 做 `match` 的代码给 `increment` 与 `insert_if_absent` 补 `Indeterminate` 分支，这个分支上不要原样重发：计数按「可能已加」处理，`insert_if_absent` 按「可能已持有占位」处理或等它的 ttl 过去。原来靠 `get_or_compute` 返回 `Err` 发现缓存故障的代码，改为观察 cache 的 warn 日志与 Redis 的健康指标；依赖「并发调用方拿到同一个值」的代码改用 `insert_if_absent` 加读回自行判定。

## cron-generation

引入提交：`3f56ffd7`（2026-10-09）、`0019c02f`（2026-10-09）、`7cb79ff8`（2026-10-10）、`f6dc3875`（2026-10-10）

`TaskService::declare_app_cron(name, schedule, task, generation)` 与 `TaskService::retire_undeclared_app_crons(declared, generation)` 新增末尾参数 `generation: u64`。`App::cron` 的计划模板在 App 标记之后多写一个代次（0 不写出，模板字节与之前相同）；读到的记录带 App 标记且代次高于这次声明时不改写，启动对账只取消代次不高于本进程代次的计划。

代次缺省取 `#[kxed::main]` 在应用 crate 编译时记下的构建时刻（unix 秒），新构建总比旧构建大，业务代码与部署配置都不用写。设了 `SOURCE_DATE_EPOCH` 的构建取它，它必须随发布递增（取提交时间）；早于 2026-01-01 的值改取编译时刻；固定成同一个较新常量的构建，新旧代次相同，要给每次发布配递增的 `tasks.cron.generation`。部署配置 `tasks.cron.generation`（环境变量 `KXED__TASKS__CRON__GENERATION`，u64，缺省 0 表示取构建时刻）非零时取代构建时刻，只在回退时使用：回退到旧产物后旧产物的代次更低，它既不改写也不撤掉新版本的计划；要让旧声明重新生效，给旧产物配回退时刻的 `date +%s`，新版本加的计划由对账取消，不需要重新构建；再次发布前删掉覆盖值，规则见 [SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence)。不经 `#[kxed::main]` 启动的进程（测试里直接 `App::start`）代次为 0。`3f56ffd7` 里的 `App::cron_generation(n)` 已删除。`TaskSettings` 新增 `cron_generation` 与 `cron_misfire_grace` 两个字段（`TaskSettings` 是 `#[non_exhaustive]`，用 `TaskSettings::default()` 再赋值的代码不受影响）。

- 混跑期间，不认识代次字段的旧 binary 能解码带代次的模板，但它重新声明同名计划时写回不带代次的模板，代次可能被抹掉；全部升级后由新 binary 下一次声明补回。
- 代次相同的进程之间以最后启动的进程为准。

```bash
rg -n 'declare_app_cron|retire_undeclared_app_crons|cron_generation|CRON__GENERATION|\.cron(_named)?\(' -g '*.rs' -g '*.yaml' -g '*.env' -g '*.toml'
```

迁移：直接调用两个 `TaskService` 方法的代码补上代次参数，沿用原行为传 `0`。删掉代码里的 `.cron_generation(n)`；部署环境里按发布递增的 `KXED__TASKS__CRON__GENERATION` 一并删掉，否则它会一直取代构建时刻，回退时才按上面的规则设。`retire_undeclared_app_crons` 的错误类型见 [cron-reconcile-error](#cron-reconcile-error)。

## cron-list-index

引入提交：`3f56ffd7`（2026-10-09）

`list_cron` 与 `App::cron` 启动对账按声明翻页的存储布局变化，不需要改代码：

- Redis/Valkey 为每个声明新增字典序索引 ZSET `:cron-index:<声明摘要>`，与 `:cron-ready:<声明摘要>` 在同一次脚本里增删。升级后对每个声明的第一次 `list_cron` 发现索引成员少于就绪集合时，按 512 条一批一次性补齐，这一次的代价与该声明的 Active 计划数成正比。滚动升级窗口内旧 binary 新注册的计划不进新索引，要等新 binary 下一次推进它或下一次 `list` 补齐，才出现在 `cron_schedules` 与启动对账里；旧 binary 在同一声明下先取消一条计划再注册一条时，索引与就绪集合成员数相等，补齐要等 `list` 移出失效成员之后才触发，见 [REDIS.md](../capabilities/task/REDIS.md)。
- SQL 存储新增索引 `kxed_cron_declared (namespace, kind, identity, version, state, id)`。已有表在下次启动时补建：PostgreSQL 在迁移事务外用 `CREATE INDEX CONCURRENTLY`，不挡写入；MySQL、TiDB 与 SQLite 在迁移里直接 `CREATE INDEX`，`kxed_cron_schedules` 很大时建索引期间会阻塞写入。表级幂等约束的旧版宽索引布局不补建任何后加索引，`list_cron` 与启动对账在这类表上照旧扫描本声明的记录；需要索引时手工建立，PostgreSQL 用 `CREATE INDEX CONCURRENTLY kxed_cron_declared ON kxed_cron_schedules (namespace, kind, identity, version, state, id)`，其余数据库去掉 `CONCURRENTLY`。

```bash
rg -n 'cron_schedules|list_cron|kxed_cron_schedules' -g '*.rs' -g '*.sql'
```

迁移：`kxed_cron_schedules` 行数很多的 MySQL 或 TiDB 部署，在低峰期先手工执行 `CREATE INDEX kxed_cron_declared ON kxed_cron_schedules (namespace, kind, identity, version, state, id)`，再滚动升级。

## fly-sqlx-patch-marker

引入提交：`d042d520`（2026-10-09）

`kxed-livecell-fly` 的 `seaorm-postgres` 与 `seaorm-mysql` feature 新增可选依赖 `sqlx-core`，并在编译期引用补丁标记 `sqlx_core::REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML`。经 facade 选 feature 的应用原来就受同一检查；不经 facade、直接依赖 `kxed-livecell-fly` 并开启这两个 feature 的应用，根 `Cargo.toml` 漏抄 [dependency-patches](#dependency-patches) 的补丁表时，原来编译通过并静默使用上游 sqlx-core，现在编译失败。

```bash
rg -n 'kxed-livecell-fly|seaorm-postgres|seaorm-mysql|patch\.crates-io' -g '*.toml'
```

迁移：把根 README「依赖补丁」的 `[patch.crates-io]` 表照抄进应用的根 `Cargo.toml`。

## cron-policy-store

引入提交：`0019c02f`（2026-10-09）

持久 Cron 支持错过触发（`CronMisfire`）与防重叠（`CronOverlap`）策略，自定义 Cron 存储的合同随之变化：

| 变化 | 处理 |
|---|---|
| `CronAdvance` 新增 `admit: bool`。为 `false` 时只把游标移到 next_due_unix_millis（现名 `next_due_unix_ms`，见 [duration-suffixes](#duration-suffixes)），不写 occurrence、不接纳 `task`，也不检查 task id 是否被占用 | 自定义存储按 `admit` 分支实现；构造 `CronAdvance` 字面量的代码补 `admit: true` |
| `CronStore` 新增 `latest_cron_occurrence(id, incarnation)`，带逐页翻到最后一页的默认实现 | 不必改；occurrence 多时改成一次倒序读取 |
| Cron 模板尾字段从 3 个扩到 5 个（名字、App 标记、代次、misfire、overlap），只写到最后一个非缺省字段为止 | 缺省策略的模板字节与内容 id 不变；带非缺省策略的未命名计划得到另一个 id |

混跑期间，不认识新尾字段的旧 binary 按缺省策略执行带策略的计划，滚动升级窗口内可能补跑或重叠一次。显式内存模式收到非缺省策略时返回 `TriggerError::CronPolicyNeedsStorage`。

```bash
rg -n 'impl CronStore for|CronAdvance \{' -g '*.rs'
```

## task-backlog-status

引入提交：`0019c02f`（2026-10-09）

`TaskService::backlog()` 改为按状态细分，存储 trait 随之新增一个必需方法。

| 变化 | 处理 |
|---|---|
| `TaskStore` 新增必需方法 `status_census(&self) -> TaskFuture<'_, Result<Vec<StatusCount>, TaskStoreError>>` | 自定义 store 实现它；包装 store 转发给内层 store |
| `TaskBacklog` 新增 `scheduled`、`queued`、`running`、`mapping`、`waiting_children`、`reducing`，`unfinished` 是它们之和 | 只读字段的代码不用改；用结构体字面量构造或穷尽解构的地方补上新字段，或改用 `..` |

`backlog()` 整次普查以 `tasks.storage.startup_timeout`（缺省 10s，上限 300s）为期限，超过返回 `TaskControlError::Timeout`。Redis 存储按每页 512 条逐条读记录状态，耗时随积压线性增长，积压很大时调大这个期限或拉长采样间隔。

```bash
rg -n 'impl TaskStore for|TaskBacklog \{' -g '*.rs'
```

## durable-identity

引入提交：`0019c02f`（2026-10-09）

预检报告的 `identity:` 段为每个 `#[on(E, durable)]` 订阅者新增一行 `durable <名字> explicit|derived`，写了 `aliases` 时追加 ` aliases=<a,b>`；`IdentityKind` 新增变体 `Durable`（现名见 [declared-names-report](#declared-names-report)）。`#[on(E, durable, name = "..", aliases = [..])]` 显式固定名字并接回旧名，缺省值见 [declaration-names](#declaration-names)。

```bash
rg -n 'IdentityKind|identity: ' -g '*.rs' -g '*.sh'
```

迁移：对 `IdentityKind` 做穷尽 `match` 的代码补 `Durable` 分支；按行比对预检输出的脚本会多出 durable 行。改函数名前，给 durable 订阅者写上 `name = ".."`，或把旧名写进 `aliases`。

## resident-not-declared

引入提交：`0019c02f`（2026-10-09）

本进程未声明该 Resident 类型时的 `ResidentError::NotRegistered` 是装配错误，HTTP 仍为 500，code 由 `resident_not_registered` 改为 `resident_not_declared`。`ResidentCallError::NotRegistered`（滚动升级期 owner 不认识这个 Resident 名字或消息名）仍是 503 `resident_not_registered`，见 [resident-not-registered](#resident-not-registered)。两者从此只凭 code 就能区分：前者重发没有意义，后者退避重发。

```bash
rg -n 'resident_not_registered' -g '*.rs' -g '*.ts' -g '*.js'
```

迁移：按 code 分流的调用方把 `resident_not_declared` 当作部署缺陷处理，不重发。

## durable-handler-missing

引入提交：`0019c02f`（2026-10-09）

durable 投递找不到订阅者（`HandlerMissing`，订阅者改名或被删除）或订阅者改听了另一个 Event 时，原来直接进死信，现在按投递策略退避重试（10 次，500ms 起），滚动升级期另一个版本的进程可以认领；次数用完后以 `RetryExhausted` 进死信。期间每进程每 10 秒至多一条 warn，写出补 `aliases` 再 `requeue_dead` 的做法。

```bash
rg -n 'HandlerMissing|EventMismatch|kxed.event.durable' -g '*.rs'
```

迁移：按「死信里出现 `HandlerMissing`」告警的运维脚本改为按 `RetryExhausted { last: HandlerMissing { .. } }` 判断，并预期它晚于原来出现（重试窗口约数分钟）。改名的订阅者写上 `aliases` 后，用 `TaskService::requeue_dead` 重放已进死信的记录。

## proxy-exempt-sources

引入提交：`e069bc90`（2026-10-09）

经代理接入时全部连接的来源都是代理地址，原来 Compose 的代理拓扑用 `KXED__SERVER__CONNECTIONS__MAX_PER_SOURCE=4096` 放宽按来源的配额，单个客户端经代理就能占满整个 Runtime 的连接名额。现在改为豁免代理网段，按客户端的上限交给代理：

| 拓扑 | 变化 |
|---|---|
| Compose nginx、caddy、full-stack | 删除 `MAX_PER_SOURCE=4096`；代理网络设固定 subnet（缺省 `172.31.1.0/24`、`172.31.2.0/24`、`172.31.3.0/24`，`KXED_COMPOSE_SUBNET` 可覆盖），app 用 `KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES` 豁免它 |
| NGINX（Compose 与 EC2） | HTTP 与 stream 按客户端 `limit_conn` 256，超额返回 429 |
| k8s forwarded-headers component | 写入 `EXEMPT_SOURCES=10.244.0.0/16,127.0.0.0/8,::1/128`（kind 的 Pod 网段）；Ingress 加 `nginx.ingress.kubernetes.io/limit-connections: "256"` |
| EC2 | 代理经 loopback 转发，已在默认豁免网段里，不需要新键 |

Caddy 与 Envoy Gateway 没有按客户端的连接数上限，见 [deploy/README.md](../deploy/README.md)。

```bash
rg -n 'MAX_PER_SOURCE|EXEMPT_SOURCES|limit_conn|limit-connections' deploy -g '*.yaml' -g '*.conf' -g '*.env'
```

迁移：复制过这些清单的部署跟着改。Compose 的代理网段与已有网络冲突时设 `KXED_COMPOSE_SUBNET`；k8s 把 `EXEMPT_SOURCES` 换成本集群入口 controller 所在的 Pod 网段。

## full-backend-local-loopback

引入提交：`0019c02f`（2026-10-09）、`e069bc90`（2026-10-09）

examples/full-backend 的 `config/environments/local` 带仓库公开的演示密钥。现在选中 `local` 环境且 `server.http.bind` 不是回环地址时，配置加载阶段就返回 `ConfigError` 拒绝启动，预检同样以 78 退出；镜像经 `.dockerignore` 不再包含这个目录，EC2 安装步骤在复制配置后删除它。

```bash
rg -n 'KXED_ENV=local|environments/local' -g '*.yaml' -g '*.env' -g '*.sh' -g 'Dockerfile'
```

迁移：原来用 `KXED_ENV=local` 对外提供服务的部署改用 `KXED_ENV=production`，并注入自己的密钥。

## notification-renderer-locale

引入提交：`1fe56319`（2026-10-09）、`5b48a975`（2026-10-09）

`kxed_livecell::NotificationRenderer::render(notifications)` 改为 `render(notifications, locale)`，runtime 传入目标 page 在 mount 时协商出的 locale。新增 `NotificationRenderer::localized(Fn(&[NotificationRecord], &Locale) -> Html)`；`NotificationRenderer::new` 的回调签名不变，仍只收到通知列表。SDUI 的 `NotificationTheme::renderer()` 改走 `localized`，关闭键文案随 page locale 变化。

```bash
rg -n 'NotificationRenderer|\.render\(&' -g '*.rs'
```

迁移：直接调用 `NotificationRenderer::render` 的代码补上语言参数，现行写法传 `Language`（没有 page 时传 `Language::default()`）；要按语言渲染的自定义渲染器改用 `NotificationRenderer::new_localized`，回调收 `&Language`。`localized` 与 `&Locale` 参数已删除，现行写法见 [livecell-request-language](#livecell-request-language)。

## task-retry-call-failure

引入提交：`cdd457ce`（2026-10-09）

`#[task(retry = "at_least_once")]` 要求 `error` 类型实现 `CallFailure`，否则编译失败，报错落在 error 类型上，与 `#[on(E, durable)]` 同一要求。缺省的 `AppErr` 已实现它；`retry = "none"` 与只在提交点调用 `.retry(..)` 的 Task 不受影响。

```bash
rg -n 'retry = "at_least_once"' -g '*.rs'
```

迁移：给错误枚举加 `#[derive(kxed::CallFailure)]` 并按变体标注分类，或把错误转成 `AppErr`。

## markdown-footnote-ids

引入提交：`c8c3a892`（2026-10-09）

`kxed_livecell_sdui::markdown_to_html` 与 `markdown_body` 渲染的脚注 `id` 与 `href` 由原始标签改为 `kxed-fn-` 加标签经 Unicode case folding 折叠后 UTF-8 字节的十六进制，例如 `[^a]` 由 `id="a"` 变为 `id="kxed-fn-61"`。用户写的标签不再能占用页面上已有的 id；pulldown-cmark 按 unicase 认作同一脚注的引用与定义（大小写不同，含 `[^SS]` 与 `[^ß]`）现在链接能对上。

```bash
rg -n 'markdown_to_html|markdown_body|#fn|footnote' -g '*.rs' -g '*.css' -g '*.js' -g '*.html'
```

迁移：按脚注标签写的 CSS 选择器、脚本与外部锚点链接（`#label`）改为新形式 `#kxed-fn-<十六进制>`；只依赖渲染结果展示的代码不用改。

## config-check-value

引入提交：`8dcb6060`（2026-10-09）

已并入 [commands](#commands)：本节的 `KXED_CONFIG_CHECK` 取值规则已随变量一起删除，预检改为 `./app config check`，按该节改。

## task-limit-errors

引入提交：`8dcb6060`（2026-10-09）

`TaskRegistrationError::InvalidInputLimit` 由 `{ key }` 改为 `{ identity, declared, limit }`，`InvalidResultLimit` 由 `{ key }` 改为 `{ identity, declared, min, limit }`。报错写出声明 identity、声明的 `max_input` 或 `max_result` 与上下限；上限常量是 `kxed::limits::MAX_TASK_INPUT_BYTES`（63,001）与 `kxed::limits::MAX_TASK_RESULT_BYTES`（64,504），结果下限是 `kxed::limits::MIN_ENCODED_RESULT_BYTES`（64）。`TaskRegistrationError` 后来改名，见 [task-registration-names](#task-registration-names)。

```bash
rg -n 'InvalidInputLimit|InvalidResultLimit' -g '*.rs'
```

迁移：按字段匹配这两个变体的代码改用新字段，或改成 `{ .. }`；只打印错误的代码不用改。

## task-retry-child-error

引入提交：`8dcb6060`（2026-10-09）

`#[task(retry = "at_least_once")]` 写在 `map` 或 `map_reduce` 根上时，被重试的是 child，宏改为检查 child 的错误类型（`<child as TaskSpec>::Error`）是否实现 `CallFailure`；`normal` 仍检查自己的 `error`。原来检查的是根自己的错误类型，child 的错误类型没有实现 `CallFailure` 时也能编译。

```bash
rg -n 'retry = "at_least_once"' -g '*.rs'
```

迁移：给 child 的错误类型加 `#[derive(kxed::CallFailure)]` 并按变体标注分类，或把 child 的错误改成 `AppErr`。

## durable-payload-limit

引入提交：`8dcb6060`（2026-10-09）

已并入 [events](#events)，持久投递记录的载荷上限按该节改。

## facade-paths

引入提交：`efe29e85`（2026-10-06）、`c72637c0`（2026-10-06）、`c558e69b`（2026-10-08）、`3a3be0c5`（2026-10-09）、`8e5ffff0`（2026-10-09）、`afec546e`（2026-10-09）

facade 根路径只保留 `App`、`AppCtx`、`AppErr`、`Result`、`CallFailure`（trait 与同名 derive）、宏 `main`、`dispatch`、`task`、`event`、`on`、`resident`、`handles` 与主题模块。其余名字各有一条规范路径，原来平铺到根路径的写法全部删除。宏与模块同名（如宏 `kxed::task` 与模块 `kxed::task`）分属宏和类型两个命名空间，互不冲突。

| 旧路径 | 新路径 |
|---|---|
| `kxed::TaskService`、`kxed::TaskId`、`kxed::CronSchedule` 等 Task 与 Cron 名字 | `kxed::task::TaskService` 等；`kxed::task::storage` 不变 |
| `kxed::ResidentService`、`kxed::ResidentRef` 等 Resident 名字 | `kxed::resident::ResidentService` 等 |
| `kxed::Event`、`kxed::EmitDurableError` 等 | `kxed::event::Event`、`kxed::event::EmitError` 等，Event 发布的现行写法见 [events](#events)；`kxed::EventService` 不再由 facade 导出，自定义 assembly 直接依赖 `kxed-event` |
| `kxed::Running`、`kxed::PluginSet`、`kxed::Supervised`、`kxed::AddrFile` | `kxed::app::Running` 等 |
| `kxed::ConfigLoader`、`ConfigRepository`、`ConfigSection`、`ConfigSources`、`ConfigError`、`EnvironmentSource`、`Secret`、`SecretString`、`ExposeSecret`、`config_schema_error`、`ConfigReport`、`DeclaredIdentity`、`IdentityKind` | `kxed::config::ConfigLoader` 等；后两个的现名见 [declared-names-report](#declared-names-report)，`EnvironmentSource` 的现名见 [core-method-names](#core-method-names) |
| `kxed::Router`、`kxed::StatusCode`、`kxed::RequestContext`、`kxed::HttpDrainSignal`、`kxed::sse`、`kxed::extract` | `kxed::http::Router`、`kxed::http::StatusCode`、`kxed::http::RequestContext`、`kxed::http::HttpDrainSignal`、`kxed::http::sse`、`kxed::http::extract` |
| `kxed::AxumRouter` | `kxed::axum::Router` |
| `kxed::Bytes`、`kxed::BytesMut` | `kxed::bytes::Bytes`、`kxed::bytes::BytesMut` |
| `kxed::Ws`、`WsExt`、`WsFrame`、`WsRoutes`、`ConnectionSink`、`Tcp`、`TcpService`、`Udp`、`UdpService`、`Uid`、`kxed::codec` | `kxed::net::Ws` 等，`kxed::net::codec` |
| `kxed::Identity`、`IdentityError`、`IdentitySet`、`IdentitySetError`、`Guard`、`GuardName`、`GuardNameError`、`Authenticated` | `kxed::identity::Identity` 等 |
| `kxed::FailureClass`、`CallRetry`、`Retried`、`Reject`、`app_err_of` | `kxed::error::FailureClass` 等；`app_err_of` 的现名见 [error-mapping-direction](#error-mapping-direction) |
| `kxed::DispatchError` | `kxed::dispatch::DispatchError` |
| `kxed::AppCtxPush`、`AppCtxPresence`、`PushError`、`BroadcastError`、`TopicMembers`、`TopicMembersError` | `kxed::presence::AppCtxPush` 等 |
| 根路径的框架上限常量 `kxed::MAX_*`、`kxed::MIN_*`（如 `MAX_HTTP_BODY_LIMIT`、`MAX_TOPIC_MEMBERS`、`MAX_CONCURRENT_TOPIC_MEMBER_QUERIES`），以及 `kxed::task::MAX_CRON_NAME_BYTES`、`MAX_CRON_OCCURRENCE_PAGE`、`MAX_CRON_SCHEDULE_PAGE` | `kxed::limits::MAX_HTTP_BODY_LIMIT` 等 |
| `kxed::task_storage` | `kxed::task::storage` |
| `kxed::task::task`、`kxed::event::{event, on}`、`kxed::resident::{resident, handles}` | 根路径宏 `kxed::task`、`kxed::event`、`kxed::on`、`kxed::resident`、`kxed::handles`，或 prelude |
| `kxed::config_section!` | `#[derive(ConfigSection)]`，见 [config-section-derive](#config-section-derive) |
| `kxed::RuntimeConfig`、`kxed::config_check_requested`、`kxed::CONFIG_CHECK_VARIABLE` | 删除，见 [app-entry](#app-entry) |
| `kxed::TaskOptions`、`kxed::RetryableFailure` | 删除，见 [task-submit](#task-submit) 与 [failure-classes](#failure-classes) |
| `TaskPlugin`、`TaskSettings`、`QueueSettings`、`TaskSettingRule`、`TaskSettingsError`、`TaskServiceError`、`Tasks`、`TaskRegistrationError`、`TaskRegistryError`、`TaskFuture`、`EventPlugin`、`EventCapability`、`EncodedEvent`、`ResidentPlugin`、`ResidentCapability`、`ResidentRegistrationError`、`ResidentSettings`、`ResidentSettingBound`、`ResidentSettingRule`、`ResidentSettingsError`、`ResidentCallRetry` | 移出 facade；自定义 assembly 直接依赖 `kxed-task`、`kxed-event`、`kxed-resident`；`TaskRegistrationError` 现名见 [task-registration-names](#task-registration-names) |
| `TaskDeclaration`、`EventJsonError`、`ResidentMessage`，以及宏展开用的 `key_of`、`event_json_result`、`EventCodecReg`、`ResidentDecl`、`DEFAULT_TASK_INPUT_BYTES`、`DEFAULT_TASK_RESULT_BYTES`、`__serde` 等隐藏项 | 只在 `kxed::__private`，宏展开使用，没有稳定承诺，应用不直接引用；公开的上限常量从 `kxed::limits` 取；`EventCodecReg` 的现名见 [event-fanout-names](#event-fanout-names)，`TaskDeclaration`、`ResidentDecl` 的现名见 [task-resident-names](#task-resident-names) |

prelude 移出 `Running`、`Router`、`Identity`、`Reject`、`PushError`、`BroadcastError`、`EmitDurableError`、`Event`、`ResidentCallError`、`ResidentRef`、`ResidentId`、`MapCtx`、`ReduceCtx`、`MapTask`、`MapReduceTask`、`ChildKey`、`ChildOutcomeOf`、`Tcp`、`TcpService`、`Udp`、`UdpService`、`Uid`、`RuntimeConfig`、`TaskOptions` 与 `TaskOutcome`；`WsExt` 改为匿名引入，新增匿名引入 `AppCtxAccess`（见 [context-access](#context-access)）与 derive `ConfigSection`。`StatusCode`、`Bytes`、`CronSchedule`、`CronMisfire`、`CronOverlap`、`DispatchError` 仍在 prelude。

```rust
// 改前
use kxed::{TaskService, TaskId, Reject, AxumRouter, ConfigRepository, SecretString};
use kxed::codec::LinesCodec;
use kxed::sse::Event;

// 改后
use kxed::task::{TaskService, TaskId};
use kxed::error::Reject;
use kxed::config::{ConfigRepository, SecretString};
use kxed::net::codec::LinesCodec;
use kxed::http::sse::Event;
fn routes() -> kxed::axum::Router { kxed::axum::Router::new() }
```

```bash
rg -n -U --pcre2 'kxed::(?!App\b|AppCtx\b|AppErr\b|Result\b|CallFailure\b)[A-Z]|kxed::\{[^}]*\}' -g '*.rs'
rg -n 'kxed::(sse|extract|codec|config_section|task_storage|key_of|event_json_result|__serde|task::task|event::(event|on)|resident::(resident|handles))\b|HandlesRegistered' -g '*.rs'
```

迁移：按上表给每个名字加模块前缀；编译报 cannot find type 时按名字查这张表。只用 prelude 写 handler、Task、Resident 与 WebSocket 的代码不用改。

## context-access

引入提交：`cc558102`（2026-10-09）、`2ccdc131`（2026-10-09）、`02bf09fa`（2026-10-09）、`afec546e`（2026-10-09）

所有带 `AppCtx` 的上下文改由同一个扩展 trait `kxed::app::AppCtxAccess`（kxed-core 的 `kxed_core::AppCtxAccess`）提供 `app()`、`state`、`require_state` 与 `config`，它对所有 `AsRef<AppCtx>` 类型统一实现，prelude 以 `as _` 引入。`AppCtx`、`Ws`、`Tcp`、`Udp`、`TaskCtx`、`MapCtx`、`ReduceCtx`、`ResidentCtx` 与 `kxed::app::Running` 因此写法相同，`ctx.config::<C>()?` 在任何上下文上都能直接写。

| 删除 | 改由 |
|---|---|
| `Ws`、`Tcp`、`Udp`、`TaskCtx`、`MapCtx`、`ReduceCtx`、`ResidentCtx` 的固有 `app()` | trait 的 `app()` |
| `TaskCtx`、`MapCtx`、`ReduceCtx`、`ResidentCtx` 的固有 `state`、`require_state` | trait 方法 |
| `Running` 的固有 `app`、`state`、`config` | `Running` 实现 `AsRef<AppCtx>`，trait 提供这三个方法与 `require_state` |

`AppCtx` 自己的 `state`、`require_state`、`config` 保留，只依赖 kxed-core 的 plugin 拿着 `AppCtx` 不用 import。gRPC service 取上下文改用新增的 `kxed::grpc::ctx(&request)?`，失败已是 `tonic::Status`。

```bash
rg -n '\.app\(\)\.(state|require_state|config)|AppCtx::from_extensions' -g '*.rs'
```

迁移：`ctx.app().config::<C>()?` 改写成 `ctx.config::<C>()?`；gRPC 里的 `AppCtx::from_extensions(request.extensions()).map_err(kxed::grpc::status)?` 改成 `kxed::grpc::ctx(&request)?`；只依赖 kxed-core、在 `Ws` 等上下文上调用这些方法的 plugin 加 `use kxed_core::AppCtxAccess as _;`。用 prelude 的应用不用改。

## failure-classes

引入提交：`53f9a027`（2026-10-03）、`de53490d`（2026-10-05）、`62fc073e`（2026-10-08）、`cf8d57fc`（2026-10-08）、`f44105c8`（2026-10-08）、`c558e69b`（2026-10-08）、`71e617b4`（2026-10-09）、`7bda5753`（2026-10-09）、`cc558102`（2026-10-09）、`380afd75`（2026-10-09）、`2ccdc131`（2026-10-09）、`977d90d9`（2026-10-09）、`02bf09fa`（2026-10-09）、`fb846569`（2026-10-09）、`850f16f5`（2026-10-09）、`37f43dc6`（2026-10-09）、`afec546e`（2026-10-09）

失败分类只剩一个入口 `CallFailure::class()`，每个重试消费方（`CallRetry`、Task 的 `RetryPolicy`、`#[on(E, durable)]` 投递与 Fly `resource_error_of`，现名见 [into-error-mappings](#into-error-mappings)）都按 `FailureClass::can_retry(idempotent)` 判定：`NotExecuted` 总是可重试，`Indeterminate` 只在幂等时重试，`Settled` 不重试。

| 删除 | 改用 |
|---|---|
| `CallFailure::retry_class`、doc(hidden) 的 `kxed_core::retry_class` 与 trait `DurableError`，含 derive 生成的实现与各错误类型的覆写 | `class()`；包装另一个 `CallFailure` 的变体委托内层的 `class()` |
| `CallFailure::is_retryable`、`Reject::is_retryable` | `class() == FailureClass::NotExecuted` 或 `class().can_retry(false)` |
| `AppErr::recorded_class` | `class()` |
| `RetryableFailure`（含 `AT_LEAST_ONCE`）、`RetryPolicy::with_retryable_failures`、`TaskOptionsError::TooManyRetryableFailures`、`EmptyRetryableFailures` | `RetryPolicy::idempotent()` |
| `NormalTask::should_retry`（更早的名字是 `NormalTask::is_retryable`） | 错误类型的 `class()`；没有实现 `CallFailure` 的错误按 `Indeterminate` 处理 |
| `CallRetry::idempotent(bool)` | `CallRetry::idempotent()`，不带参数 |

新增 `FailureClass::can_retry(idempotent)` 与 `FailureClass::of_status(status)`（503 为 `NotExecuted`，其余 5xx 为 `Indeterminate`，4xx 为 `Settled`）。`CallFailure::may_have_executed()` 的缺省实现改为 `class() == Indeterminate`，只有已执行的 `Settled` 业务错误需要覆写。

`RetryPolicy` 只有两档：`none()`、`fixed(..)`、`exponential(..)` 只重试确定没执行的 attempt，原来缺省还重试业务错误与单次超时；在它们后面加 `.idempotent()` 再重试结果未知的 attempt（panic、单次超时、`Indeterminate` 的业务错误）。`RetryPolicy::at_least_once()` 等于 `exponential(10, 500ms).idempotent()`，与 `#[on(E, durable)]` 投递同一策略。`fixed`、`exponential` 与 `with_attempt_timeout` 直接返回 `RetryPolicy`，越界的次数、退避与单次时限在提交 `.await` 时以 `TaskSubmitError::InvalidOptions` 报出。

分类结论有变化的错误：

| 错误 | 原分类 | 现分类 |
|---|---|---|
| 没有记录分类的 `AppErr` 5xx（`AppErr::internal`、io 错误、`ConfigError`，503 除外） | `Settled`，`may_have_executed()` 为 false | `Indeterminate`，`may_have_executed()` 为 true；HTTP 状态不变 |
| `TaskFailure::Panic` | `Settled` | `Indeterminate`；HTTP 仍是 500 `task_panicked`（后来改为 `task_panic`，见 [task-error-codes](#task-error-codes)） |
| 未归类的库错误 500 `database_error`（现名见 [error-code-names](#error-code-names)） | `Settled` | `Indeterminate` |
| gRPC 映射 `AppErr::internal` | `Internal` | `Unknown`（`Indeterminate` 都映射为 `Unknown`） |
| `SearchError` 的 `InvalidRequest` 与 `Engine`、`ObjectStoreError` 除不可用与未找到以外的错误、`SessionError` 的编解码错误（`session_invalid`）、`PasswordVerifyError::HashRejected`、Task 的 `task_internal` | 转成 `AppErr` 后按 5xx 处理 | 转成 `AppErr` 时记录 `Settled`，durable 订阅与 Task 第一次失败就结算，Fly `resource_error_of` 显示 `Failed` |
| Task 或 durable 订阅返回 4xx `AppErr` 或 `#[derive(CallFailure)]` 的 `Settled` 变体 | 重试到 `RetryExhausted` | 首次即结算为 `TaskFailure::Business(E)` 或进死信 |

行为后果：确定性的 500 在 `CallRetry::idempotent()`、`at_least_once` Task 与 durable 订阅下会重试到次数用尽再结算；按 `may_have_executed() == false` 认定「肯定没执行」再重发非幂等副作用的代码，对这类 500 不再重发。

```bash
rg -n 'retry_class|is_retryable|recorded_class|RetryableFailure|with_retryable_failures|should_retry|DurableError|idempotent\((true|false)\)|RetryableFailures|may_have_executed' -g '*.rs'
rg -nU 'RetryPolicy::(fixed|exponential)\([^;]*?\)\?|with_attempt_timeout\([^;]*?\)\?' -g '*.rs'
```

迁移：按上表替换；确定性失败不想被重试时，给错误枚举的变体标 `Settled` 或返回 4xx，确实要重试的错误映射成 503（`NotExecuted`）；按 gRPC `Internal` 统计的监控改看 `Unknown`；`RetryPolicy` 构造后面的 `?` 删掉。

## payload-codec

引入提交：`cc558102`（2026-10-09）、`380afd75`（2026-10-09）、`2ccdc131`（2026-10-09）、`977d90d9`（2026-10-09）、`02bf09fa`（2026-10-09）、`a95cb47d`（2026-10-09）、`afec546e`（2026-10-09）

业务载荷由 postcard 改为 CBOR（ciborium）：Task 的输入与结果、Event payload、Resident 消息与回复、`#[dispatch]` 的参数与返回值。CBOR 保留字段名，兼容性只看 serde 规则，不再靠人工抬升版本号。框架信封与 Fabric 控制帧仍用 postcard。

| 改动 | 新旧进程能否互通 |
|---|---|
| 加字段并写 `#[serde(default)]` | 能 |
| 删字段 | 能，旧字段被忽略 |
| 改字段类型、加枚举变体后发送新变体 | 解码失败，不会错位解码 |

- `#[task]`、`#[event]`、`#[resident]`、`#[dispatch]` 删除 `version` 参数，写了编译失败并给出改法。
- `Event` trait 只剩 `NAME`，删除 `IDENTITY`、`KIND`、`VERSION`；`Resident` 的 `NAMESPACE` 改名 `NAME` 并删除 `VERSION`；`TaskSpec::VERSION` 有缺省值 1，宏不再生成它。
- Task 远端执行或领取记录时输入解码失败，handler 没有运行，按 `NotExecuted` 判定重试；结果编码失败结算为 `TaskFailure::Codec`。
- Fabric `HELLO_VERSION` 由 10 升到 11，新旧版本进程在握手处互相拒绝，N>1 升级要整批替换。
- 声明形状指纹只做诊断：两端形状不同时不再拒绝选路与远端执行，gauge `kxed_fabric_wire_shape_mismatch_peers` 保留。
- 预检报告 `identity:` 段的行去掉 ` v<n>`，`kxed::config::DeclaredIdentity` 删除 `version` 字段（现名见 [declared-names-report](#declared-names-report)）。
- CBOR 带字段名，同样的数据编码后更大，接近上限的载荷更早得到 413。
- 普通 `Vec<u8>` 字段在 CBOR 里是整数序列，大于等于 24 的字节各占 2 字节；二进制字段改写 `Bytes`（prelude 已导出）或加 `#[serde(with = "serde_bytes")]`，按字节串 1:1 编码，见 [SPEC 第 7.10 节](SPEC.md#710-载荷编码与兼容)。

删除的指标与快照字段：

```text
kxed_event_version_mismatch_total{identity}   -> 删除，Event 不再按版本丢帧
kxed_fabric_wire_shape_mismatch_total         -> 删除，形状不同不再拒收
EventMetricsSnapshot::version_mismatch_total  -> 删除
```

```bash
rg -n 'version\s*=|const (VERSION|IDENTITY|KIND|NAMESPACE)\b|version_mismatch|DeclaredIdentity' -g '*.rs'
rg -n 'kxed_event_version_mismatch_total|kxed_fabric_wire_shape_mismatch_total' -g '*.yaml' -g '*.yml' -g '*.json'
```

迁移：删掉声明里的 `version`；加字段时写 `#[serde(default)]`；告警与看板删掉两条已删除的指标；接近 60 KiB 的载荷把大字段放进对象存储或数据库。已有 Task 存储的处理见 [dev-storage-rebuild](#dev-storage-rebuild)。

## declaration-names

引入提交：`cdd457ce`（2026-10-09）、`380afd75`（2026-10-09）、`2ccdc131`（2026-10-09）、`977d90d9`（2026-10-09）、`02bf09fa`（2026-10-09）、`afec546e`（2026-10-09）

所有声明的跨进程名字统一用参数 `name`，缺省取类型名或函数名，不带 crate 与 module 前缀。

| 声明 | 旧参数 | 旧缺省 | 新参数与缺省 |
|---|---|---|---|
| `#[task]` | `identity` | `<crate 名>::Type` | `name`，缺省类型名 |
| `#[event]` | `identity`，WebSocket 信封另用 `name` | `<crate 名>::Type` | `name`，同时是跨进程名字与 WebSocket 信封的 kind，缺省类型名 |
| `#[dispatch]` | `identity` | `<crate 名>::fn` | `name`，缺省函数名 |
| `#[resident]` | `namespace` | 类型名 | `name`，缺省不变 |
| `#[handles]` | `message` | 消息类型名最后一段 | `name`，缺省不变 |
| `#[on(E, durable)]` | `identity` | `<crate 名>::fn` | `name`，缺省函数名 |

- 写旧参数名编译失败，错误写明改成 `name`。`#[task]` 与 `#[on(E, durable)]` 的 `aliases` 保留。
- 64 位 key 由名字派生，名字变了 key 也变，Task、dispatch、Resident 与 durable 投递的 wire key 都随之变化。
- durable 投递的幂等键与 `TaskCtx::delivery_key()` 由事件 id 与订阅者名字派生，订阅者名字变了键也变：升级窗口内用同一 `.key(..)` 重发会再接纳一条记录，下游按投递键去重在升级前后失效一次；依赖这两种去重的订阅者升级前写 `name = "<旧名字>"`，旧投递记录按 `aliases` 接回。
- 同一 binary 内名字重复时启动失败，错误写出两处声明的路径；不同 crate 的同名类型以前靠 crate 前缀区分，现在会撞名。
- 预检报告 `identity:` 段与指标的 `identity` 标签值随名字变化，例如 `billing::ChargeCard` 变为 `ChargeCard`；报告段的现名见 [declared-names-report](#declared-names-report)。
- 框架内部声明带 `kxed.` 前缀，不与应用撞名。

```bash
rg -n '#\[(kxed::)?(task|event|dispatch|resident|handles|on)\([^)]*(identity|namespace|message)\s*=' -g '*.rs'
rg -n 'identity=' -g '*.yaml' -g '*.yml' -g '*.json'
```

迁移：把 `identity`、`namespace`、`message` 改写成 `name`；撞名时给其中一个写 `name = ".."`；按 `identity` 标签值过滤的告警与看板换成新名字。

## task-impl-block

引入提交：`380afd75`（2026-10-09）、`2ccdc131`（2026-10-09）

`#[task]` 由写在 struct 上改为写在 `impl NormalTask for T`、`impl MapTask for T` 或 `impl MapReduceTask for T` 块上。mode 取自 trait 名，output 与 error 取自 `run`、`map`、`reduce` 返回的 `Result`，child 取自 `type Child`；`mode`、`output`、`error`、`child` 四个参数删除，写了编译失败。struct 自己写 `#[derive(Serialize, Deserialize)]`。`#[task(retry = "at_least_once")]` 的错误类型没有实现 `CallFailure` 时，编译错误里的守卫名是 `RetryNeedsCallFailure`。

```rust
// 改前
#[task(output = u32)]
pub(crate) struct WordCount { text: String }

impl NormalTask for WordCount {
    async fn run(self, _: &TaskCtx) -> Result<u32, AppErr> { Ok(self.text.split_whitespace().count() as u32) }
}

// 改后
#[derive(Serialize, Deserialize)]
pub(crate) struct WordCount { text: String }

#[task]
impl NormalTask for WordCount {
    async fn run(self, _: &TaskCtx) -> Result<u32, AppErr> { Ok(self.text.split_whitespace().count() as u32) }
}
```

```bash
rg -n '#\[(kxed::)?task' -g '*.rs'
```

迁移：把 `#[task(..)]` 从 struct 移到 impl 块上，删掉 `mode`、`output`、`error`、`child`，给 struct 加 serde derive。

## task-submit

引入提交：`3a3be0c5`（2026-10-09）、`2ccdc131`（2026-10-09）、`3aab045e`（2026-10-09）、`afec546e`（2026-10-09）、`96716a22`（2026-10-09）、`230f70d5`（2026-10-10）

提交改为一个 builder：`ctx.submit(task)` 返回 `kxed::task::Submit`，链式设置后 `.await` 才接纳。`TaskOptions` 退出公开面，prelude 与 `kxed::task` 都不再导出；`TaskOptionsError` 保留，经 `TaskSubmitError::InvalidOptions` 返回。

| 改前 | 改后 |
|---|---|
| `ctx.submit(task, TaskOptions::default()).await?` | `ctx.submit(task).await?` |
| `ctx.submit_at(task, at, options)`、`ctx.submit_after(task, delay, options)` | `ctx.submit(task).at(at)`、`ctx.submit(task).after(delay)` |
| `ctx.submit_in(&txn, task, trigger, options)` | `ctx.submit(task).within(&txn)`，只收 `&sea_orm::DatabaseTransaction`，传连接池或普通连接编译失败 |
| `TaskOptions::default().with_idempotency_key(IdempotencyKey::new(k)?)` | `.key(k)`，键的合法性在 `.await` 时判定，非法时为 400 `task_invalid_idempotency_key` |
| `with_retry`、`with_timeout`、`with_deadline`、`with_priority`、`with_affinity`、`with_cancellation`、`with_max_result` | `.retry`、`.timeout`、`.deadline`、`.priority`、`.affinity`、`.cancellation`、`.max_result` |
| `TaskOptions::new(n)?` | 省略，结果上限缺省跟随 `#[task(max_result)]`；要收得更紧时写 `.max_result(n)`，低于 64 或高于声明值在 `.await` 时报 `TaskSubmitError::InvalidOptions` |
| `TaskService::submit(task, options)`、`submit_at`、`submit_after`、`submit_in` | `TaskService::submit(task)` 返回同一个 builder |

Cron 登记同样去掉 options，计划放在 Task 前面，接受 `&str`、`String` 或 `CronSchedule`（`kxed::task::IntoCronSchedule`），解析错误在预检与 `start` 报出同一条：

| 改前 | 改后 |
|---|---|
| `App::cron(task, CronSchedule::parse(s)?, options)` | `App::cron(s, task)` |
| `App::cron_named(name, task, schedule, options)` | `App::cron_named(name, schedule, task)` |
| `ctx.schedule_cron(task, schedule, options)`、`ctx.declare_cron(name, task, schedule, options)` | `ctx.schedule_cron(schedule, task)`、`ctx.declare_cron(name, schedule, task)` |
| `TaskService::schedule_cron`、`declare_cron`、`declare_app_cron` 的 `(task, schedule, options)` 参数 | `(schedule, task)`，`declare_app_cron` 末尾仍是 `generation` |

Cron occurrence 的优先级、重试与上限都取 `#[task]` 声明。

`Submit` 本身实现 `Future`，与 `Emit` 一致：`let _ = ctx.submit(t);` 不提交 Task，现在被 clippy 的 `let_underscore_future` 指出，运行时丢弃从未 `.await` 的 `Submit` 写一条带 Task 名的 warn。改为 `let _ = ctx.submit(t).await;`，或处理返回的 `Result`。`.into_future()` 仍可调用，返回 `Submit` 本身。

```bash
rg -n 'TaskOptions|submit_(at|after|in)\b|\.submit\([^)]*,|\.cron(_named)?\(|(schedule|declare)_cron\(' -g '*.rs'
rg -n 'let _ = .*\.submit\(' -g '*.rs'
```

迁移：按上表改写；要设策略的 Cron 把 `CronSchedule::parse(..)?.with_misfire(..)` 作为计划传入；`let _ = ` 接住的提交补 `.await`。

## task-output

引入提交：`2ccdc131`（2026-10-09）

`TaskHandle::result()` 改名 `outcome()`，返回完整终态 `TaskResult<T>`。新增 `TaskHandle::output()`，返回 `Result<T::Output, TaskOutputError<T::Error>>`，handler 里一行取结果：`ctx.submit(task).await?.output().await?`。`TaskOutputError` 转成 `AppErr` 的规则：

| `TaskOutputError` | 转成的 `AppErr` |
|---|---|
| `Business(e)`（含 Map、Reduce 阶段与重试用尽的最后一次错误） | `e.into()` |
| `Cancelled` | 409 `task_cancelled` |
| `DeadlineExceeded` | 504 `task_deadline_exceeded` |
| `Lost` | 502 `task_lost` |
| `Failed(TaskFailure)`、`Read(ResultReadError)` | 沿用两者已有的映射 |

```bash
rg -n '\.result\(\)|TaskOutcome::' -g '*.rs'
```

迁移：只要输出的地方把 `result()` 加 `match` 换成 `output().await?`；需要区分每种终态的地方把 `result()` 改名 `outcome()`。

## config-section-derive

引入提交：`cc558102`（2026-10-09）、`380afd75`（2026-10-09）、`afec546e`（2026-10-09）、`96716a22`（2026-10-09）、`b03ebd8e`（2026-10-10）

应用与 plugin 的配置段改用 `#[derive(Deserialize, ConfigSection)]`，手写 `impl ConfigSection` 加 `kxed::config_section!(..)` 登记的写法删除；`config_section!` 改为 `#[doc(hidden)]`，derive 的展开调用它，另一个 crate 给同一 section 类型追加 owner 时也直接写它，见 [config-section-owners](#config-section-owners)。derive 同时由 kxed-core 再导出，只依赖 kxed-core 的 plugin 也能用。

| 属性 | 写在 | 含义 |
|---|---|---|
| `#[config(namespace = "..")]` | struct | 缺省取类型名去掉 `Config` 后缀的 snake_case，`ChatConfig` 为 `chat` |
| `#[config(check = path)]` | struct | `fn(&T) -> Result<(), E>`，`E` 实现 `Display`（`String`、`&str`、`AppErr` 都可以），错误文案经 `ConfigError::section` 报出；返回值不是 `Result` 时编译失败，首行写出要求的签名；`E` 不实现 `Display` 时编译失败，首行报 `E` 缺 `Display` |
| `#[config(owners = [PluginType])]` | struct | 读取这一段的 plugin，可列多个；原写法 `owner = P` 见 [config-section-owners](#config-section-owners) |
| `#[config(cluster_consistent = ["key"])]` | struct | 集群内必须一致的键 |
| `#[config(default = value)]` | 字段 | 缺省值，按字段类型编译期检查；没写的字段为必填 |

字段名就是键名，`#[serde(rename_all)]` 编译失败，单个字段用 `#[serde(rename = "..")]`。新增 `ConfigError::section(namespace, message)`。

认领与检查规则改为一条：编入 binary 的 section 都认领自己的 namespace。没有 owner 的应用 section 在预检与 `start` 里总是读取校验，缺必填项在启动前失败，错误写出点分键、`config/<namespace>.toml` 与 `KXED__` 环境变量名；原来没有配置值的 section 不检查，`run()` 之前没读过的 section 也不算认领。plugin section 只在 owner 已注册时读取；owner 没注册、应用也没声明自用的 section 让预检与启动以 `ConfigError::UnregisteredOwners` 失败，见 [config-check](#config-check)。拼错的 namespace 仍按 `config.strict` 失败。

```rust
#[derive(Deserialize, ConfigSection)]
#[config(check = check_chat)]
pub(crate) struct ChatConfig {
    #[config(default = 256)]
    pub(crate) max_text_bytes: usize,
}

fn check_chat(config: &ChatConfig) -> Result<(), String> {
    (1..=4096).contains(&config.max_text_bytes).then_some(()).ok_or_else(|| "max_text_bytes must be in 1..=4096".to_owned())
}
```

```bash
rg -n 'impl\s+(kxed::)?(config::)?ConfigSection\s+for|config_section!' -g '*.rs'
```

迁移：把手写实现与 `config_section!` 换成 derive，`defaults()` 里的值搬到字段的 `#[config(default = ..)]`，plugin 加 `#[config(owners = [P])]`；原来靠「没配置就不检查」启动的应用，给必填字段补缺省值或补配置。

## app-entry

引入提交：`380afd75`（2026-10-09）、`afec546e`（2026-10-09）

启动 App 的进程只有一种入口：`#[kxed::main] async fn main() -> kxed::Result<()>`。它自建多线程 Tokio runtime，停机后 runtime 至多再等 2 秒（见 [runtime-shutdown-grace](#runtime-shutdown-grace)），卡住的 `spawn_blocking` 与 `tokio::fs` 不会让进程挂住。`#[kxed::tokio::main]` 保留给不启动 App 的进程。

| 删除 | 改用 |
|---|---|
| `App::run_blocking()` 与同步 `fn main` | `#[kxed::main]` 加 `run().await` |
| `kxed::RuntimeConfig`（含 `load`、`from_repository`、`section`）、`App::runtime_config` | `App::new().config(ConfigLoader::new().root(..))` 指定配置来源；读应用配置用下面的 `provide_with` |
| `App::exit_on_config_error`、`kxed::config_check_requested`、`kxed::CONFIG_CHECK_VARIABLE` | 不再需要在 `run()` 之前读配置：`App::provide_with(\|config\| Ok(config.config::<C>()?.build()))` 在预检与 `start` 里各执行一次，错误报在预检报告里 |

`provide_with` 的闭包同步执行、不做 I/O；要连库的依赖放进 `App::plugins_with`。`App::config` 重复调用时 `start` 失败。

```rust
#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .provide_with(|config| Ok(config.config::<MailConfig>()?.mailer()))
        .run()
        .await
}
```

```bash
rg -n 'run_blocking|runtime_config|RuntimeConfig|exit_on_config_error|config_check_requested|CONFIG_CHECK_VARIABLE|kxed::tokio::main' -g '*.rs'
```

迁移：`main` 改成上面的形状；`main` 里预读配置再塞给闭包的代码改为 `provide_with`；换配置根的代码改为 `App::config`。

## database-errors

引入提交：`cc558102`（2026-10-09）、`fb846569`（2026-10-09）、`afec546e`（2026-10-09）

删除 `kxed_plugin_seaorm::DbError`、`DbResultExt` 与 `.db()`（facade `kxed::plugins::seaorm::DbError`、`DbResultExt`）。facade 的 `seaorm-postgres`、`seaorm-mysql`、`seaorm-sqlite` 打开 kxed-core 的 `sea-orm` feature，由它实现 `From<sea_orm::DbErr> for AppErr`，handler 对 SeaORM 结果直接 `?`。`ErrorCause` 仍由 `kxed_plugin_seaorm::ErrorCause` 导出。

| 库错误 | HTTP 与 code | 分类 |
|---|---|---|
| 拿不到连接、锁或资源繁忙 | 503 `database_unavailable`、`database_busy` | `NotExecuted` |
| 执行期断连 | 504 `database_connection_lost` | `Indeterminate` |
| 唯一与外键冲突 | 409 `database_duplicate`、`database_foreign_key` | `Settled` |
| 记录缺失 | 404 `not_found`（与 `AppErr::not_found()` 相同，见 [app-err-not-found](#app-err-not-found)） | `Settled` |
| 其余 | 500 `database_error`（现名见 [error-code-names](#error-code-names)），响应体固定为 `internal error` | `Indeterminate`（原为 `Settled`） |

```bash
rg -n '\.db\(\)|DbError|DbResultExt' -g '*.rs'
```

迁移：删掉 `.db()` 与 `DbResultExt` 的 import，直接写 `?`；只依赖 kxed-core 的 plugin 打开 `kxed-core` 的 `sea-orm` feature。

本节的 `database_duplicate`、`database_foreign_key` 后来改名，现行写法见 [error-code-domains](#error-code-domains)。

## session-handle

引入提交：`850f16f5`（2026-10-09）

`kxed_plugin_session::Session`（facade `kxed::plugins::session::Session`）由 `tower_sessions::Session` 的再导出改为包装类型：`get`、`insert`、`remove`、`save`、`cycle_id` 等方法直接返回 `SessionError`，`?` 即转成 `AppErr`。作为 extractor 时没有注册 `SessionPlugin` 返回 500 `state_missing`（现名见 [error-code-names](#error-code-names)）。`mark_authenticated`、`clear_authenticated`、`is_authenticated` 与 `cycle_id_keep_old` 的参数改为这个 `Session`。上游类型经 `Session::inner()` 取得，`From<tower_sessions::Session>` 构造包装。

```bash
rg -n 'map_err\(SessionError::from\)|tower_sessions::Session' -g '*.rs'
```

迁移：删掉 `.map_err(SessionError::from)`，直接 `?`；直接用 `tower_sessions::Session` 的签名改为 `kxed::plugins::session::Session`。

## event-on-default

引入提交：`380afd75`（2026-10-09）、`977d90d9`（2026-10-09）

`#[on(E)]` 的缺省由每个进程各执行一次改为只在 emit 所在进程执行一次（原来的 `once`），远端进程发出的 Event 不再投递给它。`once` 关键字删除，写了编译失败并提示删掉。原来的缺省行为改写为 `#[on(E, every_process)]`。`ForbiddenOrigin`（500 `task_forbidden_origin`）只作用于 `every_process` 订阅与由它里面 emit 触发的订阅，缺省订阅里可以提交 Task。

| 改前 | 改后 |
|---|---|
| `#[on(E)]`（每进程） | `#[on(E, every_process)]` |
| `#[on(E, once)]` | `#[on(E)]` |
| `#[on(E, durable)]` | 不变 |

```bash
rg -n '#\[(kxed::)?on\(' -g '*.rs'
```

迁移：逐处判断。每个进程都要执行的订阅（清本机缓存、推送给本进程持有的 WebSocket 连接）加 `every_process`；原来写 `once` 的删掉 `once`。这一项编译不会报错，漏改的每进程订阅会静默变成只执行一次。

本节的 `task_forbidden_origin` 后来改名，现行写法见 [error-code-domains](#error-code-domains)。

## durable-emit

引入提交：`da6d8008`（2026-10-07）、`977d90d9`（2026-10-09）、`afec546e`（2026-10-09）

已并入 [events](#events)，持久发布的写法按该节改。

## resident-ref

引入提交：`02bf09fa`（2026-10-09）

`ctx.resident::<R>(id)` 的参数由 `ResidentId` 改为 `impl Into<String>`，返回 `ResidentRef<R>`，不再是 `Result`。id 不合法时在 `call`、`notify` 返回新变体 `ResidentCallError::InvalidId`（400 `resident_invalid_id`，`Settled`），没有安装 `ResidentPlugin` 时返回 `Closed`。`ResidentId::new` 保留，用于提前校验。

```rust
// 改前
let room = ctx.resident::<ChatRoom>(ResidentId::new(id)?)?;
room.call(Say(text)).await?

// 改后
ctx.resident::<ChatRoom>(id).call(Say(text)).await?
```

```bash
rg -n 'resident::<[^>]+>\(|ResidentId::new' -g '*.rs'
```

迁移：去掉两处 `?` 与 `ResidentId::new` 包装，删掉为此写的取引用辅助函数。

## payload-limits-default

引入提交：`380afd75`（2026-10-09）、`2ccdc131`（2026-10-09）

声明不写上限时，缺省值由 16 KiB 改为各自的协议上限：`#[task]` 的 `max_input`、`max_result` 取 `kxed::limits::MAX_TASK_INPUT_BYTES`、`MAX_TASK_RESULT_BYTES`（`DEFAULT_TASK_INPUT_BYTES`、`DEFAULT_TASK_RESULT_BYTES` 等于它们），`#[resident]` 的 `max_call`、`max_reply` 取 Resident 消息协议上限 65024 bytes。声明的值只用来收紧。原来超过 16 KiB 被拒绝的载荷现在会被接纳。

```bash
rg -n 'max_(input|result|call|reply)\s*=' -g '*.rs'
```

迁移：删掉只为放宽上限写的参数；依赖 16 KiB 拒绝大载荷的声明显式写 `max_input = 16384` 等值。

## task-queues-default

引入提交：`2ccdc131`（2026-10-09）、`3aab045e`（2026-10-09）、`afec546e`（2026-10-09）

`#[task(queue = "reports")]` 声明的队列不再要求在 `tasks.queues` 里配置，原来缺配置时启动失败。声明过的队列自动存在，并发取新键 `tasks.queues.default_concurrency`（`KXED__TASKS__QUEUES__DEFAULT_CONCURRENCY`），未设时取 `tasks.concurrency`；`tasks.queues.<name>.concurrency` 仍可单独设。配置了却没有任何声明的队列名仍在启动前失败。`default_concurrency` 成为保留键，不能再作队列名。

```bash
rg -n 'queues' -g '*.toml' -g '*.yaml' -g '*.env'
```

迁移：删掉只为让队列存在而写的配置与 loader 包装；所有声明队列共用的并发写进 `tasks.queues.default_concurrency`。

## retry-idempotency

引入提交：`2ccdc131`（2026-10-09）、`afec546e`（2026-10-09）

`RetryPolicy` 选了重试结果未知的 attempt（`.idempotent()` 或 `#[task(retry = "at_least_once")]`）且 `max_attempts > 1` 时，提交不再要求带幂等键，删除 `TaskOptionsError::RetryRequiresIdempotency`。handler 用新增的 `TaskCtx::delivery_key()` 对外部副作用去重：同一条记录的每次 attempt 返回同一个值，提交带了 `.key(..)` 时就是这个键，否则由 TaskId 派生。`.key(..)` 只在客户端可能重发同一请求时需要。

```bash
rg -n 'RetryRequiresIdempotency|with_idempotency_key|idempotency_key\(\)' -g '*.rs'
```

迁移：删掉只为满足这条校验写的幂等键；对外部系统的写入（发信、扣款）用 `ctx.delivery_key()` 作去重键。

## auth-jwt-secret

引入提交：`850f16f5`（2026-10-09）、`a96069f9`（2026-10-09）

新增 `auth.jwt.secret`（base64 的单个 HS256 密钥，环境变量 `KXED__AUTH__JWT__SECRET`），`AuthPlugin::new()` 不需要其他代码。它与 `auth.jwt.keys` 二选一，同时设置时预检与启动失败；声明多个 `auth.jwt.issuers` 时不能用 `secret`。RS256 与密钥轮换继续用 `keys`。

参考部署随之改为 `auth.jwt.secret`：

```text
宿主机变量 KXED_ACCESS_JWT_KEY_BASE64         -> KXED_AUTH_JWT_SECRET
Compose secret 文件 secrets/access_jwt_key     -> secrets/jwt_secret
Compose 配置 secrets/access.toml               -> secrets/auth.toml，挂到 /etc/kxed/environments/production/auth.toml
EC2 unit 检查 environments/<env>/access.toml   -> environments/<env>/auth.toml
full-backend 与 mailer 的 access.jwt_key_base64 -> 删除，改配 auth.jwt.secret
```

```bash
rg -n 'ACCESS_JWT_KEY_BASE64|access_jwt_key|access\.toml|jwt_key_base64' -g '*.yaml' -g '*.yml' -g '*.env' -g '*.sh' -g '*.service' -g '*.toml'
```

迁移：单个 HS256 密钥改写到 `auth.jwt.secret`，删掉应用里为拼 `auth.jwt.keys` 写的配置段；按上面的对照表改部署变量与文件名。

## fly-resource-async

引入提交：`37f43dc6`（2026-10-09）、`850f16f5`（2026-10-09）

Fly `ResourceContract` 的 `access`、`find`、`create`、`update`、`delete`、`authorize_action`、`run_action` 与 `mount_form` 改为 `async fn`，删除 `ResourceFuture`；实现里去掉 `Box::pin(async move ..)` 与显式生命周期。Fly 打开 `seaorm-postgres`、`seaorm-mysql` 或 `seaorm-sqlite` 时 `ResourceError` 实现 `From<sea_orm::DbErr>`，service 里直接 `?`：约束冲突为 `Conflict`，记录缺失为 `NotFound`，确定没有执行为 `Failed`，其余为 `Unconfirmed`。`AuthSessionValidator::valid` 同样改为 `async fn`，不再返回 `AuthFuture`（后来改名 `is_valid`，见 [account-method-names](#account-method-names)）；`AuthFuture` 本身随 `AuthStore` 改为 `async fn` 删除，见 [auth-store-async](#auth-store-async)。

```bash
rg -n 'ResourceFuture|Box::pin\(async|fn valid' -g '*.rs'
```

迁移：把这些方法改写成 `async fn`；删掉手写的 `DbErr` 到 `ResourceError` 转换函数。

## dev-storage-rebuild

引入提交：`380afd75`（2026-10-09）、`2ccdc131`（2026-10-09）、`977d90d9`（2026-10-09）、`02bf09fa`（2026-10-09）

已有 Task 存储里的记录与新 binary 不兼容，原因有三处：业务载荷改用 CBOR（[payload-codec](#payload-codec)）；声明名字与由它派生的 64 位 key 变化（[declaration-names](#declaration-names)）；`RetryPolicy` 的持久化形状变化，Cron 计划 id 的派生域升级，同一计划得到新的 `CronScheduleId`。系统未发版，不提供迁移。

升级前先停掉全部旧进程，再按存储类型处理：

| `tasks.storage.url` | 处理 |
|---|---|
| 缺省的 SQLite 文件 `kxed-tasks.sqlite` | 删除文件，启动时重建 |
| PostgreSQL、MySQL、TiDB | 删除 Task 存储所在的库或 schema 后重建，或把 `tasks.storage.namespace` 换成新值 |
| Redis、Valkey | 清空 Task 用的库，或把 `tasks.storage.namespace` 换成新值 |

Session、认证与业务表不受影响。

```bash
rg -n 'kxed-tasks\.sqlite|tasks\.storage|TASKS__STORAGE' -g '*.toml' -g '*.yaml' -g '*.env'
```

迁移：按上表重建 Task 存储，再用新 binary 整批启动；`App::cron` 声明的计划在启动时按新 id 重新登记。

## task-name-fields

引入提交：`96716a22`（2026-10-09）、`947ad66a`（2026-10-10）、`72fac66c`（2026-10-10）

死信与积压统计里指声明名字的字段与声明参数 `name` 同名，不再叫 `identity`。Task 声明不再带版本号，公开类型里的 `version` 一并删除：`DeadLetter` 与 `TaskBacklog` 删除字段 `version`，`TaskService::backlog()` 只按声明 `name` 归并，同名的旧记录与新记录合成一行，task-queues 示例的 `/admin/tasks/dead` 与 `/admin/tasks/backlog` 输出不再带 `version`；`TaskLookupError::SchemaMismatch` 删除 `expected_version` 与 `actual_version`，报错文本改为 `Task record format mismatch: declaration <identity> cannot read the stored record of <identity> ...`，不再带 `@1`；`CronLookupError::SchemaMismatch` 的文本同样不再提声明版本。存储层记录格式仍保留一列恒为 1 的 `version`，见 [Task 存储合同](../capabilities/task/STORAGE.md)，应用代码不读写它。

| 旧写法 | 新写法 |
|---|---|
| `DeadLetterQuery { identity: Some(..), .. }` | `DeadLetterQuery { name: Some(..), .. }` |
| `letter.identity`（`DeadLetter`） | `letter.name` |
| `entry.identity`（`TaskBacklog`） | `entry.name` |
| `letter.version`（`DeadLetter`）、`entry.version`（`TaskBacklog`） | 删除；按 `name` 区分声明 |
| `TaskLookupError::SchemaMismatch { expected_version, actual_version, .. }` | 删除这两个字段，模式里改用 `..` |

```bash
rg -n 'DeadLetterQuery|TaskBacklog|dead_letters|backlog\(\)|SchemaMismatch' -g '*.rs'
rg -n '\.version\b' -g '*.rs'
rg -n '"version"' -g '*.json' -g '*.yaml' -g '*.sh'
```

迁移：按上表改字段名，删掉读 `version` 的代码；运维接口把它们原样序列化成 JSON 时，同步核对对外字段名；运维脚本与看板按 `name` 汇总，不再按 `(name, version)` 分组；按报错文本里的 `Task schema mismatch` 或 `@<版本>` 匹配的日志告警改为匹配 `Task record format mismatch` 与 identity。

## business-failure-class

引入提交：`57564e37`（2026-10-09）

包着业务错误的框架类型一律取业务错误自己的失败分类，从哪个入口读、`?` 前后都是同一个结论：

| 类型与变体 | 原来的 `class()` 与 `may_have_executed()` | 现在 |
|---|---|---|
| `TaskFailure` 的 `Business`、`Map`、`Reduce`、`RetryExhausted` | 固定 `Settled`，`may_have_executed()` 为 true | 取业务错误自己的值，与 `TaskOutputError::Business` 及 `?` 转出的 `AppErr` 一致 |
| `ResidentCallError::Business` | 固定 `Settled`，`may_have_executed()` 为 true | 取业务错误自己的值，与 `Activate` 及 `?` 转出的 `AppErr` 一致 |

`TaskFailure<E>` 只在 `E: CallFailure` 时实现 `CallFailure`，原来的约束是 `E: Error`。code（`task_business`、`resident_business` 等）不变。

业务 503 因此是 `NotExecuted`：对 `handle.outcome()` 里的 `TaskFailure` 或 `ResidentCallError::Business` 做 `CallRetry` 时会重发，与客户端拿到 503 后重发的结论相同。handler 已提交副作用之后返回的业务错误不要用 503；要表达「已执行、结局已定」时返回 4xx，或用 `#[derive(CallFailure)]` 声明 `Settled` 变体。

```bash
rg -n 'TaskFailure|ResidentCallError::Business|CallRetry|\.class\(\)|may_have_executed' -g '*.rs'
```

迁移：逐个核对按 `class()` 或 `may_have_executed()` 判断 `TaskFailure`、`ResidentCallError::Business` 的地方，原来依赖它们固定为 `Settled` 的分支改为按业务错误自己的分类处理；`TaskFailure<E>` 的 `E` 没有实现 `CallFailure` 时，先转成 `AppErr` 再判定。

## resident-deactivate-ctx

引入提交：`57564e37`（2026-10-09）

`Resident::deactivate` 增加 `ctx: &ResidentCtx` 参数，与 `activate`、`handle`、`tick` 拿到同一次激活的上下文：落盘用 `ctx.fence()` 做条件写，依赖用 `ctx.require_state::<T>()` 取，不必在 `activate` 里把 `ctx` 克隆进字段。

改前：

```rust
async fn deactivate(&mut self, _reason: DeactivateReason) {
    save(&self.room, &self.state);
}
```

改后：

```rust
async fn deactivate(&mut self, _reason: DeactivateReason, ctx: &ResidentCtx) {
    save(&self.room, ctx.fence(), &self.state);
}
```

```bash
rg -n 'fn deactivate' -g '*.rs'
```

迁移：每个 `deactivate` 实现补上第三个参数；原来在 `activate` 里克隆 `ResidentCtx` 只为在 `deactivate` 里取 fence 或 state 的字段可以删除。完整写法见 [RESIDENT 第 3 节](RESIDENT.md#3-生命周期)。

## config-repository-config

引入提交：`57564e37`（2026-10-09）

`ConfigRepository::section::<T>()` 改名 `config::<T>()`，与 handler、plugin 上下文的 `ctx.config::<T>()` 同名同义；返回类型、缓存与错误不变。`ConfigError::section(namespace, message)` 是另一个方法，不受影响。

| 旧写法 | 新写法 |
|---|---|
| `.provide_with(\|config\| Ok(config.section::<MailConfig>()?.mailer()))` | `.provide_with(\|config\| Ok(config.config::<MailConfig>()?.mailer()))` |
| `repository.section::<DatabaseConfig>()?.connect().await?` | `repository.config::<DatabaseConfig>()?.connect().await?` |
| `config.section()?`（类型由上下文推断） | `config.config()?` |

```bash
rg -n '\.section(::<|\(\))' -g '*.rs' -g '*.md'
```

迁移：按上表把 `ConfigRepository` 上的 `section` 调用改为 `config`；搜索结果里的 `ConfigError::section(..)` 保持不变。

## state-extractor

引入提交：`aaa6f465`（2026-10-10）

`kxed::prelude` 与 `kxed::http::extract` 不再导出 axum 的 `State`。`App::routes` 的路由表不带 axum state，handler 写 `State<T>` 会编译失败；依赖改由 `App::provide` 放入，handler 里用 `ctx.require_state::<T>()` 取。

| 旧写法 | 新写法 |
|---|---|
| `async fn list(State(repo): State<Repo>) -> ..` 加 `App::provide(repo)` | `async fn list(ctx: AppCtx) -> Result<.., AppErr> { let repo = ctx.require_state::<Repo>()?; .. }` |
| 自带 `with_state` 的 axum Router 里 `use kxed::prelude::*` 取 `State` | `use kxed::axum::extract::State` |

```bash
rg -n '\bState\b' -g '*.rs'
```

迁移：`App::routes` 里的 `State<T>` 参数改为 `AppCtx` 加 `require_state`；只在自己 `with_state` 的 axum Router 里用 `State` 的代码改从 `kxed::axum::extract` 导入。写法见 [上手教程](guide/02-http.md#上下文的方法)。

## runtime-shutdown-grace

引入提交：`aaa6f465`（2026-10-10）

`#[kxed::main]` 在 `run()` 返回后等待卡住的阻塞任务（`spawn_blocking`、`tokio::fs`、静态文件与证书读取）的上限从 10 秒改为 2 秒。内部最坏停机时间是 12s Plugin、3s Fabric 加 2s runtime 等待，共 17s，部署示例的 20s 退出窗口留 3s 余量。

```bash
rg -n 'TimeoutStopSec|terminationGracePeriodSeconds|stop_grace_period' -g '*.yaml' -g '*.yml' -g '*.service' -g '*.toml'
```

迁移：自定义退出窗口按 17s 加调度余量核对；依赖停机后阻塞任务还能运行 10 秒的代码，把这段工作放进 Plugin 的 `drain` 或 `shutdown`，在 12 秒 lifecycle 窗口内完成。

## database-log-kinds

引入提交：`aaa6f465`（2026-10-10）

Fly 账户 store（`kxed-livecell-fly` 的 seaorm feature）与 Auth SQL store 的数据库错误日志改用 kxed-core `ErrorCause` 的类别词表，与 Task 存储、SeaORM plugin 的日志字段一致；错误码与 `ErrorCause::code` 相同：数据库错误取驱动报告的 code（PostgreSQL 与 MySQL 是 SQLSTATE，SQLite 是数字结果码），`io` 类别取 IO 错误的 `ErrorKind`。

| 位置 | 旧值 | 新值 |
|---|---|---|
| Fly 账户 store 的 kind | `pool`、`connection`、`exec`、`query`、`not_found`、`custom` | `pool_timeout`、`pool_closed`、`database`、`io`、`tls`、`configuration`、`protocol`、`worker_crashed`、`internal`、`driver`、`other` |
| Auth SQL store 的 `detail` | `unique_violation`、`connection`、`execute`、`query`、`decode`、`record_not_found` 等 | `<kind>` 或 `<kind> code=<code>`，例如 `database code=1` |

```bash
rg -n 'pool_timeout|unique_violation|record_not_found|kind=\"(exec|query|connection)\"' -g '*.yaml' -g '*.yml' -g '*.json'
```

迁移：按旧类别过滤日志的告警与查询改用新词表；区分唯一冲突等具体错误时改按 `code` 匹配。

## dead-letter-failure

引入提交：`7cb79ff8`（2026-10-10）

`DeadLetter` 新增字段 `failure: Option<DeadLetterFailure>`，给出进死信前最后一次失败的 `code` 与文本（文本截到 1024 字节；结果已回收、读不出或类型不在本 binary 时为 `None`）。durable Event 投递的死信因此能看到原因：投递错误的每个变体都带订阅者名与 Event 名。`prometheus-delivery.yaml` 新增告警 `KxedTaskDeadLettered`。

```bash
rg -n 'DeadLetter \{|DeadLetter\{' -g '*.rs'
```

迁移：用结构体字面量构造或穷尽解构 `DeadLetter` 的代码补上 `failure` 字段或写 `..`；死信列表与运维脚本按需输出 `failure`，`task dead list --json` 的 `code` 与 `message` 列就是它。

## cron-reconcile-error

引入提交：`7cb79ff8`（2026-10-10）

`TaskService::retire_undeclared_app_crons` 的错误类型由 `CronControlError` 改为 `CronReconcileError { retired, error }`：中途失败时 `retired` 带回出错前已经取消的计划，`error` 是原来的 `CronControlError`。`App::cron` 启动对账的重试、失败计数与 warn 见 [SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence)。

```bash
rg -n 'retire_undeclared_app_crons' -g '*.rs'
```

迁移：直接调用这个方法并匹配 `CronControlError` 的代码改为匹配 `CronReconcileError` 的 `error` 字段，并记录或处理 `retired`。

## http-route-conflict

引入提交：`7cb79ff8`（2026-10-10）

`Router` 上 axum 会 panic 的登记统一改为启动错误，覆盖 `route(path, get(h))` 与简写的任意组合、参数名不同的同形路径（`/notes/{id}` 与 `/notes/{note}`）以及 `App::axum_router`、`map_axum` 合入冲突；预检报同一条。报错文案由 `duplicate HTTP route <METHOD> <path>` 改为 `conflicting HTTP route <path>: <axum 原因>`，merge 冲突为 `conflicting axum router: ..`，`App::routes` 闭包里的其他 panic 为 `App::routes panicked: ..`。

```bash
rg -n 'duplicate HTTP route' -g '*.rs' -g '*.sh' -g '*.yaml'
```

迁移：按旧文案匹配启动错误的测试与脚本改用新文案；原来在构建期 panic 的应用现在启动失败并给出冲突路径，按报错删掉重复登记。

## fabric-standalone-key

引入提交：`7cb79ff8`（2026-10-10）

没有 `fabric.seeds`、没有显式写 `fabric.cluster.bind` 与 `fabric.gossip.bind`、也没有 PSK 的单进程，改用启动时随机生成的 Fabric key，同机其他进程不能再用公开的回环默认 key 把它当 seed 加入。显式写了 bind 或配了 seeds 的进程不变。EC2 的 N=1 preset 因此删掉了 `KXED__FABRIC__CLUSTER__BIND` 与 `KXED__FABRIC__GOSSIP__BIND`。

```bash
rg -n 'FABRIC__(CLUSTER|GOSSIP)__BIND|fabric\.(cluster|gossip)\.bind' -g '*.env' -g '*.yaml' -g '*.toml'
```

迁移：要让一个单进程被同机其他进程当作 seed 接入时，显式写 `fabric.cluster.bind` 与 `fabric.gossip.bind`；N=1 部署照抄过 EC2 preset 的两行 bind 可以删掉。

## deploy-template

引入提交：`7cb79ff8`（2026-10-10）

部署资产拆成通用模板加 full-backend 叠加层：Kubernetes 新增 `deploy/k8s/template`（单 HTTP 应用基座，只带 HTTP、运维端口、Task 存储与 Fabric）与 `deploy/k8s/full-backend` component（追加 TCP、UDP 具名监听、业务端口、session cookie 与 `MAX_PER_SOURCE`），`deploy/k8s/app/workload` 移到 `deploy/k8s/template/workload`；base 的 `kxed-ingress` 不再有 9443/9444 规则，由 component 用 `add /spec/ingress/-` 整条追加。Compose 的 `deploy/compose/n1/compose.yaml` 改成通用模板，full-backend 的构建、具名监听、JWT 与 session 移到 `deploy/compose/n1/full-backend.yaml`。

```bash
rg -n 'spec/ingress/[0-9]|k8s/app/workload|compose/n1/compose.yaml' -g '*.yaml' -g '*.sh' -g '*.md'
```

迁移：自有 overlay 改为引用 `deploy/k8s/template`，按 [改造清单](../deploy/README.md#改造清单) 逐行改，除 image 与名字外还要处理「进程内数据面」与 `security.trusted_proxy.policy` 两行；按下标 `/spec/ingress/2` 做 test 或 remove 的 JSON patch 删掉；引用 `deploy/k8s/app/workload` 的改为新路径。Compose 运行 full-backend 时叠加两份文件：`-f deploy/compose/n1/compose.yaml -f deploy/compose/n1/full-backend.yaml`。`security.trusted_proxy.policy` 随后也移出通用模板，见 [deploy-template-security](#deploy-template-security)。

## uses-config

引入提交：`7cb79ff8`（2026-10-10）

新增 `App::uses_config::<S>()`：应用在 `plugins_with` 闭包里自己使用某个 plugin 认领的 section 时声明它，预检与 `start` 各读取校验一次，这段配置算应用自用。原来为此写的空 `App::check(|config| { config.config::<S>()?; Ok(()) })` 换成这一行。`App::check` 改名 `App::config_rule`，与运行预检的 `App::check_config()` 区分，报错前缀随之由 `App::check at` 改为 `App::config_rule at`。

| 旧写法 | 新写法 |
|---|---|
| `.check(\|config\| { config.config::<DatabaseConfig>()?; Ok(()) })` | `.uses_config::<DatabaseConfig>()` |
| `.check(\|config\| Ok(local_keys_on_loopback(config)?))` | `.config_rule(\|config\| Ok(local_keys_on_loopback(config)?))` |

```bash
rg -n '\.check\(\|' -g '*.rs'
```

迁移：只为认领 section 读一次的 `check` 换成 `uses_config`，其余 `check` 改名 `config_rule`。

## panel-access-async

引入提交：`7cb79ff8`（2026-10-10）

`PanelAccess` 的 `allows` 与 `allows_paths` 改为返回 `impl Future + Send`，实现方直接写 `async fn`；`PanelFuture` 删除。`Panel::new` 的第三个参数由 `Arc<dyn PanelAccess>` 改为 `Arc<impl PanelAccess>`。`ResourceContract` 新增 `async fn list(&self, viewer, query) -> Result<RecordPage, ResourceError>`，`records` 改为有默认实现，平铺列表只写 `list` 即可，旧的 `records` 实现不用改。

```bash
rg -n 'PanelFuture|impl PanelAccess|dyn PanelAccess' -g '*.rs'
```

改前：

```rust
impl PanelAccess for PublicDemoAccess {
    fn allows<'a>(&'a self, _panel: &'a str, _viewer: &'a Viewer, _path: &'a str) -> PanelFuture<'a, bool> {
        Box::pin(async { Ok(true) })
    }
}
```

改后：

```rust
impl PanelAccess for PublicDemoAccess {
    async fn allows(&self, _panel: &str, _viewer: &Viewer, _path: &str) -> Result<bool, String> {
        Ok(true)
    }
}
```

迁移：按上例把实现改成 `async fn`，删掉 `PanelFuture` 的 import；保存为 `Arc<dyn PanelAccess>` 再传给 `Panel::new` 的代码改为传具体类型的 `Arc`。

## deploy-template-security

引入提交：`a707ba39`（2026-10-10）、`72fac66c`（2026-10-10）、`88593848`（2026-10-10）、`ea94f0ce`（2026-10-10）

上列提交里的构建期预检写成 `KXED_CONFIG_CHECK=1 ...`，现在是 `<binary> config check`，见 [commands](#commands)。

`KXED__SECURITY__TRUSTED_PROXY__POLICY` 从两份通用模板 `deploy/compose/n1/compose.yaml` 与 `deploy/k8s/template` 移到 full-backend 的叠加层 `deploy/compose/n1/full-backend.yaml` 与 `deploy/k8s/full-backend` component，通用模板不再带任何 plugin 的键。

[Dockerfile 模板](../deploy/README.md#打包自有应用)不在 image 里写 Security 相关的键：

- `KXED__SECURITY__TRUSTED_PROXY__POLICY`：注册了 SecurityPlugin 的应用由自己的 override、component 或 EC2 preset 按拓扑写，直连写 `peer`，代理后写 `forwarded_headers`；漏写时预检与启动以 `unset` 失败，不会在代理后静默按 `peer` 运行。
- `KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true`：只在构建期预检那一条 `RUN` 上临时放行，不进 image。参考网关不做 CSRF 与 Origin 校验，放行键只适合不带 cookie 会话、已有其他 CSRF 措施的应用，由部署清单显式承认；没有注册 SecurityPlugin 又没在清单里写这个键的容器启动时报 `is reachable beyond loopback without SecurityPlugin`。注册了 SecurityPlugin 的应用把预检行的这个前缀换成 `KXED__SECURITY__TRUSTED_PROXY__POLICY=peer`。

Dockerfile 模板的配置目录与数据目录是 `/etc/kxed` 与 `/var/lib/kxed`，与两份通用模板的挂载一致；模板旁有配套的 `deploy/template/.dockerignore`，与 Dockerfile 一起复制到应用根目录。[Fly 教程](FLY-GUIDE.md)与 full-backend、plugin-stack、fly-tenant 三个示例的 `config/security.toml` 不再写 `trusted_proxy.policy`，本机的 `peer` 移到 `config/environments/local/security.toml`：基础配置随 `COPY config` 进入镜像，写在那里的 `peer` 会让代理后漏写清单的部署照常启动。

```bash
rg -n 'TRUSTED_PROXY__POLICY|ALLOW_WITHOUT_SECURITY|KXED_CONFIG_CHECK|KXED_CONFIG_DIR|WORKDIR' -g 'Dockerfile*' -g '*.yaml' -g '*.env'
rg -n '^\s*policy\s*=' config/security.toml
```

迁移：

- Dockerfile 里写了 `ENV KXED__SECURITY__TRUSTED_PROXY__POLICY=peer` 或 `ENV KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true` 的应用删掉这一行，预检行照现行模板写：没注册 SecurityPlugin 时加 `KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true` 前缀，注册了时加 `KXED__SECURITY__TRUSTED_PROXY__POLICY=peer` 前缀。
- 注册了 SecurityPlugin 的应用在每个部署清单里按拓扑写 `KXED__SECURITY__TRUSTED_PROXY__POLICY`，接在 Ingress、Gateway 或反向代理后的清单写 `forwarded_headers`。
- 没注册 SecurityPlugin、不带 cookie 会话且已有其他 CSRF 措施的应用在部署清单里显式写 `KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true`（`docker run -e`、Compose override 的 `environment`、Kubernetes overlay 的 `env`）；带 cookie 会话的应用改为注册 SecurityPlugin。
- 复制 `deploy/template/.dockerignore` 到应用根目录，已有 `.dockerignore` 的合并其中各项。照旧版 Dockerfile 模板把配置放在其他目录的 image，按 [改造清单](../deploy/README.md#改造清单) 的「配置目录」与「数据目录与 Task 存储」两行改成 `/etc/kxed` 与 `/var/lib/kxed`，或在清单里改挂载路径。
- 照旧版 Fly 教程或示例在 `config/security.toml` 写了 `policy` 的应用，把 `[trusted_proxy]` 的 `policy` 一行移到 `config/environments/local/security.toml`。

## http-extractors

引入提交：`72fac66c`（2026-10-10）

`kxed::prelude` 的 `Json`、`Query`、`Path` 与 `kxed::http::extract` 的 `Json`、`Query`、`Form`、`Path` 改为 `kxed_core` 自己的类型（`Form` 只在 `kxed::http::extract`，不在 prelude），用法不变（同样是元组结构体，`Json(body)` 解构与 `Json(value)` 作响应照旧），解析失败的响应由 axum 的 `text/plain` 改为带 `error` 码的 JSON，与其他 `AppErr` 同一格式：

| 情形 | 改前 | 改后 |
|---|---|---|
| JSON 语法错误或字段类型不符 | 400 或 422，`text/plain` | 400 `invalid_json` |
| 缺 `Content-Type: application/json`，或表单 Content-Type 不符 | 415，`text/plain` | 415 `unsupported_media_type` |
| 查询参数解析失败 | 400，`text/plain` | 400 `invalid_query` |
| 表单解析失败 | 400 或 422，`text/plain` | 400 `invalid_form` |
| 路径参数解析失败 | 400，`text/plain` | 400 `invalid_path`（路由模板与参数类型对不上时 500，同样带 `invalid_path`，响应体固定为 `internal error`，原文只写 error 日志） |
| `Json`、`Form` 读请求体失败（超过上限或连接中断） | 413 或 400，`text/plain` | 状态码不变，code `invalid_body` |

`Valid<..>` 只接受 kxed 的 `Json`、`Form`、`Query`，`Valid<axum::Json<T>>` 编译失败。

```bash
rg -n 'axum::(extract::)?(Json|Query|Form|Path)\b|axum::Json|Valid<axum' -g '*.rs'
rg -n 'text/plain|status\(\) == 422|UNPROCESSABLE_ENTITY' -g '*.rs' -g '*.ts'
```

迁移：直接写 `axum::Json`、`axum::extract::Query`、`axum::extract::Path` 的 handler 改用 prelude 或 `kxed::http::extract` 里的同名类型，`axum::Form` 改用 `kxed::http::extract::Form`；客户端与测试按上表改读 JSON 的 `error` 码，原来按 422 判断 JSON 字段类型错误的改为 400 `invalid_json`。

## rate-quota-period

引入提交：`72fac66c`（2026-10-10）、`e02bd4b7`（2026-10-10）

`RateQuota` 按周期构造，表达得了每分钟、每小时的限额：在 `RateQuota::new(name, per_second, burst)` 之外新增 `per_minute(name, count, burst)`、`per_hour(name, count, burst)` 与 `per(name, count, period, burst)`（`period` 取 1s..=24h，换算后每次至少 1us）。这四个构造函数都是 `const fn`，`name` 收 `&'static str`，直接返回 `RateQuota`，参数不合规时 panic，写在 `static` 或 `const` 里即编译错误；名字或数值来自运行期时改用 `RateQuota::try_per(name, count, period, burst) -> Result<RateQuota, InvalidRateQuota>`（错误类型现名见 [error-type-names](#error-type-names)）。读取方法 `requests_per_second()` 删除，改为 `count()` 与 `period()`。

`security.rate_limit.routes` 的每一档可写 `requests_per_second`、`requests_per_minute`、`requests_per_hour` 三者之一，写多个或都不写时启动失败。在 Rust 里直接构造或读取 `RouteRateLimitConfig` 的代码要跟着改：`requests_per_second` 从 `u32` 改为 `Option<u32>`，新增 `requests_per_minute: Option<u32>` 与 `requests_per_hour: Option<u32>` 两个字段。

handler 内限流的 Redis key 里速率一段改为 `<次数>/<周期纳秒>ns`，例如 `...:op:sms:1/60000000000ns:1`，与进程内按整个 `RateQuota` 区分计数器一致；滚动升级期间新旧进程各用各的 key，同一主体可能各得一份额度，窗口一过即收敛。

```bash
rg -n 'requests_per_second\(\)|RateQuota::|RouteRateLimitConfig|LazyLock<RateQuota>' -g '*.rs'
rg -n 'requests_per_second' -g '*.toml' -g '*.yaml' -g '*.env'
```

迁移：读 `quota.requests_per_second()` 的代码改为 `quota.count()` 与 `quota.period()`；原来为了表达每分钟 N 次而写成每秒 1 次加大 `burst` 的配额与路由档位，改为 `RateQuota::per_minute` 或 `requests_per_minute`；直接构造 `RouteRateLimitConfig` 的代码把速率写成 `requests_per_second: Some(n)`，另外两个字段写 `None`。`static X: LazyLock<RateQuota> = LazyLock::new(|| RateQuota::per_minute(..).expect(..))` 改为 `static X: RateQuota = RateQuota::per_minute(..)`；对构造结果调用 `?`、`expect` 或 `unwrap` 的代码去掉这一步；用 `String` 名字或运行期数值构造的改用 `RateQuota::try_per`。

## resident-result-alias

引入提交：`72fac66c`（2026-10-10）

`#[resident]` 没写 `error = ..` 且 `activate` 返回单参数 `Result` 别名（如 `type Result<T> = std::result::Result<T, MyError>` 后写 `Result<Self>`）时，错误类型取别名里的 `MyError`，原来回退为 `AppErr`，`Handles` 的错误类型与之不符时报指向内部路径的 E0271。这类 Resident 的形状指纹随之改为按 `<别名>::Error` 的字面文本计算；指纹只用于诊断，混跑期间 `kxed_fabric_wire_shape_mismatch_peers` 可能短暂非零，不影响选路与调用。`activate` 返回 `kxed::Result<Self>` 时错误类型是 `Box<dyn Error + Send + Sync>`，不满足 Resident 错误的 `Serialize + DeserializeOwned + Clone`，编译报错里有一条指向签名、给出改法的说明，按它改为 `Result<Self, AppErr>` 或自有错误类型。

```bash
rg -n 'async fn activate' -g '*.rs'
```

迁移：为绕开旧推断而写的 `error = MyError` 可以删掉；调用方按 `ResidentCallError<AppErr>` 匹配这类 Resident 错误的代码，改成别名里的错误类型。

## emit-durable-fanout

引入提交：`e02bd4b7`（2026-10-10）

已并入 [events](#events)，持久发布投递全部订阅者的行为按该节改。

## multipart-extractor

引入提交：`e02bd4b7`（2026-10-10）

`kxed::http::extract::Multipart` 改为再导出 `kxed_core::Multipart`，应用的引入路径不变；它 `Deref` 到 axum 的 `Multipart`，`next_field` 等用法不变。请求不是合法 multipart 时的拒绝由 axum 的 `text/plain` 改为 400 `invalid_multipart` JSON；新增 `From<MultipartError> for AppErr`，读字段超过上限时是 413 `invalid_body`，客户端中途断连等读请求体失败是 400 `invalid_body`，格式错误是 400 `invalid_multipart`。`kxed-core` 新增 `multipart` feature，facade 的 `multipart` feature 改为启用它。

```bash
rg -n 'Multipart|MultipartError|map_err\(malformed' -g '*.rs'
```

迁移：为把 `MultipartError` 转成 `AppErr` 自写的 `map_err(..)` 可以删掉，直接写 `?`；直接写 `axum::extract::Multipart` 的 handler 改用 `kxed::http::extract::Multipart`；客户端按 `invalid_multipart` 与 `invalid_body` 的 `error` 码判断。

## lookup-schedule-str

引入提交：`b878d4be`（2026-10-10）

已并入 [task-id-text](#task-id-text)，`lookup_schedule` 收 id 或文本与 `CronReconcileError` 的 `#[non_exhaustive]` 按该节改；方法现在叫 `lookup_cron`，见 [task-resident-names](#task-resident-names)。

## emit-unified

引入提交：`48868307`（2026-10-10）

已并入 [events](#events)，统一的 `ctx.emit` 入口按该节改。

## push-offline

引入提交：`48868307`（2026-10-10）

已并入 [push](#push)，push 离线返回 `Ok(false)` 按该节改。

## task-transaction-unsupported

引入提交：`48868307`（2026-10-10）

`.within(&txn)` 遇到 Redis 存储或显式内存模式时的 `TaskSubmitError::TransactionUnsupported`，code 由 `task_internal` 改为 `task_transaction_unsupported`，仍为 500 与 `Settled`，响应体不再固定为 `internal error`，而是写出去掉 `.within(..)` 或把 `tasks.storage.url` 指到事务所在的库。经 `App::task_store` 或 `TaskService::with_storage` 注入的 `SqlTaskStore` 现在能加入调用方事务，原来返回 `TransactionUnsupported`。`TaskStore` 新增 `sql_store()`（`storage-sql` feature），缺省返回 `None`，内置 SQL 存储返回自身。

```bash
rg -n 'task_internal|TransactionUnsupported|impl TaskStore for' -g '*.rs' -g '*.yaml'
```

迁移：按 `task_internal` 识别这个错误的告警与客户端改按 `task_transaction_unsupported`；包装 `SqlTaskStore` 的自定义 `TaskStore` 要加入调用方事务时，实现 `sql_store()` 并返回内层的 `SqlTaskStore`。

## task-transaction-wrong-database

引入提交：`0e0ad763`（2026-10-10）、`711d345e`（2026-10-10）

`.within(&txn)` 的事务不在 Task 存储所在的库上时，`ctx.submit(task).within(&txn)` 与 `ctx.emit(event).within(&txn)` 返回 `TaskSubmitError::Storage(TaskStoreError::TransactionWrongDatabase)`，code 为 `task_transaction_wrong_database`，500、`Settled`。有两道判定：

| 判定 | 拦下的情况 | 原来的结果 |
|---|---|---|
| 写入前比较调用方连接与 Task 存储的库身份：PostgreSQL 比较 `current_database()` 与连接按 search_path 解析到的 `kxed_task_records` 的 OID，MySQL 与 TiDB 比较 `DATABASE()`，SQLite 比较主库文件路径 | 同一服务器上的另一个库或 schema，包括其中也有 kxed Task 表的库（例如业务库以前当过 Task 存储）；比较不含服务器身份 | 接纳静默写进那个库并随事务提交，handler 拿到 `Ok`，却没有进程领取这条记录 |
| 调用方连接上被拒语句的错误码（SQLite 码 1，SQLSTATE 类 `42` 与 `3F000`），不逐次探测表 | 另一个库上没有 Task 表，最常见的是缺省 Task 存储在业务库之外 | 同方言返回 503 `task_storage_unavailable` 并带 `Retry-After`，客户端会无效重试；方言不同返回 500 `task_internal` |

断连、传输错误、锁等待与死锁仍是 503 `task_storage_unavailable`。

身份查询让接纳在调用方事务里先读后写。SQLite 上用 deferred 的 `begin()` 开的事务，若 Task 存储在读与写之间提交过，升级写锁会立即 BUSY，返回 503 `task_storage_unavailable`。`kxed::task::storage::BeginWrite`（prelude 匿名引入）给 `DatabaseConnection` 加 `begin_write()`，SQLite 上以 IMMEDIATE 开始，其他数据库等同 `begin()`。

```bash
rg -n 'task_storage_unavailable|InvalidConfig|within\(' -g '*.rs' -g '*.yaml'
rg -n 'SqliteTransactionMode::Immediate|begin_with_options' -g '*.rs'
```

迁移：把 `tasks.storage.url` 指到业务事务所在的库（或经 `App::task_store` 注入同库的 `SqlTaskStore`），业务库里残留的旧 kxed Task 表确认没有未结束记录后删除；按 `task_storage_unavailable` 重试 `.within` 请求的客户端和告警，把 `task_transaction_wrong_database` 当作配置错误处理，不要重试。带 `.within` 的业务事务改用 `db.begin_write().await?` 开，手写的 `begin_with_options(TransactionOptions { sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate), .. })` 换成它。

本节的 `task_transaction_wrong_database` 后来改名，现行写法见 [error-code-domains](#error-code-domains)。

## task-transaction-identity

引入提交：`711d345e`（2026-10-10）

已并入 [task-transaction-wrong-database](#task-transaction-wrong-database)，库身份比较与 `begin_write()` 按该节改。

## task-storage-open

引入提交：`711d345e`（2026-10-10）

本节提到的预检现在是 `./app config check`，见 [commands](#commands)。

没有 Task 声明、也没有 durable 订阅者的应用，原来默认 assembly 不打开 Task 存储，配置里的 `tasks.storage.url` 被忽略，`emit(..).within(&txn)` 返回 500 `event_transaction_unsupported`，只能在 `run()` 之前自建 `SqlTaskStore` 再经 `App::task_store` 注入。现在 `tasks.storage.url` 指向缺省文件 `sqlite://kxed-tasks.sqlite?mode=rwc` 与内存 SQLite 以外的 SQL 库时，默认 assembly 也打开它：启动时连库、建表并做健康检查，连不上时启动失败；`KXED_CONFIG_CHECK` 预检同样按打开的 Task 存储判定集群里的进程内实现面。Redis 连接串仍不打开，它不能加入调用方事务。

```bash
rg -n 'task_store\(|SqlTaskStore::connect' -g '*.rs'
rg -n 'storage' -g 'tasks*.toml'
```

迁移：删掉只为 `.within` 写的 `SqlTaskStore::connect` 与 `App::task_store` 注入，改为把 `tasks.storage.url` 指到业务库；不用 Task 也不写 `.within` 的应用若配置了指向业务库的 `tasks.storage.url`，删掉这项，否则启动时会多建一组 Task 表。

## deploy-template-allow-without-security

引入提交：`ea94f0ce`（2026-10-10）

已并入 [deploy-template-security](#deploy-template-security)，Dockerfile 模板只在预检行临时放行 `ALLOW_WITHOUT_SECURITY` 按该节改。

## idempotency-key-scope

引入提交：`7ab21eae`（2026-10-10）、`b2ba8ec9`（2026-10-11）

`kxed::http::extract::IdempotencyKeyHeader` 按请求的身份给客户端键加前缀，同一个键在不同用户之间、已认证与匿名请求之间都不再互相命中：

| 请求 | 存下的键 |
|---|---|
| 在 primary guard 上已认证 | `<guard>:<subject 字节数>:<subject>:<客户端键>` |
| 匿名，或只在非 primary guard 上登录 | `-:<客户端键>`，原来原样使用 |

primary guard 的认证存储不可用时，提取返回 503 `authentication_unavailable`，不会退回成未隔离的键。拼接后的总长仍受 `MAX_IDEMPOTENCY_KEY_BYTES` 约束，subject 较长时客户端键可用的长度相应变短，匿名请求少 2 字节。空的 `Idempotency-Key` 在提取时返回 400 `task_invalid_idempotency_key`。元组字段改为私有，不能再写 `IdempotencyKeyHeader(raw)`。

```bash
rg -n 'IdempotencyKeyHeader|idempotency_key\(\)' -g '*.rs'
```

迁移：Task 保留期内升级前写入的键与新键不同，升级窗口内用旧键重发不再命中旧记录，会接纳新 Task，需要严格去重的接口在升级前排空重发；读取 `TaskCtx::idempotency_key()` 原文或断言键原文的代码与测试改为按上述前缀格式解析；直接构造 `IdempotencyKeyHeader(..)` 或读 `.0` 的代码改用 `IdempotencyKeyHeader::scope(ctx.request_context(), key)?` 与 `as_str()`；客户端键接近长度上限的调用方缩短键。

## prelude-form

引入提交：`7ab21eae`（2026-10-10）

`Form` 与 `Json`、`Path`、`Query` 一起进入 `kxed::prelude`。同时 glob 引入 prelude 和另一个导出 `Form` 的模块时，使用 `Form` 报 E0659 ambiguous。

```bash
rg -n 'use .*::\*;' -g '*.rs'
rg -n '\bForm\b' -g '*.rs'
```

迁移：报 E0659 的模块改为显式导入其中一个 `Form`；原来写 `use kxed::http::extract::Form;` 的代码不用改。

## dead-letter-replay

引入提交：`bbba72de`（2026-10-11）、`452186ac`（2026-10-11）、`9f1b80b6`（2026-10-13）

`TaskService::requeue_all_dead(name)` 删除，换成按页重放的 `requeue_dead_letters(query)`：一次调用至多重放 `query.limit` 条，重放部分以一个 `tasks.control_timeout` 为预算，返回 `DeadLetterReplay { requeued, failed, next, interrupted }`。原来的方法先把全部死信 id 收进内存再串行重放，积压大时整次调用没有时长上界，放在 HTTP handler 里会被 `server.http.handler_timeout` 截断，已重放的新 TaskId 随之丢失；一条输入解不开的死信还会中断整批。现在记录解不开的条目记进 `failed`，其余照常重放。

存储不可用、超时或停机这类整库错误发生在处理第一条之前时，调用返回 `Err`；发生在处理过任何条目之后时返回 `Ok`，`requeued`（现名 `replayed`，见 [dead-letter-shapes](#dead-letter-shapes)）与 `failed` 是已处理的部分，错误放在 `interrupted: Option<TaskControlError>`（JSON 是 `"interrupted": {"code", "message"}` 或 `null`），`next` 指向第一条没处理的死信，带它续跑不会重复重放。`task dead retry --all` 输出已重放的对照与 `next` 后按该错误退出。`DeadLetterQuery` 实现 `Deserialize`（省略的字段取缺省值），HTTP 路由直接写 `Query<DeadLetterQuery>`。

一轮的边界由框架定：`after` 为 `None` 的第一页读一次存储时钟，把边界写进返回的游标，后续页沿用，重放后再次失败的记录不算进这一轮，应用主机与数据库之间的时钟偏差不影响结果。

`DeadLetterCursor` 改为不透明类型：字段不再公开，`Display`/`FromStr` 与 serde 都是一段字符串，`Query` 与 `Json` 直接进出，解析失败为 `ParseDeadLetterCursorError`（400 `task_invalid_page`）。原来 HTTP 路由把游标拆成死信时刻与 id 两个参数再拼回，现在一个 `after: Option<DeadLetterCursor>` 参数就够。`DeadLetterQuery` 只有 `name`、`after`、`limit` 三个字段，用结构体字面量构造而没写 `..DeadLetterQuery::default()` 的代码，以及写了 `before` 字段的代码编译失败。自定义 `TaskStore` 的实现方：存储层的翻页位置改名 `kxed::task::storage::DeadLetterPosition`（字段是 `id` 与死信时刻，后者现名 `dead_unix_ms`，见 [duration-suffixes](#duration-suffixes)），`StoredDeadLetter::cursor()` 改名 `position()`。死信分页的 `limit` 越界与 `purge_dead` 超过 256 个 id 原来返回 500 `task_internal`（日志是 `task storage record is invalid`），现在返回 `TaskControlError::InvalidLimit`，400 `task_invalid_page`；上限常量另从 `kxed::limits::MAX_DEAD_LETTER_PAGE` 导出。

```bash
rg -n 'requeue_all_dead|requeue_dead_letters|DeadLetterQuery \{|DeadLetterReplay \{|DeadLetterCursor|StoredDeadLetter|before:|purge_dead|task_internal' -g '*.rs' -g '*.yaml'
```

迁移：`requeue_all_dead(name)` 改成下面的循环，放在管理命令里（`name` 是旧调用点的 `Option<&str>`），循环在 `page.interrupted` 为 `Some` 时停下并上报，下一次带 `page.next` 续跑；HTTP 路由每次请求只调用一次 `requeue_dead_letters`，把 `next` 原样交给调用方，下一次请求经 `Query` 带回 `after`。结构体字面量构造 `DeadLetterReplay` 的补 `interrupted: None`。`DeadLetterQuery` 字面量删掉 `before`，补 `..DeadLetterQuery::default()`；手写的游标拆分、拼回与「两个参数必须同时出现」的 400 校验删掉。自定义 `TaskStore` 把 `DeadLetterCursor` 改成 `DeadLetterPosition`、`cursor()` 改成 `position()`。自己校验 `limit` 与 id 数、返回 400 的代码可以删掉，依赖框架的 `task_invalid_page`。

```rust
let mut query = DeadLetterQuery {
    name: name.map(str::to_owned),
    ..DeadLetterQuery::default()
};
loop {
    let page = service.requeue_dead_letters(query.clone()).await?;
    replayed.extend(page.replayed.into_iter().map(|(_, task)| task));
    if let Some(error) = page.interrupted {
        return Err(error.into());
    }
    match page.next {
        Some(next) => query.after = Some(next),
        None => break,
    }
}
```

## idempotency-key-anonymous-scope

引入提交：`b2ba8ec9`（2026-10-11）

已并入 [idempotency-key-scope](#idempotency-key-scope)，匿名请求的 `-:` 前缀与 `IdempotencyKeyHeader` 的私有字段按该节改。

## implicit-environment-overlay

引入提交：`e4291e68`（2026-10-11）、`fdb6dec7`（2026-10-13）

没设 `KXED_ENV` 时缺省环境是 `local`。local overlay（`config/environments/local/` 或 `.env.local`）常关掉 cookie 的 `Secure` 并把 `security.trusted_proxy.policy` 写成 `peer`，漏设 `KXED_ENV` 时会静默生效：cookie 不带 `Secure`，代理后的限流按代理 IP 共用一个桶。公开连接进程没设 `KXED_ENV` 而读到缺省环境的 overlay 时，下面两种情况预检与启动都失败：

| 情况 | 错误开头 |
|---|---|
| `server.http.bind` 或 `server.websocket.bind` 离开回环 | `<key> <addr> is reachable beyond loopback while KXED_ENV is unset` |
| release 构建（`cargo build --release`），包括绑 `127.0.0.1`、由同机 Caddy 或 NGINX 对外的应用 | `this release build serves public connections while KXED_ENV is unset` |

`cargo run` 的 debug 构建绑回环时不检查；后台进程（`server.public.enabled = false`）与命令进程不受影响。

```bash
rg -n 'KXED_ENV' -g '*.service' -g '*.env' -g 'Dockerfile*' -g '*.yaml'
```

改前（`/etc/kxed/kxed.env`）：

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:8080
```

改后：

```bash
KXED_ENV=production
KXED__SERVER__HTTP__BIND=127.0.0.1:8080
```

迁移：自己打包、用 systemd 或裸 binary 部署的应用在环境里设 `KXED_ENV`（例如 `production`）；参考部署的 image、Compose、Kubernetes 与 EC2 preset 已经设了 `KXED_ENV=production`，不受影响。

## livecell-page-call

引入提交：`a442f436`（2026-10-11）

`LivecellAppCtx::call` 不再需要 `fly` feature，返回类型从 `Result<T, ResourceError>` 改为 `Result<T, PageCallError>`。`PageCallError` 实现到 `LiveError` 与（`fly` 下）`ResourceError` 的 `From`，在返回这两种错误的函数里直接 `?`，归类与日志不变。

```bash
rg -n 'live_error_of|[.]call[(][|]' -g '*.rs'
```

迁移：直接返回 `self.app.call(..).await` 的函数改成 `Ok(self.app.call(..).await?)`；非 Fly 页面把 `let app = self.app.require()?;` 加 `.map_err(live_error_of)?` 的写法改成 `self.app.call(|app| async move { .. }).await?`；`live_error_of` 的现名见 [into-error-mappings](#into-error-mappings)。

## task-id-text

引入提交：`b878d4be`（2026-10-10）、`0f7a1021`（2026-10-11）、`8067e946`（2026-10-11）

`TaskId`、`CronScheduleId` 与 `CronOccurrenceId` 在 JSON、`Path`、`Query`、`Form` 这类人读格式里改为与 `Display` 相同的字符串（前两者是 32 位小写十六进制，`CronOccurrenceId` 是 `<schedule id>:<到期毫秒>:<序号>`），原来是 16 个整数的数组（`CronOccurrenceId` 是带三个字段的对象）。二进制格式（postcard 帧与持久信封、CBOR）不变，wire 与已落库的字节照旧，混跑新旧进程不受影响。`AppCtxTasks::lookup_task` 与 `lookup_schedule` 的参数改为 `impl IntoTaskId` 与 `impl IntoCronScheduleId`，既收 id 本身，也收 `&str`、`&String` 文本；文本不合法时 `lookup_task` 返回 `TaskLookupError::InvalidId`，`lookup_schedule` 返回新增的 `CronLookupError::InvalidId`，转成 `AppErr` 都是 400 `task_invalid_id`。`TaskService::lookup` 与 `TaskService::lookup_schedule` 仍只收 id。`CronReconcileError` 加了 `#[non_exhaustive]`，跨 crate 不能再用结构体字面量构造它，解构要带 `..`。死信运维同样如此：`TaskService::requeue_dead` 的参数改为 `impl IntoTaskId`，`purge_dead` 由 `Vec<TaskId>` 改为 `impl IntoIterator<Item = impl IntoTaskId>`，文本不合法时返回新增的 `TaskControlError::InvalidId`（400 `task_invalid_id`），`purge_dead` 里任一文本不合法时整批不作用。`lookup_schedule` 与 `TaskService::lookup` 后来改名 `lookup_cron` 与 `lookup_task`，见 [task-resident-names](#task-resident-names)。

```bash
rg -n 'TaskId|CronScheduleId|CronOccurrenceId|lookup_task|lookup_schedule|requeue_dead[(]|purge_dead|TaskControlError::|CronLookupError::|CronReconcileError \{' -g '*.rs'
rg -n 'task_id|schedule_id' -g '*.ts' -g '*.js' -g '*.json'
```

迁移：把 id 用 serde 写进 JSON、并按整数数组解析的客户端与持久化 JSON 改按字符串读；以前写成数组的 JSON 记录要按字符串重写一次，否则读回时解析失败。handler 里的 `id.to_string()` 与 `Path<String>` 加 `parse::<TaskId>()?` 可以改成在响应结构体里直接放 `TaskId`、用 `Path<TaskId>` 提取，再把 id 交给 `ctx.lookup_task::<T>(id)`；这时路径里的 id 格式错误由提取器返回 400 `invalid_path`，原来是 400 `task_invalid_id`，按 code 分支的客户端一并处理。`ctx.lookup_schedule::<T>(CronScheduleId::from_str(&id)?)` 改为 `ctx.lookup_schedule::<T>(&id)`；穷举匹配 `CronLookupError` 的代码补 `InvalidId(_)` 分支或沿用 `_` 分支；`CronReconcileError { retired, error }` 模式改为 `CronReconcileError { retired, error, .. }`。死信运维代码里为 `requeue_dead` 与 `purge_dead` 先写的 `text.parse::<TaskId>()?` 可以删掉，直接传文本；`purge_dead(Vec::new())` 这类推不出元素类型的空集合写成 `purge_dead(Vec::<TaskId>::new())`；穷举匹配 `TaskControlError` 的代码补 `InvalidId(_)` 分支或沿用 `_` 分支。

## call-retry-run

引入提交：`02ed2649`（2026-10-11）

`CallRetry::run` 改为返回 `Result<T, E>`：成功时直接是值，失败时是最后一次的错误，错误类型与被调用的函数相同，自定义错误类型的 handler 直接 `?`。原来返回 `Result<Retried<T>, Retried<E>>`，要多写 `.value`，自定义错误也不能直接 `?`。需要实际调用次数时改用新增的 `run_counted`，返回值与原来的 `run` 相同。

```bash
rg -n 'CallRetry|Retried|_RETRY' -g '*.rs'
```

迁移：只用值的调用删掉 `.value` 与为拆 `Retried` 写的 `map_err`；读 `attempts` 的调用把 `.run(..)` 改成 `.run_counted(..)`，其余不变。

## fly-account-database

引入提交：`7e1a37be`（2026-10-11）、`56a4afa4`（2026-10-11）

`SeaOrmAccountService::migrate` 删除，账户五张表改由 `SeaOrmAccountService::migrations()` 返回的迁移建出，记在 `seaql_migrations`，迁移名 `m20261011_000001_fly_account_tables`；已有库上表已存在，迁移只补记录、不改表。新增的 `FlyAccountPlugin::database(accounts)` 在 start 时建 `kxed_auth_subjects`、`kxed_auth_records` 与 `kxed_session_records` 三张表并构造存储，认证记录的 namespace 从应用自定的字符串变为账户所属 guard 名（默认 `auth.default_guard`），因此升级后原有登录态与 token 全部失效，用户需要重新登录。

```bash
rg -n 'SeaOrmAccountService::migrate|SqlAuthStore|SqlSessionStore|FlyAccountPlugin::new' -g '*.rs'
```

改前：

```rust,ignore
let migration = SerializedMigration::begin(&db, MigrationLock::new("app.migrations")).await?;
if let Err(error) = SeaOrmAccountService::migrate(migration.transaction()).await {
    migration.abort().await?;
    return Err(error);
}
migration.up::<Migrator>().await?;
SqlAuthStore::migrate(&database, config.config::<AuditConfig>()?.actor_id_kind()).await?;
let auth_store = SqlAuthStore::new(database.clone(), "app").await?;
SqlSessionStore::migrate(&database).await?;
let sessions = SqlSessionStore::new(database.clone()).await?;
let auth = AuthPlugin::new().with_store(Arc::new(auth_store), accounts.clone()).with_sessions();
Ok((SeaOrmPlugin::from_connection(database), SessionPlugin::sql(sessions), auth, FlyAccountPlugin::new(accounts)))
```

改后：

```rust,ignore
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        let mut migrations = SeaOrmAccountService::migrations();
        migrations.push(Box::new(CreateArticles));
        migrations
    }
}

migrate_serialized::<Migrator>(&db, MigrationLock::new("app.migrations")).await?;
Ok((SeaOrmPlugin::from_connection(database), FlyAccountPlugin::database(accounts)))
```

迁移：按上面改写；Cargo feature 可去掉 `auth-sqlite` 与 `session-sqlite`（后者已删除，见 [session-database-one-way](#session-database-one-way)），保留 `livecell-fly-seaorm`、`seaorm-sqlite`、`seaorm-migration`：`seaorm-sqlite` 已打开认证与 session 的 SQLite 存储。认证存储或 session 后端要另选时继续用 `FlyAccountPlugin::new` 加自行注册的 `SessionPlugin` 与 `AuthPlugin::with_store`。原来挂在 `AuthPlugin` 上的 `with_access` 改写到 `FlyAccountPlugin::database(accounts).with_access(source)`，额外的 guard（包括 `auth.jwt.guard` 指向的 API guard）改写成 `.guard(AuthGuard::new("api")?)`。不能再单独注册 `SessionPlugin` 或 `AuthPlugin`，同时注册时预检与 start 报 `plugin capability .. is provided by both ..`，报错写明改法。这两个 builder 只在 `FlyAccountPlugin::database` 返回的 `FlyDatabaseAccountPlugin` 上，写在 `FlyAccountPlugin::new` 上编译失败。

## declared-names-report

引入提交：`bde6039b`（2026-10-11）、`a2f70ece`（2026-10-11）、`722203b2`（2026-10-11）

跨进程声明名的宏参数已统一叫 `name`，预检报告、公开类型与指标随之改名，与认证身份 `kxed::identity::Identity` 不再撞名：报告每行的前缀 `identity:` 改为 `name:`，行内格式不变；`kxed::config::DeclaredIdentity` 改名 `DeclaredName`，字段 `identity` 改名 `name`；`IdentityKind` 改名 `NameKind`，变体不变；`ConfigReport::identities` 改名 `names`，排序键为 `(kind, owner, name)`。gauge `kxed_task_unregistered_identity_records` 改名 `kxed_task_unregistered_name_records`，告警 `KxedTaskUnregisteredIdentityRecords` 改名 `KxedTaskUnregisteredNameRecords`；`kxed_dispatch_schema_mismatch_total` 的 `reason` 取值 `identity` 改为 `name`。Event 指标按 Event 名字分 series 的标签同样改名，取值不变：

| 旧写法 | 新写法 |
|---|---|
| `kxed_event_drop_total{identity}` | `kxed_event_drop_total{name}` |
| `kxed_event_durable_skip_total{identity}` | `kxed_event_durable_skip_total{name}`（告警 `KxedTaskUnregisteredNameRecords` 的现行写法见 [observability-vocabulary](#observability-vocabulary)） |
| `kxed_event_handler_total{identity}` | `kxed_event_handler_total{name}` |
| `kxed_event_handler_seconds_total{identity}` | `kxed_event_handler_seconds_total{name}` |
| `kxed_event_handler_in_flight{identity}` | `kxed_event_handler_in_flight{name}`（指标名的现行写法，见 [observability-names](#observability-names)） |

Task 存储 SPI、注册错误与 Resident 的公开类型同样改名，自定义或包装 `TaskStore` 的实现方与按变体匹配错误的代码受影响；存储列名与 Redis 记录字段不变，已落库的数据不用迁移：

| 旧写法 | 新写法 |
|---|---|
| `TaskStore::identity_census()` | `TaskStore::name_census()` |
| `kxed::task::storage::IdentityCount { key, identity, version, pending }` | `NameCount { key, name, version, pending }` |
| `StoredTaskType.identity`、`StatusCount.identity`、`DeadLetterScan.identity` | 字段 `name` |
| `TaskRegistryError::DuplicateIdentity { identity, .. }`、`InvalidIdentity { key, identity }` | `DuplicateName { name, .. }`、`InvalidName { key, name }`；`ReservedKey`、`InvalidVersion`、`Registration` 的字段 `identity` 改名 `name` |
| `TaskRegistrationError::DuplicateIdentity { identity, version }`、`InvalidIdentity { key }` | `DuplicateName { name, version }`、`InvalidName { key }`；`InvalidInputLimit`、`InvalidResultLimit` 的字段 `identity` 改名 `name`；错误类型的现名见 [task-registration-names](#task-registration-names) |
| `TaskLookupError::SchemaMismatch { expected_identity, actual_identity }` | `SchemaMismatch { expected_name, actual_name }` |
| `Tasks::get_by_identity(..)` | `Tasks::get_by_name(..)` |
| `kxed::resident::ResidentIdentity` | `kxed::resident::DeclaredResident`，字段不变 |

由宏生成或只供框架装配使用的接线仍沿用 `identity` 这个名字，应用写 `#[task]` 时不直接构造或读取它们：`TaskDeclaration::identity`、`CronTarget::identity` 与 `TaskRouteAdapter` 的 `RemoteExecuteRequest::identity`，以及 SQL 表的 `identity` 列与 Redis 记录字段；`TaskDeclaration` 现在叫 `TaskRegistration`，见 [task-resident-names](#task-resident-names)；这几个 Rust 字段后来也改名 `name`，存储的列与字段不变，见 [task-declared-name-fields](#task-declared-name-fields)。

`#[task]` 与 `#[dispatch]` 重名或键冲突的启动报错改用 name 的叫法并给出写法：Task 的报错以 `Task name` 开头、以 `give one of them #[task(name = "..")]` 结尾，dispatch 的报错以 `dispatch name` 或 `dispatch key` 开头、以 `give one of them #[dispatch(name = "..")]` 结尾，原来的结尾是 `give one an explicit identity`。

```bash
rg -n 'DeclaredIdentity|IdentityKind|\.identities\b|identity: |unregistered_identity_records|UnregisteredIdentityRecords|reason="identity"' -g '*.rs' -g '*.sh' -g '*.yaml' -g '*.json'
rg -n 'kxed_event_.*identity|by \(identity\)|labels\.identity|\{\{identity\}\}' -g '*.rs' -g '*.yaml' -g '*.json'
rg -n 'identity_census|IdentityCount|DuplicateIdentity|InvalidIdentity|expected_identity|actual_identity|get_by_identity|ResidentIdentity|task_type\.identity|explicit identity' -g '*.rs' -g '*.sh'
```

迁移：按上面的对应关系改类型名、字段名与 `ConfigReport::names`；按行比对预检输出的脚本把 `identity:` 换成 `name:`；Prometheus 规则、看板与 recording rule 换用新指标名、新告警名与 `reason="name"`，Event 指标的 `by (identity)`、`on (.., identity)`、`{{ $labels.identity }}` 与 `{{identity}}` 图例改写成 `name`。仓库的 `deploy/observability/` 已同步。自定义 `TaskStore` 把 `identity_census` 改名 `name_census` 并返回 `NameCount`，构造 `StoredTaskType` 与读写死信扫描条件的地方把 `identity` 换成 `name`；断言启动报错原文的测试与脚本按新文本改。

## session-backend-constructor

引入提交：`ad317500`（2026-10-11）

`SessionPlugin::with_backend` 改名为 `SessionPlugin::backend`，参数与行为不变。Session 的三个入口 `new()`、`sql(store)`、`backend(backend)` 都是构造函数，`with_` 前缀只用于 `AuthPlugin::with_store` 这类接在 `new()` 之后的 builder；数据库 session 写 `new()` 加 `session.backend = "database"`，见 [session-database-one-way](#session-database-one-way)。

```bash
rg -n 'SessionPlugin::with_backend' -g '*.rs'
```

迁移：把 `SessionPlugin::with_backend(` 替换为 `SessionPlugin::backend(`。

## duplicate-capability-composite

引入提交：`0cfddc3d`（2026-10-11）

`PluginError::DuplicateCapability` 新增字段 `composite: Option<&'static str>`：两个提供者里有一个是内嵌了另一方的组合 plugin（例如 `FlyAccountPlugin::database` 内嵌 `SessionPlugin` 与 `AuthPlugin`）时，它是这个组合 plugin 的名字，报错随之写明改法。枚举本身已是 `#[non_exhaustive]`，但这个变体的字段没有，按完整字段解构或构造它的代码编译失败。

```bash
rg -n 'DuplicateCapability \{' -g '*.rs'
```

迁移：解构写成 `PluginError::DuplicateCapability { capability, first, second, .. }`；测试里构造这个变体时补 `composite: None`。

## fly-database-plugin-type

引入提交：`19f8319d`（2026-10-11）

本节提到的预检现在是 `./app config check`，见 [commands](#commands)。

`FlyAccountPlugin::database(accounts)` 改为返回组合 plugin `FlyDatabaseAccountPlugin`（facade 路径 `kxed::plugins::livecell::FlyDatabaseAccountPlugin`，feature `livecell-fly-seaorm`）。`with_access(source)` 与 `guard(AuthGuard)` 只在这个类型上，`FlyAccountPlugin::new(accounts)` 返回的类型只承担账户路由，原来在它上面调用这两个 builder 要到 start 才失败，现在编译失败。它自带数据库 session store，`session.backend` 只能不写或写 `database`（取值见 [backend-explicit](#backend-explicit)），这条判定改为按类型做，`App::plugins_with` 闭包里构造时预检与 start 给出同一结论。

```bash
rg -n 'FlyAccountPlugin\)>|FlyAccountPlugin::new\(.*\)\.(with_access|guard)' -g '*.rs'
```

迁移：把 `plugins_with` 闭包或辅助函数的返回类型由 `kxed::Result<(SeaOrmPlugin, FlyAccountPlugin)>` 改为 `kxed::Result<(SeaOrmPlugin, FlyDatabaseAccountPlugin)>`，并 `use kxed::plugins::livecell::FlyDatabaseAccountPlugin`。`FlyAccountPlugin::new(..).with_access(..)` 或 `.guard(..)` 编译失败时，把这个 builder 移到自己注册的 `AuthPlugin` 上，或改用 `FlyAccountPlugin::database`。

## authz-authorize-result

引入提交：`e6421a6a`（2026-10-11）

`AuthorizationService::authorize` 改为返回 `Result<(), AuthorizationError>`，拒绝时返回新变体 `AuthorizationError::Forbidden`（403、code `forbidden`），handler 写 `.authorize(..).await?` 一步得到 403。原来返回 `Result<bool, AuthorizationError>` 的方法改名为 `allows`，留给需要按结果分支的调用方。这两个方法后来改名为 `authorize_path` 与 `allows_path`，返回类型不变，见 [authz-path-methods](#authz-path-methods)。

```bash
rg -n '\.authorize\(' -g '*.rs'
```

迁移：`let allowed = service.authorize(..).await?; allowed.then_some(()).ok_or_else(AppErr::forbidden)?;` 改为 `service.authorize(..).await?;`；需要 `bool` 的地方改调 `allows`，它在拒绝时返回 `Ok(false)`，非法路径与 grants 故障仍返回错误。`AuthorizationError` 是 `#[non_exhaustive]`，match 本来就带通配臂；通配臂把错误映射成 5xx 的代码要单独处理 `Forbidden`，否则拒绝会被当成服务端故障返回。

## auth-builder-impl-trait

引入提交：`ba9cbef4`（2026-10-11）

`AuthPlugin::with_store`、`AuthPlugin::with_access`、`AuthGuard::with_store`、`AuthGuard::with_access` 改收 `impl AuthStore` 与 `impl GuardAccess`，内部再包 `Arc`；`AuthStore` 与 `GuardAccess` 对 `Arc<T>` 实现，传 `Arc<T>` 的旧写法照常编译；`Arc<dyn AuthStore>` 改为 `SharedAuthStore::new(store)`，见 [auth-store-async](#auth-store-async)。

```bash
rg -n 'with_store\(Arc::new|with_access\(Arc::new' -g '*.rs'
```

迁移：不需要改动。`with_store(Arc::new(store), v)` 可简写为 `with_store(store, v)`，`with_access(Arc::new(source))` 可简写为 `with_access(source)`。

## session-backend-database

引入提交：`22768e37`（2026-10-11）

已并入 [session-database-one-way](#session-database-one-way)，`session.backend = "database"` 与 `SessionBackendKind::Database` 按该节改。

## seaorm-feature-auth-storage

引入提交：`ca516ab0`（2026-10-11）

facade 的 `seaorm-sqlite`、`seaorm-postgres`、`seaorm-mysql` 在开了 `auth` 或 `session` 时同时打开 `kxed-plugin-auth` 与 `kxed-plugin-session` 的同名驱动存储。只开 `livecell-fly-seaorm` 加 `seaorm-*` 的应用由此编入认证存储池占满时的探测连接复查，`kxed::plugins::auth::SqlAuthStore` 与 `kxed::plugins::session::SqlSessionStore` 也随之可用。

```bash
rg -n 'auth-(sqlite|postgres|mysql)|session-(sqlite|postgres|mysql)' -g 'Cargo.toml'
```

迁移：只开 `livecell-fly-seaorm` 加 `seaorm-*` 时，认证与 session 存储随之编入，不用再单独开 `auth-*` 或 `session-*`；已开的照常生效。

## task-spec-name

引入提交：`5b55f68d`（2026-10-11）

`TaskSpec::IDENTITY` 改名 `TaskSpec::NAME`，与 Event、Resident、guard 的 `NAME` 一致。值仍是 `#[task(name = "..")]` 声明的名字，缺省为类型名；死信与 backlog 的 `name` 筛选填的就是它。

```bash
rg -n '::IDENTITY\b' -g '*.rs'
```

迁移：把 `T::IDENTITY` 换成 `T::NAME`，例如 `DeadLetterQuery { name: Some(ChargeCard::NAME.to_owned()), .. }`。

## async-app-traits

引入提交：`3c5c0a52`（2026-10-11）

Livecell、SDUI 与 Fly 里应用实现的异步 trait 统一写成 `async fn`：`LiveComponent`、`RecordSource`、`NavigationAccess`、`TreeLoader`、`GlobalSearchSource` 与 `AccountService`，与 `GuardAccess`（见 [guard-access-async](#guard-access-async)）、`PanelAccess`、`ResourceContract` 的写法一致。删除 `RecordFuture`、`DetailFuture`、`TreeFuture`、`SearchFuture`、`NavigationBatchFuture` 与 `AccountFuture`。这些 trait 不再是 trait object，需要装箱持有时用新增的 `SharedRecordSource`、`ComponentBox` 与 `SharedAccountService`，三者都由 `new(..)` 构造；`SharedRecordSource` 另有 `From<S: RecordSource>`。`ResourceContract::records` 返回 `SharedRecordSource`，表格与列表 state 收 `impl Into<SharedRecordSource>`。`SharedRecordSource` 引入时名为 `Records`，改名见 [online-local-shared-names](#online-local-shared-names)。

```bash
rg -n 'RecordFuture|DetailFuture|TreeFuture|SearchFuture|NavigationBatchFuture|ComponentFuture<|Box<dyn LiveComponent>|dyn (RecordSource|AccountService)' -g '*.rs'
```

改前：

```rust
fn event<'a>(&'a mut self, event: ComponentEvent, context: &'a mut EventContext<'_>) -> ComponentFuture<'a> {
    Box::pin(async move { BODY })
}

fn records(&self, viewer: &Viewer) -> Arc<dyn RecordSource> {
    Arc::new(MemoryRecords::new(rows))
}
```

改后：

```rust
async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
    BODY
}

fn records(&self, viewer: &Viewer) -> SharedRecordSource {
    SharedRecordSource::new(MemoryRecords::new(rows))
}
```

迁移：`fn x<'a>(&'a self, ..) -> XFuture<'a> { Box::pin(async move { BODY }) }` 改为 `async fn x(&self, ..) -> Result<..> { BODY }`，删掉 Future 别名的 import；`Arc<dyn RecordSource>` 改为 `SharedRecordSource`，`Arc::new(source)` 改为 `SharedRecordSource::new(source)` 或 `source.into()`，`records.load(&query).await` 写法不变；`Box<dyn LiveComponent>` 改为 `ComponentBox::new(component)`；自己装箱持有 `AccountService` 的地方改为 `SharedAccountService::new(service)`，`FlyAccounts::new` 直接收实现类型。

## guard-access-async

引入提交：`7caeea58`（2026-10-11）

`GuardAccess::grants` 改为 `async fn`，删除 `AccessFuture`，与同一认证教程里 `AuthSessionValidator` 的写法一致。`GuardAccess` 不再是 trait object：`AuthPlugin::with_access` 与 `AuthGuard::with_access` 直接收实现类型，自己装箱持有时用新增的 `SharedGuardAccess::new(access)`，同一个来源注册到多个 guard 时传它的 `Arc`。没有注册来源的 guard 第一次被检查时写一条 `guard has no GuardAccess source` 的 warn。

```bash
rg -n 'AccessFuture|dyn GuardAccess' -g '*.rs'
```

改前：

```rust
fn grants<'a>(&'a self, identity: &'a Identity) -> AccessFuture<'a> {
    Box::pin(async move { Ok(Grants::new(roles, permissions)?) })
}
```

改后：

```rust
async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
    Ok(Grants::new(roles, permissions)?)
}
```

迁移：按上面改写，从 import 删掉 `AccessFuture`，加入 `AccessError`；`Arc<dyn GuardAccess>` 改为 `SharedGuardAccess::new(access)` 或直接传实现类型。

## ws-identity-revalidation

引入提交：`7caeea58`（2026-10-11）

已并入 [require-identity-async](#require-identity-async)，WebSocket 连接上的身份复查按该节改。

## require-identity-async

引入提交：`7caeea58`（2026-10-11）、`d0154515`（2026-10-11）、`5a2b4a1a`（2026-10-11）

`AppCtx`、`Ws` 与 `AppCtxAccess` 的 `require_identity()`、`require_identity_for(guard)` 改为 async，与 `grants()`、`require_role`、`require_permission` 一致。`require_identity_for` 现在叫 `require_identity_of`，见 [select-by-name-of](#select-by-name-of)。

| 位置 | 行为 |
|---|---|
| HTTP 请求 | 直接返回准入时认证的身份，不访问认证存储 |
| WebSocket 连接 | 这五个方法每次调用都按认证记录复查升级请求的身份：token 过期或 session 已撤销返回 401 `unauthorized`，认证存储不可用返回 503 `authentication_unavailable`；原来只按升级时的身份判定，登出或撤销之后仍然放行 |
| 经 `socket.app()` 交给辅助函数 | 与连接上同样复查；原来的同步 `require_identity` 只查本地到期，登出或撤销后仍放行，现在返回 401 |

WebSocket 上的复查同时记录活动，只用 WebSocket 的客户端靠这些检查延长 cookie session 的闲置期限 `auth.stateful.session_idle`（现名见 [account-commands-and-keys](#account-commands-and-keys)）。`Ws` 上的同名固有方法删除，`socket.require_identity().await` 改由 `AppCtxAccess` 提供，经 prelude 的代码写法不变；不经 prelude 时应用写 `use kxed::app::AppCtxAccess as _;`，只依赖 kxed-core 的 plugin 写 `use kxed_core::AppCtxAccess as _;`，否则编译报 E0599。

自己实现认证 plugin 并发布 `kxed_core::access::IdentityRevalidation` 的代码另有一处变化：`IdentityRevalidation::new` 的闭包改收 `(Arc<Identity>, Initiator)`，`still_valid` 同样多一个 `Initiator` 参数。`Initiator::Client` 是客户端消息触发的检查（WebSocket 上的 `require_identity`、`grants`、`require_*`），应记录活动；`Initiator::Server` 是服务端推送触发的检查（带身份的 SSE），只复查、不延长闲置期限。使用 `AuthPlugin` 的应用不受这一处影响。

```bash
rg -n 'require_identity(_for)?\([^)]*\)\?' -g '*.rs'
rg -n 'socket\.require_identity(_for)?\(' -g '*.rs'
rg -n 'IdentityRevalidation::new|still_valid\(' -g '*.rs'
```

改前：

```rust
let identity = socket.require_identity()?;
IdentityRevalidation::new(move |identity| async move { check(&identity, true).await })
```

改后：

```rust
let identity = socket.require_identity().await?;
IdentityRevalidation::new(move |identity, initiator| async move {
    check(&identity, initiator == Initiator::Client).await
})
```

迁移：`ctx.require_identity()?` 与 `socket.require_identity()?` 改为 `.await?`，`require_identity_for(guard)?` 同样补 `.await`；调用它的同步辅助函数改成 `async fn`，调用处补 `.await`。长连接里需要随登出失效的判定，在处理每条消息时调用这些方法，不要只在连接建立时判定一次。自写认证 plugin 的复查闭包补第二个参数，按 `Initiator` 决定是否记录活动；直接调用 `still_valid(identity)` 的地方补 `Initiator::Client` 或 `Initiator::Server`。

## auth-store-async

引入提交：`1310bad4`（2026-10-11）

`AuthStore` 的 8 个存储方法（`health`、`issue`、`replace`、`rebind`、`load`、`list`、`revoke`、`prune`）改为返回 `impl Future + Send`，同步的 `is_process_local` 不变，实现方直接写 `async fn`，删除 `AuthFuture`，与 `AuthSessionValidator`、`GuardAccess` 的写法一致。`AuthStore` 不再是 trait object：`with_store` 照常收实现类型或 `Arc<T>`，要装箱传递时用新增的 `SharedAuthStore::new(store)`；`AuthSessions::new` 改收 `impl AuthStore`。

```bash
rg -n 'AuthFuture|dyn AuthStore' -g '*.rs'
```

改前：

```rust
fn load<'a>(&'a self, id: &'a str, now: i64, touch: bool) -> AuthFuture<'a, Option<StoredAuthSession>> {
    Box::pin(async move { BODY })
}
```

改后：

```rust
async fn load(&self, id: &str, now: i64, touch: bool) -> Result<Option<StoredAuthSession>, AuthError> {
    BODY
}
```

迁移：每个方法按上面改写，从 import 删掉 `AuthFuture`；`Arc<dyn AuthStore>` 改为 `SharedAuthStore`。

## session-backend-async

引入提交：`43ca3c63`（2026-10-11）

`SessionBackend` 的 `create`、`save`、`load`、`delete` 改为返回 `impl Future + Send`，实现方直接写 `async fn`，不再加 `#[async_trait]`；删除 `kxed_plugin_session::async_trait` 与 `kxed::plugins::session::async_trait` 再导出。

```bash
rg -n 'session::async_trait|impl SessionBackend for' -g '*.rs'
```

迁移：删掉 `impl SessionBackend for X` 上方的 `#[async_trait]` 及其 import，方法体不变。

## livecell-navigation-async

引入提交：`2f939bab`（2026-10-11）

`NavigationAuthorizer::authorize` 改为 `async fn`，删除 `NavigationDecisionFuture`；`LivecellRuntime::navigation_authorizer` 改收 `impl NavigationAuthorizer`。`NavigationItem::visible_for` 改收普通 async 闭包 `Fn(Viewer) -> impl Future<Output = Result<bool, String>>`，`NavigationVisibility` 与 `NavigationAccessFuture` 不再公开。`UploadFuture`、`UploadDiscardFuture` 不再公开，`UploadHandler::new` 与 `on_discard` 照常收闭包。

```bash
rg -n 'NavigationDecisionFuture|NavigationVisibility|NavigationAccessFuture|UploadFuture|UploadDiscardFuture|navigation_authorizer\(Arc' -g '*.rs'
```

改前：

```rust
item.visible_for(Arc::new(|viewer| Box::pin(async move { allowed(viewer).await })))
```

改后：

```rust
item.authorize_with(|viewer| async move { allowed(&viewer).await })
```

迁移：`fn authorize<'a>(&'a self, request: NavigationAuthorizeRequest<'a>) -> NavigationDecisionFuture<'a>` 改为 `async fn authorize(&self, request: NavigationAuthorizeRequest<'_>) -> NavigationDecision`；`runtime.navigation_authorizer(Arc::new(x))` 改为 `runtime.set_navigation_authorizer(x)`（安装器的现行名见 [livecell-runtime-installers](#livecell-runtime-installers)）；`visible_for` 的闭包收 viewer 的副本，直接返回 async 块（现行名 `authorize_with` 见 [sdui-navigation-closures](#sdui-navigation-closures)）。

## identity-revalidation-initiator

引入提交：`5a2b4a1a`（2026-10-11）

已并入 [require-identity-async](#require-identity-async)，`IdentityRevalidation` 闭包的 `Initiator` 参数按该节改。

## commands

引入提交：`0b1a79ad`（2026-10-11）

应用 binary 自带运维命令：`#[kxed::main]` 记下命令行，`App::run()` 与 `App::supervise()` 不带参数或带 `serve` 时启动服务，带子命令时执行一条命令后退出。随之有四处变化：

| 删除或改变 | 改用 |
|---|---|
| 环境变量 `KXED_CONFIG_CHECK=1` 触发的预检 | `./app config check`，报告与退出码 0/78 不变，另有 `--json`；「命令分支按改写后的配置预检」一并删除，预检只检查 serve 会用的配置 |
| `App::run_command(command)` 与 `main` 里按 `std::env::args` 的分支 | `#[derive(Command)]` 加 `impl Command`，见 [运维命令教程](guide/09-commands.md)；死信重放、Cron 列表这类常用操作直接用内建的 `task dead retry`、`cron list` |
| `#[kxed::main]` 接受不写返回类型的 `async fn main()` | 只接受 `async fn main() -> kxed::Result<()>`，否则编译失败；进程退出码由框架给出，serve 启动时的配置错误退出 78，其他启动失败退出 1 |
| 命令进程的日志写 stdout、缺省 `info` | 写 stderr、缺省 `warn`，`-v` 提到 info；stdout 只有命令结果 |

```bash
rg -n 'KXED_CONFIG_CHECK|run_command|std::env::args' -g '*.rs' -g '*.toml' -g '*.yaml' -g '*.env' -g 'Dockerfile' -g '*.service' -g '*.sh'
```

改前：

```rust
#[kxed::main]
async fn main() -> kxed::Result<()> {
    let app = build_app();
    match std::env::args().nth(1).as_deref() {
        Some("replay-dead-letters") => {
            app.run_command(|ctx| async move { Ok(replay(ctx).await?) }).await?;
            Ok(())
        }
        _ => app.run().await,
    }
}
```

改后：

```rust
#[kxed::main]
async fn main() -> kxed::Result<()> {
    build_app().run().await
}
```

```rust
/// 重放全部死信。
#[derive(Command)]
#[command(name = "orders replay")]
pub struct ReplayOrders {}

impl Command for ReplayOrders {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let replayed = replay(ctx).await?;
        Ok(Record::new().field("replayed", replayed).into())
    }
}
```

部署改前：

```dockerfile
RUN KXED_CONFIG_CHECK=1 /usr/local/bin/my-app
```

改后：

```dockerfile
RUN /usr/local/bin/my-app config check
```

迁移：Dockerfile 与脚本里的预检改成 `<binary> config check`；自写的 systemd unit 写 `ExecStart=/bin/sh -c '<binary> config check && exec <binary>'` 并加 `RestartPreventExitStatus=78`，预检写在 `ExecStartPre` 时配置错误会每个 `RestartSec` 重跑一次，见 [EC2 部署的存活探测与自动重启](../deploy/ec2/README.md#存活探测与自动重启)；`main` 删掉命令行分支，原来的命令体搬进 `impl Command`，只读配置的命令加 `#[command(offline)]`；没有写返回类型的 `#[kxed::main]` 补上 `-> kxed::Result<()>` 并返回 `Ok(())`；采集命令输出的脚本改读 stdout，日志从 stderr 收。测试里执行命令用 `testing` feature 的 `App::call(argv)`。

## method-route

引入提交：`0b1a79ad`（2026-10-11）、`abd5bc48`（2026-10-11）

prelude 与 `kxed::http` 的 `get`、`post`、`put`、`patch`、`delete`、`head`、`options` 改为 kxed 自己的包装，返回 `kxed::http::MethodRoute`，它记下注册了哪些方法，`./app routes` 据此列出 METHOD。`Router::route` 只收 `MethodRoute`，链式 `get(a).post(b)` 与 `.layer(..)` 写法不变。原生 `kxed::axum::Router` 不收 `MethodRoute`。

```bash
rg -n 'axum::routing::|MethodRouter|Router::new\(\)\.route' -g '*.rs'
```

改前：

```rust
use kxed::prelude::*;

let native = kxed::axum::Router::new().route("/stats", get(stats));
```

改后：

```rust
use kxed::prelude::*;

let native = kxed::axum::Router::new().route("/stats", get(stats).into_axum());
```

迁移：交给原生 axum `Router` 的地方写 `.into_axum()`，或改用 `kxed::axum::routing::get`；把 `axum::routing::MethodRouter` 传给 kxed `Router::route` 的地方改用 kxed 的 `get` 等函数；需要 `route_layer`、`fallback` 等其余 axum 组合时用 `MethodRoute::map_axum`。

把 `kxed::axum::routing::any(h)` 传给 `Router::route` 的地方改成 `use kxed::http::any;` 后的 `router.route(path, any(h))` 或 `router.any(path, h)`；`on(MethodFilter::GET.or(MethodFilter::POST), h)` 改用 `kxed::http::{on, MethodFilter}`。

`get_service(..)` 等已经是 axum `MethodRouter` 的值写 `router.route(path, MethodRoute::from_axum(get_service(svc)))`，`routes` 里列出路径，METHOD 为 `*`。

## node-stat-kind

引入提交：`c2276880`（2026-10-11）

`stat --cluster` 新增 Fabric wire kind `KIND_NODE_STAT = 31`，`KIND_RESERVED` 由 31 提到 32，`#[dispatch]` 共用的 `DISPATCH_KIND`（`KIND_RESERVED + 1`）由 32 变为 33，`HELLO_VERSION` 抬到 12。版本 11 与 12 的进程建不成 Fabric session。只有自建 assembly、直接用 `kxed_fabric` kind 常量的代码要改。

```bash
rg -n 'KIND_RESERVED|HELLO_VERSION' -g '*.rs'
```

改前：

```rust
const MY_KIND: u16 = kxed_fabric::KIND_RESERVED + 1;
```

改后：

```rust
const MY_KIND: u16 = kxed_fabric::KIND_RESERVED + 1; // 现在是 33
```

迁移：滚动升级不能混跑新旧版本，整批替换全部进程；写死 31 或 32 的自建 kind 改为相对 `KIND_RESERVED` 计算。

## fly-new-account-path

引入提交：`0c19cd7f`（2026-10-11）

`NewAccount` 从 `kxed::plugins::livecell::fly::seaorm::account` 移到 `kxed::plugins::livecell::fly::account`，与新增的 `AccountAdmin` 合同同在账户模块，不再要求 `seaorm` feature。旧路径删除。

```bash
rg -n 'seaorm::account::\{?[^;]*NewAccount' -g '*.rs'
```

改前：

```rust
use kxed::plugins::livecell::fly::seaorm::account::{NewAccount, PasswordParams};
```

改后：

```rust
use kxed::plugins::livecell::fly::account::NewAccount;
use kxed::plugins::livecell::fly::seaorm::account::PasswordParams;
```

迁移：按上面改 `use`；自定义 `AccountService` 想支持 `fly tenant/user/member/totp` 命令时实现 `AccountService::admin`，缺省 `None` 时这些命令报错退出。这个小节引入时它返回 `Some(&dyn AccountAdmin)`，后来改为 `Some(AccountAdminRef::new(self))`，现在的写法见 [account-admin-async](#account-admin-async)；方法名后来改为 `admin_ref`，见 [fly-admin-ref](#fly-admin-ref)。

## cron-read-error-not-copy

引入提交：`489f7dbb`（2026-10-11）

`CronReadError` 新增 `UnknownTask(String)`（`TaskService::cron_schedules_named` 收到未注册的名字，404 `task_not_found`）并去掉 `Copy`，仍是 `Clone`。`TaskStore` 新增带缺省实现的 `dead_census()`，返回 `Vec<kxed_task::storage::DeadCount>`；缺省实现逐页翻 `list_dead`。`cron_schedules_named` 现在叫 `cron_schedules_by_name`，见 [task-resident-names](#task-resident-names)。

```bash
rg -n 'CronReadError|impl TaskStore for' -g '*.rs'
```

改前：

```rust
let copied = error;
report(error);
```

改后：

```rust
let copied = error.clone();
report(error);
```

迁移：按值复制 `CronReadError` 的地方改成 `.clone()`，穷尽 `match` 补 `UnknownTask` 或通配臂；包装其他存储的 `TaskStore` 实现把 `dead_census` 转发给内层，才能用上 SQL 与 Redis 的聚合计数。

## seaorm-command-process

引入提交：`0b1a79ad`（2026-10-11）

`SeaOrmPlugin::migrate::<M>(lock)` 登记的迁移只在服务进程启动时自动执行，执行运维命令的命令进程不再迁移；迁移改由 `./app migrate status`、`migrate up [--steps N]` 与 `migrate down [--steps N]` 管理，三者共用同一把迁移锁；这三条命令只在打开 `seaorm-migration` feature 并注册了 `SeaOrmPlugin` 时出现。应用自己的启动档命令遇到表还没迁移时，先运行 `migrate up` 或先启动一次服务。

```bash
rg -n 'migrate::<|migrate_serialized' -g '*.rs'
```

改前：

```bash
./app replay-dead-letters   # 命令分支启动时顺带迁移
```

改后：

```bash
./app migrate up
./app task dead retry --all
```

迁移：部署流程里依赖「管理命令顺带迁移」的步骤改为先跑 `migrate up`；用 `migrate_serialized` 在 `plugins_with` 里自己迁移的应用，每条启动档命令仍会执行闭包里的迁移，也没有 `migrate` 命令可用：把闭包改成只连库与构造，返回 `SeaOrmPlugin::from_connection(db).migrate::<Migrator>(lock)`，闭包里的种子写入改成迁移或运维命令，写法见 [Fly 教程的接线](FLY-GUIDE.md#接线)。

## command-output

引入提交：`2f1c5189`（2026-10-11）、`ff9c94f2`（2026-10-11）、`0d488892`（2026-10-11）、`4a148b37`（2026-10-11）

`kxed::prelude` 不再导出 `Table`、`Record`、`Cell`，命令文件从 `kxed::command` 引入。`Table::row` 与 `push` 改收 `IntoRow`：元组（1 到 12 元，各格经 `Into<Cell>`）、`[Cell; N]` 与 `Vec`，不再收任意迭代器。只实现 `Display` 的值写 `Cell::display(value)`，可空的写 `Cell::opt(value)`。

```bash
rg -n 'Table::new|Record::new|Cell::' -g '*.rs'
```

改前：

```rust
use kxed::prelude::*;

table.push([Cell::from(order.id.to_string()), Cell::from(order.name), Cell::from(order.total)]);
```

改后：

```rust
use kxed::command::{Cell, Record, Table};
use kxed::prelude::*;

table.push((Cell::display(order.id), order.name, order.total));
```

内建命令的输出有四处变化：

| 输出 | 变化 | 脚本改法 |
|---|---|---|
| `routes --json` | 从数组改为 `{"items": [..], "unlisted_plugins": [..]}`，`unlisted_plugins` 列出没有实例、路由要启动后才存在的 plugin 类型名 | `.[]` 改成 `.items[]` |
| `about --json` 的 `ws` | 只在会单独绑定 WebSocket 时给出地址，否则为 null | 接受 null |
| management `GET /stat` | 与 `/metrics` 共用 scrape 通道，快照并发占满时返回 503 | 处理 503 并重试 |
| `config show` | 键名兜底新增 `passphrase`、`authorization`、`bearer`、`dsn`，忽略结尾的 `base64`、`b64`、`pem`、`hex`；scheme 之后没有 `:` 的 URL userinfo 整段遮掉 | 依赖这些值明文的脚本改读配置源，词表见 [配置参考](CONFIGURATION.md) |

迁移：按搜索式找到只引入了 prelude 的命令文件补 `use`；原来的 `[Cell::from(a), Cell::from(b)]` 与 `[a.into(), b.into()]` 仍可用；把迭代器直接传给 `push`、`row` 的地方先 `.collect::<Vec<_>>()`。

## command-exit

引入提交：`2f1c5189`（2026-10-11）

命令进程的退出码按错误的类别判定，不再读 `AppErr` 的 code 文本：只有 `usage_error(..)` 是 64，503 或 `NotExecuted` 一类是 69，命令冲突与 panic 是 70，配置错误是 78，信号是 130，其余是 1。业务错误自取 `usage`、`config`、`panic`、`interrupted` 等 code 不再改变退出码。

命令体里 `AppErr::internal(detail)`、`std::fs::read(path)?`、`ctx.config::<T>()?` 的原文出现在 `error:` 行与 `--json` 的 message 里，HTTP 响应体仍是 `internal error`；`ConfigError` 以 78 退出。命令体成功而停机收尾失败时 stdout 有完整结果，stderr 有一条以 `command "<name>" completed` 开头的错误，退出码 1：看到这条不要重跑。

```bash
rg -n 'INTERNAL_SERVER_ERROR|with_code\("(usage|config|panic|interrupted)"\)|ArgSpec \{' -g '*.rs'
```

改前：

```rust
let failed = |error: std::io::Error| AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string());
let body = std::fs::read(&self.path).map_err(failed)?;
if self.ids.is_empty() && !self.all {
    return Err(usage_error("pass an id or --all"));
}
```

改后：

```rust
let body = std::fs::read(&self.path)?;
```

```rust
#[arg(required_unless = "all")]
ids: Vec<TaskId>,
#[arg(long)]
all: bool,
```

迁移：删掉只为让运维看到原因而手写的 500 包装，直接用 `?`；要脱敏的错误（例如带连接串的数据库错误）保留自己的固定文案。靠业务 code 文本得到 64、78 的脚本改用 `usage_error(..)` 或按新的退出码分流。「二选一必填」从命令体里的判断改成字段属性 `#[arg(required_unless = "..")]`，缺参数在确认提示之前以 64 报出。手写 `ArgSpec { .. }` 的代码补 `required_unless: &[]`；`validate_as` 删除，`validate_in` 改为对已解析的值核对范围。

## task-commands-storage

引入提交：`48f7dd78`（2026-10-11）

`task list`、`task show`、`task cancel`、`task dead list/retry/purge`、`cron list`、`cron run` 与不带 `--remote` 的 `stat`，在本进程没有与服务进程共享的 Task 存储时以 503、code `task_process_local` 拒绝，退出 69；此前写一条 warn 并输出空结果。成因有三种，前两种的 stderr 以 `Task storage is not open in this process` 开头，第三种以 `Task storage is an in-memory SQLite database` 开头：

- 应用没有 Task 声明与 durable Event 订阅者。这时只有非缺省的 SQL URL 会打开存储，缺省文件、内存 SQLite 与 Redis URL 都不打开。
- TaskPlugin 被装成内存模式。
- 应用有声明，`tasks.storage.url` 是内存 SQLite。存储打开了，但每个进程各有一份。

同一批变化：

| 命令 | 变化 |
|---|---|
| `task dead list/retry/purge --name` | 名字不属于任何声明、别名或现存死信时以 64 拒绝 |
| `task dead retry`、`task dead purge` | 缺少 id 与 `--all` 时由参数解析以 64 报出，发生在确认提示之前 |
| `task dead list --all` | 一次至多读 10000 行，未读完时结果带 `next`；`--all --after <cursor>` 续读，两者不再互斥 |
| 本机 `stat` | 积压、死信、Cron 三段各自读取：一段失败时它的字段为 null、退出 1，原因在文本模式是 stderr 的 `note:` 行、在 `--json` 是文档里的 `errors` 数组（没有失败时为空数组）；三段都失败才以 69 报错 |
| `about` 的 `task_storage` | 存储不会打开时显示 `not opened`，此前总是显示 URL 的 scheme |
| `stat` 的 `cron_next_schedule` | 无名计划输出计划 id（此前是 `<task>/<task>`），值可原样交给 `cron run` |

```bash
rg -n 'task (list|show|cancel|dead)|cron (list|run)|[^-]stat( |$)' -g '*.sh' -g '*.yaml' -g '*.service' -g 'Makefile'
```

改前：

```bash
./app task dead list --all --json > dead.json   # 没有共享存储时得到空数组与退出码 0
```

改后：

```bash
after=""
while :; do
    page=$(./app task dead list --all ${after:+--after "$after"} --json) || exit $?
    printf '%s\n' "$page"
    after=$(printf '%s' "$page" | jq -r '.next // empty')
    [ -n "$after" ] || break
done
```

迁移：把这些命令的空输出当作「没有记录」的脚本改为检查退出码；存储没有打开时声明 Task，是内存 SQLite 时把 `tasks.storage.url` 指向服务进程用的库，只想看运行中进程的快照用 `stat --remote`。读 `stat --json` 的脚本接受计数字段为 null，原因读 `errors`。

本节的 `task_process_local` 后来改名，现行写法见 [error-code-domains](#error-code-domains)。

## account-admin-set-password

引入提交：`fcedcf4c`（2026-10-11）

已并入 [account-admin-async](#account-admin-async)，`AccountAdmin::set_password` 按该节实现。

## command-non-exhaustive

引入提交：`35c72d97`（2026-10-12）

`kxed::command` 的 `Output`、`Cell`、`CommandTier`、`ArgKind` 与 `RouteKind` 加 `#[non_exhaustive]`，跨 crate 的穷尽 `match` 编译失败；`matches!`、`let .. else` 与构造变体不受影响。

```bash
rg -n 'match .*(Output|Cell|CommandTier|ArgKind|RouteKind)|(Output|Cell|CommandTier|ArgKind|RouteKind)::\w+ =>' -g '*.rs'
```

迁移：穷尽 `match` 加通配臂。

## dead-letter-commands-bounded

引入提交：`b0287634`（2026-10-12）

| 命令 | 变化 |
|---|---|
| `task dead retry` | `--json` 从数组改为 `{items, next}`；`--all` 一次至多处理 10000 条，新增 `--after <cursor>` 续接；翻页中途的存储错误不再占一行没有 id 的记录，改为在已重放的行之后写到 stderr 并按该错误退出（存储不可用是 69，此前是 1） |
| `task dead purge` | 中途失败时先输出已清除的 `purged`，再按该错误退出，此前不输出 |

```bash
rg -n 'task dead (retry|purge)' -g '*.sh' -g '*.yaml' -g '*.service' -g 'Makefile'
```

改前：

```bash
./app task dead retry --all --json | jq -r '.[].new_id'
```

改后：

```bash
after=""
while :; do
    page=$(./app task dead retry --all ${after:+--after "$after"} --json) || exit $?
    printf '%s' "$page" | jq -r '.items[].new_id'
    after=$(printf '%s' "$page" | jq -r '.next // empty')
    [ -n "$after" ] || break
done
```

迁移：读 `retry --json` 的脚本改读 `.items`，并按 `next` 续接；把存储错误时的退出码 1 当作「部分重放」的脚本改为区分 1 与 69。

## command-process-refusals

引入提交：`94bfab76`（2026-10-12）

命令进程里四种出站调用从静默成功或等待重试改为立即拒绝，命令以 69 退出，stderr 附一行 note 说明是命令进程拒绝了它们：

| 调用 | 改前 | 改后 |
|---|---|---|
| `ctx.push(uid, event)` | `Ok(false)` | `Rejected(Reject::Closed)`，503、code `closed` |
| `ctx.broadcast(topic, event)` | `Ok(())` | `Rejected(Reject::Closed)` |
| `ctx.resident::<R>(id)` 上的 `call` 与 `notify` | 等完 `residents.call_retry` 后返回 `Unavailable` | 立即返回 `ResidentCallError::Closed` |
| `#[dispatch]` 函数 | 选路后返回 `DispatchError::NoExecutor` | 不选路，直接返回 `DispatchError::NoExecutor` |

```bash
rg -n 'ctx\.(push|broadcast|resident)' -g '*.rs'
```

迁移：命令体里的 `push`、`broadcast`、Resident 调用与 `#[dispatch]` 改为提交一个 Task，在它的 `run` 里做，由服务进程执行；原来忽略 `push` 返回值的写法同样要改。

## command-process-local-database

引入提交：`2aabafd7`（2026-10-12）

`database.url` 是 SQLite 内存库（`sqlite::memory:` 或带 `mode=memory`）时，`migrate status/up/down`、`search status/dead list/dead retry/relay run` 与全部 `fly` 命令以 69 退出并报 `the database is process-local (an in-memory SQLite database); a command process cannot see the serving process's data`；此前它们在命令进程自己的空库上执行并以 0 退出。`fly` 的判定在开了 `livecell-fly-seaorm` 时生效。`App::call` 同样启动一个命令进程，结论相同。`DatabaseCapability` 新增 `is_process_local()` 与 `require_shared(&ctx)`。

```bash
rg -n 'sqlite::memory:|mode=memory' -g '*.rs' -g '*.toml' -g '*.env'
```

迁移：要用这些命令时把 `database.url` 指向 SQLite 文件或共享库；测试里在内存库上调用这些命令的用例改用临时文件（`sqlite://<tempdir>/app.sqlite?mode=rwc`）。应用自己的命令用 `kxed::plugins::seaorm::DatabaseCapability::require_shared(&ctx)?` 得到同一判定。

## account-admin-roster

引入提交：`23153316`（2026-10-12）

已并入 [account-admin-async](#account-admin-async)，`AccountAdmin` 的账户查询与停用方法和 `fly_users.disabled` 列按该节改。

## fly-terminal-prompt

引入提交：`bdea2627`（2026-10-12）

stdin 是终端时 `fly user create`、`fly user password` 不回显地提示输入密码两次并比对，`fly totp import` 提示输入一次密钥；此前终端上以 64 退出，要求从管道给出密码。`fly user password` 在终端上先走破坏性确认再提示，不带 `--force` 也能执行。stdin 不是终端时行为不变：取第一行，`fly user password` 仍要带 `--force`。

```bash
rg -n 'fly (user (create|password)|totp import)' -g '*.sh' -g '*.yaml' -g 'Makefile'
```

迁移：脚本里 stdin 不是终端，不受影响；人工操作不必再建密码文件。

## livecell-forward-command-process

引入提交：`aefa2de5`（2026-10-12）

部署配置写了 `livecell.forward.enabled = true` 时，此前每条启动档命令都在 `LivecellPlugin` build 处失败并报 `Livecell forward requires PUBLIC_CONNECTIONS`（命令进程强制 `server.public.enabled = false`），而 `config check` 通过。现在命令进程把这个键按 `false` 处理，不建转发器。

```bash
rg -n 'KXED__LIVECELL__FORWARD__ENABLED' -g '*.sh' -g '*.yaml' -g '*.env' -g '*.service'
```

迁移：为绕过这个错误给命令单独设的 `KXED__LIVECELL__FORWARD__ENABLED=false` 可以删掉。

## account-admin-async

引入提交：`fcedcf4c`（2026-10-11）、`23153316`（2026-10-12）、`677d54f8`（2026-10-12）

`kxed::plugins::livecell::fly::account::AccountAdmin` 的方法改为 `async fn`，类型别名 `AdminFuture` 删除。`AccountService::admin()` 的返回类型由 `Option<&dyn AccountAdmin>` 改为 `Option<AccountAdminRef<'_>>`，用 `AccountAdminRef::new(self)` 构造，方法名后来改为 `admin_ref()`，见 [fly-admin-ref](#fly-admin-ref)。trait 新增下列必选方法与类型 `AccountRecord`（字段 `id`、`username`、`display_name`、`disabled`、`totp_enabled`），`SeaOrmAccountService` 都已实现：

| 方法 | 合同 |
|---|---|
| `async fn set_password(&self, user: i64, password: &str) -> Result<(), AccountError>` | 不校验当前密码，新哈希与新安全戳同一次写入；账户不存在返回 `Denied`，密码不合长度要求返回 `PasswordRejected` |
| `async fn show_user(&self, username: &str) -> Result<Option<AccountRecord>, AccountError>` | 按用户名查一个账户 |
| `async fn list_users(&self, after: Option<i64>, limit: u64) -> Result<Vec<AccountRecord>, AccountError>` | 按 id 升序，取 id 大于 `after` 的至多 `limit` 个 |
| `async fn set_disabled(&self, user: i64, disabled: bool) -> Result<(), AccountError>` | 停用后登录返回 `Denied`，停用同时换安全戳；账户不存在返回 `Denied` |
| `async fn reset_totp(&self, user: i64) -> Result<(), AccountError>` | 清密钥、待启用状态与恢复码并换安全戳；账户不存在返回 `Denied` |
| `async fn find_tenant(&self, id: &str) -> Result<Option<AccountTenant>, AccountError>` | 按 id 查租户 |
| `fn min_password_chars(&self) -> usize` | 新密码至少要有的字符数，运维命令在报错里写出它 |
| `async fn set_role(&self, user: i64, tenant: &str, role: &str) -> Result<(), AccountError>` | 改已有成员的角色，不是成员返回 `Denied` |

运维命令 `fly user password`（新密码取 stdin 第一行）、`fly user show`、`fly user list`、`fly user disable`、`fly user enable` 与 `fly totp reset` 调用这些方法；`remove_member` 的返回类型与名字校验见 [fly-admin](#fly-admin)；按用户名与按 id 读账户的方法后来改名，见 [account-method-names](#account-method-names)。

参考实现的 `fly_users` 表新增 `disabled` 列。`SeaOrmAccountService::migrations()` 带迁移 `m20261012_000001_fly_users_disabled`，已有的库执行 `migrate up` 或启动一次服务即可，新库上这条迁移发现列已存在直接跳过。不加列时登录与全部账户查询报 `Account service unavailable`，warn 日志带指向迁移的 hint。不经 `migrations()` 管表结构的库按后端手工执行下面一条：

```sql
-- PostgreSQL
ALTER TABLE fly_users ADD COLUMN disabled BOOLEAN NOT NULL DEFAULT FALSE;
-- MySQL 与 TiDB
ALTER TABLE fly_users ADD COLUMN disabled TINYINT(1) NOT NULL DEFAULT 0;
-- SQLite
ALTER TABLE fly_users ADD COLUMN disabled BOOLEAN NOT NULL DEFAULT 0;
```

```bash
rg -n 'impl AccountAdmin for|AdminFuture|fn admin\(' -g '*.rs'
```

改前：

```rust
impl AccountAdmin for MyAccounts {
    fn set_password<'a>(&'a self, user: i64, password: &'a str) -> AdminFuture<'a, ()> {
        Box::pin(self.replace_password(user, password))
    }
}

impl AccountService for MyAccounts {
    fn admin(&self) -> Option<&dyn AccountAdmin> {
        Some(self)
    }
}
```

改后：

```rust
impl AccountAdmin for MyAccounts {
    async fn set_password(&self, user: i64, password: &str) -> Result<(), AccountError> {
        self.replace_password(user, password).await
    }
}

impl AccountService for MyAccounts {
    fn admin(&self) -> Option<AccountAdminRef<'_>> {
        Some(AccountAdminRef::new(self))
    }
}
```

迁移：自己实现 `AccountAdmin` 的应用把每个方法的签名改成 `async fn` 并去掉 `Box::pin`，补上表里缺的方法，`admin()` 改返回 `AccountAdminRef`；`set_password`、`set_disabled` 与 `reset_totp` 在同一次写入里换掉安全戳，让旧凭据失效。使用 `SeaOrmAccountService` 的应用只需按上面给 `fly_users` 加列。

## fly-admin

引入提交：`677d54f8`（2026-10-12）、`9adbfb3c`（2026-10-12）、`7cf90d1f`（2026-10-12）、`17ec81d3`（2026-10-13）

Fly 管理面只经 `FlyAccounts::require_admin()` 取得，它返回 `kxed::plugins::livecell::FlyAdmin`，没有管理面的 service 返回 422。`FlyAdmin` 的方法与 `AccountAdmin` 一一对应并直接返回 `AppErr`：账户不存在是 404，用户名占用是 409，密码与名字不合规是 422，存储不可用是 503。另有 `require_user(username)` 与 `require_tenant(id)`，目标不存在时返回 404。`FlyAccounts::admin()`（返回 `Option<FlyAdmin>`）删除，它与 `AccountService::admin()`（返回 `Option<AccountAdminRef>`）同名而类型不同；后来取句柄的方法改回 `admin()`，契约一侧改名 `admin_ref()`，见 [fly-admin-ref](#fly-admin-ref)。`AccountAdmin` trait 本身的变化见 [account-admin-async](#account-admin-async)，`AccountError` 的新变体见 [account-error-variants](#account-error-variants)。本节的取句柄方法、名字校验函数、错误码与 `fly member role` 命令后来都改了名，现行写法见 [account-method-names](#account-method-names)、[account-error-codes](#account-error-codes) 与 [account-commands-and-keys](#account-commands-and-keys)。

| API | 变化 |
|---|---|
| `AccountAdmin::remove_member`，`AccountAdminRef` 与 `FlyAdmin` 的同名方法 | 返回类型从 `Result<(), AccountError>` 改为 `Result<bool, AccountError>`，`true` 表示删掉了成员关系 |
| `create_tenant`、`add_member`、`set_role` | 校验写进库的名字，不合规返回 `AccountError::InvalidName` |

名字规则：

| 值 | 规则 |
|---|---|
| 租户名、成员角色 | `valid_account_name`，与用户名相同：非空、首尾无空白、不超过 80 个字符、不含控制字符与 Unicode 双向控制符 |
| 租户 id | `valid_tenant_id`：上面的规则，另不能含 `/`，不能是 `.` 或 `..`。租户 id 替换账户 home 里的 `{tenant}` 路径段，这样的 id 没有可达的地址 |

校验只在写入时做，已有的行照常读取、登录与改角色。库里已有的不合规租户 id 不能再加成员；要继续用就建一个合规 id 的租户，把成员加过去。

运维命令：

| 命令 | 变化 |
|---|---|
| `fly user list` | `--json` 由数组改为 `{items, next}`，后面还有账户时带 `next`，把它传给 `--after`；分页约定见 [command-paging-convention](#command-paging-convention) |
| `fly user create` | 用户名占用与名字不合规在提示输入密码之前报出 |
| `fly user password`、`fly user disable`、`fly member remove`、`fly totp reset` | 先校验账户存在再要求确认 |
| `fly tenant create` | 输出 `tenant`、`name`、`changed`；租户已存在且名字相同时 `changed` 为 `false`，名字不同时以 1 退出（`--json` 的 code 是 `fly_tenant_name_differs`），不改名；这三条命令的结果字段后来改名，见 [fly-command-result-fields](#fly-command-result-fields) |
| `fly member add` | 输出增加 `changed`，`role` 是回读到的生效角色；账户已是成员而请求的角色不同时以 409 退出（退出码 1，code `fly_role_differs`），什么都不改，此前以 0 退出并保留原角色；租户不存在以 404 退出，此前写入一条指向不存在租户的成员关系 |
| `fly member role` | 新增：改已有成员的角色，输出 `changed`，不是成员是 404 |
| `fly member remove` | 账户不是这个租户的成员（含写错的租户 id）时以 1 退出并报 `user <name> is not a member of tenant <tenant>`，在确认提示之前；此前输出 `removed: true` 并以 0 退出 |
| `fly tenant create`、`fly member add`、`fly member role` | 名字不合规时在读写账户库之前以 422、code `fly_invalid_name`、退出码 1 结束 |
| `fly totp import` | 成为破坏性命令：终端上先确认，没有终端时要带 `--force` |

```bash
rg -n 'require_admin\(\)|accounts\.admin\(\)|account_error_of' -g '*.rs'
rg -n 'fn remove_member|\.(remove_member|create_tenant|add_member|set_role)\(' -g '*.rs'
rg -n 'fly (user list|member (add|remove|role)|tenant create|totp import)' -g '*.sh' -g '*.yaml' -g 'Makefile'
```

改前：

```rust
let Some(admin) = accounts.admin() else { return Err(missing()) };
let user = admin.create_user(account).await.map_err(account_error_of)?;
```

```bash
./app fly user list --json | jq -r '.[].username'
./app fly member remove alice acme --force && ./app fly member add alice acme admin
./app fly tenant create 'acme/eu' 'Acme EU'
./app fly totp import alice < secret.txt
```

改后：

```rust
let admin = accounts.admin()?;
let user = admin.create_user(account).await?;
```

```bash
./app fly user list --json | jq -r '.items[].username'
./app fly member update acme alice --role admin
./app fly tenant create acme-eu 'Acme EU'
./app fly totp import alice --force < secret.txt
```

`fly member` 的参数后来改过三次，见 [command-target-write-back](#command-target-write-back)、[account-by-id](#account-by-id) 与 [fly-member-role-option](#fly-member-role-option)，改角色的命令名见 [account-commands-and-keys](#account-commands-and-keys)；现行写法见 [fly-member-guard](#fly-member-guard)：租户、账户加 `--role`，应用在账户 plugin 上登记了 `with_roles::<R>()` 时是 `./app fly member update acme alice --role admin`，没有登记时另写 `--manager-role admin`。

迁移：

- `accounts.admin()` 改为 `accounts.require_admin()?`，删掉之后的 `.map_err(account_error_of)`；直接持有 `AccountService` 的调用方见 [livecell-one-way](#livecell-one-way)。并发开户时判断用户名占用，写 `error.code() == Some(USERNAME_TAKEN_CODE)`。
- 自己实现 `AccountAdmin` 的 service 让 `remove_member` 按受影响行数返回 `bool`，并用 `valid_tenant_id` 与 `valid_account_name` 做同样的校验；直接调用 `AccountAdmin` 的代码处理 `AccountError::InvalidName`，不关心 `remove_member` 结果时忽略返回值。
- 读 `fly user list --json` 的脚本改读 `.items` 并按 `next` 翻页；改角色改用 `fly member role`；`fly member add` 之前先 `fly tenant create`；建租户与加成员的脚本确认 id、名字与角色满足上面的规则；`fly totp import` 的脚本补 `--force`。
- 靠重跑保持幂等的脚本：`fly member add` 角色相同时仍以 0 退出；`fly member remove` 把退出码 1 加 `is not a member` 当作已移出。

## account-error-variants

引入提交：`677d54f8`（2026-10-12）

`AccountError` 新增 `UsernameTaken`、`PasswordRejected` 与 `InvalidName`，此前这三种情形都返回 `Conflict`：

| 情形 | 改前 | 改后 |
|---|---|---|
| 用户名已被占用 | `Conflict`，409 | `UsernameTaken`，409，命令的 code 是 `fly_username_taken` |
| 密码不合长度要求 | `Conflict`，409 | `PasswordRejected`，422，命令的报错写出最短长度 |
| 用户名或显示名不合规 | `Conflict`，409 | `InvalidName`，422 |

用户名与显示名用同一条规则 `valid_account_name`：非空、首尾没有空白、不超过 80 个字符（`MAX_ACCOUNT_NAME_CHARS`），不含控制字符与 Unicode 双向控制符。账户页面上密码太短与显示名不合规因此由 409 变为 422。校验函数的现名见 [account-method-names](#account-method-names)。

```bash
rg -n 'AccountError::Conflict' -g '*.rs'
```

迁移：按 `Conflict` 判断用户名占用或密码被拒的代码改为匹配新变体；自己实现 `AccountService` 的应用在这三种情形下返回新变体。库里已有的名字不受影响，下一次改名时才按新规则校验。

## command-check

引入提交：`f1228c59`（2026-10-12）

`Command` 新增缺省方法 `async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr>`，并要求 `Sync`。破坏性命令的顺序改为：参数解析，启动 plugin，`check`，确认提示，`run`；此前确认提示在启动 plugin 之前。没有终端又缺 `--force` 时仍在启动 plugin 之前以 64 结束。

手写 `kxed_core::command::CommandDecl` 的代码要补字段 `check`，`parse` 与 `run` 的装箱类型改为 `ParsedCommand`（`Box<dyn Any + Send + Sync>`）；derive 引用的内部函数由 `erased_run` 改为 `erased_entry`。`CommandDecl` 后来改名，见 [command-registration-name](#command-registration-name)。

```bash
rg -n 'CommandDecl \{|derive\(Command\)' -g '*.rs'
```

改前：

```rust
impl Command for DisableUser {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let user = find(&ctx, &self.username).await?.ok_or_else(|| AppErr::new(StatusCode::NOT_FOUND, "no such user"))?;
        disable(&ctx, user).await?;
        Ok(Output::text("disabled"))
    }
}
```

改后：

```rust
impl Command for DisableUser {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        find(ctx, &self.username).await?.ok_or_else(|| AppErr::new(StatusCode::NOT_FOUND, "no such user"))?;
        Ok(())
    }

    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let user = find(&ctx, &self.username).await?.ok_or_else(|| AppErr::new(StatusCode::NOT_FOUND, "no such user"))?;
        disable(&ctx, user).await?;
        Ok(Output::text("disabled"))
    }
}
```

迁移：命令类型里有不是 `Sync` 的字段（`Cell`、`RefCell`）时换成 `Sync` 的类型，否则 `#[derive(Command)]` 编译失败。破坏性命令把「目标是否存在」的校验搬进 `check`，运维不会先对一条注定失败的命令答 `y`；不写 `check` 的命令行为不变。官方命令 `task dead purge --all --name <写错的名字>`、`auth revoke --guard <不存在的 guard>` 与内存库上的 `migrate down` 因此在确认提示之前报错；auth 认证记录命令的现名见 [account-commands-and-keys](#account-commands-and-keys)。

## route-group-layer

引入提交：`e6d4728c`（2026-10-12）

已并入 [router-layer](#router-layer)，`Router` 与 `RouteGroup` 的作用域类型参数按该节改。

## command-process-emit

引入提交：`204fda5e`（2026-10-12）

已并入 [events](#events)，命令进程里 `ctx.emit` 不执行缺省与 `every_process` 订阅者按该节改。

## fly-member-role

引入提交：`677d54f8`（2026-10-12）

已并入 [fly-admin](#fly-admin)，`fly user list`、`fly member add`、`fly member role` 等命令的变化按该节改；改角色命令的现名见 [account-commands-and-keys](#account-commands-and-keys)。

## serve-global-options

引入提交：`1232b470`（2026-10-12）

| 情形 | 改前 | 改后 |
|---|---|---|
| `serve -v`、`serve -vv`（含不带命令词的 `./app -v`） | 被忽略 | 日志提到 info、debug，盖过 `RUST_LOG` 与 `App::logging` 给的过滤器 |
| `serve --json`、`serve --color <x>`（含不带命令词） | 被忽略 | 以 64 退出；JSON 日志用 `KXED_LOG_FORMAT=json` |
| 命令的全部文本输出 | Unicode 双向控制符原样输出 | 换成 U+FFFD |
| 表格与键值结果的单元格 | 保留换行与制表符 | 换行与制表符也换成 U+FFFD |

```bash
rg -n '(serve|/app) .*--(json|color)|serve "\$@"' -g '*.sh' -g '*.yaml' -g '*.service' -g 'Dockerfile'
```

第二个模式找出把参数原样转给 `serve` 的入口脚本，例如复制自 full-backend 的 `entrypoint.sh`：`docker run <image> --color never` 这类启动参数原来通过预检后被忽略，现在预检通过后 `serve` 以 64 退出。

迁移：启动命令里的 `--json` 与 `--color` 删掉；复制过 `examples/full-backend/entrypoint.sh` 的应用同步到现在的版本，它在预检之前以 64 拒绝这两个选项；启动命令里原来不起作用的 `-v` 现在会打开 info 日志，不需要时删掉。按行、按制表符切分命令文本输出的脚本改读 `--json`。

## command-run-context-by-reference

引入提交：`d9769bdc`（2026-10-12）

`Command::run` 的签名从 `async fn run(self, ctx: AppCtx)` 改为 `async fn run(self, ctx: &AppCtx)`，与 `check`、Task、Resident 和 `#[dispatch]` 一致。`CommandDecl::run` 与 `ErasedCommand::run` 仍按值接收 `AppCtx`，直接调用 `(decl.run)(parsed, ctx)` 的测试代码不用改。`CommandDecl` 后来改名，见 [command-registration-name](#command-registration-name)。

```bash
rg -n 'fn run\(self, .*: AppCtx\)' -g '*.rs'
```

改前：

```rust
impl Command for DisableUser {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        disable(&ctx, &self.username).await?;
        Ok(Output::text("disabled"))
    }
}
```

改后：

```rust
impl Command for DisableUser {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        disable(ctx, &self.username).await?;
        Ok(Output::text("disabled"))
    }
}
```

迁移：把每个 `impl Command` 的 `run` 参数改成 `&AppCtx`，函数体里的 `&ctx` 改成 `ctx`；要把上下文带进 `tokio::spawn` 的地方写 `ctx.clone()`。本文更早小节里的 `run(self, ctx: AppCtx)` 示例是当时的签名，照这一节再改一次。

## plugin-configuration-exit-78

引入提交：`3622b67b`（2026-10-12）

启动因配置类错误失败时，`serve` 以 78 退出（原来是 1），启动档命令也以 78 退出（原来是 69）。配置类包括：

- plugin 的 `build` 与注册阶段的失败、plugin 依赖图错误。
- App 的登记错误与公网暴露检查。
- `ctx.config::<T>()` 的失败与 `Plugin::check_config` 的结论。
- 进程内数据面与 Resident 托管判定。
- `App::provide_with`、`config_rule`、`uses_config` 的失败。

`start` 阶段的其他失败（连不上库、绑不上端口）不变：`serve` 仍是 1，启动档命令仍是 69。`PluginError` 新增 `Config` 变体、`config()`、`into_config()` 与 `is_configuration()`；它是 `#[non_exhaustive]`，新增的变体不影响已有的 match。

```bash
rg -n 'check_config\(' -g '*.rs'
rg -n 'exit|\$\?' -g '*.sh' -g '*.service' -g '*.yaml'
```

改前：

```rust
async fn start(&mut self, ctx: PluginRun) -> PluginResult {
    let probe = ctx.process_local_probe()?;
    self.check_config(&probe)?;
    Ok(())
}
```

改后：

```rust
async fn start(&mut self, ctx: PluginRun) -> PluginResult {
    let probe = ctx.process_local_probe()?;
    self.check_config(&probe).map_err(PluginError::into_config)?;
    Ok(())
}
```

迁移：按退出码分支的部署脚本把 78 当作要改配置、不要重试。自己写的 plugin 在 `start` 里调用 `check_config` 时按上面的写法标成配置类；直接报配置错误用 `PluginError::config("..")`。之后框架改为自己调用 `check_config`，这类调用可以删掉，见 [plugin-preflight-before-build](#plugin-preflight-before-build)。

## cron-list-paged

引入提交：`147b8862`（2026-10-12）

已并入 [command-paging-convention](#command-paging-convention)，`cron list` 分页与 `cron run` 的读取范围按该节改。

## method-route-layer-all-methods

引入提交：`6feb4b17`（2026-10-12）

已并入 [router-layer](#router-layer)，`MethodRoute::layer` 包住整条路由的全部方法按该节改。

## fly-admin-outcomes

引入提交：`9adbfb3c`（2026-10-12）

已并入 [fly-admin](#fly-admin)，`remove_member` 返回 `bool` 与 `fly member remove`、`fly tenant create`、`fly totp import` 的变化按该节改。

## migrate-down-rollback-error

引入提交：`2a7942a8`（2026-10-12）

`SeaOrmMigrations::down` 的返回类型从 `Result<Vec<String>, DbErr>` 改为 `Result<Vec<String>, RollbackError>`。`RollbackError` 有三个字段：`migration`（失败的迁移名，取锁、读状态或提交阶段失败时为 `None`）、`rolled_back`（失败之后库里确实已回滚的迁移，最近执行的在前；PostgreSQL 与 SQLite 的事务整体撤回时为空）、`error`（原始 `DbErr`）；`missing_down()` 表示失败的迁移没有实现 `MigrationTrait::down`，后来改名 `is_missing_down()`，见 [predicate-names](#predicate-names)。它是 `#[non_exhaustive]`，crate 外不能用结构体字面量构造，解构时带 `..`。`down_serialized` 与 `SerializedMigration::down` 仍返回 `DbErr`。

`migrate down` 只能回滚实现了 `down` 的迁移，没有实现时报 `migration <name> has no down()`（`--json` 的 code 是 `migration_no_down`）。`SeaOrmAccountService::migrations()` 的两条迁移现在可以回滚：先删 `fly_users.disabled` 列，再删五张账户表连同其中的数据。

```bash
rg -n 'SeaOrmMigrations|\.down\(' -g '*.rs'
```

改前：

```rust
let rolled_back = migrations.down(1).await.map_err(|error| error.to_string())?;
```

改后：

```rust
let rolled_back = migrations.down(1).await.map_err(|failed| failed.error.to_string())?;
```

迁移：原来对错误调用 `to_string()` 取原因的代码改读 `error` 字段；要用 `migrate down` 的迁移照着 `up` 写出 `down`。

## search-dead-list-paged

引入提交：`ffa3f646`（2026-10-12）

已并入 [command-paging-convention](#command-paging-convention)，`Search::dead_letters` 与 `search dead list` 的分页按该节改。

## dead-purge-bounded

引入提交：`147b8862`（2026-10-12）

`task dead purge --all` 一次运行至多清 10000 条。结果多一个 `more` 字段：为 `true` 时后面可能还有死信，文本模式另写一行 note。清掉的不再列出，所以不需要游标，重跑同一条命令接着清。

```bash
rg -n 'task dead purge' -g '*.sh' -g '*.yaml' -g 'Makefile'
```

改前：

```bash
./app task dead purge --all --force
```

改后：

```bash
while :; do
    page=$(./app task dead purge --all --force --json) || exit $?
    [ "$(printf '%s' "$page" | jq -r '.more')" = true ] || break
done
```

迁移：一次要清到底的脚本在 `more` 为 `true` 时重跑；命令以非零退出时停下，不按输出继续循环。

## search-dead-retry-bounded

引入提交：`0571a621`（2026-10-12）

`Search::replay_dead_letters(index)` 改为 `replay_dead_letters(index, after, limit)`，返回 `DeadLetterReplay { replayed, next, error }` 而不是 `Result<u64, SearchError>`。一次调用至多重放 `limit` 条（上限 `kxed::plugins::search::sync::MAX_REPLAY_ROWS`，10000），只处理调用开始时已有的死信；`next` 非空表示后面还有，把它传回 `after` 继续。被存储错误打断时 `error` 非空，`replayed` 仍是已经放回 outbox 的条数。

`search dead retry <index>` 新增 `--after <id>`，输出新增 `next`。被存储错误打断时先输出已重放的条数，再按那个错误退出，此时 `next` 为空，同一条命令再跑一次即续接；一条都没重放时直接报错。

同一组命令的另外三处变化：

- `search dead list` 的 `--limit` 上限由 1000 改为 256，缺省仍是 64。
- `search dead list` 带 `--after` 读到空页的文案是 `No more dead letters.`，空表仍是 `No dead letters.`。
- `search` 命令缺 `with_sync` 的 422 带 code `search_sync_not_registered`，状态与退出码不变。

```bash
rg -n '\.replay_dead_letters\(' -g '*.rs'
rg -n 'search dead (retry|list)' -g '*.sh' -g '*.yaml' -g 'Makefile'
```

改前：

```rust
let replayed = search.replay_dead_letters("articles").await?;
```

改后：

```rust
use kxed::plugins::search::sync::MAX_REPLAY_ROWS;

let replay = search.replay_dead_letters("articles", None, MAX_REPLAY_ROWS).await;
if let Some(error) = replay.interrupted {
    return Err(error.into());
}
let replayed = replay.replayed;
```

迁移：调用点补 `after` 与 `limit`，再看 `interrupted`（原名 `error`，见 [dead-letter-shapes](#dead-letter-shapes)）、`replayed` 与 `next`。要重放到底的脚本读 `search dead retry --json` 的 `next`，非 null 时带 `--after <next>` 再跑；这条命令后来改为按 id 或 `--all` 二选一，续接写 `--all --after <next>`，输出字段改为 `retried`，见 [search-notify-names](#search-notify-names)。`search dead list --limit` 大于 256 的脚本会以 64 退出，改成不超过 256 并按 `next` 翻页。

## cron-list-undeclared

引入提交：`8f76fc8b`（2026-10-12）

已并入 [cron-catalog](#cron-catalog)，`cron list` 的 `status` 列与遗留计划按该节改。

## task-paging-next

引入提交：`8f76fc8b`（2026-10-12）

已并入 [command-paging-convention](#command-paging-convention)，`next` 只在确有下一页时给出与空页文案按该节改。

## migrate-command-refusals

引入提交：`8e75d813`（2026-10-12）

| 位置 | 变化 |
|---|---|
| `migrate status/up/down` | 没有登记 Migrator 时由 500 改为 422，带 code `migration_not_registered`，退出码仍是 1 |
| `RollbackError` | 新增字段 `state_unknown`：回滚失败后读不出迁移状态时为 `true`，此时 `rolled_back` 不可信，先运行 `migrate status` |

```bash
rg -n 'RollbackError' -g '*.rs'
rg -n 'migrate (status|up|down)' -g '*.sh' -g '*.yaml' -g 'Makefile'
```

改前：

```rust
let RollbackError { migration, rolled_back, error, .. } = failed;
report(migration, rolled_back, error);
```

改后：

```rust
let RollbackError { migration, rolled_back, error, state_unknown, .. } = failed;
if state_unknown {
    warn_state_unknown();
}
report(migration, rolled_back, error);
```

迁移：按 HTTP 状态判断 `migrate` 命令缺 Migrator 的调用方把 500 改成 422，或按 code 判断。读 `rolled_back` 的代码先看 `state_unknown`。

## fly-admin-name-rules

引入提交：`7cf90d1f`（2026-10-12）

已并入 [fly-admin](#fly-admin)，租户名、成员角色与租户 id 的校验规则按该节改。

## command-paging-convention

引入提交：`147b8862`（2026-10-12）、`ffa3f646`（2026-10-12）、`8f76fc8b`（2026-10-12）、`7cf90d1f`（2026-10-12）

分页类运维命令 `task dead list`、`cron list`、`search dead list`、`fly user list` 共用一组约定：`--limit` 缺省 64、上限 256，超过上限以 64 退出；还有下一页时文本模式末行是 `next: <id>`，`--json` 的 `next` 非空，传给 `--after` 取下一页；`next` 只在确有下一页时给出，恰好读满一页且后面没有时为空；带 `--after` 读到空页的文案是 `No more <things>.`，空表仍是 `No <things>.`。自己的分页命令用 `kxed::command` 的 `page_of`、`empty_page`、`assert_page_limits` 与 `PAGE_LIMIT`、`MAX_PAGE_LIMIT`、`MAX_RUN_ROWS` 对齐同一约定。

各命令与 API 的变化：

| 位置 | 变化 |
|---|---|
| `cron list` | 不再一次列出全部计划，各 Task 声明的计划按 id 归并成页；`--json` 从 `[..]` 改为 `{"items": [..], "next": <id 或 null>}` |
| `cron run` | `cron run <计划 id>` 只读那一条计划；`cron run <task>/<name>` 只翻该声明；裸名字才翻全部声明，受 `tasks.storage.startup_timeout` 约束 |
| `search dead list` | 新增 `--after <id>`，`--json` 从数组改为 `{"items": [..], "next": <id 或 null>}`；`--limit` 上限由 1000 改为 256，同批的其他变化见 [search-dead-retry-bounded](#search-dead-retry-bounded) |
| `Search::dead_letters` | 由 `(index, limit)` 改为 `(index, after, limit)`：`after` 为 `None` 时从头读，下一页把上一页最后一条的 `id` 传回 |
| `task dead list` | `next` 不再指向空页 |
| `TaskService::dead_letters`、`requeue_dead_letters` | 返回的 `DeadLetterPage.next` 与 `DeadLetterReplay.next` 只在确有下一页时给出，原来恰好读满一页时给出一个指向空页的游标 |
| `fly user list` | `--limit` 缺省由 100 改为 64，上限由 1000 改为 256，空页文案是 `No more accounts.` 与 `No accounts.`；`--json` 的形状见 [fly-admin](#fly-admin) |

```bash
rg -n '(cron|fly user|search dead|task dead) list' -g '*.sh' -g '*.yaml' -g 'Makefile'
rg -n 'No (dead letters|Cron schedules|accounts)\.' -g '*.sh' -g '*.yaml' -g 'Makefile'
rg -n '\.dead_letters\(|requeue_dead_letters\(' -g '*.rs'
```

改前：

```bash
./app cron list --json | jq -r '.[].id'
./app fly user list --limit 1000 --json
```

```rust
let letters = search.dead_letters("articles", 100).await?;
let page = tasks.dead_letters(query).await?;
let more = page.letters.len() == limit;
```

改后：

```bash
./app cron list --json | jq -r '.items[].id'
./app fly user list --limit 256 --json
```

```rust
let letters = search.dead_letters("articles", None, 100).await?;
let page = tasks.dead_letters(query).await?;
let more = page.next.is_some();
```

迁移：读这些命令 `--json` 的脚本把 `.[]` 改成 `.items[]`，并在 `next` 非空时带 `--after` 续读；`--limit` 大于 256 的脚本改成不超过 256 并按 `next` 翻页，不带 `--limit` 的 `fly user list` 一页由 100 行变成 64 行，同样按 `next` 翻页；按文案判断读完的脚本改看 `--json` 的 `next`。`Search::dead_letters` 的调用点在 `limit` 前补一个 `None`。按「读到空页为止」翻页的代码不受影响；按「读满一页就一定有 `next`」写的断言改成看 `next` 是否为空。

## plugin-preflight-before-build

引入提交：`ddd3129f`（2026-10-12）、`dbec2b32`（2026-10-13）

启动时框架在每个 plugin 的 `build` 之前调用 `Plugin::check_config` 与 `Plugin::process_local_surfaces`（后者交给 `ProcessTopology::check_process_local`）。plugin 不再需要在自己的 `build` 或 `start` 里调用 `self.check_config(..)` 或把 `process_local_surfaces` 的结果交给 `check_process_local`，已有的这两类调用可以删掉。

直接使用 `PluginManager`、没有经 `provide_framework_state` 注入 `ConfigRepository` 的自建 host 按只有缺省值的配置（不读文件、dotenv 与进程环境）执行这一步，拒绝缺省值的 plugin 会让 `build` 以配置错误失败；原来这类 host 在 build 前跳过这一步，被 `check_config` 拒绝的配置照样启动。缺仓库时 `PluginBuild::process_local_probe()` 与 `PluginRun::process_local_probe()` 也返回这份缺省配置，不再报缺 state。facade 的 `App` 与 `PluginHarness` 都注入了仓库，不受影响。

这类失败的阶段从 start 变成 build，错误文案是 `plugin <名> failed during build: ...`，退出码是 78。

同时改为以 78 退出的 `start` 判定：

- TLS 证书与私钥读不到或解析失败、静态目录挂载失败、两个监听写成同一地址。
- `redis.url` 解析失败与连接池参数非法。
- `auth` 的 JWT key 编译失败、匿名路径与 `auth.required_paths` 冲突。
- `authorization` 引用未声明的 guard。
- Fly 账户的 guard 没有 session 认证。
- search 引擎参数解析失败。

连不上库、绑不上端口仍是 `serve` 退出 1、启动档命令退出 69。

```bash
rg -n 'check_config\(|check_process_local\(' -g '*.rs'
rg -n 'PluginPhase::Start|PluginManager::new\(\)' -g '*.rs'
```

改前：

```rust
async fn start(&mut self, ctx: PluginRun) -> PluginResult {
    let probe = ctx.process_local_probe()?;
    self.check_config(&probe).map_err(PluginError::into_config)?;
    self.connect(&ctx).await
}
```

改后：

```rust
async fn start(&mut self, ctx: PluginRun) -> PluginResult {
    self.connect(&ctx).await
}
```

自建 host 注入配置仓库，改前：

```rust
let mut manager = PluginManager::new();
manager.register(OrdersPlugin::new())?;
manager.boot().await?;
```

改后：

```rust
let mut manager = PluginManager::new();
manager.provide_framework_state(ConfigLoader::new().load()?)?;
manager.register(OrdersPlugin::new())?;
manager.boot().await?;
```

迁移：删掉 plugin 里手工的 `check_config` 与 `check_process_local` 调用。自己写的组合 plugin（在 `embedded_plugins` 里列出内嵌 plugin 的）转发内嵌 plugin 的全部 hook，包括 `check_config`、`check_type_config`、`process_local_surfaces`、`ready`、`begin_drain`、`drain` 与 `shutdown`，只转发 `build` 与 `start` 时内嵌 `SessionPlugin`、`AuthPlugin` 的配置判定与 N>1 进程内实现的 fail-closed 判定都不执行，写法见 [Plugin 指南第 3 节](PLUGIN.md#3-plugin-trait-的完整表面)。按 `PluginPhase::Start` 匹配这类错误的代码改成 `PluginPhase::Build`，或改用 `PluginError::is_configuration()`。只能在 `start` 里下结论的配置判定写 `PluginError::config("..")`。

## backend-explicit

引入提交：`0b7150fe`（2026-10-13）

`session.backend`、`cache.backend` 与 `security.rate_limit.backend` 删除取值 `auto`，缺省改为 `memory`。注册了 `RedisPlugin` 并设了 `redis.url` 不再让三者自动改用 Redis，要共享时显式写 `redis`（session 另可写 `database`）。缺连接池或缺 `SeaOrmPlugin` 时 `config check` 预检与启动报同一条错误；配置里仍写 `auto` 的在解析期报错，报错列出合法取值。三个枚举的 `Auto` 变体删除：`SessionBackendKind::Auto`、`CacheBackendKind::Auto`、`RateLimitBackendKind::Auto`。

```bash
rg -n '"auto"|BackendKind::Auto|BACKEND=auto|BACKEND: auto' -g '*.rs' -g '*.toml' -g '*.yaml' -g '*.env'
```

改前：

```toml
# config/redis.toml
url = "redis://redis:6379/0"
```

改后：

```toml
# config/redis.toml
url = "redis://redis:6379/0"

# config/session.toml
backend = "redis"

# config/cache.toml
backend = "redis"

# config/security.toml
[rate_limit]
backend = "redis"
```

环境变量写法是 `KXED__SESSION__BACKEND=redis`、`KXED__CACHE__BACKEND=redis`、`KXED__SECURITY__RATE_LIMIT__BACKEND=redis`。

迁移：原来靠 `auto` 在有 `redis.url` 时选 Redis 的部署，按上面把三项写成 `redis`；写了 `auto` 却没有 Redis 的，删掉这一行；穷举 match 这三个枚举的代码删掉 `Auto` 分支；`SessionPlugin::sql` 与 `SessionPlugin::backend` 原来要求 `auto`，现在要求缺省 `memory`，删掉配置里的 `session.backend`。

## session-database-one-way

引入提交：`22768e37`（2026-10-11）、`0b7150fe`（2026-10-13）

`session.backend` 新增取值 `database`：`SessionPlugin::new()` 把 session 存进 `SeaOrmPlugin` 的库，start 时建表，缺 `SeaOrmPlugin` 或没有编入 SQL 存储时启动失败。`SessionBackendKind` 新增变体 `Database`，穷举 match 它的代码编译失败。数据库 session 只有 `SessionPlugin::new()` 加 `session.backend = "database"` 一种写法，公开构造 `SessionPlugin::database()` 删除；组合 plugin 内嵌的数据库 store 走隐藏入口 `SessionPlugin::embedded_database()`，只给 `FlyAccountPlugin::seaorm` 这类组合 plugin 使用。删除 facade feature `session-sqlite`、`session-postgres`、`session-mysql`，`SqlSessionStore` 与 `session.backend = "database"` 由 `session` 加任一 `seaorm-*` 打开。`session.backend` 的其他取值与缺省值见 [backend-explicit](#backend-explicit)。

```bash
rg -n 'session-sqlite|session-postgres|session-mysql|SessionPlugin::database\(\)|SessionBackendKind::' -g '*.rs' -g 'Cargo.toml'
```

改前，`Cargo.toml` 的 kxed 依赖开 `session-postgres`，代码是：

```rust
App::new().plugin(SeaOrmPlugin::new()).plugin(SessionPlugin::database());
```

改后：

```toml
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["session", "seaorm-postgres"] }

# config/session.toml
backend = "database"
```

```rust
App::new().plugin(SeaOrmPlugin::new()).plugin(SessionPlugin::new());
```

迁移：`session-sqlite` 改为 `session` 加 `seaorm-sqlite`，`session-postgres`、`session-mysql` 同理；`SessionPlugin::database()` 改为 `SessionPlugin::new()` 加 `session.backend = "database"`；穷举 match `SessionBackendKind` 的代码补 `Database` 分支；不经 `SeaOrmPlugin`、自管连接的应用直接依赖 `kxed-plugin-session` 的 `storage-*` feature，用 `SessionPlugin::sql(store)`。

## session-key-digest

引入提交：`0b7150fe`（2026-10-13）

session store 与 Auth 认证记录只存 session id 的 SHA-256 摘要 `SessionKey`：SQL 的 `kxed_session_records.id`、Redis 的 `kxed:session:<SessionKey>` 与认证记录的 `cookie_id` 都是 64 位小写十六进制，record 字节里的 id 固定为 0，读库或备份外流时拼不出 cookie。`SessionBackend` 的 `create`、`save`、`load`、`delete` 第一个参数从 `&Id` 改为 `SessionKey`（`Copy`），`SessionStoreHandle::read` 第一个参数从 `&str` 改为 `SessionKey`。升级后现有 session 与 cookie 登录的认证记录全部失效，用户需重新登录；SQL 旧行由 create 时的过期清理分批删除，Redis 旧键按原到期时间过期；token 登录不受影响。

```bash
rg -n 'impl SessionBackend for|SessionStoreHandle' -g '*.rs'
```

改前：

```rust
impl SessionBackend for MyStore {
    async fn load(&self, id: &Id, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.get(&id.to_string(), max_bytes).await
    }
}
```

改后：

```rust
impl SessionBackend for MyStore {
    async fn load(&self, key: SessionKey, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.get(&key.to_string(), max_bytes).await
    }
}
```

`create`、`save`、`delete` 同样改收 `key: SessionKey`。迁移：自定义 backend 用 `key.to_string()`（64 位小写十六进制）作存储键；直接调 `SessionStoreHandle::read` 的代码改为 `handle.read(SessionKey::of(&id), name)`；这个类型后来改名 `SessionReader`，见 [session-names](#session-names)。

## fly-seaorm-entry

引入提交：`17ec81d3`（2026-10-13）

Fly 账户由 `FlyAccountPlugin::seaorm(base, home)` 一个入口接好：start 时用 `SeaOrmPlugin` 的连接与 `fly.accounts.totp_key`、`fly.accounts.totp_issuer`（缺省 `kxed`）构造 `SeaOrmAccountService`，`.panels(|ready| ..)` 回调（后来改名 `with_panels`，见 [builder-and-error-names](#builder-and-error-names)）拿到 `ready.accounts()` 与 `ready.connection()` 注册 Panel；账户 guard 缺省以当前租户的成员角色作 `GuardAccess`。fly-tenant 示例的 TOTP 密钥变量由 `KXED__FLY_TENANT__TOTP_KEY` 改为 `KXED__FLY__ACCOUNTS__TOTP_KEY`。

```bash
rg -n 'plugins_with|SeaOrmAccountService::new|FlyAccountPlugin::database|impl GuardAccess|TOTP_KEY' -g '*.rs' -g '*.toml' -g '.env*'
```

改前：

```rust
App::new()
    .plugin(livecell)
    .plugins_with(move |config| connect(config, runtime));

async fn connect(config: ConfigRepository, runtime: LivecellRuntime) -> kxed::Result<(SeaOrmPlugin, FlyDatabaseAccountPlugin)> {
    let db = config.config::<DatabaseConfig>()?.connect().await?;
    let service = Arc::new(SeaOrmAccountService::new(db.clone(), key, issuer));
    let accounts = Arc::new(FlyAccounts::new("/account", "/t/{tenant}/orders", service.clone())?);
    Panel::new("admin", "/t/{tenant}", accounts.clone()).register(&runtime)?;
    Ok((
        SeaOrmPlugin::from_connection(db).migrate::<Migrator>(lock),
        FlyAccountPlugin::database(accounts).with_access(MemberRoles(service)),
    ))
}
```

改后：

```rust
let accounts = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/orders")?.with_panels(move |ready| {
    let orders = Orders::new(ready.connection(), ready.accounts())?;
    Panel::new("admin", "/t/{tenant}", ready.accounts())
        .tenant_parameter("tenant")
        .resource(move || orders.clone())
        .register(&runtime)?;
    Ok(())
});
App::new()
    .plugin(livecell)
    .plugin(SeaOrmPlugin::new().migrate::<Migrator>(lock))
    .plugin(accounts)
```

迁移：把应用自建的 TOTP 密钥配置移到 `fly.accounts.totp_key`（环境变量 `KXED__FLY__ACCOUNTS__TOTP_KEY`，取值不变，否则已保存的密钥解不开），issuer 写进 `fly.accounts.totp_issuer`；删掉把成员角色接成 `Grants` 的 `impl GuardAccess` 与 `with_access`；业务 service 里 `SeaOrmAccountService::role(user, tenant)` 改为 `FlyAccounts::member_role(&viewer)`（现名 `member_role_of`，见 [fly-accounts-entry](#fly-accounts-entry)）；`session.backend` 不再要写，写 `redis` 时启动失败。自己构造 service（换 argon2 参数、具名 guard、既有账户系统）的应用保留 `FlyAccountPlugin::database(accounts)` 加 `plugins_with`，它同样缺省带成员角色授权。

## livecell-one-way

引入提交：`c9e293cd`（2026-10-13）

`LivecellAppCtx::get` 与 `LivecellAppCtx::require` 不再公开，页面动作调用 kxed 只写 `call`；`account_error_of` 不再公开；构造函数改名 `ObjectStorePlugin::with_stores` -> `stores`、`LivecellPlugin::with_config` -> `limits`。`ObjectStorePlugin::stores` 后来改回 `with_stores`，与同族 setter 一致，下面「改后」按现行写法给出，见 [object-store-names](#object-store-names)；service 一侧取管理面的方法现名 `admin_ref()`，见 [fly-admin-ref](#fly-admin-ref)。

```bash
rg -n 'app\.(get|require)\(\)|account_error_of|with_stores\(|LivecellPlugin::with_config\(' -g '*.rs'
```

改前：

```rust
let app = self.app.require()?;
app.submit(task).await.map_err(live_error_of)?;
admin.create_user(account).await.map_err(account_error_of)?;
let objects = ObjectStorePlugin::with_stores(stores);
let livecell = LivecellPlugin::with_config(limits)?;
```

改后：

```rust
self.app.call(|app| async move { app.submit(task).await }).await?;
FlyAdmin::from(service.admin_ref().ok_or(missing)?).create_user(account).await?;
let objects = ObjectStorePlugin::with_stores(stores);
let livecell = LivecellPlugin::with_limits(limits)?;
```

迁移：`call` 的失败在页面 `event` 里 `?` 成 `LiveError`，在 Fly Resource service 里 `?` 成 `ResourceError`，并按进程级窗口记错误码；经 `FlyAdmin` 的密码被拒报错会写出最短长度。

## fly-require-admin

引入提交：`17ec81d3`（2026-10-13）

已并入 [fly-admin](#fly-admin)，管理面只经 `require_admin()` 取得按该节改；该方法现名 `admin()`，见 [account-method-names](#account-method-names)。

## task-storage-database-default

引入提交：`7003c0fc`（2026-10-13）

`tasks.storage.url` 没写、开了 `seaorm-*` feature 且 `database.url` 指向 SQL 库（内存 SQLite 除外）时，Task 存储改为业务库，原来落到工作目录下的 `kxed-tasks.sqlite`。`.within(&txn)` 因此不必把同一个 URL 写两遍。升级后 Task 表建在业务库里，`kxed-tasks.sqlite` 中未完成的 Task、Cron 计划与死信不会自动搬过去。显式写了 `tasks.storage.url` 的应用不受影响。沿用的业务库只在应用有 Task 声明或 durable 订阅者时打开，没有的应用（例如只用 SeaORM 与 Fly 的后台）不在业务库里建 Task 表、不多开连接池，也因此不能只靠 `database.url` 写 `emit(..).within(&txn)`。

```bash
rg -n 'TASKS__STORAGE__URL|tasks\.storage\.url|kxed-tasks\.sqlite' -g '*.toml' -g '*.yaml' -g '*.env*' -g '*.sh' -g '*.rs'
```

改前：

```bash
export KXED__DATABASE__URL='postgres://app:secret@db/app'
export KXED__TASKS__STORAGE__URL="$KXED__DATABASE__URL"
```

改后：

```bash
export KXED__DATABASE__URL='postgres://app:secret@db/app'
```

业务库是 SQLite 文件且应用有 Task 声明时，Task 存储成了同一个文件上的又一个写者：业务里先读后写的 deferred 事务在 Task 存储于两者之间提交过时，升级写锁会立即返回 BUSY，这类事务改用 `db.begin_write()` 开（SQLite 上以 IMMEDIATE 开始）；写入密集且不需要 `.within` 时，用 `tasks.storage.url` 把 Task 存储分到独立文件。

迁移：要继续用文件存储时显式写 `tasks.storage.url = "sqlite://kxed-tasks.sqlite?mode=rwc"`；改用业务库前，先用旧 binary 排空 `kxed-tasks.sqlite` 里未完成的 Task 与死信；有 Task 声明或 durable 订阅者的应用，为 `.within` 写的 `KXED__TASKS__STORAGE__URL="$KXED__DATABASE__URL"` 删掉；两者都没有、只为 `emit(..).within(&txn)` 写这一项的应用保留它。

## command-relative-sqlite

引入提交：`7003c0fc`（2026-10-13）

命令进程（`./app task ..`、`./app fly ..` 等）遇到相对路径的 SQLite，包括缺省 Task 存储文件和 `sqlite://app.sqlite` 这类 `database.url`，而该文件在当前工作目录下还不存在时，不再新建空库，以 69 退出，stderr 写出解析后的绝对路径与「回到服务进程工作目录或改成绝对路径」。原来 Task 存储写一条 warn 后对空库输出 `No dead letters.` 并以 0 退出，SeaORM 新建空库后报缺表。服务进程不变。

```bash
rg -n 'sqlite://[^/]|sqlite:[^/]' -g '*.toml' -g '*.yaml' -g '*.env*' -g '*.sh'
```

改前：

```bash
cd /tmp && /srv/app/app task dead list
```

改后：

```bash
cd /srv/app && ./app task dead list
```

迁移：脚本在服务进程的工作目录执行命令，或把 URL 写成绝对路径；依赖「命令顺带建库」的初始化脚本，改为先启动一次服务进程（它会建库并迁移）。

## cron-misfire-latest

引入提交：`ee00dda3`（2026-10-13）、`ba1f889e`（2026-10-13）

持久 Cron 的缺省 misfire 由 `CronMisfire::CatchUp` 改为 `CronMisfire::Latest`，停机后只补最后一个到期 occurrence，与 Laravel scheduler 相同；账单、结算这类每期都要跑的计划显式写 `.with_misfire(CronMisfire::CatchUp)`。启动 warn 只对显式 `CatchUp` 的高频 `App::cron` 写。持久模板里的 misfire 码改为 0=Latest、1=CatchUp、2=Skip：缺省计划的模板字节与内容 id 不变，已落库且不写策略的计划从此按 `Latest` 处理积压；原来显式写 `Latest` 落库的计划（码 1）读作 `CatchUp`。显式内存模式原来只接受 `CatchUp`、拒绝 `Latest`，现在只接受缺省 `Latest`（与不写相同），拒绝 `CatchUp` 与 `Skip`，错误仍是 `TriggerError::CronPolicyNeedsStorage`。

显式内存模式的运行也按 `Latest`：owner 落后不止一个 occurrence（进程暂停、容量满后重试或接管）时合并成不晚于当前时刻的最后一个再触发，更早的积压只计一次 `kxed_task_cron_occurrence_total{outcome="skipped"}`，不再逐个补跑至多 `TaskSettings::cron_catch_up_limit` 个，也不再按每个跳过的 instant 各计一次；不持有计划的进程同样按合并推进。容量满时 cursor 仍不越过未接纳的 occurrence，但恢复后如果已有更晚的 occurrence 到期，只触发最后一个。接管时至多重复一个 occurrence。`cron_catch_up_limit` 只约束持久模式每轮的推进量。

```bash
rg -n 'with_misfire|CronMisfire' -g '*.rs'
```

改前：

```rust
App::new()
    .cron(CronSchedule::parse("*/5 * * * * *")?.with_misfire(CronMisfire::Latest), jobs::Heartbeat)
    .cron("0 0 2 * * *", jobs::Settle)
```

改后：

```rust
App::new()
    .cron("*/5 * * * * *", jobs::Heartbeat)
    .cron(CronSchedule::parse("0 0 2 * * *")?.with_misfire(CronMisfire::CatchUp), jobs::Settle)
```

迁移：需要逐期补跑的计划补 `.with_misfire(CronMisfire::CatchUp)`；原来写 `.with_misfire(CronMisfire::Latest)` 的删掉这一句，命名计划与 `App::cron` 下次声明时按新码替换模板，未命名的 `schedule_cron` 计划先 cancel 再重新登记；显式内存模式下写了 `CatchUp` 的改为不写。依赖显式内存模式逐期补跑的计划改用持久存储并写 `.with_misfire(CronMisfire::CatchUp)`；按每个 instant 计 `skipped` 设的告警阈值调低。

## dead-letter-replay-interrupted

引入提交：`9f1b80b6`（2026-10-13）

已并入 [dead-letter-replay](#dead-letter-replay)，`DeadLetterReplay.interrupted` 与按页循环的写法按该节改。

## after-side-effect-failure

引入提交：`2d2af600`（2026-10-13）

`Result` 上的 `.after_side_effect()` 原来返回 `Result<T, AppErr>`，现在返回 `Result<T, SideEffectFailure>`。`SideEffectFailure` 在 `kxed::error`，prelude 也导出；它包着改写后的 `AppErr`，经 `From<SideEffectFailure> for AppErr` 转回，所以错误类型是 `AppErr` 的 `.after_side_effect()?` 不用改。`#[derive(CallFailure)]` 新增 `after_side_effect` 标注：只能用在 `class = indeterminate` 的变体上，每个枚举至多一个。单元变体会丢弃原错误，按状态码限频写一条 warn；元组变体 `Interrupted(SideEffectFailure)` 保留原错误，并随 Task 结果一起序列化。

```bash
rg -n 'after_side_effect|class = indeterminate' -g '*.rs'
```

改前：

```rust
#[derive(Debug, Serialize, Deserialize, CallFailure)]
enum ChargeError {
    #[call_failure(code = "card_declined")]
    Declined,
    #[call_failure(code = "charge_interrupted", class = indeterminate)]
    Interrupted,
}
ctx.emit(Charged { id }).await.map_err(|_| ChargeError::Interrupted)?;
```

改后：

```rust
#[derive(Debug, Serialize, Deserialize, CallFailure)]
enum ChargeError {
    #[call_failure(code = "card_declined")]
    Declined,
    #[call_failure(code = "charge_interrupted", class = indeterminate, after_side_effect)]
    Interrupted,
}
ctx.emit(Charged { id }).await.after_side_effect()?;
```

迁移：错误类型是 `CallFailure` 枚举、原来写 `.map_err(|_| MyErr::Interrupted)` 的，给该变体加 `after_side_effect` 标注，改成 `.after_side_effect()?`；不经 `?` 而直接把返回值当 `Result<T, AppErr>` 用的，补 `.map_err(AppErr::from)`。

## cron-catalog

引入提交：`8f76fc8b`（2026-10-12）、`58a2e7a1`（2026-10-13）

`cron list` 的每行多一个 `status`：`declared`，或存储里有、本 binary 已经没有声明的 `undeclared`；全部存储后端都列出这类遗留计划。`CronStore` 新增跨声明读取 `cron_catalog`，`TaskService` 新增 `cron_schedule_page`。`CronStore::cron_catalog` 没有默认实现，自定义存储必须实现它，返回 `Vec<StoredCronSchedule>`。请求 `CronCatalog { declared, only_declared, after, limit }` 改为 `CronCatalog { tasks, after, limit }`：`tasks` 为 `None` 时按 id 列全部 Active 计划；给出名字表时只列存储名字在其中的计划，不比对键与版本。`CronCatalogPage` 与它的 `covers_undeclared` 删除。`CronSchedulePage` 删除 `undeclared_listed`，遗留计划总在列表里，`cron list` 不再输出「按声明枚举」的 note。`TaskService::cron_schedule_page` 与 `cron_schedules_named` 给出声明名或别名时也列出按别名存下的计划，行的 task 列写主名；`cron_schedule_page` 收到未注册的名字时按存储名列遗留计划，存储里也没有时才返回 `CronReadError::UnknownTask`。`cron_schedules_named` 现在叫 `cron_schedules_by_name`，见 [task-resident-names](#task-resident-names)。

Redis/Valkey 新增跨声明索引 `:cron-catalog`，不回填：仍有声明的计划在进程启动重复声明时补进索引；升级前写入、声明已经删除的计划不会出现在 `cron list` 里，要列出它们就清掉该 namespace 的 Cron 数据后重新声明。

```bash
rg -n 'cron_catalog|CronCatalog|CronCatalogPage|covers_undeclared|undeclared_listed|only_declared|impl CronStore for' -g '*.rs'
rg -n 'cron list' -g '*.sh' -g '*.yaml' -g 'Makefile'
```

改前：

```rust
fn cron_catalog(&self, request: CronCatalog) -> TaskFuture<'_, Result<CronCatalogPage, TaskStoreError>> {
    // 按 request.declared 逐个读
}
```

```bash
./app cron list --json | jq -r '.items[].id'
```

改后：

```rust
fn cron_catalog(&self, request: CronCatalog) -> TaskFuture<'_, Result<Vec<StoredCronSchedule>, TaskStoreError>> {
    // request.tasks 为 None 时按 id 列全部 Active 计划，Some(names) 时只列存储名字在其中的计划
}
```

只取本 binary 仍会触发的计划：

```bash
./app cron list --json | jq -r '.items[] | select(.status == "declared") | .id'
```

迁移：自己实现 `CronStore` 的存储实现 `cron_catalog`；读 `page.undeclared_listed` 的代码删掉这个判断，`CronSchedulePage` 只有 `rows` 与 `next`。按列位置解析 `cron list` 文本表的脚本跟着多出的一列改；把列出的计划都当作会触发的脚本按 `status` 过滤。

## auth-prune-limit

引入提交：`f9575048`（2026-10-13）

`auth prune` 删除 `--limit`：一次至多清 10000 条（`kxed::command::MAX_RUN_ROWS`），输出 `pruned` 与 `more`，`more` 为 `true` 时重跑同一条命令接着清。批量删除不报告剩余数，`more` 表示停在上界、可能还有，刚好清完 10000 条时重跑一次得到 `pruned` 0 与 `more` false；`task dead purge --all` 按游标判定，`more` 为 `true` 时确有剩余。仍带 `--limit` 的调用以 64 退出。命令后来改名 `auth session prune`，见 [account-commands-and-keys](#account-commands-and-keys)。

```bash
rg -n 'auth prune' -g '*.sh' -g '*.yaml' -g '*.yml' -g '*.toml' -g 'Makefile' -g '*.md'
```

改前：

```bash
./app auth prune --limit 5000
```

改后：

```bash
while ./app --json auth session prune | jq -e '.more' >/dev/null; do :; done
```

## auth-token-default-abilities

引入提交：`7ba838bf`（2026-10-13）

`LoginOptions::default()` 的 `abilities` 由空表改为 `["*"]`：缺省签出的 token 带账户的全部角色与权限，与 Laravel Sanctum 的 `createToken` 相同。原来缺省 token 不带任何角色与权限，`require_role`、`require_permission` 一律 403，并按 guard 写一条 `token has no abilities` 的 warn；这条 warn 已删除。显式写空表的 token 仍什么都不放行，`AuthSessions::allows` 对按缺省选项签出的 token 与 session 返回 true。

```bash
rg -n 'LoginOptions::default\(\)|\.\.LoginOptions::default\(\)|token has no abilities' -g '*.rs' -g '*.yaml' -g '*.yml'
```

改前，依赖缺省空表签出最小权限的 token：

```rust
let issued = sessions.issue_token(principal, LoginOptions::default()).await?;
```

改后：

```rust
let options = LoginOptions {
    abilities: vec![],
    ..LoginOptions::default()
};
let issued = sessions.issue_token(principal, options).await?;
```

迁移：要最小权限 token 的调用方显式写 `abilities: vec![]` 或列出权限；为带上整个账户写的 `abilities: vec!["*".to_owned()]` 可以删掉；按 `token has no abilities` 配的日志告警删除。

## router-layer

引入提交：`e6d4728c`（2026-10-12）、`6feb4b17`（2026-10-12）、`2ec097eb`（2026-10-13）

`Router` 带作用域类型参数：顶层是 `Router`（即 `Router<TopLevel>`），`group` 的闭包拿到 `kxed::http::RouteGroup`（即 `Router<Grouped>`）。`map_axum`、`merge_axum`、`fallback` 只在顶层，写错位置由启动错误变为编译错误。路径缺前导 `/` 的启动错误统一为 `path "users" must start with '/'`，组内带 `route group <prefix>:` 前缀，不再以 `conflicting HTTP route` 开头。

中间件在顶层、组与单条路由（`MethodRoute::layer`）上都写 `layer`，三处同一语义：

- 包住所在的整个范围，与写在哪一行无关；同一范围的多个 `layer` 按书写顺序执行，外层范围先执行。原来 `MethodRoute::layer` 直接转给 axum，只包住链上写在它之前的方法，多个 `layer` 后写的先执行。
- 未匹配的请求、`fallback`、plugin 路由与 WebSocket 路由不经过它；单条路由上未登记的方法也不经过它，鉴权中间件不会把 405 变成 401。`any(..)` 与 `MethodRoute::from_axum(..)` 的路由没有方法表，中间件包住整条路由。
- 写了 `layer` 的顶层路由表或组里不能再登记 WebSocket 路由（顶层含 `App::ws`），也不能没有 HTTP 路由，两者都是启动错误；同时要 WebSocket 与全局中间件时把 HTTP 路由和 `layer` 放进 `group("", ..)`。
- `MethodRoute::layer` 的 bound 从 `Error: Into<Infallible>` 收为 `Error = Infallible`，`from_fn` 与 tower-http 的层不受影响。

原来的 `map_axum(|routes| routes.layer(..))` 只包住调用时已登记的路由，换成顶层 `layer` 后写在任何位置都包住全部业务 HTTP 路由。`Router::route` 的第二个参数由 `MethodRoute` 改为 `impl IntoMethodRoute`（只有 `MethodRoute` 实现），传入 axum `MethodRouter` 的编译错误由 E0308 变为 E0277，note 写出改法。手写的按角色放行中间件换成 `kxed::access::require_role(..)` 或 `require_permission(..)`。三种范围的写法见 [HTTP 教程](guide/02-http.md#路由分组与局部中间件)。

```bash
rg -n 'map_axum|from_fn\(|FromRequestParts|&mut Router' -g '*.rs'
rg -n '\.layer\(' -g '*.rs'
```

传给 `group` 的具名函数，改前：

```rust
fn admin_routes(router: &mut Router) {
    router.get("/users", users);
}
```

改后：

```rust
use kxed::http::RouteGroup;

fn admin_routes(group: &mut RouteGroup) {
    group.get("/users", users);
}
```

单条路由上的 `layer`，改前 `auth` 只包 GET：

```rust
router.route("/notes", get(list).layer(from_fn(auth)).post(create));
```

改后，同一写法下 GET 与 POST 都经过 `auth`；只包 GET 时把两个方法登记成两条：

```rust
router.route("/notes", get(list).layer(from_fn(auth)));
router.route("/notes", post(create));
```

全局中间件与按角色放行，改前：

```rust
async fn admins_only(ctx: AppCtx, request: Request, next: Next) -> Result<Response, AppErr> {
    ctx.require_role("admin").await?;
    Ok(next.run(request).await)
}

App::new().routes(|router| {
    router
        .route("/", get(index))
        .group("/admin", |admin| {
            admin.layer(from_fn(admins_only)).get("/users", users);
        })
        .map_axum(|routes| routes.layer(from_fn(no_store)));
});
```

改后：

```rust
use kxed::access::require_role;

App::new().routes(|router| {
    router
        .layer(from_fn(no_store))
        .route("/", get(index))
        .group("/admin", |admin| {
            admin.layer(require_role("admin")).get("/users", users);
        });
});
```

迁移：传给 `group` 的具名函数把参数类型改成 `&mut RouteGroup`，闭包不用改；`map_axum(|routes| routes.layer(x))` 换成顶层 `layer(x)`；依赖「只包前面的方法」的单条路由写法拆成两次 `route` 登记同一路径，依赖执行顺序的两个 `layer` 交换书写顺序；同时有 WebSocket 路由与顶层 `layer` 的路由表把 HTTP 路由放进 `group("", ..)`。

## event-publishing

引入提交：`2ec097eb`（2026-10-13）

已并入两节：`broadcast` 返回 future 按 [broadcast-error](#broadcast-error) 改，`every_process` 订阅里的 emit 一律拒绝按 [events](#events) 改。

## undispatched-command-exit

引入提交：`d0c788f3`（2026-10-13）

`#[kxed::main]` 记下命令行，`run()` 与 `supervise()` 据此分发命令。`main` 写成 `#[tokio::main]` 等其他形式的 binary 不分发命令：以前带着本 App 的命令运行（`./app task dead list`）时只写一条 warn，然后启动服务；现在不启动服务，stderr 写 `error: "task" is a command of this app, but main is not declared with #[kxed::main] ...`，`supervise()` 返回 `kxed::app::Exit { code: 64 }`，进程以 64 退出。命令行首词不是本 App 的命令时照常启动服务。

```bash
rg -n 'tokio::main' -g '*.rs'
```

改前：

```rust
#[tokio::main]
async fn main() -> kxed::Result<()> {
    App::new().run().await
}
```

改后：

```rust
#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().run().await
}
```

在测试进程里直接调 `run()` 或 `supervise()` 时，如果 `cargo test <过滤词>` 的过滤词恰好是命令名（`task`、`stat`、`config` 等），同样以 64 结束。测试里执行命令改用 `testing` feature 的 `App::call(argv)`，启动服务用 `App::start()`。

## command-registration-codes

引入提交：`eb088c3a`（2026-10-13）

`auth sessions`、`auth revoke`、`auth prune` 的 `--guard` 写了没声明的 guard 时，按名字写错处理，与 `task`、`search` 一致：以前是 422、没有 code、退出 1，现在是用法错误、退出 64，`--json` 的 code 是 `usage`，消息列出已声明的 guard。命令需要的登记缺失时仍是 422、退出 1，现在带稳定 code：缺 `AuthPlugin` 发布的 guard 表是 `auth_guards_not_registered`，guard 已声明但没有 AuthStore 是 `auth_store_not_registered`，`session stat` 缺 `SessionPlugin` 的存储是 `session_store_not_registered`，`fly` 命令缺 `FlyAccounts` 是 `fly_accounts_not_registered`。这三条命令的现名见 [account-commands-and-keys](#account-commands-and-keys)。

```bash
rg -n 'auth (sessions|revoke|prune)' -g '*.sh' -g '*.yaml' -g '*.service'
```

改前：

```bash
./app auth revoke alice --guard admin --force
[ $? -eq 1 ] && echo "guard admin is missing"
```

改后：

```bash
./app auth session revoke alice --guard admin --force
case $? in
  64) echo "guard admin is not declared" ;;
  1) echo "a registration is missing or the command failed" ;;
esac
```

## implicit-environment-release

引入提交：`fdb6dec7`（2026-10-13）

已并入 [implicit-environment-overlay](#implicit-environment-overlay)，release 构建绑回环时同样要求 `KXED_ENV` 按该节改。

## preflight-without-config-repository

引入提交：`dbec2b32`（2026-10-13）

已并入 [plugin-preflight-before-build](#plugin-preflight-before-build)，没有注入 `ConfigRepository` 的自建 host 按缺省配置预检按该节改。

## seaorm-from-connection-identity

引入提交：`aef5b516`（2026-10-13）

`SeaOrmPlugin::from_connection(pool)` 在 ready 时比对交进来的池与按 `database.url` 新建的复查池是否连着同一个库（PostgreSQL 比 `current_database()`，MySQL 与 TiDB 比 `DATABASE()`，SQLite 比主库文件路径），不一致时以配置错误启动失败（退出码 78），错误文本是 `database: the pool given to SeaOrmPlugin::from_connection and database.url are not the same database`。以前这种配置能启动，但 readiness、`require_writable` 与 SQLite 内存库判定作用在 `database.url` 那个库上，业务库不可用时 readiness 仍是绿的。现行比法比较服务器与库，见 [seaorm-server-identity](#seaorm-server-identity)。

```bash
rg -n 'from_connection' -g '*.rs'
```

改前，池按另一份 URL 建出：

```rust
let database = Database::connect(std::env::var("TENANT_DATABASE_URL")?).await?;
Ok((SeaOrmPlugin::from_connection(database),))
```

改后，池从同一份 `database` 配置建出，要连别的库时改 `database.url`：

```rust
let database = config.config::<DatabaseConfig>()?.connect().await?;
Ok((SeaOrmPlugin::from_connection(database),))
```

## multipart-next-file

引入提交：`1c794d75`（2026-10-13）

`kxed::http::extract::Multipart`（`kxed_core::Multipart`）不再是公开字段的元组结构，内部记录已读 part 个数供 `next_part(&FileRule)` 检查 `max_fields`。经 extractor 取得、经 `Deref` 调 `next_field`、`chunk` 的写法不变；用 `Multipart(inner)` 构造或 `let Multipart(inner) = form` 解构的代码不再编译。

```bash
rg -n 'Multipart\(' -g '*.rs'
```

迁移：解构取 axum `Multipart` 的地方改为直接对 `form` 调 `next_field`（`Deref` 到 axum 类型）；按大小、个数、类型自写的检查改用 `form.next_part(&FileRule::new().max_bytes(..).max_fields(..).mime(&[..]))`，它返回 `FormPart::File` 或 `FormPart::Text`。

## app-err-violations

引入提交：`8f534737`（2026-10-13）

`AppErr` 新增 `with_violation(FieldViolation)` 与 `violations()`，带规则 code 的字段错误随 `AppErr` 一起走：`Valid<..>` 的 `ValidationRejection` 经 `?` 转成 `AppErr` 后响应体仍有 `violations`，`validation_error(report)` 与 multipart 类型拒绝也带 `violations`，422 `validation_failed` 只有一种响应体。

| 改动 | 迁移 |
|---|---|
| `AppErr` 的 wire 形状由 7 元组变为 8 元组，`fields` 之后多一个 `violations`；Fabric `HELLO_VERSION` 由 12 升到 13 | N>1 滚动升级时整批替换 binary，版本 12 与 13 的进程建不成 Fabric session |
| `FieldViolation::rule()` 返回 `&str`（原 `&'static str`），`params()` 返回 `(&str, &str)` 迭代器（原 `&[(&'static str, String)]`） | 与 `&'static str` 比较的代码不用改；把 `params()` 当切片用的改成迭代，单个参数用 `param(name)` |
| `VALIDATION_FAILED` 不再要求 `validate` feature | 无需改动 |
| JSON 错误响应的 `with_detail` 键不能叫 `violations` | 改用别的键名 |

```bash
rg -n 'FieldViolation|\.params\(\)|HELLO_VERSION' -g '*.rs'
```

改前，`?` 把 `ValidationRejection` 转成 `AppErr` 时丢掉 `violations`：

```json
{"error":"validation_failed","message":"request validation failed","fields":{"username":["length is lower than 3"]}}
```

改后：

```json
{"error":"validation_failed","message":"request validation failed","fields":{"username":["length is lower than 3"]},"violations":[{"field":"username","rule":"length_min","params":{"min":"3"},"message":"length is lower than 3"}]}
```

## livecell-upload-detected-type

引入提交：`8f534737`（2026-10-13）

`kxed-plugin-livecell` 读完上传字节后按内容前 8 KiB 判定类型（`kxed_core::detect_mime`，与 `Multipart::next_part` 同一判定），交给 `UploadHandler` 的 `UploadRequest::content_type` 是判定值，不再是浏览器申报的 `X-Kxed-Upload-Type`。CSV、JSON 与不带 XML 声明的 SVG 判为 `text/plain`，以 `<?xml` 声明开头的 SVG 与其他 XML 判为 `text/xml`，HTML 判为 `text/html`，认不出的二进制判为 `application/octet-stream`。`ObjectStoreUploads` 存下的类型与上传响应里的 `UploadedFile.content_type` 随之变化。

```bash
rg -n 'content_type' -g '*.rs'
```

迁移：`UploadHandler` 里按申报类型放行的白名单改按判定值写，例如 CSV 白名单写 `text/plain`；需要区分文本格式时再按文件名后缀检查。

## channel-rules

引入提交：`472ddc52`（2026-10-13）、`18a5e40c`（2026-10-13）、`63684065`（2026-10-13）

topic 订阅改为按 `App::channel` 的频道规则授权，没有规则匹配的 topic 拒绝。Presence 控制帧新增 `Disconnect` 变体，Fabric `HELLO_VERSION` 由 13 升到 14，版本 13 与 14 的进程建不成 Fabric session，N>1 必须整批替换 binary。`472ddc52` 到抬升版本之前的 binary 已经带 `Disconnect` 却仍自称 13，与更早的 13 互相握手成功但旧进程解不开这一帧，这两段 rev 之间同样只能整批替换。

topic 广播给 WebSocket 与 SSE 成员的 Event 信封在 `kind`、`body` 之后多一个 `topic` 字段；`kxed::net::channels()` 与 `Sse::from_topic` 的连接带身份时按 primary guard 的 subject 登记为 uid，`ctx.push(uid, ..)`、`is_online` 与 `disconnect_user` 因此也作用于它们。

```bash
rg -n 'Sse::from_topic|\.broadcast\(' -g '*.rs'
```

| 改动 | 迁移 |
|---|---|
| `Sse::from_topic(&ctx, topic)` 变为 async，错误类型由 `Reject` 变为 `AppErr` | 写 `Sse::from_topic(&ctx, topic).await?`，原来的 `.map_err(AppErr::from)` 删掉 |
| 没有匹配规则的 topic 上 `Sse::from_topic` 返回 403 `channel_denied` | 公开 topic 登记一条放行规则：`App::new().channel("news", \|_, _\| async { Ok(true) })`；按身份授权的 topic 在规则里检查，写法见 [WebSocket 教程](guide/03-websocket.md#频道与浏览器客户端) |
| `AppCtxPush::broadcast` 返回 `kxed::presence::Broadcast<E>`，实现 `IntoFuture` 而不是 `Future` | `.await` 写法不变；直接交给 `tokio::spawn`、`join_all` 这类只接受 `Future` 的 API 时改成 `async move { ctx.broadcast(..).await }` |
| `HELLO_VERSION` 14 | N>1 部署整批替换，不能滚动 |
| topic 广播的 WebSocket、SSE 信封多一个 `topic` 字段 | 按 `kind`、`body` 取值的客户端不用改；逐字节比较整帧的断言补上 `"topic"` |
| `presence.single_connection` 顶掉的 WebSocket 收到 close code 1008（原为不带 code 的关闭） | 把 1008 当成「在别处登录」处理，不自动重连 |
| 带身份的 channels 与 `Sse::from_topic` 连接按 subject 登记 uid | 用 `is_online(uid)` 表示「打开了聊天连接」的应用，改用自己的 topic 成员查询区分连接种类 |

规则只按 `.` 分段，`room:lobby` 这类用其他分隔符的名字整段算一段，按房间放行要把 topic 改成 `rooms.lobby` 再登记 `rooms.{room}`；含 `/` 的 topic 不匹配任何规则。

## logging-layer

引入提交：`5bc8e572`（2026-10-13）

`kxed::logging::Logging` 持有应用经 `Logging::layer` 追加的 tracing Layer，Layer 不能复制，`Logging` 因此不再实现 `Clone`。`App::logging(..)` 的写法不变。

```bash
rg -n 'Logging::' -g '*.rs'
```

迁移：原来 clone 一份 `Logging` 分给多处的代码，改为在每处各自构造，写 `Logging::from_env()?` 或 `Logging::new().filter(..)`。

## app-namespace

引入提交：`c62bb314`（2026-10-13）、`14efd99a`（2026-10-13）

框架认领配置 namespace `app`，键是 `app.key`、`app.previous_keys` 与 `app.url`（见 [配置键](CONFIGURATION.md#配置键)）。应用自己名为 `AppConfig`、没写 `#[config(namespace = ..)]` 的 section 按名字推导出同一个 namespace，启动与 `config check` 都失败，错误是 `config namespace app is declared by both <类型> and <类型>`。任何两个类型认领同一个 namespace 都按这条判定，不再由先读到的一方占住、另一方到运行时才报 `NamespaceOwner`。

```bash
rg -n 'struct AppConfig|KXED__APP__|config/app.toml' -g '*.rs' -g '*.toml' -g '*.env'
```

改前：

```rust,ignore
#[derive(Deserialize, ConfigSection)]
struct AppConfig {
    name: String,
}
```

改后：

```rust,ignore
#[derive(Deserialize, ConfigSection)]
#[config(namespace = "myapp")]
struct AppConfig {
    name: String,
}
```

也可以把结构体改名，例如 `MyappConfig` 推导出 `myapp`。配置文件 `config/app.toml` 与 `config/environments/*/app.toml` 改名为新 namespace，环境变量 `KXED__APP__*` 改为 `KXED__MYAPP__*`。

## task-control-plane

引入提交：`bf807c0c`（2026-10-13）、`bb162085`（2026-10-13）

存储：启动迁移在 `kxed_task_records` 上追加 `exclusive_mode BIGINT NOT NULL DEFAULT 0` 与可空的 `exclusive_key VARCHAR(128)`，并新建 `kxed_task_control`；只追加列与表，不改已有数据。Redis/Valkey 新增 `:exclusive`、`:exclusive:until`、`:control`、`:control:until` 四个键，旧记录没有 `exclusive` 字段时按无互斥处理。

混跑：滚动升级期间旧进程照常领取带互斥键的记录，不查也不取占用，同键的 Task 可能在旧进程与新进程上并行执行；队列暂停与并发覆盖也只在新进程上生效。依赖互斥与暂停的代码等全部进程升级后再用。回退时旧 binary 不认识这两列与控制表，记录照常领取。

```bash
rg -n 'TaskDeclaration \{|TaskAdmission \{|ClaimedTasks \{|record_submissions|impl TaskStore for' -g '*.rs'
```

迁移：

- 手写的 `TaskDeclaration` 字面量补上 `retry: <T as TaskSpec>::RETRY` 与 `dead_letter: <T as TaskSpec>::DEAD_LETTER`；`#[task]` 生成的声明不受影响。这个类型现在叫 `TaskRegistration`，见 [task-resident-names](#task-resident-names)。
- 手写的 `TaskAdmission` 字面量补上 `exclusive: None`；`ClaimedTasks` 字面量改为 `ClaimedTasks { tasks, ..ClaimedTasks::default() }`。
- 自定义 `TaskStore` 不必改：`control_rows`、`put_control`、`delete_control` 有缺省实现（读返回空，写返回 `UnsupportedBackend`）。包装存储要把三者转发给内层存储，否则队列控制与维护状态对它不生效。要支持互斥键的自定义存储，在 `claim_rounds` 里实现「同键至多一条持有租约」，并把 `Skip` 的记录放进 `skipped`，规则见 [Task 存储协议](../capabilities/task/STORAGE.md#队列控制与互斥键)。
- `kxed_task::testing::record_submissions` 的回调参数从 `(&'static str, &Bytes)` 改为 `&Submitted`，名字与输入是 `submitted.name`、`submitted.input`。

## task-observability

引入提交：`ba427f3b`（2026-10-13）

`kxed_task_duration_seconds` 每个 (mode, status) 组合按声明名拆成多条 series，新增标签 `name`。没有对 `name` 聚合的查询会返回多条 series，按 `{mode="normal",status="succeeded"}` 精确匹配一条 series 的看板与断言要改写。

```bash
rg -n 'kxed_task_duration_seconds' -g '*.yaml' -g '*.json' -g '*.rs'
```

迁移：

- PromQL 里先 `sum by (le, mode, status)` 再 `histogram_quantile`，仓库自带的 dashboard 已是这个写法。
- 读 `/metrics` 文本的测试要在标签里补上 `,name="<T::NAME>"`，例如 `kxed_task_duration_seconds_count{mode="normal",status="succeeded",name="test.echo"}`。
- trace 里 `task.run` 下多了子 span `task.attempt`，导出的 `task.run` 名字不变。按 span 层级取字段的日志处理要改为从 `task.attempt` 读 `task`、`task_id`、`attempt`。

## database-config-non-exhaustive

引入提交：`86329b79`（2026-10-13）、`33a46712`（2026-10-13）

`kxed_plugin_seaorm::DatabaseConfig` 新增 `slow_statement_threshold` 与 `slow_statement_level` 两个公开字段，并加上 `#[non_exhaustive]`：其他 crate 里的结构体字面量（含 `..` 补齐写法）不再编译，以后新增配置键也不会再破坏应用代码。读字段的代码不受影响。

```bash
rg -n 'DatabaseConfig \{' -g '*.rs'
```

迁移：从配置加载，`ConfigLoader::testing().with_override("database.url", url)?.load()?.config::<DatabaseConfig>()?` 得到同样的值；测试里改连接参数用对应的 `database.*` 覆盖键。

## testing-submissions

引入提交：`33a46712`（2026-10-13）

`kxed::testing::TestApp::submitted::<T>()` 删除。它与 `submissions::<T>()` 返回同一批记录，后者每条另带提交选项，一个概念只留一种读法。

```bash
rg -n '\.submitted::<' -g '*.rs'
```

迁移：`app.submitted::<T>()` 改为 `app.submissions::<T>()`，输入从每条的 `input` 字段取，例如 `app.submissions::<T>().into_iter().map(|submission| submission.input).collect::<Vec<_>>()`；只数条数时直接 `app.submissions::<T>().len()`，断言次数用 `assert_submitted_times::<T>(n)`。

## resident-interrupted

引入提交：`aafb5edf`（2026-10-14）

Resident 的 `handle`（Call 与 Notify）超过 `residents.call_timeout` 被取消或 panic 后，框架以 `DeactivateReason::Interrupted` 结束本次激活：这次调用照常得到 `Timeout` 或 `Panic`，排在后面的调用交回 `Unavailable` 重试，下一次调用以更大的 fence 重新 `activate`。此前同一实例继续服务后续调用，提交途中被取消的外部写入可能在之后落地，同一 fence 的条件写挡不住它，会覆盖之后写下的值。`tick` 的 `Err` 与 panic 仍不停用实体。

```bash
rg -n 'DeactivateReason::|unsettled|write_interrupted' -g '*.rs'
```

迁移：

- 对 `DeactivateReason` 做穷尽 `match` 的代码补 `Interrupted` 分支。
- `handle` 跨 `await` 分步修改字段、又在 `deactivate` 里写回内存状态的类型，在 `reason` 为 `Interrupted` 时跳过写回，以存储为准由新激活重读。只在同步代码里一次性改完字段的类型（如 Resident 教程的 `ChatRoom`）不会被撕裂，照常写回。
- 为了挡迟到写入而自己维护「写入未决」标记、下一次调用再 `ctx.supersede()` 的代码可以删掉，框架已经换了激活。
- `kxed_resident_deactivate_total` 多了 `reason="interrupted"`，按 `reason` 精确列举的查询与告警补上它。

## outbound-receive-redirect

引入提交：`9d92b960`（2026-10-14）

`kxed-plugin-http-client` 的收尾方法按「body_* 发送、receive_* 接收」重命名：`HttpRequest::json::<T>()` 改名 `receive_json::<T>()`，`text()` 改名 `receive_text()`。两者要求 2xx，没有跟随的 3xx 也返回 `OutboundErr::Status`（502 `outbound_rejected`）。`HttpResponse::json::<T>()` 不变。

客户端只在同一 origin 内跟随重定向，另放行同 host 从 http 升到 https 默认端口。跨 origin 的 3xx 不再跟随：`send()` 原样返回，`location` 头给出目标。

新增 `http_client.max_in_flight`（缺省 128，范围 1 到 65536），限制本进程同时在途的出站请求。名额占满、本次尝试期限内等不到时返回新变体 `OutboundErr::Busy`（`NotExecuted`，503 `outbound_busy`）。穷尽匹配 `OutboundErr` 的代码要加这一支。`OutboundErr` 与 `outbound_*` 错误码后来改名 `HttpClientError` 与 `http_client_*`，见 [http-client-names](#http-client-names)。

```bash
rg -n '\.(json|text)(::<[^>]*>)?\(\)\s*\.await|OutboundErr::' -g '*.rs'
```

迁移：请求链末尾的 `.json()` 改 `.receive_json()`，`.text()` 改 `.receive_text()`。依赖跨 origin 跳转的调用改用 `send()`，读 `header("location")` 并校验目标后再发一次。高并发出站的应用按内存预算设置 `http_client.max_in_flight`。

## app-cookie-expiry

引入提交：`9d92b960`（2026-10-14）

`Cookies::add`、`add_signed`、`add_private` 在未设置 `Secure` 时缺省加上它，`app.url` 写明 `http://` 时不加；显式 `.secure(false)` 照写。signed cookie 的值由 `MAC.原值` 改为 `MAC.到期 unix 秒.原值`，private cookie 的明文前加 8 字节到期时刻，两者的用途域名升到 v2。到期时刻取 `Max-Age`（优先）或 `Expires`，会话 cookie 写 0；过期的值 `get_signed`、`get_private` 返回 `None`。

升级前写出的 signed、private cookie 读不出，表现与 cookie 缺失相同，用户需要重新产生这些值（例如购物车、记住的偏好）。

```bash
rg -n 'add_signed|add_private|get_signed|get_private' -g '*.rs'
```

迁移：读不到值时按缺失处理的代码不用改。本地用 http 开发、不是 localhost 的应用设置 `app.url = "http://..."`，浏览器才收得下 cookie。需要服务端控制有效期的值，在写入时设置 `max_age`。

## channels-revalidation

引入提交：`9d92b960`（2026-10-14）

`kxed::net::channels()` 的连接每秒以 `Initiator::Server` 复查一次建立时的身份，不延长闲置期限。登出、按会话、设备或 `Except` 撤销与闲置到期后，连接退出全部 topic、解除 uid 登记，发出新控制帧 `{"type":"unauthorized"}` 后关闭。认证存储不可用（复查超时或报错）时连接保持，连续 3 次复查不可用（约 3 秒）才退出全部 topic 并关闭，这时不发 `unauthorized`，客户端按退避重连并重新认证；存储故障期间按会话撤销因此最多晚约 3 秒生效。规则见 [channels README 的身份复查](../crates/kxed/src/protocol/ws/channels/README.md#身份复查)。

`Sse::new` 与 `Sse::from_topic` 的带身份流在没有事件时也每秒复查，身份失效时发 `kxed.unauthorized` 后结束，不再等下一个事件；认证存储不可用按同一宽限处理，连续 3 次不可用才结束流。

成本：每条带认证记录的连接或流每秒读一次认证存储，并调用一次 validator；存储故障期间这一读取仍每秒发生，宽限只推迟关闭。

```bash
rg -n 'KxedChannels|"type"|from_topic' -g '*.js' -g '*.ts' -g '*.rs'
```

迁移：使用 `channels_script` 提供的 `KxedChannels` 不用改，它把 `unauthorized` 帧按 `onClosed(4001, "unauthorized")` 通知应用。自写客户端要识别 `type` 为 `unauthorized` 的帧，转去登录且不重连。

## authz-path-methods

引入提交：`b087eb77`（2026-10-14）

`AuthorizationService::authorize(identity, object, action)` 与 `allows(identity, object, action)` 改名为 `authorize_path(identity, path, method)` 与 `allows_path(identity, path, method)`，参数顺序与裁决不变。原名与对象级授权的 `ctx.authorize(action, &resource)` 同名、实参顺序相反，传错时运行期才报 403 或 500 `policy_missing`。

```bash
rg -n '\.(authorize|allows)\(&' -g '*.rs'
```

迁移：`service.authorize(&identity, "/reports/1", "GET").await?` 改为 `service.authorize_path(&identity, "/reports/1", "GET").await?`，`allows` 同理改 `allows_path`。按业务对象（作者本人才能改）判定的代码改用 `App::policy` 登记 Policy 与 `ctx.authorize("update", &post)`。

本节的 `policy_missing` 后来改名，现行写法见 [error-code-domains](#error-code-domains)。

## app-err-not-found

引入提交：`b087eb77`（2026-10-14）

`AppErr::not_found(message)` 改为零参 `AppErr::not_found()`，响应固定为 404、JSON `{"error":"not_found","message":"not found"}`。`DbErr::RecordNotFound` 与 `RecordNotUpdated` 经 `?` 得到的响应由 404 `database_not_found`、message `record not found` 改为同一响应。Policy 返回 `Decision::NotFound` 时的响应与它逐字节相同，handler 的找不到分支用它，调用方才无法凭响应区分「对象不存在」与「对象被隐藏」。

```bash
rg -n 'AppErr::not_found\(|database_not_found' -g '*.rs' -g '*.ts' -g '*.md'
```

迁移：取单条找不到写 `.ok_or_else(AppErr::not_found)?`；需要保留自定义文案或 code 的（例如运维命令输出）改为 `AppErr::new(StatusCode::NOT_FOUND, "user u-1 does not exist")`，但这样的响应能与 Policy 隐藏的对象区分开，不要用在需要隐藏存在性的路由上。客户端或告警按 `database_not_found` 匹配的改按 `not_found`。

## maintenance-error

引入提交：`fa25d505`（2026-10-14）

维护模式是 HTTP 层的概念，类型从 `kxed::task` 移到 `kxed::maintenance`，错误改为专用的 `MaintenanceError`。`Maintenance::with_bypass_secret` 与 `TaskService::{maintenance, set_maintenance}` 返回 `MaintenanceError`：口令不合规是 `InvalidBypassSecret`，文案编码后放不进控制行是 `MessageTooLarge`（原 `QueueControlError::MaintenanceTooLarge`），两者转成 HTTP 400、code `maintenance_invalid`（原 `task_invalid_queue_control`）；`Timeout` 与 `Storage` 的映射不变。`QueueControlError` 删除 `MaintenanceTooLarge` 与 `InvalidBypassSecret`。HTTP 维护 stage 不再每秒读一次控制行，改为订阅 `TaskService::maintenance_updates()`：队列控制的刷新循环每个 `tasks.storage.poll_interval`（缺省 100ms）读一次控制行，同时发布维护状态，`down`、`up` 的传播时间随这个间隔变化，把它调大到秒级的部署，维护生效也相应变慢。

```bash
rg -n 'task::Maintenance|MaintenanceTooLarge|InvalidBypassSecret|task_invalid_queue_control' -g '*.rs'
```

改前：

```rust
use kxed::task::{Maintenance, QueueControlError};

match service.set_maintenance(Some(down)).await {
    Err(QueueControlError::MaintenanceTooLarge) => {}
    _ => {}
}
```

改后：

```rust
use kxed::maintenance::{Maintenance, MaintenanceError};

match ctx.tasks()?.set_maintenance(Some(down)).await {
    Err(MaintenanceError::MessageTooLarge) => {}
    _ => {}
}
```

## task-followers

引入提交：`7563a887`（2026-10-14）

Task 新增失败钩子与任务链，持久执行信封与存储协议随之变化。持久数据不自动迁移：开发库删除重建，已有生产数据的部署先让待执行任务跑完再整批替换。

| 改动 | 迁移 |
|---|---|
| 执行信封格式由 3 升到 4，带 `.then`、`.catch` 的后继；旧 binary 读到格式 4 记录按无法解释处理，累计 5 次领取后结算为 `Failed`。新 binary 读到格式 3 记录在本节引入时同样结算，自 [task-envelope-foreign-format](#task-envelope-foreign-format) 起改为不执行、不结算 | 升级前让待执行与重试中的 Task 跑完，整批替换进程，不做逐台滚动 |
| `TaskOrigin` 新增 `Failed(TaskId)`，是失败钩子这次运行的来源 | 穷举匹配 `TaskOrigin` 的代码补分支 |
| `TaskStore` 新增 `finish_with(lease, status, result, retention, followers)`，缺省实现先 `finish` 再逐条 `admit` | 包装存储转发给内层；自定义存储要保证后继不丢时在同一事务里实现 |
| `TaskSpec` 新增隐藏常量 `FAILED_HOOK`，`NormalTask` 新增带缺省实现的 `failed` | 手写 `TaskSpec` 且实现 `failed` 时同时写 `const FAILED_HOOK: bool = true;` |
| 显式内存模式注册写了 `failed` 的类型返回 `TaskRegistrationError::FailedHookRequiresDurable`，带 `.then` 或 `.catch` 的提交返回 `TaskOptionsError::ChainNeedsStorage` | 配置 `tasks.storage.url`，或去掉钩子与链；错误类型的现名见 [task-registration-names](#task-registration-names) |

```bash
rg -n 'impl TaskStore for|TaskOrigin::|impl NormalTask for' -g '*.rs'
```

改前，在 handler 末尾手写后继：

```rust
async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
    import_orders(self.batch).await?;
    ctx.submit(RebuildReport { batch: self.batch }).key(ctx.delivery_key()).await?;
    Ok(())
}
```

改后：

```rust
ctx.submit(ImportOrders { batch }).then(RebuildReport { batch }).catch(NotifyOperator { batch }).await?;
```

## presence-tracking

引入提交：`43430563`（2026-10-14）

Presence 新增成员跟踪，同步帧 `SyncFrame` 追加变体 `Topic`，经 `KIND_PRESENCE_SYNC` 传输，Fabric `HELLO_VERSION` 由 14 升到 15。版本 14 与 15 的进程在握手处互相拒绝，N>1 升级必须整批替换 binary。

应用代码不需要改动：不调用 `Ws::join_with`、不订阅 `presence.` 开头的 topic 时不产生任何跟踪帧。自建 assembly 若直接组装 `PresenceRuntime`，要在接受连接之前调用 `set_presence_listener` 登记自己的 `TopicPresenceListener`，并在连接关闭时调用 `untrack_connection`。原来就用 `presence.` 开头命名普通 topic 的应用，经 `kxed::net::channels()` 订阅后会开始收到 `presence_state` 帧并登记带身份的连接；不想要时改名。

```bash
rg -n 'presence\.' -g '*.rs' -g '*.js'
```

## seaorm-tenant-defaults

引入提交：`532a7500`（2026-10-14）

`#[tenant]` 现在为实体生成一组与 SeaORM 同名的固有方法，第一个参数是租户来源（`&ctx`、`CurrentTenant` 或 `TenantId`），原来不带租户的调用编译失败（E0061）。

```bash
rg -n 'Entity::(find|find_by_id|update_many|delete_many|delete_by_id|insert|insert_many|update|delete)\(|\.(insert|update|save|delete)\(&' -g '*.rs'
```

只改 `#[tenant]` 实体上的调用。改前：

```rust
let rows = order::Entity::scoped(&ctx)?.all(&*db).await?;
let order = insert_in(&ctx, &*db, draft).await?;
let raw = order::Entity::find_by_id(id).one(&*db).await?;
```

改后：

```rust
let rows = order::Entity::find(&ctx)?.all(&*db).await?;
let order = draft.insert(&ctx, &*db).await?;
let raw = order::Entity::find_by_id(&ctx, id)?.one(&*db).await?;
```

确实要跨租户读写的地方（运维命令、全表统计、测试断言）改写成 trait 路径，例如 `<order::Entity as EntityTrait>::find()`、`ActiveModelTrait::insert(model, db)`。`update_many` 改成闭包形式：`order::Entity::update_many(&ctx, |update| update.col_expr(..))?`。`insert_in`、`update_in`、`delete_in`、`update_many_in` 与 `TenantScoped::scoped` 仍然保留，给泛型代码用。带 `#[sea_orm(model_ex)]` 的实体不能再标 `#[tenant]`。

## seaorm-cursor-columns

引入提交：`532a7500`（2026-10-14）

`cursor_json` 与 `cursor_json_desc` 的第三个参数从任意迭代器改为 1 到 8 列的数组。空数组原来在运行期返回 500，现在编译时就失败。

```bash
rg -n 'cursor_json(_desc)?\(' -g '*.rs'
```

传数组的调用不用改。传 `Vec`、切片或迭代器的调用改成数组字面量，例如 `[Column::CreatedAt, Column::Id]`；排序列由运行期条件决定时，按分支分别写两次调用。

## session-cookie-app-key

引入提交：`80a97f6c`（2026-10-14）

`session.cookie.protection.mode` 为 `signed` 或 `private` 时，`key_base64` 不再必填：不写时从 `app.key` 按用途 `session cookie` 派生，随 `app.previous_keys` 轮换；写了就只用它，轮换前的旧值写进新键 `previous_keys_base64`（只用于验证，至多 8 把）。请求带来的 cookie 当前 key 验不过、旧 key 验得过时，plugin 在 session 层读取之前换成当前 key 重签，并在同一响应下发新 cookie。`CookieProtection::Signed`、`Private` 的 `key_base64` 字段类型改为 `Option<SecretString>`，并新增 `previous_keys_base64: Vec<SecretString>`。`key_base64` 与 `app.key` 都没配时预检与启动给出同一条错误。

```bash
rg -n 'CookieProtection::(Signed|Private)|protection\.key_base64|PROTECTION__KEY_BASE64' -g '*.rs' -g '*.toml' -g '*.yaml' -g '*.env'
```

已配 `key_base64` 的部署不用改。想只配一把 `app.key` 时，先配好 `app.key` 再删掉 `key_base64`；旧显式 key 不在派生链里，删除这一步会让现有 cookie 失效一次，用户重新登录。按字段解构 `CookieProtection::Signed { key_base64 }` 的代码改为 `Signed { key_base64, .. }` 并按 `Option` 处理。两个键后来改名 `key` 与 `previous_keys`，现行写法见 [session-names](#session-names)。

## auth-remember-hash

引入提交：`80a97f6c`（2026-10-14）

`LoginOptions` 新增 `remember: bool`（缺省 false）：cookie 登录为 true 时记录期限上限取新配置 `auth.stateful.remember_lifetime`（缺省 30d，范围 `session_lifetime..=365d`）、不闲置过期，session cookie 带持久 `Max-Age`；token 签发为 true 时返回 `AuthError::Invalid`。`PasswordVerifier::hash` 按新配置 `auth.password.hash_memory_kib`、`hash_iterations`、`hash_parallelism`（缺省 19456、2、1，须不超过对应 `max_*`）生成哈希。

```bash
rg -n 'StatefulAuthConfig \{|PasswordConfig \{|LoginOptions \{|max_memory_kib|max_iterations|session_lifetime|hash_password\(|Argon2::default\(\)' -g '*.rs' -g '*.toml'
```

不带 `..Default::default()` 的 `StatefulAuthConfig`、`PasswordConfig`、`LoginOptions` 结构体字面量补新字段。`auth.password.max_memory_kib` 低于 19456 或 `max_iterations` 低于 2 的配置，同时写低 `hash_memory_kib` 或 `hash_iterations`；`session_lifetime` 超过 30d 的配置同时调高 `remember_lifetime`。应用里直接调 `Argon2::default().hash_password(..)` 的注册与改密改为 `PasswordVerifier::hash(SecretString::from(password)).await?`。

## fly-totp-app-key

引入提交：`80a97f6c`（2026-10-14）

`fly.accounts.totp_key` 改为可选：不写时从 `app.key` 按用途 `fly totp` 派生 32 字节，随 `app.previous_keys` 轮换；写了就只用它，轮换前的旧值写进新键 `fly.accounts.totp_previous_keys`。旧 key 加密的 TOTP 密钥在本人下一次通过第二因素时按当前 key 重新加密写回。`TotpKey` 新增 `with_previous([u8; 32])`。Fly 登录页新增「Remember me」勾选项，表单字段 `remember`。

```bash
rg -n 'totp_key|TOTP_KEY|TotpKey' -g '*.rs' -g '*.toml' -g '*.yaml' -g '*.env'
```

已有部署保留 `totp_key` 不变：删掉它会改用派生 key，已保存的 TOTP 密钥解不开。`totp_previous_keys` 要求同时有显式 `totp_key`，所以从显式值切到派生 key 没有无缝路径；确实要切换时，切换后由运维对已绑定 TOTP 的账户执行 `fly totp reset`，用户再登录后重新绑定。新部署只配 `app.key` 即可。旧值键的现名见 [account-commands-and-keys](#account-commands-and-keys)。

## livecell-upload-token-app-key

引入提交：`b1503bd7`（2026-10-14）

本节的键名、类型名与方法名后来改为 `token_key`、`previous_token_keys`、`ObjectStoreUploadConfig` 与 `signing_key(&AppConfig)`，见 [livecell-config-names](#livecell-config-names)。

`livecell.uploads.token_key_base64` 改为可选：不写时从 `app.key` 按用途 `livecell upload token` 派生，随 `app.previous_keys` 轮换；写了就只用它，轮换前的旧值写进新键 `livecell.uploads.previous_token_keys_base64`（只用于校验）。`ObjectStoreUploadSettings` 的 `token_key_base64` 字段类型改为 `Option<SecretString>`，新增 `previous_token_keys_base64: Vec<SecretString>`；`ObjectStoreUploadSettings::token_key()` 改为 `token_key(&AppConfig)`，返回的 `UploadTokenKey` 已带上旧 key。`UploadTokenKey` 新增 `with_previous(&UploadTokenKey)`，`open` 依次尝试当前与旧 key。`token_key_base64` 与 `app.key` 都没配时预检与启动给出同一条错误。

```bash
rg -n 'token_key_base64|TOKEN_KEY_BASE64|ObjectStoreUploadSettings|\.token_key\(\)' -g '*.rs' -g '*.toml' -g '*.yaml' -g '*.env'
```

已配 `token_key_base64` 的部署不用改：删掉它会改用派生 key，业务记录里已存的上传 token 全部按 404 处理。自己读设置的代码把 `settings.token_key()?` 改为 `settings.token_key(&*repository.config::<kxed::crypto::AppConfig>()?)?`；按字段读 `token_key_base64` 的代码按 `Option` 处理。

## account-admin-rekey-totp

引入提交：`b1503bd7`（2026-10-14）

`AccountAdmin` 新增必填方法 `rekey_totp() -> Result<TotpRekey, AccountError>`：轮换 TOTP 加密密钥后，把只有旧 key 解得开的已存密钥按当前 key 重新加密，`TotpRekey` 给出 `resealed` 与 `unreadable` 两个计数。`AccountAdminRef` 与 `FlyAdmin` 新增同名方法，运维命令 `fly totp rekey` 调用它。`SeaOrmAccountService` 已实现。计数字段的现名见 [account-commands-and-keys](#account-commands-and-keys)。

```bash
rg -n 'impl\s+AccountAdmin\s+for' -g '*.rs'
```

自己实现 `AccountAdmin` 的 service 补上 `async fn rekey_totp(&self) -> Result<TotpRekey, AccountError>`；密钥不在本地加密存储时返回 `Ok(TotpRekey::default())`。轮换 TOTP 加密密钥的部署在删掉旧 key 之前运行一次 `fly totp rekey`，输出 `unreadable 0` 后再删，步骤见 [Fly 账户运维命令](FLY.md#账户运维命令)。

## testing-requests

引入提交：`c56ef131`（2026-10-14）

`kxed::testing::TestApp` 的 `get`、`post`、`request` 原来返回 `reqwest::RequestBuilder`，现在与 `TestClient` 的同名方法一样返回 `TestRequest`，并新增 `put`、`patch`、`delete`。`.await` 后得到读完响应体的 `TestResponse`，可以直接调用 `assert_status` 等断言。`acting_as` 与 `acting_as_on` 原来返回 `Result<TestClient, AuthError>`，现在直接返回 `TestClient`；账户 validator 拒绝签发时 panic，消息里带 guard 与 subject。

```bash
rg -n '\.(get|post|request)\([^;]*\)\s*\.send\(\)|acting_as(_on)?\(' -g '*.rs'
```

迁移：

- `app.get(path).send().await.unwrap()` 改为 `app.get(path).await`，再在返回值上做断言。要逐块读 SSE 这类流式响应时写 `app.get(path).send().await`，它返回 `reqwest::Response`。
- `.header`、`.json`、`.body` 在 `TestRequest` 上写法不变；`TestRequest::bearer_auth` 后来改名 `with_token`，见 [same-names](#same-names)。其他 reqwest 选项写成 `.with(|builder| builder.timeout(..))`。
- 签名为 `reqwest::RequestBuilder` 的测试辅助函数改为接收和返回 `kxed::testing::TestRequest`。
- `TestResponse::read(app.get(path).send().await.unwrap()).await` 改为 `app.get(path).await`。
- `app.acting_as(principal).await?` 与 `.await.unwrap()` 改为 `app.acting_as(principal).await`。要断言签发被拒，直接调用 `AuthSessions::issue_token(principal, LoginOptions::default())`，取 `.err()`。

## task-unique-limits

引入提交：`13f034e0`（2026-10-14）

Task 新增唯一任务、时间窗限速、全局并发与批次进度，存储 SPI 与存储布局随之变化。只追加控制行与键，不改已有记录。

| 改动 | 迁移 |
|---|---|
| `TaskAdmission` 新增 `unique: Option<UniqueKey>` | 手写的 `TaskAdmission` 字面量补上 `unique: None` |
| `TaskClaim` 新增 `limits: Vec<ClaimLimit>`，存储在领取时按它限速与限并发 | 手写的 `TaskClaim` 字面量补上 `limits: Vec::new()`；自定义 `TaskStore` 要执行 `limits` 才能让 `rate` 与 `global_concurrency` 生效，包装存储原样转发 |
| `GraphStore` 新增带缺省实现的 `batch_progress(root)`，缺省返回 `UnsupportedBackend` | 包装存储转发给内层，否则 `TaskHandle::progress()` 读不到进度 |
| SQL `kxed_task_control` 新增 kind 5（唯一键）、6（全局并发名额）、7（限速计数）三种行；Redis/Valkey 新增 `:unique`、`:slots:<声明>`、`:rate:<声明>` 键，图的 Hash 新增 `succeeded`、`failed` 计数 | 混跑期间旧进程不判唯一键也不执行限额，同键可能重复入队、限额可能被旧进程突破；依赖它们的声明等全部进程升级后再上线。升级前已在执行的子任务不计入 Redis 的成功与失败数 |
| `TaskSpec` 新增常量 `RATE`、`GLOBAL_CONCURRENCY` 与方法 `unique_key`，都有缺省值；显式内存模式注册带限额的声明返回 `TaskRegistrationError::LimitRequiresDurable`，带唯一键的提交返回 `TaskOptionsError::UniqueNeedsStorage` | 手写 `TaskSpec` 无需改动；内存模式下去掉这些声明或配置 `tasks.storage.url`；错误类型的现名见 [task-registration-names](#task-registration-names) |

```bash
rg -n 'TaskAdmission \{|TaskClaim \{|impl (TaskStore|GraphStore) for' -g '*.rs'
```

改前，用幂等键加 handler 里的查询去重，限速靠失败后重试：

```rust
ctx.submit(SyncInventory { sku: sku.clone() }).key(format!("sync:{sku}")).await?;
```

改后：

```rust
#[task(unique = "sync:{sku}", rate = "60/1m", global_concurrency = 2)]
impl NormalTask for SyncInventory {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}
```

## non-exhaustive-error-structs

引入提交：`f66390d3`（2026-10-14）

名字以 `Error` 或 `Err` 结尾的公开错误 struct 与错误枚举一样加 `#[non_exhaustive]`，以后增加字段不再是破坏性变化：core 的 `AppErr`、`ArgError`、`AppKeyError`，Task 的 `TaskSettingsError`、`ParseTaskIdError`、`ParseCronScheduleIdError`、`ParseCronOccurrenceIdError`、`ParseDeadLetterCursorError`，session 的 `SessionError`、`ParseSessionKeyError`，Livecell 的 `LiveError`、`CommandError`、`AttributeNameError`、`PageCallError`，SDUI 的 `RecordError`、`TreeError`、`GlobalSearchError` 与 Fly 的 `ResourceError`。字段私有的那些本来就只能经构造函数创建，不受影响；受影响的是在应用里写字段全公开的 `TaskSettingsError`、`ArgError`、`CommandError` 的结构体字面量，以及把单元 struct（`ParseTaskIdError` 等）当值构造或当模式匹配的代码。

```bash
rg -n '(TaskSettingsError|ArgError|CommandError) \{|Parse(TaskId|CronScheduleId|CronOccurrenceId|DeadLetterCursor|SessionKey)Error\b|AppKeyError\b' -g '*.rs'
```

迁移：

- `ArgError { arg, message }` 改为 `ArgError::missing(arg)` 或 `ArgError::invalid(arg, value, reason)`。
- 断言 `Err(TaskSettingsError { field, rule })` 改为取 `unwrap_err()` 后比较 `field` 与 `rule`，解构写 `TaskSettingsError { field, rule, .. }`。
- 模式里的单元 struct 写成 `ParseTaskIdError { .. }`，例如 `matches!(result, Err(TaskControlError::InvalidId(ParseTaskIdError { .. })))`；应用不再构造这些解析错误，由对应的 `FromStr` 返回。

## webhook-schemes

引入提交：`f26e69d7`（2026-10-14）、`d91534fc`（2026-10-14）

`VerifiedWebhook<S>` 支持四种签名格式（`kxed` 缺省、`stripe`、`github`、`standard_webhooks`），可改头名的配置删除。本节引入时格式由配置 `webhooks.<name>.scheme` 选择，这个键已删除，现行写法是在来源类型上声明 `const SCHEME`，见 [webhook-scheme-registration](#webhook-scheme-registration)；去重改用 `Cache::once`，见 [webhook-once](#webhook-once)：

| 改动 | 迁移 |
|---|---|
| `webhooks.<name>.signature_header` 与 `timestamp_header` 删除，写了时配置校验以未知字段失败 | 删掉这两个键；对方是 Stripe、GitHub 或 Standard Webhooks 时在 `impl WebhookSource` 里写 `const SCHEME: WebhookScheme = WebhookScheme::Stripe;` 等 |
| `kxed` 格式的头名由 `Webhook-Signature`、`Webhook-Timestamp` 改为 `Kxed-Signature`、`Kxed-Timestamp`，不再与 Standard Webhooks 撞名 | 自己写的发送方改发新头名；发送方是 kxed 应用时随升级一起改 |
| `kxed` 以外的格式必须写 `webhooks.<name>.secret`，缺了 `config check` 与启动失败；只有 `kxed` 格式在没写时从 `app.key` 派生 | 为每个第三方来源配置对方给的签名密钥；两个不同应用之间配显式 `secret`，不再为此共用 `app.key` |
| `Webhook::new(secret)` 改为 `Webhook::new(scheme, secret)`，返回 `Result<Webhook, InvalidWebhookSecret>`（错误类型现名见 [error-type-names](#error-type-names)） | 原来的调用写成 `Webhook::new(WebhookScheme::Kxed, secret)?` |
| `WebhookScheme` 加 `#[non_exhaustive]`，crate 外的穷举 `match` 编译失败 | 给 `match scheme` 补一个 `_ =>` 分支 |
| 文档不再建议按 `X-GitHub-Delivery` 去重：这个头不在签名范围内，重放时可以随意改写 | 改用 `hook.replay_key()` 作去重键，开 `cache` feature 时直接 `ctx.cache()?.once(&hook, async { .. }).await?` |

```bash
rg -n 'signature_header|timestamp_header|SIGNATURE_HEADER|TIMESTAMP_HEADER|Webhook-Signature|Webhook-Timestamp|Webhook::new\(|match .*scheme|(?i)x-github-delivery' -g '*.rs' -g '*.toml' -g '*.yaml' -g '*.env'
```

改前，对方是 Stripe 时只能改头名，签名格式对不上，回调全部 403：

```toml
[webhooks.billing]
signature_header = "Stripe-Signature"
```

改后，格式由来源类型声明，配置里不写 `scheme`：

```rust
struct Billing;

impl WebhookSource for Billing {
    const NAME: &'static str = "billing";
    const SCHEME: WebhookScheme = WebhookScheme::Stripe;
}

App::new().webhook::<Billing>()
```

密钥照旧放在 `KXED__WEBHOOKS__BILLING__SECRET`，对方轮换时旧值放进 `webhooks.billing.previous_secrets`。

## maintenance-scope

引入提交：`e2aaafa8`（2026-10-14）

没有 Task 声明与 durable 订阅、也没有显式写 `tasks.storage.url` 的应用不打开 Task 存储，`down` 与 `up` 把维护状态写进工作目录下的 `kxed-maintenance` 文件，只有本机同一工作目录的进程读得到。以前多进程部署在一处执行 `down` 照常成功，其余进程继续放行业务请求。现在部署配置按多进程写（`fabric.seeds` 非空，或 `fabric.placement.expected_nodes`、`quorum` 大于 1）时，这两条命令以 69 拒绝执行、不写文件，stderr 写出改法。没有 Task 声明时，显式写成 Redis 或 Valkey 的 `tasks.storage.url` 现在也打开存储，维护状态写进共享控制行。`down` 与 `up` 的输出新增 `scope`（`shared` 或 `local`）与 `file`（`local` 时是文件的绝对路径），解析 `--json` 输出的脚本要接受这两个字段。维护文件读写失败的响应 code 由 `task_storage_unavailable` 改为 `maintenance_unavailable`（仍是 503），`MaintenanceError` 实现 `CallFailure`。

```bash
rg -n '\b(down|up)\b.*(--force|--json)|kxed-maintenance|task_storage_unavailable' -g '*.sh' -g '*.yaml' -g '*.yml' -g '*.rs' -g 'Makefile'
```

迁移：

- 多进程部署在每个进程的配置里显式写 `tasks.storage.url`，取共享的 PostgreSQL、MySQL、TiDB、Redis 或 Valkey，可以与 `database.url` 相同；写好后 `down` 输出 `scope shared`。
- 单进程部署不用改，输出的 `scope local` 与 stderr 的 `note:` 写明只作用于本机。

## presence-diff

引入提交：`d46f83bd`（2026-10-14）

presence channel 的增量帧 `presence_joined` 与 `presence_left` 合并为 `presence_diff`，对应 Phoenix 的 `presence_diff`：`{"type":"presence_diff","topic":..,"joins":[..],"leaves":[..]}`。一次操作（进程离开、对端快照、连接关闭）的变化在每个 topic 合成一帧，同一 uid 先离开后加入时两边各有一项，接收方先应用 `leaves` 再应用 `joins`；超过 64KiB 时切成多帧，`leaves` 全部在 `joins` 之前。原来收不下增量帧的连接静默丢帧并留下已离开的成员，现在改收一帧 `presence_state`，见 [presence-resync](#presence-resync)。

用 `KxedChannels`（`channels_script` 提供的脚本）的应用不需要改动，`here`、`joining`、`leaving` 回调不变。自己解析这些帧的客户端改为读 `joins` 与 `leaves` 两个数组。

`kxed-presence`：`TopicPresenceListener::presence_changed(&self, topic, &PresenceChange)` 改为 `presence_changed(&self, &PresenceDiff)`，`PresenceDiff` 带 `topic`、`joins`、`leaves`；`PresenceChange` 不再公开。listener 仍按发生顺序串行调用，实现仍只能非阻塞入队。只有直接组装 `PresenceRuntime` 并实现自己 listener 的宿主受影响。

```bash
rg -n 'presence_joined|presence_left|PresenceChange|presence_changed' -g '*.rs' -g '*.js' -g '*.ts'
```

## presence-resync

引入提交：`2cdfb3c2`（2026-10-14）

presence channel 收不下 `presence_diff` 的连接不再被关闭。以下三种情况，这条连接改收一帧 `presence_state`，按那一刻的成员表纠正：发送队列或进程出站字节预算收不下 diff；一个 diff 的各帧合计超过 256KiB；Presence 的投递积压超过 16384 条、丢弃了这个 topic 的增量。全量也立即收不下时，连接等出站预算，期间跳过后续 diff，等满 120s 仍收不下才按慢读关闭。规则见 [channels 的 presence channel](../crates/kxed/src/protocol/ws/channels/README.md#presence-channel)。

用 `KxedChannels` 的应用不需要改动：订阅中途收到全量时成员表整体替换，`here` 回调再触发一次。自己解析这些帧的客户端在订阅期间也要处理 `presence_state`，收到时整体替换成员表，之后的 diff 按成员 id 应用（已在的不再加入，不在的不再离开）。

`kxed-presence`：`TopicPresenceListener` 新增必须实现的 `presence_resync(&self, topic: &str)`，投递积压超限、丢弃了 `topic` 的增量时调用，实现读 `topic_presence` 把全量发给订阅者。成员变化改由 `PresenceRuntime::run` 里的投递任务交给 listener，`track`、`untrack` 与对端帧接纳只入队；只用 `managed` 构造又不运行 `run` 的 runtime 不再投递成员变化。只有直接组装 `PresenceRuntime` 并实现自己 listener 的宿主受影响。

```bash
rg -n 'impl TopicPresenceListener|PresenceRuntime::managed' -g '*.rs'
```

## compose-app-key

引入提交：`bd53280e`（2026-10-14）

full-backend image 的配置不再带 `session.cookie.protection.key_base64`（现名 `session.cookie.protection.key`，见 [session-names](#session-names)）的空串占位，session cookie 密钥从 `app.key` 派生。`deploy/compose` 的 `n1`、`nginx`、`caddy` 改从 host 变量 `KXED_APP_KEY` 注入 `KXED__APP__KEY`，不再读 `KXED_SESSION_KEY_BASE64`；`split` 与 `full-stack` 的 `prepare-secrets.sh` 新生成 `secrets/app_key` 与 `secrets/app.toml`，作为 Compose secret `app_config` 挂到 production overlay，`secrets/session.toml` 不再带 key。`cargo xtask compose-contract` 要求每个应用服务都收到 `app.key`。host 变量后来改名 `KXED__APP__KEY`，见 [host-variable-names](#host-variable-names)。

```bash
rg -n 'KXED_SESSION_KEY_BASE64|PROTECTION__KEY_BASE64|session_config' -g '*.yaml' -g '*.env' -g '*.sh'
```

照 compose 拓扑部署的环境把 `KXED_SESSION_KEY_BASE64` 换成 `KXED_APP_KEY`（`openssl rand 64 | base64 | tr -d '\n'`），自己的 compose 文件同样换成 `KXED__APP__KEY`，并重新运行 `prepare-secrets.sh` 生成 `app.toml`。session 密钥随之改变，现有 cookie 失效一次，用户重新登录。EC2 overlay 与 Kubernetes `kxed-resources` Secret 的文档同样改为放 `app.toml`（`key = ".."`），`session.toml` 不再带 key；已在 `session.toml` 或环境里写显式 `session.cookie.protection.key_base64` 的部署不受影响，显式值优先。

## client-ip-source

引入提交：`10536025`（2026-10-14）

`security.trusted_proxy` 成为唯一的可信代理配置，SecurityPlugin 写入请求扩展的 `ClientIp` 成为唯一的客户端地址。`livecell.forward.trusted_proxy`、`fly.accounts.trusted_proxy` 与类型 `TrustedProxyMode`（`kxed::plugins::livecell::TrustedProxyMode`）删除；配置里残留的这两个键不再生效，Livecell 与 Fly 也不再自己解析转发头。Livecell 的转发准入与本机首屏闸、Fly 的登录来源改读 `ClientIp`，因此跟随 `security.trusted_proxy.cidrs`：多层代理下取到真实客户端，连接对端不在 `cidrs` 里时伪造的转发头不再换来新的限流桶。

WebSocket 的按来源连接配额改按握手请求的 `ClientIp` 计：Security 取 `forwarded_headers` 时，代理后的每个客户端各占 `server.connections.max_per_source`，不再共用代理地址的一份；`Ws::client_ip()` 返回同一个地址，连接上的 `AppCtx::client_ip()` 不再是 `None`。业务 TCP、SSE 与流式 gRPC 仍按连接对端计，代理网段继续写在 `server.connections.exempt_sources`；SSE 与流式 gRPC 的现行口径见 [long-response-client-ip](#long-response-client-ip)。

```bash
rg -n 'livecell\.forward\.trusted_proxy|fly\.accounts\.trusted_proxy|FORWARD__TRUSTED_PROXY|ACCOUNTS__TRUSTED_PROXY|TrustedProxyMode|trusted_proxy' -g '*.rs' -g '*.toml' -g '*.yaml' -g '*.env'
```

只写了 Livecell 或 Fly 的键而没有注册 SecurityPlugin 的部署：注册 `SecurityPlugin`（facade feature `security`），把取值改写到 `security.trusted_proxy.policy`，删掉 `livecell.forward.trusted_proxy` 与 `fly.accounts.trusted_proxy`。改前：

```toml
# config/fly.toml
[accounts]
trusted_proxy = "forwarded_headers"
```

改后：

```toml
# config/security.toml
[trusted_proxy]
policy = "forwarded_headers"
cidrs = ["10.0.0.0/8"]
```

原来显式写 `peer` 覆盖 Security 的部署改为 Security 写 `peer`。已经只设 Security 策略、两个键保持缺省 `inherit` 的部署删掉这两个键即可，单层代理下取值不变。启动 warn 的条件随之收窄为「没有注册 SecurityPlugin 或 `security.trusted_proxy.policy` 是 `unset`」。

## forwarded-header-order

引入提交：`45b59738`（2026-10-14）

`security.trusted_proxy.policy = "forwarded_headers"` 读转发头的顺序由 `X-Forwarded-For`、`X-Real-IP`、`Forwarded` 改为 `X-Forwarded-For`、`Forwarded`、`X-Real-IP`，`kxed_core::forwarded_client` 与 `forwarded_client_through` 同样改变。`X-Real-IP` 只有一项、没法按 `cidrs` 跳过可信代理，原来只写 `Forwarded` 的入口代理透传客户端带来的 `X-Real-IP` 时，伪造值会成为 `ClientIp`。入口代理写 `X-Forwarded-For` 的部署（包括仓库 `deploy/` 下的 nginx、Caddy 与 Kubernetes Ingress）结果不变。

```bash
rg -n -i 'x-real-ip|real_ip|forwarded' -g '*.conf' -g '*.yaml' -g 'Caddyfile' -g '*.cfg'
```

入口代理只写 `X-Real-IP` 时，结果在客户端带了 `Forwarded` 的请求上改变：在代理上删掉客户端带来的 `Forwarded` 与 `X-Forwarded-For`（nginx 写 `proxy_set_header Forwarded "";`），或改为覆盖写入 `X-Forwarded-For`（`proxy_set_header X-Forwarded-For $remote_addr;`）。入口代理只写 `Forwarded` 时同样删掉客户端带来的 `X-Forwarded-For`。

## task-identity

引入提交：`d91534fc`（2026-10-14）

`Identity` 只实现 `Serialize`，不再实现 `Deserialize`：请求体里的身份是客户端自报的，以前写进 `Json<..>` 的结构体也能编译，再交给 `ctx.authorize_as` 就按伪造的身份判定。Task payload 里的发起方身份改为 `TaskIdentity`，由 `identity.for_task()` 产生，序列化形状不变，已写进 Task 存储的记录照常读回；它按 `&Identity` 解引用，`ctx.authorize_as(&self.who, ..)`、`can_as`、`inspect_as` 的写法不变。

```bash
rg -n 'Identity::clone|who: Identity|: Identity,|from_(str|slice|value)::<Identity>' -g '*.rs'
```

改前：

```rust,ignore
#[derive(Serialize, Deserialize)]
struct PublishPost {
    who: Identity,
    post_id: u64,
}

ctx.submit(PublishPost { who: Identity::clone(&who), post_id: id }).await?;
```

改后：

```rust,ignore
#[derive(Serialize, Deserialize)]
struct PublishPost {
    who: TaskIdentity,
    post_id: u64,
}

ctx.submit(PublishPost { who: who.for_task(), post_id: id }).await?;
```

## totp-verify-last-step

引入提交：`d91534fc`（2026-10-14）

`TotpSecret::verify(code, unix_seconds)` 改为 `verify(code, unix_seconds, last_step)`（参数 `unix_seconds` 现名 `unix_secs`，见 [duration-suffixes](#duration-suffixes)）：只接受晚于 `last_step`（账户上次成功的 step，没有时传 `None`）的码。以前防重放全靠调用方自己比较 step，写成 `verify(..).is_some()` 时同一个码在约 90 秒内能用两次。返回的 step 仍要按「已存 step 早于它」条件写回账户行，并发提交同一个码时只有一个成功；不想自己写这段时改用 `ctx.two_factor_login()?`，见 [auth README](../plugins/auth/README.md#json-两步登录)。

```bash
rg -n '\.verify\([^,]+,[^,]+\)' -g '*.rs'
```

改前：

```rust,ignore
let step = secret.verify(&code, now).ok_or(rejected())?;
if step <= account.totp_last_step.unwrap_or(i64::MIN) {
    return Err(rejected());
}
```

改后：

```rust,ignore
let step = secret.verify(&code, now, account.totp_last_step).ok_or(rejected())?;
```

## same-names

引入提交：`88bbeaee`（2026-10-14）

同一个概念在测试、handler 与出站请求里用同一个名字，名字取 Laravel 的叫法（`withToken`、`withBasicAuth`、`json`、`assertSee`、`assertRedirect`）：

| 改动 | 迁移 |
|---|---|
| `TestApp::tasks()` 删除，`app.tasks()` 解析到 handler 里的 `AppCtxTasks::tasks`，返回 `Result<Arc<TaskService>, AppErr>` | `app.tasks().trigger_cron(id)` 改为 `app.tasks()?.trigger_cron(id)`，测试函数不返回 `Result` 时写 `.unwrap()` |
| 出站 `HttpRequest` 的 `bearer`、`basic_auth`、`body_json`、`body_form` 改名 `with_token`、`with_basic_auth`、`json`、`form` | 按名字替换，参数不变 |
| `TestRequest::bearer_auth` 改名 `with_token` | 按名字替换 |
| 测试客户端（`TestApp`、`TestClient`、`session_client`）不再跟随重定向，3xx 原样交给断言；`TestResponse` 新增 `assert_see`、`assert_dont_see`、`assert_redirect(location)` | 依赖自动跳转的测试先 `assert_redirect(..)`，再按 `Location` 请求一次目标页 |

```bash
rg -n '\.(bearer|basic_auth|body_json|body_form|bearer_auth)\(|app\.tasks\(\)\.' -g '*.rs'
```

## task-storage-declarations

引入提交：`88bbeaee`（2026-10-14）

`#[task(unique = ..)]` 与 `#[task(exclusive = ..)]` 生成 `TaskSpec::UNIQUE`、`TaskSpec::EXCLUSIVE`，没有持久存储的 `TaskPlugin`（直接 `TaskPlugin::new` 或 `TaskService::new` 的显式内存模式）注册这类声明时返回 `TaskRegistrationError::UniqueRequiresDurable` 或 `ExclusiveRequiresDurable`，原来注册成功、第一次提交才返回 500 `task_internal`。死信、失败钩子、限额与这两类声明由 `TaskSpec::storage_refusal` 给出同一个错误，`TaskPlugin` 在 build 与 `config check` 预检时都按它判定，预检通过的配置启动时不会再因这类声明失败。默认 assembly 有 Task 声明时总会打开 Task 存储，不受影响。

| 改动 | 迁移 |
|---|---|
| 内存模式下带 `unique` 或 `exclusive` 声明的 Task 注册失败 | 测试改用 `kxed::testing::config()`（内存 SQLite 存储），或把键移到提交处的 `.unique(..)`、`.exclusive(..)` |
| `TaskDeclaration` 新增 `storage_refusal: fn() -> Option<TaskRegistrationError>` | 手写 `TaskRegistration` 字面量补上 `storage_refusal: <T as TaskSpec>::storage_refusal`，或返回 `None` 的函数；类型名的现行写法见 [task-resident-names](#task-resident-names)，错误类型的现行写法见 [task-registration-names](#task-registration-names) |

```bash
rg -n 'TaskDeclaration \{|TaskService::new\(|TaskPlugin::new\(' -g '*.rs'
```

## maintenance-business-database

引入提交：`88bbeaee`（2026-10-14）

没有 Task 声明与 durable 订阅的应用，`database.url` 是 SQL 业务库（内存 SQLite 除外）而没写 `tasks.storage.url` 时，维护状态写进业务库的共享控制表 `kxed_task_control`，不再写工作目录的 `kxed-maintenance` 文件。启动时连业务库并只建这一张表，不建 Task 表、不领取 Task，`about` 的 `task_storage` 仍是 `not opened`；连不上业务库时启动失败。多进程部署的 `down` 与 `up` 输出 `scope shared`，原来以 69 拒绝执行，要求另写一份与 `database.url` 相同的 `tasks.storage.url`。没有业务库的应用照旧写本机文件。

```bash
rg -n 'tasks\.storage\.url|TASKS__STORAGE__URL|kxed-maintenance' -g '*.toml' -g '*.yaml' -g '*.yml' -g '*.env'
```

迁移：只为维护模式写了与 `database.url` 相同的 `tasks.storage.url` 的部署可以删掉它；保留时它把业务库当作完整的 Task 存储打开并建 Task 表。维护期间留在旧 `kxed-maintenance` 文件里的状态不再被读取，升级前先执行 `up`。

## task-envelope-request-id

引入提交：`c8e83c69`（2026-10-14）

在 HTTP 请求、WebSocket 或业务 TCP 的请求作用域里提交的 Task，记录带上那次请求的 request id，执行时 `task.attempt` span 带 `request_id` 字段，handler 日志据此关联到发起请求，不开 OTel 也能按 id 串起来；超过 128 字节的 id 不记。持久记录把它存在信封里，SQL 与 Redis 存储的表结构和布局不变，执行信封格式由 4 升到 5。远端执行帧不带它，经 Fabric 交给别的进程执行的那一次 attempt 的 span 没有 `request_id`。

| 改动 | 迁移 |
|---|---|
| 旧 binary 读到格式 5 记录按无法解释处理，累计 5 次领取后结算为 `Failed`。新 binary 读到格式 4 记录在本节引入时同样结算，自 [task-envelope-foreign-format](#task-envelope-foreign-format) 起改为不执行、不结算 | 升级前让待执行与重试中的 Task 跑完，整批替换进程，不做逐台滚动；开发库可按 [dev-storage-rebuild](#dev-storage-rebuild) 删除重建 |
| `kxed_core::audit::current_request_id()` 读当前请求作用域的 request id，`as_actor` 改写的作用域里为 `None`（现名 `within_actor`，见 [core-method-names](#core-method-names)） | 自己的 Task 存储或日志层要关联请求时调用它 |

```bash
rg -n 'request_id|task\.attempt' -g '*.rs' -g '*.yaml'
```

## task-envelope-foreign-format

引入提交：`c65002a3`（2026-10-14）

已领到租约的 Task 记录，执行信封的格式号（记录输入的第一个字节，公开为 `kxed_task::storage::ENVELOPE_FORMAT`）与本 binary 不同时，不再按无法解释累计领取次数、到第 5 次结算为 `Failed`：本 binary 不执行、不计 attempt、不调 `hold_unexplained`、不结算，保留租约到期后交给其他进程，计入 `kxed_task_unexplained_records_total{outcome="foreign_format"}`，error 日志带 `record_format` 与 `binary_format`。格式号相同而解不开或与声明不符的记录照旧在第 5 次领取时结算。保护只在新旧两侧都带这一版时成立：更早的 binary 读到更新格式的记录仍按 5 次后 `Failed` 处理。

| 改动 | 迁移 |
|---|---|
| 执行信封格式变化的 release 混跑时，双方的在途 Task 都停在领取上，不再丢成 `Failed` | 照旧整批替换，不做逐台滚动，升级与回退前都先让待执行与重试中的 Task 跑完；部署文档的不能滚动条件与回退表已列入这一项，见 [deploy 的回退表](../deploy/README.md#回退到上一版-binary) |
| 全部换成新格式后，本 binary 读不懂的残留记录不会再被执行，每个租期写一次 error 日志 | 用 `./app task list --foreign-format` 列出、`./app task cancel --foreign-format --force` 结束，需要时重新提交；前一个格式自 [task-envelope-previous-format](#task-envelope-previous-format) 起直接读出 |
| `kxed_task_unexplained_records_total` 多一个 `outcome="foreign_format"` 取值 | 按 outcome 求和的看板与告警排除它；单独告警用 `deploy/observability/prometheus-service.yaml` 的 `KxedTaskForeignFormatReleased` |
| `cargo xtask upgrade-mix` 按两个 revision 的 `HELLO_VERSION` 与 `ENVELOPE_FORMAT` 选择逐台或整批替换；只有信封格式不同时先让在途 Task 跑完再整批替换 | 无 |

```bash
rg -n 'kxed_task_unexplained_total' -g '*.yaml' -g '*.yml' -g '*.json'
```

## webhook-once

引入提交：`95598a21`（2026-10-14）

`first_delivery` 先记下去重键再处理，处理失败的分支要手动 `invalidate`，`?` 提前返回的路径漏掉这一步时，Standard Webhooks 与 GitHub 用同一个键的重投被当成重放吞掉。`Cache::once` 只在处理成功后保留键。签名格式改由来源类型声明，只经环境变量注入 `secret` 的部署不再回落成 `kxed` 格式。

| 改动 | 迁移 |
|---|---|
| `Cache::first_delivery(&hook)` 删除 | `if !cache.first_delivery(&hook).await? { return .. }` 加处理代码，改为 `cache.once(&hook, async { .. }).await?`，返回 `None` 时按重复投递应答；删掉失败分支里的 `invalidate(hook.replay_key())` |
| `WebhookSource` 新增 `const SCHEME: WebhookScheme`，缺省 `WebhookScheme::Kxed`；格式取它，不再取配置 | 第三方来源在 `impl WebhookSource` 里写 `const SCHEME: WebhookScheme = WebhookScheme::Stripe;` 等；删掉配置里的 `scheme`，它已在 [webhook-scheme-registration](#webhook-scheme-registration) 删除，写了时配置校验以未知字段失败 |
| 本节引入时配置 `webhooks.<name>.scheme` 与 `SCHEME` 不同的请求返回 500 `webhook_scheme_mismatch`，这个配置键与错误码已在 webhook-scheme-registration 删除；第三方来源缺 `secret` 或解不开时请求返回 500 `webhook_secret_invalid` | 每个来源按 webhook-scheme-registration 在 `App::new()` 上登记 `.webhook::<S>()`，缺 `secret` 在 `config check` 与启动时就报出 |

```bash
rg -n 'first_delivery|impl WebhookSource|webhooks\.[a-z_]+\.scheme|WEBHOOKS__.*__SCHEME' -g '*.rs' -g '*.toml' -g '*.env' -g '*.yaml'
```

本节的 `webhook_secret_invalid` 后来改名，现行写法见 [error-code-domains](#error-code-domains)。

## task-identity-payload-only

引入提交：`a4a7d1d7`（2026-10-14）

`TaskIdentity` 只在框架解 Task 输入、Resident 消息与 Resident 调用的 payload 时能反序列化。以前它公开实现 `Deserialize`，Task 结构体兼作 `Json<..>` 请求体时客户端能在请求里自报 guard、subject 与 tenant，再经 `ctx.authorize_as(&self.who, ..)` 按伪造的身份判定。现在请求体、Event payload 与应用自己的 `serde_json::from_*` 里出现它都解码失败，请求返回 4xx；Task 里的写法与已写进 Task 存储的记录不变。

```bash
rg -n 'TaskIdentity' -g '*.rs'
```

改前：

```rust,ignore
async fn publish(ctx: AppCtx, Json(task): Json<PublishPost>) -> Result<&'static str, AppErr> {
    ctx.submit(task).await?;
    Ok("queued")
}
```

改后：

```rust,ignore
#[derive(Deserialize)]
struct PublishRequest {
    post_id: u64,
}

async fn publish(ctx: AppCtx, Json(body): Json<PublishRequest>) -> Result<&'static str, AppErr> {
    let who = ctx.require_identity().await?;
    ctx.submit(PublishPost { who: who.for_task(), post_id: body.post_id }).await?;
    Ok("queued")
}
```

## second-factor-security-stamp

引入提交：`a4a7d1d7`（2026-10-14）

JSON 两步登录的 challenge 带上签发时 principal 的安全戳，`PendingLogin::verify` 先与账户当前的戳比对，不一致返回 401 `login_challenge_invalid`；交出的 principal 带回这个戳，不再是 `None`。本节引入时 principal 经 `into_principal()` 取得，它已删除，现行写法是 `verify` 验过后直接返回 principal，见 [pending-login-verify](#pending-login-verify)。第二步失败按 `SECOND_FACTOR_QUOTA`（每账户 300 秒 5 次）自动计数，满额 429 `rate_limited`，计数用 `SecurityPlugin` 发布的 `RateLimiter`，没装时按进程计数。账户在 Fly 的 `SeaOrmAccountService` 里时改用 `FlyAccountPlugin::seaorm` 发布的 `FlySecondFactors`。本节的错误码、配额常量与两个类型后来改名，见 [account-error-codes](#account-error-codes) 与 [account-method-names](#account-method-names)。

| 改动 | 迁移 |
|---|---|
| `SecondFactorAccounts` 新增必需方法 `security_stamp(subject)` | 返回账户当前的安全戳，账户已删除或停用时返回 `None`；不用安全戳的应用返回 `Ok(None)` |
| `TwoFactorLogin::new(signer, guard)` 增加第三个参数 `RateLimiter` | 应用经 `ctx.two_factor_login()?` 取得时不用改；自己构造时传 `(*ctx.rate_limiter()?).clone()` 或 `RateLimiter::process_local()` |
| 原来在取出 principal 之后补 `with_security_stamp`、在 `verify` 失败时自己 `hit` 的代码 | 删掉：戳由 challenge 带回，计数由 `verify` 完成；`challenge(&principal)` 传入的 principal 要带上安全戳 |

```bash
rg -n 'SecondFactorAccounts|TwoFactorLogin::new|into_principal\(\)' -g '*.rs'
```

## task-unique-method

引入提交：`cd5c8688`（2026-10-14）

提交处的唯一键按阶段分成两个方法：`.unique(key)` 挡到同键的那一条结束，`.unique_until_started(key)` 只挡到它开始执行，双参数的 `.unique(key, UniquePolicy)` 删除。声明处新增 `unique_until = "started"`，写在 `unique = ".."` 旁边，`TaskSpec` 随之新增带缺省值 `UntilFinished` 的常量 `UNIQUE_POLICY`，手写 `TaskSpec` 无需改动。存储与 wire 不变。提交处的 `.unique(key)` 后来改为只换键、阶段沿用声明的 `unique_until`，见 [task-submit-key-only](#task-submit-key-only)。

```bash
rg -n '\.unique\(' -g '*.rs'
```

改前：

```rust
ctx.submit(SyncOrder { order_id }).unique(format!("order:{order_id}"), UniquePolicy::UntilFinished).await?;
ctx.submit(SyncOrder { order_id }).unique(format!("order:{order_id}"), UniquePolicy::UntilStarted).await?;
```

改后：

```rust
ctx.submit(SyncOrder { order_id }).unique(format!("order:{order_id}")).await?;
ctx.submit(SyncOrder { order_id }).unique_until_started(format!("order:{order_id}")).await?;
```

## openapi-routes-one-path

引入提交：`8d896a57`（2026-10-14）

`Router::api` 收到一次 `routes!` 里路径不同的 handler 时，整条登记成为启动错误 `Router::api got handlers of more than one path (..)`。原来这些 handler 合成的同一个方法路由挂到每条路径上，例如 `routes!(index, destroy)` 让 `/notes` 多出 DELETE、`/notes/{id}` 多出 GET，`routes` 命令列出它们而文档里没有。同一路径的多个方法照旧写在一次 `routes!` 里。

| 改动 | 迁移 |
|---|---|
| 跨路径的 `routes!` 启动失败 | 按路径拆开：`router.api(routes!(index, store)).api(routes!(show, destroy))`，每次 `routes!` 只收同一路径的 handler |

```bash
rg -n 'api\(routes!' -g '*.rs'
```

## webhook-scheme-registration

引入提交：`a2f723ad`（2026-10-15）

webhook 的签名格式在代码 `WebhookSource::SCHEME` 与配置 `webhooks.<name>.scheme` 两处声明，不一致要到第一条回调才报 500，只在代码里声明的第三方来源缺 `secret` 也要到请求时才发现。现在格式只由 `SCHEME` 声明，`App::webhook::<S>()` 把来源送进预检。`Cache::once` 原来在处理前就按 `replay_window()` 占键，进程在处理途中崩溃时 GitHub 格式的重投 72 小时内都被当成重放丢掉；现在先写短期的处理中标记，成功后才延长。

| 改动 | 迁移 |
|---|---|
| 配置键 `webhooks.<name>.scheme`（`KXED__WEBHOOKS__<NAME>__SCHEME`）删除，写了时配置校验以未知字段失败；500 `webhook_scheme_mismatch` 删除 | 删掉配置与部署清单里的 `scheme`，在 `impl WebhookSource` 里写 `const SCHEME: WebhookScheme = WebhookScheme::Stripe;` 等 |
| 新增 `App::webhook::<S>()`：登记的来源缺 `secret`、解不开或 `kxed` 格式两种密钥都没有时，`config check` 与启动报同一条 `App::webhook at <位置> failed: ..` | 每个来源在 `App::new()` 上登记一次，例如 `.webhook::<Billing>()`；原来靠配置里的 `scheme` 换取预检的部署改用这一行 |
| `WebhookScheme` 进 prelude；`Webhook::configured::<S>(&config)` 与 `WebhookConfigError` 公开；`InvalidWebhookSecret` 的消息改为同时说明缺失与解不开（类型现名见 [error-type-names](#error-type-names)） | 无需改动；断言过这条消息原文的测试改成断言 code `webhook_invalid_secret` |
| `Cache::once` 处理前写 `WEBHOOK_PROCESSING_TTL`（60 秒）的处理中标记，成功后改为保留 `replay_window()`；进程崩溃后最长 60 秒内的重投按重放返回，之后再处理；处理超过 60 秒时之后到达的重投会再处理一次 | 处理耗时可能超过 60 秒的 webhook 改成把工作交给 Task，handler 只提交并返回；业务仍按事件 id 幂等 |

```bash
rg -n 'webhooks\.[a-z_]+\.scheme|WEBHOOKS__.*__SCHEME|webhook_scheme_mismatch|impl WebhookSource|\.once\(&' -g '*.rs' -g '*.toml' -g '*.env' -g '*.yaml'
```

本节的 `webhook_secret_invalid` 后来改名，现行写法见 [error-code-domains](#error-code-domains)。

## pending-login-verify

引入提交：`5e44e0f2`（2026-10-15）

`PendingLogin::verify` 改为 `verify(self, accounts, code) -> Result<AuthPrincipal, AppErr>`，验过才交出要签发的 principal（带 challenge 里签过的安全戳与租户），公开的 `into_principal()` 删除。原来两个独立调用只靠先后顺序保证「先验后签」，漏写或吞掉 `verify` 的错误时照样能签出跳过第二因素的 token。

| 改动 | 迁移 |
|---|---|
| `verify(&self, ..) -> Result<(), AppErr>` 与 `into_principal(self)` | 合成一步：`let principal = login.open(challenge)?.verify(&accounts, code).await?;` |
| 同一个 `PendingLogin` 多次 `verify` | `verify` 取走所有权；每次提交都 `open(challenge)` 一份新的 |

```bash
rg -n 'into_principal\(\)|\.verify\(&' -g '*.rs'
```

## second-factor-process-local

引入提交：`5e44e0f2`（2026-10-15）

没注册 `SecurityPlugin` 而缺省 guard 有认证存储的 `AuthPlugin` 报出进程内数据面 `rate_limit`：JSON 两步登录的每账户失败计数这时只在本进程，N 个进程时同一账户每个窗口能猜 N 倍次数。启动时已在集群里（配置了 `fabric.seeds`）而 `fabric.allow_process_local` 没有列出 `rate_limit` 时，`config check` 与 start 都失败；运行期才被加入集群只写 warn。这份进程内计数改为 `AuthPlugin` 在 start 发布到本 App，不再是进程级全局，同一进程里的多个 App 不再共用。

| 改动 | 迁移 |
|---|---|
| 集群里只注册 `AuthPlugin`（带 `with_store` 或 `with_database`）、没注册 `SecurityPlugin` 时启动失败 | 注册 `SecurityPlugin` 并设 `security.rate_limit.backend = "redis"`；不用两步登录或接受按进程计数时在 `fabric.allow_process_local` 列出 `rate_limit` |

```bash
rg -n 'AuthPlugin::new\(\)|FlyAccountPlugin::|SecurityPlugin' -g '*.rs'
rg -n 'allow_process_local|seeds' -g '*.toml' -g '*.yaml' -g '*.env'
```

## real-ip-inside-cidrs

引入提交：`5e44e0f2`（2026-10-15）

`security.trusted_proxy.policy = "forwarded_headers"` 且 `cidrs` 非空时，请求只带 `X-Real-IP`、它的值又落在 `cidrs` 内，按取不到来源处理（503），`kxed_core::forwarded_client_through` 返回 `None`。原来这个值原样成为 `ClientIp`：只写 `X-Real-IP` 的内层代理把上一层代理的地址写进去时，全部客户端共用这个代理地址的限流桶与登录来源。`cidrs` 为空与入口代理写 `X-Forwarded-For` 或 `Forwarded` 的部署结果不变。

| 改动 | 迁移 |
|---|---|
| `X-Real-IP` 是可信代理地址时 503 | 让写 `X-Real-IP` 的那层代理填客户端地址（nginx 在内层用 `real_ip_header` 与 `set_real_ip_from` 还原后再写 `$remote_addr`），或改为追加 `X-Forwarded-For`（`proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;`） |

```bash
rg -n -i 'x-real-ip|real_ip' -g '*.conf' -g '*.yaml' -g 'Caddyfile' -g '*.cfg'
```

## found-binding

引入提交：`1e9d1991`（2026-10-15）

`Found<E>` 不再固定取路径最后一个参数，`#[audit]` 实体的绑定排除软删除行。原来 `/teams/{team}/notes/{note}` 上的 `Found<team::Entity>` 与 `Found<note::Entity>` 都按 `{note}` 查库，前者静默拿到另一个团队；`#[tenant]` 加 `#[audit]` 的实体把已软删除的行交给 handler，也无法改。

| 改动 | 迁移 |
|---|---|
| 多参数路由上没有指明参数的 `Found` 返回 500 `invalid_path` | 普通实体在 impl 里写 `const PARAM: Option<&'static str> = Some("note");`，`#[tenant]` 或 `#[audit]` 实体写宏参数 `param = "note"`；只有一个参数的路由不用改 |
| `#[audit]` 实体由宏实现 `RouteBinding`，`Found` 对软删除行 404 | 删掉审计实体上手写的 `impl RouteBinding for Entity`，否则重复实现编译失败；要取到软删除行的 handler 改用 `FoundWithTrashed<E>`；原来在 handler 里判断 `deleted_at` 的代码可以删掉 |
| 覆写 `binding_query` 的普通实体 | 签名不变；软删除行与租户条件之外的约束照旧写在里面，`FoundWithTrashed` 走新的 `binding_query_with_trashed`，缺省是 `find_by_id` |
| `#[tenant]` 与 `#[audit]` 的未知参数报错改列出 `param` | 不需要迁移 |

```bash
rg -n 'Found<|impl .*RouteBinding for' -g '*.rs'
```

改前：

```rust
#[kxed::tenant]
#[kxed::audit]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "notes")]
pub struct Model { /* .. */ }

async fn show(Found(team): Found<team::Entity>, Found(note): Found<note::Entity>) -> Result<Json<Model>, AppErr> {
    if note.deleted_at.is_some() {
        return Err(AppErr::not_found());
    }
    Ok(Json(note))
}
```

改后：

```rust
#[kxed::tenant(param = "note")]
#[kxed::audit]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "notes")]
pub struct Model { /* .. */ }

impl RouteBinding for team::Entity {
    const PARAM: Option<&'static str> = Some("team");
}

async fn show(Found(team): Found<team::Entity>, Found(note): Found<note::Entity>) -> Result<Json<Model>, AppErr> {
    if note.team_id != team.id {
        return Err(AppErr::not_found());
    }
    Ok(Json(note))
}
```

## task-exclusive-method

引入提交：`6588845b`（2026-10-15）

提交处的互斥键与唯一键同形：`.exclusive(key)` 让后到的排队，对应 Laravel 的 `WithoutOverlapping`；`.exclusive_or_skip(key)` 让后到的在轮到执行时以 `Cancelled` 结束，对应加 `dontRelease()`。双参数的 `.exclusive(key, ExclusiveMode)` 删除。声明处新增 `exclusive_mode = "skip"`，写在 `exclusive = ".."` 旁边，`TaskSpec` 随之新增带缺省值 `Queue` 的常量 `EXCLUSIVE_MODE`，手写 `TaskSpec` 无需改动。存储与 wire 不变。提交处的 `.exclusive(key)` 后来改为只换键、处置沿用声明的 `exclusive_mode`，见 [task-submit-key-only](#task-submit-key-only)。`ExclusiveMode`、`EXCLUSIVE_MODE` 与 `Exclusive::mode` 现在叫 `ExclusivePolicy`、`EXCLUSIVE_POLICY` 与 `Exclusive::policy`，见 [task-resident-names](#task-resident-names)；声明处的属性键现在叫 `exclusive_policy`，见 [task-registration-names](#task-registration-names)。

| 改动 | 迁移 |
|---|---|
| `.exclusive(key, ExclusiveMode::Queue)` 与 `.exclusive(key, ExclusiveMode::Skip)` 删除 | 分别改为 `.exclusive(key)` 与 `.exclusive_or_skip(key)` |
| 只能在提交处选 `Skip` | 每个提交点都写 `Skip` 的 Task 改在声明里写 `exclusive_policy = "skip"`，提交处不再重复 |
| `ExclusiveMode` 与 `UniquePolicy` 移出 `kxed::prelude`，提交处已没有接收它们的方法 | 手写 `TaskSpec` 常量或读 `Exclusive::policy` 时写 `use kxed::task::{ExclusivePolicy, UniquePolicy};`，现行类型名见 [task-resident-names](#task-resident-names) |

```bash
rg -n '\.exclusive\(|ExclusiveMode|UniquePolicy' -g '*.rs'
```

改前：

```rust
ctx.submit(SyncLedger { account_id }).exclusive(format!("account:{account_id}"), ExclusiveMode::Skip).await?;
```

改后：

```rust
ctx.submit(SyncLedger { account_id }).exclusive_or_skip(format!("account:{account_id}")).await?;
```

## task-envelope-previous-format

引入提交：`6588845b`（2026-10-15）

执行信封按首字节的格式号分派解码：新 binary 直接读前一个格式（格式 4，比格式 5 少提交方 request id），缺的字段取缺省值，下一次检查点或结算写回格式 5。升级前提交、升级后才到期的延迟 Task 照常执行，`N=1` 的应用不必先等它们跑完。其他格式号的记录照旧不执行、不结算；`N=1` 时没有进程会接手它们，改由命令列出与批量取消，不再翻日志逐条处理。旧 binary 仍读不懂格式 5，混跑与回退照旧整批替换。

| 改动 | 迁移 |
|---|---|
| 格式 4 的记录在格式 5 的 binary 上执行，原来按 `foreign_format` 留着 | 无；原来按日志逐条 `task cancel` 的残留格式 4 记录不再出现 |
| 新命令 `./app task list --foreign-format` 与 `./app task cancel --foreign-format`；`task cancel` 的 id 变为可选，两者必须给一个 | 脚本里的 `task cancel <id>` 不变 |
| `TaskStore` 新增 `foreign_format_records(readable, limit)`，缺省实现返回 `UnsupportedBackend`；`TaskService::foreign_format_records(limit)` 与 `ForeignFormatRecord`、`MAX_FOREIGN_FORMAT_PAGE` 公开 | 包装内置存储的自定义 `TaskStore` 把它转发给内层存储，否则这两条命令返回存储错误 |
| 新告警 `KxedTaskForeignEnvelopeFormat`（`deploy/observability/prometheus-service.yaml`，现名见 [observability-vocabulary](#observability-vocabulary)） | 复制规则文件的部署重新同步四个 rule file |

```bash
rg -n 'impl .*TaskStore for' -g '*.rs'
```

## object-store-list-download

引入提交：`b1638ba0`（2026-10-15）

`ObjectStores::list` 改为按 key 字典序分页，`download` 读请求头应答单段 `Range`，本机目录与 S3 的构造函数返回 `ConfigError`。`ObjectStores` 后来改名 `ObjectStoreClient`，见 [object-store-names](#object-store-names)。原来的 `list(prefix, limit)` 截取前 `limit` 个，本机目录上截到的是任意子集，取不到其余对象；`download` 总是整段 200，视频拖动与断点续传都会重新拉整个对象。

| 改动 | 迁移 |
|---|---|
| `list(prefix, limit) -> Vec<ObjectMeta>` 改为 `list(prefix, after, limit) -> ObjectPage` | 第一页写 `list(prefix, None, limit)`，结果取 `.objects`；要取全部时把 `page.next` 作为下一次的 `after`，直到 `next` 为 `None`。`limit` 截到 `1..=MAX_LIST_PAGE`（1000） |
| `download(path, filename)` 改为 `download(path, filename, &headers)` | handler 加参数 `headers: HeaderMap` 并传入；不在 handler 里调用时传 `&HeaderMap::new()`，仍是整段 200，另带 `Accept-Ranges` 与 `ETag` |
| `ObjectStores::local` 与 `ObjectStores::s3` 的错误由 `String` 改为 `ConfigError` | 需要文本时调用 `.to_string()`；`object_store.local.root` 建不成目录时 start 以配置错误失败，进程以 78 退出 |
| key 类型 | 改从 `kxed::plugins::object_store::ObjectPath`（或 `kxed_plugin_object_store::ObjectPath`）引入，原来的 `object_store::path::Path` 仍是同一类型 |

```bash
rg -n '\.list\(|\.download\(|ObjectStores::(local|s3)\(|object_store::path::Path' -g '*.rs'
```

## openapi-route-docs

引入提交：`b8ad6850`（2026-10-14）

facade 的 `kxed::plugins::openapi` 不再再导出 `RouteDocs`。它是 `Router::api` 把登记的路由文档交给 `OpenApiPlugin` 的内部载体，`router.api(routes!(..))` 与 `OpenApiPlugin::new().with_document(..)` 都不需要应用拿到它。crate 自身仍公开导出它，自己组装文档、直接操作它的代码改为依赖 `kxed-plugin-openapi`，从 crate 路径引入。

```bash
rg -n 'RouteDocs' -g '*.rs'
```

改前：

```rust
use kxed::plugins::openapi::RouteDocs;
```

改后：

```rust
// 路由与文档照常经 router.api(routes!(..)) 登记；仍要直接操作 RouteDocs 时：
use kxed_plugin_openapi::RouteDocs;
```

## login-verify-and-upgrade

引入提交：`1bbfd2d9`（2026-10-15）、`18dd34e4`（2026-10-15）

登录只有一种写法：`PasswordVerifier::verify_or_placeholder` 不再公开，改用 `verify_and_upgrade`。两者的占位运算、名额与报错相同，后者在密码正确而存储哈希的参数过时时多返回一份新哈希；原来照教程写的登录在调整 `auth.password.hash_*` 之后从不升级旧哈希。Fly 的 `SeaOrmAccountService` 登录成功时自己写回新参数的哈希，应用不用改代码。

| 改动 | 迁移 |
|---|---|
| `verify_or_placeholder(password, hash).await?` 返回 `bool` | 改为 `verify_and_upgrade(password, hash).await?`，返回 `PasswordCheck`；账户行存在库里的应用 `match` 三个变体，见下一行 |
| 返回 `PasswordCheck::Rehashed(new_hash)` | 以旧哈希为条件写回后按登录成功处理：`UPDATE users SET password_hash = :new WHERE id = :id AND password_hash = :old` |
| 只取 `.is_valid()` | 只适用于不持久化的账户（配置或常量里的哈希、测试夹具）：`Rehashed` 里的新哈希被丢掉，账户行永远停在旧参数，编译器与 `#[must_use]` 都不提示 |

```bash
rg -n 'verify_or_placeholder' -g '*.rs'
```

改前：

```rust
let matched = ctx.passwords()?.verify_or_placeholder(password, stored).await?;
```

改后：

```rust
let matched = match ctx.password_verifier()?.verify_and_upgrade(password, stored.clone()).await? {
    PasswordCheck::Invalid => false,
    PasswordCheck::Valid => true,
    PasswordCheck::Rehashed(new_hash) => {
        // 以 stored 为条件把 new_hash 写回账户行
        true
    }
};
```

## recent-auth-confirm-password

引入提交：`1bbfd2d9`（2026-10-15）

确认密码由 `RecentAuth::confirm` 自己校验密码并计数：原来 handler 先用 `verify` 校验、再调同步的 `confirm(&identity)`，校验与签发之间没有每账户失败计数，持有被盗会话的一方换来源就能继续猜密码。JWT 身份没有认证记录，原来的确认 token 只绑 guard 与 subject，同一账户的另一张 JWT 也能用；现在绑定 JWT 的 `jti`，没有 `jti` 时绑定到期时刻（整秒），这时同一秒签发、TTL 相同的两张 JWT 无法区分。下表的错误码后来改名，见 [account-error-codes](#account-error-codes)。

| 改动 | 迁移 |
|---|---|
| `confirm(&identity) -> Result<String, AppErr>` | 改为 `confirm(&identity, password, stored).await?`，`stored` 是账户行的密码哈希；删掉 handler 里自己的 `verify` 与 422 分支，密码不符由它返回 422 `invalid_password`（code 现名见 [account-error-codes](#account-error-codes)） |
| 新的每账户计数 `PASSWORD_CONFIRMATION_QUOTA`（300 秒 5 次） | 满额 429 `rate_limited`；与两步登录用同一个限流器，集群里照 [second-factor-process-local](#second-factor-process-local) 注册 `SecurityPlugin` |
| 认证记录、`jti` 与到期时刻都没有的身份（关掉 `auth.jwt.require_expiration` 后不带 `exp` 与 `jti` 的 JWT）`confirm` 返回 500 `password_confirmation_unbound` | 给 JWT 带上 `exp` 或 `jti`，或改用 token 与 cookie session 登录 |
| `RecentAuth::new(signer)` 改为 `RecentAuth::new(signer, limiter, passwords)` | 改用 `ctx.recent_auth()?` |
| `ctx.totp_setup()?.confirm` 码不符由 422 `second_factor_invalid` 改为 422 `totp_code_invalid` | 客户端按 code 分支时改认新 code，取 `TotpSetup` 的现行写法见 [account-by-id](#account-by-id)；登录第二步仍是 401 `invalid_two_factor`（code 现名见 [account-error-codes](#account-error-codes)） |
| 表单应用 | 新常量 `RECENT_AUTH_SESSION_KEY`：确认入口把 token 存进 session，layer 在请求头缺失时读它 |

```bash
rg -n 'recent_auth\(\)|RecentAuth::new|second_factor_invalid' -g '*.rs' -g '*.ts' -g '*.js'
```

改前：

```rust
if !ctx.passwords()?.verify(password, stored).await? {
    return Err(AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, "wrong password").with_code("password_invalid"));
}
let token = ctx.recent_auth()?.confirm(&identity)?;
```

改后：

```rust
let token = ctx.recent_auth()?.confirm(&identity, password, stored).await?;
```

本节的 `password_confirmation_unbound` 后来改名，现行写法见 [error-code-domains](#error-code-domains)。

## auth-accounts-handle

引入提交：`3d604fc0`（2026-10-15）

`AuthPlugin::with_accounts()` 的账户表只有一种取法与一种写法：handler、seeder 与命令用 `ctx.accounts()?`，句柄自己带着 `PasswordVerifier` 与限流器，不再逐次传入。登录按用户名计数，用户名按小写规整，最短密码与 Fly 统一，没配 `app.key` 时启动失败而不是到启用 TOTP 时才 503。登录计数的键与用户名规整后来改为按来源计数并加 NFKC，见 [auth-accounts-login-source](#auth-accounts-login-source)。

| 改动 | 迁移 |
|---|---|
| `ctx.require_state::<SeaOrmAccounts>()?` | 改为 `ctx.accounts()?`；没用 `with_accounts()` 时 500 `state_not_registered`（现名见 [error-code-names](#error-code-names)） |
| `register(&passwords, username, password)`、`login(&passwords, username, password)`、`change_password(&passwords, subject, password)` | 删掉第一个参数 |
| `AccountLogin::TwoFactor(principal)` | 改名 `AccountLogin::Challenge(principal)`，载荷不变 |
| `SeaOrmAccounts::new(db, crypto)` 与「自己管理连接再 `with_store`」的写法删除 | 改用 `AuthPlugin::new().with_accounts()` 加 `SeaOrmPlugin` |
| `MIN_PASSWORD_CHARS` 由 8 改为 12 | 注册与改密的短密码返回 422 `password_too_short`；已存的密码不受影响 |
| 用户名去掉首尾空白后转小写存储与比较 | 已有行执行一次 `UPDATE kxed_users SET username = LOWER(username)`，撞唯一键的行先人工合并；客户端按小写展示 |
| `login` 按 guard 加用户名计 `LOGIN_QUOTA`（每分钟补 5 次、最多连续 5 次），满额 429 `rate_limited` | 客户端按 429 与 `Retry-After` 提示稍后再试；集群里注册 `SecurityPlugin` 并用 Redis 后端，见 [second-factor-process-local](#second-factor-process-local) |
| 没配 `app.key` 时 `config check` 与启动以配置错误失败 | 设 `KXED__APP__KEY`，集群内每个进程同一个值 |

```bash
rg -n 'SeaOrmAccounts|AccountLogin::TwoFactor|MIN_PASSWORD_CHARS' -g '*.rs'
```

改前：

```rust
let accounts = ctx.require_state::<SeaOrmAccounts>()?;
let passwords = ctx.passwords()?;
match accounts.login(&passwords, &form.username, password).await? {
    AccountLogin::Authenticated(principal) => sign_in(principal),
    AccountLogin::TwoFactor(principal) => challenge(principal),
}
```

改后：

```rust
match ctx.accounts()?.login(&form.username, password).await? {
    AccountLogin::Authenticated(principal) => sign_in(principal),
    AccountLogin::Challenge(principal) => challenge(principal),
}
```

## task-submit-key-only

引入提交：`26c9235c`（2026-10-15）、`4f105bdc`（2026-10-15）

提交处 `.unique(key)` 与 `.exclusive(key)` 只换键，阶段与处置沿用 `#[task]` 声明：原来 `.unique(key)` 总是 `UntilFinished`、`.exclusive(key)` 总是 `Queue`，声明了 `unique_until = "started"` 或 `exclusive_mode = "skip"` 的 Task 在提交处换键时策略被静默改回缺省。`.unique_until_started(key)` 与 `.exclusive_or_skip(key)` 仍显式指定阶段与处置。固定排队的方法名是 `.exclusive_or_queue(key)`，与 `.exclusive_or_skip(key)` 成对，唯一键一侧是 `.unique_until_started(key)` 与 `.unique_until_finished(key)`。测试断言面的唯一键改为与 `Exclusive` 同形的 `Unique`。存储与 wire 不变。声明处的 `exclusive_mode` 后来改名 `exclusive_policy`，见 [task-registration-names](#task-registration-names)。

| 改动 | 迁移 |
|---|---|
| 声明了 `unique_until = "started"` 的 Task，提交处 `.unique(key)` 由挡到结束改为挡到开始执行 | 这个提交点确实要挡到结束时改写 `.unique_until_finished(key)` |
| 声明了 `exclusive_mode = "skip"` 的 Task，提交处 `.exclusive(key)` 由排队改为 `Cancelled` | 这个提交点确实要排队时改写 `.exclusive_or_queue(key)` |
| `.exclusive_queued(key)` 改名 `.exclusive_or_queue(key)`，行为不变 | 照搜索式找到调用点后改名 |
| `Submission<T>::unique` 与 `kxed_task::testing::Submitted::unique` 由 `Option<(String, UniquePolicy)>` 改为 `Option<Unique>` | 键取 `.key()`、阶段取 `.policy()`；整体比较写 `Some(Unique::new(key, policy)?)`，`Unique` 从 `kxed::task` 引入 |

```bash
rg -n 'unique_until = "started"|exclusive_mode = "skip"|\.unique ==|submission\.unique|exclusive_queued' -g '*.rs'
```

改前：

```rust
assert_eq!(submission.unique, Some(("order:7".into(), UniquePolicy::UntilStarted)));
```

改后：

```rust
assert_eq!(submission.unique, Some(Unique::new("order:7", UniquePolicy::UntilStarted)?));
```

## auth-accounts-login-source

引入提交：`c5ada26c`（2026-10-15）

`with_accounts()` 账户表的登录计数改成 Fly 的（用户名, 来源）加账户两维做法：原来只按用户名计且在校验密码之前扣额度，任何人从一个来源每 12 秒提交一次错误密码，就能让一个已知用户名一直 429。现在硬性额度按（用户名, 来源）计，外人连错只锁住自己的来源；账户维度另有一份额度，满额时每个来源每个窗口仍放行一次。用户名规整加上 NFKC，MySQL 与 TiDB 上账户表建成 `utf8mb4_bin`，重音或全角变体不再命中别人的账户，也不再各得一份额度。公开方法的错误类型、删除的外键冲突与来源维度后来又改，见 [auth-accounts-app-err](#auth-accounts-app-err)。

| 改动 | 迁移 |
|---|---|
| `LOGIN_QUOTA` 的键由 guard 加用户名改为 guard、用户名加 `ClientIp` 来源（IPv6 按 /64）；不存在的用户名只计入来源共用的一份额度 | `ctx.accounts()` 在 HTTP handler 里自动带上来源，handler 不用改；Task 与命令里调 `login` 时共用一个来源 |
| 新增 `ACCOUNT_LOGIN_QUOTA`（每账户 300 秒 50 次），满额时写 `account-wide login failures reached the limit` warn 并计入 `kxed_auth_login_limit_saturation_total`（后来加了 `limit` 标签，见 [auth-accounts-app-err](#auth-accounts-app-err)） | 给这个指标配告警；同一账户反复满额时按分散来源猜密码处理。仓库后来自带告警 `KxedAuthLoginLimitSaturated`，见 [auth-accounts-app-err](#auth-accounts-app-err)；指标现名见 [observability-vocabulary](#observability-vocabulary) |
| 用户名先 NFKC 再转小写：全角 `Ａlice` 与 `alice` 是同一个账户 | 已有行里不是 NFKC 形式的用户名（全角字母、兼容字符）按用户名查不到。运行 `./app auth user list`，找出 `username` 含全角或兼容字符的行，记下它的 `user`；让用户按规整后的名字重新注册，再用 `./app auth user delete --id <user>` 删掉旧行。要保留账户 id 时改名：`UPDATE kxed_users SET username = '<规整后的名字>' WHERE id = <user>` |
| MySQL 与 TiDB 上 `kxed_users` 建成 `utf8mb4_bin`，`migrate` 发现旧表的用户名列不是 `utf8mb4_bin` 时执行 `ALTER TABLE kxed_users CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_bin` | 不用手工处理，转换不改写已存的用户名；只差重音的用户名（`jose` 与 `josé`）此后能各自注册。TiDB 的 utf8mb4 缺省排序规则就是 `utf8mb4_bin`，通常不触发转换。转换的等锁上限后来加入，见 [auth-accounts-app-err](#auth-accounts-app-err) |
| 新增 `SeaOrmAccounts::current(&identity)`，账户已删除或停用时 401 | `find(identity.subject()).await?.ok_or_else(AppErr::unauthorized)?` 改为 `current(&identity).await?` |

```bash
rg -n 'LOGIN_QUOTA|find\(identity\.subject\(\)\)' -g '*.rs'
```

改后的写法顺带把表单的密码字段声明成 `SecretString`，省掉 `SecretString::from`；这不是本次改动的要求。

改前：

```rust
let user = ctx.accounts()?.find(identity.subject()).await?.ok_or_else(AppErr::unauthorized)?;
let password = SecretString::from(form.password);
let token = ctx.recent_auth()?.confirm(&identity, password, user.password_hash).await?;
```

改后：

```rust
let user = ctx.accounts()?.current(&identity).await?;
let token = ctx.recent_auth()?.confirm(&identity, form.password, user.password_hash).await?;
```

## auth-accounts-app-err

引入提交：`d098ed11`（2026-10-15）、`96606e3f`（2026-10-15）、`3f86e1c3`（2026-10-15）

`SeaOrmAccounts` 的公开方法统一返回 `AppErr`：原来登录类返回 `AppErr`、管理类返回 `AuthError`，在 Task、seeder 与命令里组合两组方法要分别处理两种错误。删除被业务表外键引用的账户原来按存储不可用 503，客户端照重试也永远失败，现在是 409。登录在查库之前先占来源额度，已被拒的来源不再每次占一条连接查账户表。注册另拒绝双向控制符与零宽字符，与 Fly 的账户名规则一致。下表的方法名、错误码、配额常量与指标标签值后来改名，见 [account-method-names](#account-method-names) 与 [account-error-codes](#account-error-codes)。

| 改动 | 迁移 |
|---|---|
| `find`、`find_by_username`、`list`、`set_disabled`、`reset_totp`、`delete` 与 `rekey_totp` 的错误类型由 `AuthError` 改为 `AppErr` | 在 handler 里 `?` 照旧；`match` 了 `AuthError` 的代码改看 `AppErr::status()` 与 `code()` |
| 业务表经外键引用账户时 `delete` 与 `auth user delete` 返回 409 `account_referenced`，账户不动 | 先删引用行；要与业务行同一事务提交时改用新增的事务内删除（现名 `delete_current_within(&txn)` 与 `delete_user_within(&txn, id)`，见 [account-method-names](#account-method-names)），事务用 `ctx.db()?.begin_write().await?` 开，开在别的库上返回 500 `account_transaction_database_mismatch` |
| `login` 在查库之前原子地占一次 `SOURCE_QUOTA`：同一来源 60 秒内没成功的尝试满 20 次后查库之前就 429 `rate_limited`，并发请求也越不过上限；成功的登录退回自己占的一次 | 客户端按 429 与 `Retry-After` 提示稍后再试；测试里断言来源满额时引用 `SOURCE_QUOTA.burst()` |
| MySQL 与 TiDB 上账户表的启动 DDL 在同一会话里设 `lock_wait_timeout = 5`，并用 `GET_LOCK('kxed_accounts_ddl', 5)` 串行同时启动的进程；业务事务占着 `kxed_users` 或另一个进程持锁超过 5 秒时启动失败 | 结构已完整的库不执行 DDL，不受影响；要把旧表转成 `utf8mb4_bin` 的大表在低峰期先手工执行 `ALTER TABLE kxed_users CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_bin` |
| `deploy/observability/prometheus-overload.yaml` 新增告警 `KxedAuthLoginLimitSaturated`，`limit` 的 `account` 与 `second_factor` 两个取值都会触发 | 加载这份规则；按告警说明里各自的 warn 文本排查，同一账户反复满额时强制改密码 |
| `register` 拒绝含双向控制符与 Unicode `Default_Ignorable_Code_Point`（U+200B..U+200D、U+2060、U+FEFF 等）的用户名，422 `username_invalid` | 已有行不受影响；用 `./app auth user list` 查出含这些字符的账户，按需用 `--id` 停用或删除 |
| `kxed_auth_login_limit_saturation_total` 加 `limit` 标签：`account` 是原来的账户维度，新增 `second_factor`（第二步与 TOTP 确认撞上 `SECOND_FACTOR_QUOTA`，同时写 `second-factor failures reached the limit` warn）；`AuthMetrics::second_factor_limit_saturated()` 读后者 | 按指标名聚合的告警不用改；只要账户维度时加 `{limit="account"}`；指标现名见 [observability-vocabulary](#observability-vocabulary) |
| 漏注册 `SeaOrmPlugin` 时报错由 `AuthPlugin::with_database requires SeaOrmPlugin` 改为 `AuthPlugin::with_database or with_accounts requires SeaOrmPlugin` | 按报错文本匹配的脚本改用新文本 |
| 新增 `confirm_password(&identity, password)`、`delete_within(&txn, subject)`，`auth user` 各命令与 `auth totp reset` 新增 `--id <ID>` | 确认密码不再手递 `password_hash`，见下 |

```bash
rg -n 'AuthError|recent_auth\(\)\?\.confirm|with_database requires SeaOrmPlugin' -g '*.rs'
```

改前：

```rust
let user = ctx.accounts()?.current(&identity).await?;
let token = ctx.recent_auth()?.confirm(&identity, form.password, user.password_hash).await?;
```

改后：

```rust
let token = ctx.accounts()?.confirm_password(&identity, form.password).await?;
```

本节的 `account_transaction_wrong_database`、`second-factor failures reached the limit` 后来改名，现行写法见 [error-code-domains](#error-code-domains)。

## fly-account-usernames

引入提交：`96606e3f`（2026-10-15）、`e167f7a0`（2026-10-15）

`SeaOrmAccountService` 的用户名改为规整后存储与比较，规则与 auth `with_accounts()` 账户表相同：NFKC、转小写、去首尾空白。原来按原样存储，MySQL 上靠缺省排序规则 `utf8mb4_0900_ai_ci` 比较，重音与全角变体命中同一账户，却各得一份（用户名, 来源）额度；PostgreSQL 与 SQLite 上大小写不同又是两个账户。`AccountAdmin` 同时新增必填方法 `delete_user`，运维命令 `fly user delete` 调用它。

后来补齐的部分与 auth 账户表对齐：规整前写入的旧行按用户名定位不到，`fly user` 与 `fly totp` 命令加 `--id <ID>`，`AccountAdmin` 新增必填方法 `show_user_by_id`；业务表经外键引用账户时删除原来报 503，现在是 409 `account_referenced`；账户名另拒绝零宽等不显示的字符。两套账户表的完整对照见 [LAYOUT 的两套账户表对照](LAYOUT.md#两套账户表对照)；本节的读账户方法与名字校验函数后来改名，见 [account-method-names](#account-method-names)。

| 改动 | 迁移 |
|---|---|
| `create_user`、`find_user`、`show_user` 与 `login` 先规整用户名；（用户名, 来源）限流键用规整后的值 | 应用把迁移并进自己的 `Migrator` 时不用改代码；`fly user create Alice` 输出并存下 `alice` |
| 新迁移 `m20261015_000001_fly_usernames`：MySQL 与 TiDB 上 `fly_users` 转成 `utf8mb4_bin`（MySQL 上 `lock_wait_timeout` 5 秒），已存的用户名改写成规整形式 | 执行 `migrate up` 或启动一次服务。大表的转换会阻塞写入，低峰期先手工执行 `ALTER TABLE fly_users CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_bin`；两个旧用户名规整后相同（PostgreSQL 或 SQLite 上的 `Alice` 与 `alice`）时迁移在改写之前失败，报错写出两行的 id 与原写法。按用户名只能定位到已是规整形式的那一行，用 `./app fly user list` 找到两行的 `user`，`./app fly user delete --id <user>` 删掉要舍弃的一行后重跑；两行都要保留时给其中一行改名并保留 id：`UPDATE fly_users SET username = '<不冲突的规整形式名字>' WHERE id = <user>`。迁移先按 500 行一页查冲突，每行只在内存里留规整名的 64 位指纹与 id（约 16 字节，百万行约 32 MB），再逐页改写，每个要改写的行一条 `UPDATE` |
| `AccountAdmin` 新增 `delete_user(user) -> Result<(), AccountError>`，`AccountAdminRef` 与 `FlyAdmin` 新增同名方法 | 自己实现 `AccountAdmin` 的 service 补上它：一个事务里删账户、成员关系与第二因素，账户不存在返回 `Denied`，业务表经外键引用时返回 `Referenced` |
| `AccountAdmin` 新增 `show_user_by_id(user) -> Result<Option<AccountRecord>, AccountError>`，`AccountAdminRef` 与 `FlyAdmin` 新增同名方法；`fly user show/password/disable/enable/delete` 与 `fly totp import/reset` 加 `--id <ID>`，与用户名二选一 | 自己实现 `AccountAdmin` 的 service 补上它：按 id 读，不经用户名规整，账户不存在返回 `Ok(None)` |
| `AccountError` 新增 `Referenced`：`delete_user` 遇到业务表外键引用时返回它，`FlyAdmin` 与 `fly user delete` 报 409 `account_referenced`（命令以 1 退出），原来报 503 与「迁移未运行」（退出 69）；`SeaOrmAccountService` 新增 `delete_user_within(&txn, user)` | 按 69 重试删除的脚本改为按 `account_referenced` 先删引用行；要与业务行同一事务提交时改用 `delete_user_within`，事务开在别的库上的结局见 [fly-account-transaction-database](#fly-account-transaction-database)。`AccountError` 是 `#[non_exhaustive]`，`match` 已带通配分支 |
| `valid_account_name` 另拒绝 Unicode `Default_Ignorable_Code_Point`（U+200B..U+200F、U+00AD、U+2060..U+206F、U+FE00..U+FE0F、U+FEFF 等），用户名、显示名、租户 id、租户名与角色都受影响，`InvalidName` 的文案随之改为 `control or invisible characters` | 库里已有的名字不受影响，下一次改名时才按新规则校验；用 `./app fly user list` 查出含这些字符的账户，按需用 `--id` 停用或删除。按旧文案匹配的脚本改用 code `fly_invalid_name` |

```bash
rg -n 'impl\s+AccountAdmin\s+for' -g '*.rs'
```

改后，自己实现的 service 补上：

```rust
async fn delete_user(&self, user: i64) -> Result<(), AccountError> {
    self.store.delete_account(user).await.map_err(|_| AccountError::Unavailable)
}

async fn find_by_id(&self, user: i64) -> Result<Option<AccountRecord>, AccountError> {
    self.store.account(user).await.map_err(|_| AccountError::Unavailable)
}
```

## command-target

引入提交：`e167f7a0`（2026-10-15）

`Command` 新增缺省方法 `async fn target(&self, ctx: &AppCtx) -> Result<Option<String>, AppErr>`：破坏性命令在 `check` 之后、确认提示之前求值，返回的文字写在提示的命令行之后。按用户名找账户的命令原来只回显命令行，用户名经规整后命中的可能是另一行，运维回车前看不出来；`fly user`、`fly totp`、`fly member remove`、`auth user` 与 `auth totp reset` 的破坏性命令现在写出解析到的账户 id 与库里存的用户名，例如 `Run "fly user delete Alice" (user 2 "alice") in environment "production"? [y/N]`。

`#[derive(Command)]` 的命令不用改。手写 `kxed_core::command::CommandDecl` 的代码要补字段 `target`：`const ERASED: ErasedCommand = erased_entry::<T>();` 之后在 `check: ERASED.check` 旁加 `target: ERASED.target`。按整行比较确认提示的脚本与用例，对实现了 `target` 的命令改为匹配命令行之后多出的 ` (<目标>)`。`CommandDecl` 后来改名，见 [command-registration-name](#command-registration-name)。

```bash
rg -n 'CommandDecl \{|in environment' -g '*.rs'
```

## object-store-read-buffer-builder

引入提交：`f5915ac3`（2026-10-15）、`d3c8f566`（2026-10-15）

读缓冲额度只在构造期设定。原来 `ObjectStores::with_read_buffer_bytes` 是句柄上的公开方法，对 `ctx.object_stores()` 的克隆调用会静默得到一份独立额度，plugin 发布的句柄的上限随之失效；它也不按配置键的范围校验，传 1 字节照常接受。现在额度在 `ObjectStorePlugin` 上设定，三个构造器同一规则：缺省取配置键 `object_store.read_buffer_bytes`，代码里的 `read_buffer_bytes(bytes)` 覆盖它。`ObjectStores`、`ObjectStorePlugin::stores` 与 `ObjectStorePlugin::read_buffer_bytes` 后来改名 `ObjectStoreClient`、`with_stores` 与 `with_read_buffer_bytes`，下面「改后」按现行写法给出，见 [object-store-names](#object-store-names)。

| 改动 | 迁移 |
|---|---|
| `ObjectStores::with_read_buffer_bytes` 不再公开 | 改写 `ObjectStorePlugin::with_stores(stores).with_read_buffer_bytes(bytes)`（方法名现行写法见 [object-store-names](#object-store-names)），或改配置键 `object_store.read_buffer_bytes` |
| `stores(..)` 与 `memory()` 也读 `object_store` section，原来只有 `new()` 读；`read_buffer_bytes` 越界或 `object_store` 下有拼错的键时，这两条路径的预检与启动同样失败 | 把越界值改到 1 MiB 到 4 GiB 之内，删掉或改正拼错的键 |
| `ObjectStorePlugin::read_buffer_bytes` 与配置键同一范围（1 MiB 到 4 GiB），越界时 `config check` 预检与启动报同一条 `read_buffer_bytes must be between` | 小于 1 MiB 的测试额度放大到 1 MiB 以上，对象与段长按比例放大 |

```bash
rg -n 'with_read_buffer_bytes' -g '*.rs'
```

改前：

```rust
let plugin = ObjectStorePlugin::stores(ObjectStores::new(store).with_read_buffer_bytes(64 << 20));
```

改后：

```rust
let plugin = ObjectStorePlugin::with_stores(ObjectStoreClient::new(store)).with_read_buffer_bytes(64 << 20);
```

## auth-accounts-identity

引入提交：`582b7d53`（2026-10-15）、`3f22a553`（2026-10-15）

`SeaOrmAccounts` 上面向当前登录者的方法原来有三种参数形状：`current` 与 `confirm_password` 收 `impl AsRef<Identity>`，`TotpSetup` 与 `revoke_current` 收 `&Identity`，`change_password` 与 `delete` 收 subject 字符串。收 subject 的两个入口与 `current` 都不看身份的 guard，账户只挂在缺省 guard 上，别的 guard 上同一个 subject 的身份能读到并改动这个账户；`TotpSetup` 却按 guard 拒绝。现在这些方法统一收 `impl AsRef<Identity>` 并按 guard 判定，按 subject 操作的入口改名，只留给运维命令与 seeder。事务内删除 `delete_within` 原来也收 subject、不看 guard，教程却在 handler 里用它删除当前登录者；它同样改收身份。收账户 id 的方法原来只有 `change_password_of` 与 `delete_of` 带 `_of`，`find`、`set_disabled`、`reset_totp` 同样收 subject 却不带，现在一律以 `_of` 结尾，名字就能看出收的是身份还是 id。`_of` 一族与 `delete_within` 后来按「当前登录者」与「指定账户」改名，见 [account-method-names](#account-method-names)。

| 改动 | 迁移 |
|---|---|
| `change_password(subject, password)` 改为 `change_password(&identity, password)`，`delete(subject)` 改为 `delete(&identity)`；按 subject 的写法改名 `change_password_of(subject, password)` 与 `delete_of(subject)` | handler 里传 `&ctx.require_identity().await?`；seeder、Task 与自写命令按账户 id 操作时改调 `_of` 版本 |
| `delete_within(&txn, subject)` 改为 `delete_within(&txn, &identity)`，身份属于别的 guard 时 401 且不碰事务；按 subject 的写法改名 `delete_within_of(&txn, subject)` | handler 里把 `identity.subject()` 换成 `&identity`；seeder 与命令按账户 id 删除，现行写法 `delete_user_within` 见 [account-method-names](#account-method-names) |
| `find(subject)`、`set_disabled(subject, disabled)`、`reset_totp(subject)` 改名 `find_of`、`set_disabled_of`、`reset_totp_of`，参数与结果不变 | 改调新名字；读当前登录者的账户行用 `current(&identity)`；`_of` 一族的参数后来改为 `i64` 账户 id，见 [account-by-id](#account-by-id) |
| `current`、`confirm_password`、`change_password`、`delete`、`delete_within` 遇到别的 guard 的身份返回 401，与 `TotpSetup` 相同 | 账户路由挂在非缺省 guard 的 `auth.guard_paths` 前缀下时，改挂到缺省 guard 的路径 |
| `TotpSetup` 的 `begin`、`confirm`、`disable`、`regenerate_recovery_codes` 与 `AuthSessions::revoke_current` 的身份参数改收 `impl AsRef<Identity>` | 传 `&identity` 的代码不用改；现在也可以按值传 `Arc<Identity>`；`TotpSetup` 后来改为取得时绑定账户表，见 [account-by-id](#account-by-id) |
| 登录成功退回来源额度改用新增的原子操作 `RateLimiter::refund(quota, key, count)`，与同一来源并发的失败尝试不再互相覆盖 | 不用改；自己用 `peek`、`clear` 再 `hit` 拼退回的代码改调 `refund` |

```bash
rg -n 'change_password\(|accounts\(\)\?\.delete\(|\.delete\(&?[a-z_]*subject|\.(delete_within|set_disabled|reset_totp)\(|accounts[a-z_()?]*\.find\(' -g '*.rs'
```

改前：

```rust
let identity = ctx.require_identity().await?;
let principal = ctx.accounts()?.change_password(identity.subject(), form.password).await?;
```

改后：

```rust
let principal = ctx.accounts()?.change_password(&ctx.require_identity().await?, form.password).await?;
```

## fly-account-transaction-database

引入提交：`173f2b36`（2026-10-15）、`e75412b3`（2026-10-15）、`7e42aac5`（2026-10-15）

Fly 账户表在 auth `with_accounts()` 账户表已有的两处合同上补齐。`SeaOrmAccountService::delete_user_within` 原来不比对事务所在的库：事务开在另一个库上时，那个库没有 `fly_users` 就报 503 存储不可用，有同名表就按 id 删掉那个库里的行，账户表所在库里的账户原样保留。两套账户表同一种失败的 code 原来不同，管两套账户表的脚本要分别记两份。下表的取句柄写法与 Fly 专有 code 后来改名，见 [account-method-names](#account-method-names) 与 [account-error-codes](#account-error-codes)。

| 改动 | 迁移 |
|---|---|
| `AccountError` 新增 `WrongDatabase`：`delete_user_within(&txn, user)` 先比对事务所在的库（PostgreSQL 比库名、`system_identifier` 与 `fly_users` 的 OID，见 [within-table-identity](#within-table-identity)，MySQL 比 `@@server_uuid` 与当前库，TiDB 比当前库与 `TIDB_TABLE_ID`，SQLite 比主库文件，两侧都是内存 SQLite 时不比对，只有一侧取到库身份时拒绝），开在账户表以外的库上返回它、什么都不删；`FlyAdmin` 与 `fly` 命令的映射是 500 `account_transaction_wrong_database`，`ResourceError` 归为 `Failed` | 事务用 `ctx.db()?.begin_write().await?` 开在账户表所在的库上；`AccountError` 是 `#[non_exhaustive]`，`match` 已带通配分支 |
| 新增 `FlySecondFactors::delete_user_within(&txn, user) -> Result<(), AppErr>`，错误与 `FlyAdmin` 同一份映射；它已移到 `FlyAdmin`，见 [fly-admin-delete-within](#fly-admin-delete-within) | handler 里写 `ctx.fly_accounts()?.admin()?.delete_user_within(&txn, user).await?` |
| `SeaOrmAccountService::new` 改为 `async`，构造时查一次账户表所在库的身份，库不可达返回 `Unavailable`：比对时不再从池里另取连接，事务占着内存 SQLite 唯一的连接或池已占满时不会等到取连接超时 | 构造处加 `.await` |
| `FlyAdmin` 与 `fly` 命令的 code：`fly_username_taken` 改为 `username_taken`，`fly_password_rejected` 改为 `password_too_short`，与 auth 同码；`USERNAME_TAKEN_CODE` 的值随之改变。只有 Fly 有的失败保留 `fly_` 前缀，`fly_invalid_name`、`fly_role_differs` 与 `fly_tenant_name_differs` 不变 | 按 `USERNAME_TAKEN_CODE` 比较的代码不用改；按字面量匹配 `--json` 输出的脚本改用新 code |

```bash
rg -n 'fly_username_taken|fly_password_rejected|delete_user_within|SeaOrmAccountService::new' -g '*.rs' -g '*.sh'
```

改后：

```rust
let txn = ctx.db()?.begin_write().await?;
ctx.fly_accounts()?.admin()?.delete_user_within(&txn, user).await?;
txn.commit().await?;
```

本节的 `account_transaction_wrong_database` 后来改名，现行写法见 [error-code-domains](#error-code-domains)。

## command-target-write-back

引入提交：`173f2b36`（2026-10-15）、`590ff5cb`（2026-10-15）

`Command::target` 的接收者由 `&self` 改为 `&mut self`。原来破坏性命令在 `target` 里按用户名解析出账户 id 写进确认提示，`run` 再按用户名解析一次：提示停留期间账户被删、同名账户重新注册时，回车后改的是另一行。现在 `target` 把解析到的 id 写回自己的参数，`run` 按它执行；`auth user`、`auth totp reset`、`fly user`、`fly member remove` 与 `fly totp` 的破坏性命令都这样做，按名字只解析一次，原来与 `target` 重复的 `check` 一并删掉。

| 改动 | 迁移 |
|---|---|
| `fn target(&mut self, ctx: &AppCtx)` | 实现了 `target` 的命令把 `&self` 改成 `&mut self`；解析结果要带到 `run` 时写回参数字段 |
| `ErasedCommand::target` 与 `CommandDecl::target` 的函数指针收 `&mut (dyn Any + Send + Sync)` | 手写 `CommandRegistration`（类型名现行写法见 [command-registration-name](#command-registration-name)）时照旧写 `target: ERASED.target`，不用改 |
| `fly member` 四条命令改为租户在前：`fly member add <tenant> <username> <role>`、`role <tenant> <username> <role>`、`remove <tenant> <username>`、`show <tenant> <username>`；`fly member remove` 的用户名可以换成 `--id <ID>`，解析到的 id 写回 `--id`。可选的用户名之后不能再跟必填的租户，所以租户挪到前面，四条命令保持同一顺序 | 脚本与运维手册里的 `fly member` 命令交换用户名与租户两个参数；`fly member add` 角色不同时报错里给出的改角色命令已是新顺序；`add` 与改角色命令的角色后来改为 `--role` 选项，见 [fly-member-role-option](#fly-member-role-option)，改角色命令现名 `fly member update`，见 [account-commands-and-keys](#account-commands-and-keys) |

```bash
rg -n 'fn target\(&self, ctx: &AppCtx\)|fly member (add|role|remove|show)' -g '*.rs' -g '*.sh' -g '*.md'
```

改后：

```rust
async fn target(&mut self, ctx: &AppCtx) -> Result<Option<String>, AppErr> {
    let order = find_order(ctx, &self.number).await?;
    self.id = Some(order.id);
    Ok(Some(format!("order {}", order.id)))
}
```

## within-table-identity

引入提交：`582b7d53`（2026-10-15）、`6f77d201`（2026-10-15）

Task 的 `.within(&txn)`、`SqlTaskStore::admit_in` 与账户表的 `delete_within`（含 Fly 的 `delete_user_within`）在写入前比对调用方事务与目标表是否在同一个库。原来 MySQL 与 TiDB 只比 `DATABASE()` 库名，PostgreSQL 只比库名与表 OID，两台服务器上同名、按同样迁移顺序建表的库无法区分；任一侧取不到身份时直接放行。现在各处共用 `kxed_core::database::table_identity` 与 `same_table`：PostgreSQL 比库名、`pg_control_system()` 的 `system_identifier` 与表 OID，MySQL 比 `@@server_uuid` 与库名，TiDB 的 `server_uuid` 是固定全零值，改比库名与集群内唯一的 `TIDB_TABLE_ID`；只有一侧取到身份时按别的库拒绝，两侧都是内存 SQLite 时仍不比对。TiDB 没有可查的集群标识，两个 TiDB 集群上的同名库仍无法区分，由部署保证。auth 的 `delete_within` 后来改名，见 [account-method-names](#account-method-names)；`SqlTaskStore::admit_in` 后来改名 `admit_within`，见 [task-admit-within](#task-admit-within)。

| 改动 | 迁移 |
|---|---|
| PostgreSQL 或 MySQL 上事务开在另一台服务器的同名库时，`.within` 返回 `task_transaction_wrong_database`，`delete_within` 返回 500 `account_transaction_wrong_database`，原来放行 | 让事务与目标表用同一个连接配置；经代理把同一个连接池分到多台 MySQL 主库的部署改为固定连到主库；PostgreSQL 流复制的各节点共用 `system_identifier`，不受影响 |
| PostgreSQL 上 Task 存储的健康检查、auth 账户表的启动与 Fly `SeaOrmAccountService::new` 都执行 `pg_control_system()` | 连接角色要能执行它（缺省对所有角色开放）；被收回时用 `GRANT EXECUTE ON FUNCTION pg_control_system() TO <角色>` 补回，否则 Task 存储不可用、账户表启动失败 |
| 调用方连接没选库（MySQL 的 `DATABASE()` 为空）或只有一侧是内存 SQLite 时同样拒绝，原来放行 | 连接串写上库名；业务库与 Task 存储同为文件库或同为内存库 |
| 存储一侧在健康检查时多一次 `VERSION()` 查询以区分 TiDB，调用方一侧仍是一次查询 | 不用改 |

本节的 `task_transaction_wrong_database`、`account_transaction_wrong_database` 后来改名，现行写法见 [error-code-domains](#error-code-domains)。

## fly-admin-delete-within

引入提交：`590ff5cb`（2026-10-15）

Fly 事务内删账户的 handler 入口原来挂在 `FlySecondFactors` 上：类型名指向两步登录，管理面 `FlyAdmin` 上找不到，而且只有 `FlyAccountPlugin::seaorm` 入口发布它。现在它与 `delete_user` 在同一个句柄上，`seaorm`、`database` 与 `new` 三个入口都能取；`FlySecondFactors` 只做 JSON 两步登录。下表的 feature `fly-database` 现名 `fly-seaorm`，见 [livecell-config-names](#livecell-config-names)；类型名与取句柄写法后来改名，见 [account-method-names](#account-method-names)。

| 改动 | 迁移 |
|---|---|
| `FlySecondFactors::delete_user_within` 删除，改为 `FlyAdmin::delete_user_within(&txn, user) -> Result<(), AppErr>`（feature `fly-database`），错误映射不变；账户 service 不是 `SeaOrmAccountService` 时返回 422，现行是 500 `fly_account_service_mismatch`，见 [account-by-id](#account-by-id) | handler 里写 `ctx.fly_accounts()?.admin()?.delete_user_within(&txn, user).await?` |
| `AccountAdminRef` 新增 `downcast_ref::<T>()`，宿主据此取回具体的 service | 不用改 |

```bash
rg -n 'FlySecondFactors' -g '*.rs'
```

改前：

```rust
ctx.require_state::<FlySecondFactors>()?.delete_user_within(&txn, user).await?;
```

改后：

```rust
ctx.fly_accounts()?.admin()?.delete_user_within(&txn, user).await?;
```

## seaorm-server-identity

引入提交：`590ff5cb`（2026-10-15）、`6f77d201`（2026-10-15）

`SeaOrmPlugin::from_connection(pool)` 在 ready 时比对交进来的池与按 `database.url` 新建的复查池，原来 PostgreSQL、MySQL 与 TiDB 只比库名，另一台服务器上的同名库会通过，健康探测与 `require_writable` 随之作用在另一台服务器上。现在比较服务器与库，MySQL 的取法与 Task 的 `.within` 相同，都是 `@@server_uuid` 与库名。`SeaOrmPlugin::new()` 的业务池与复查池按同一个 `database.url` 建立，仍只比库名，经代理按连接分发到多台 MySQL 时不会因两条连接落在不同节点而启动失败。

| 改动 | 迁移 |
|---|---|
| `from_connection` 的池在 PostgreSQL 上比库名与 `pg_control_system()` 的 `system_identifier`，在 MySQL 上比 `@@server_uuid` 与库名；连着另一台服务器的同名库时启动以配置错误失败（退出码 78），报错是 `database: the pool given to SeaOrmPlugin::from_connection and database.url are not the same database` | 让交给 `from_connection` 的池与 `database.url` 固定连到同一台服务器，经代理分发到多台 MySQL（ProxySQL、HAProxy 前置的 Galera 或 PXC、组复制多主）时改为直连主库；PostgreSQL 的连接角色要能执行 `pg_control_system()`（缺省对所有角色开放），被收回权限时 ready 报 `database identity check failed` |
| `SeaOrmPlugin::new()` 与 TiDB 仍只比库名：TiDB 的 `server_uuid` 是固定全零值，库级比对找不到集群内唯一的值 | 不用改 |

```bash
rg -n 'from_connection' -g '*.rs'
```

## outbound-public-targets

引入提交：`b6741443`（2026-10-15）

出站地址过滤的配置键改为与方法同名，两种来源的拒绝分开返回。原来显式 `only_public_targets()` 与全局开关被拒都是 422 `outbound_private_target`，配置里的上游解析到内网时，前端会把它当成提交的值有误。现在显式调用被拒仍是 422；只由全局开关拒绝的请求返回新变体 `OutboundErr::PrivateUpstream`，转 500 `outbound_private_upstream`。

| 改动 | 迁移 |
|---|---|
| 配置键 `http_client.deny_private_targets` 改名 `http_client.only_public_targets`，环境变量改为 `KXED__HTTP_CLIENT__ONLY_PUBLIC_TARGETS`，`HttpClientSettings` 字段同名 | 改配置文件、环境变量与读这个字段的代码；旧键名启动时按未知键报配置错误 |
| 全局开关打开、调用没有显式 `only_public_targets()` 时被拒，由 422 `outbound_private_target` 改为 500 `outbound_private_upstream` | URL 来自用户输入的调用显式写 `only_public_targets()`，仍得到 422；按 code 分支的客户端与告警加上新 code |

`HttpClientSettings`、`OutboundErr` 与 `outbound_*` 错误码后来改名 `HttpClientConfig`、`HttpClientError` 与 `http_client_*`，见 [http-client-names](#http-client-names)。

```bash
rg -n 'deny_private_targets|DENY_PRIVATE_TARGETS|outbound_private_target' -g '*.rs' -g '*.toml' -g '*.env' -g '*.yaml'
```

改前：

```toml
[http_client]
deny_private_targets = true
```

改后：

```toml
[http_client]
only_public_targets = true
```

## account-by-id

引入提交：`1a8ac3f0`（2026-10-15）

按账户 id 操作的入口原来各走各的。auth 账户表的 `_of` 方法收 subject 字符串，而账户行的 `users::Model::id` 与命令的 `--id` 都是 `i64`，每处调用先 `to_string()`；`change_password_of` 遇到不存在的账户返回 401，同族的 `set_disabled_of` 返回 `false`。`TotpSetup` 的四个方法每次都要另传账户表。`fly member add`、`role` 与 `show` 不收 `--id`，规整迁移冲突留下的旧行没法加进租户或改角色。Fly 管理面的两处应用接线错误报 422，前端会当成表单错误，按 5xx 统计的告警也看不到。`_of` 一族、`require_admin` 与 `fly member role` 后来改名，见 [account-method-names](#account-method-names) 与 [account-commands-and-keys](#account-commands-and-keys)。

| 改动 | 迁移 |
|---|---|
| `find_of`、`change_password_of`、`set_disabled_of`、`reset_totp_of`、`delete_of` 与 `delete_within_of` 的账户参数由 subject 字符串改为 `i64` 账户 id | 传 `user.id`；手里只有 `AuthPrincipal` 时传 `principal.subject.parse()` 的结果 |
| `change_password_of` 改返回 `Option<AuthPrincipal>`，账户不存在时 `Ok(None)`，原来 401；`_of` 一族遇到不存在的账户都不报错 | 按 `None` 分支；面向当前登录者的 `change_password(&identity, ..)` 仍是 401 |
| `TotpSetup` 改为 `TotpSetup<A>`，在取得时绑定账户表：`ctx.accounts()?.totp_setup()`，自己的账户表用 `ctx.totp_setup(accounts)?`；`begin`、`confirm`、`disable` 与 `regenerate_recovery_codes` 去掉账户表参数，`TotpSetup::new` 末尾多一个账户表参数 | `with_accounts()` 的应用改写 `ctx.accounts()?.totp_setup()`；自己的账户表把它交给 `ctx.totp_setup(..)`，各方法删掉第一个参数 |
| `fly member add` 与 `fly member role` 改为 `<tenant> <role> <username>`：账户可以换成 `--id`，可选的用户名之后不能再跟必填的角色；`add`、`role` 与 `show` 都收 `--id <ID>`；角色不同时报错给出按 `--id` 的改法 | 角色后来改为 `--role` 选项，按 [fly-member-role-option](#fly-member-role-option) 改 |
| `FlyAccounts::require_admin()` 遇到没有管理面的 service 由 422 改为 500 `fly_admin_unavailable`（现码见 [fly-admin-unsupported](#fly-admin-unsupported)）；`FlyAdmin::delete_user_within` 遇到不是 `SeaOrmAccountService` 的 service 由 422 改为 500 `fly_account_service_mismatch`；命令仍以 1 退出 | 按 422 识别这两种情况的代码改按 code |
| `username_or_id_command!` 在 `--id` 说明之后可以再给位置参数的说明，`struct Name { .. };` 的花括号里声明排在用户名之前的必填位置参数 | 不用改 |

```bash
rg -n '(find|change_password|set_disabled|reset_totp|delete|delete_within)_of\(|totp_setup\(|fly member (add|role)' -g '*.rs' -g '*.sh' -g '*.md'
```

改前：

```rust
ctx.accounts()?.set_disabled_of(&user.id.to_string(), true).await?;
let enrollment = ctx.totp_setup()?.begin(&ctx.accounts()?, &identity, "Books API", &user.username).await?;
```

改后：

```rust
ctx.accounts()?.set_disabled(user.id, true).await?;
let enrollment = ctx.accounts()?.totp_setup().begin(&identity, "Books API", &user.username).await?;
```

## fly-member-role-option

引入提交：`807d8616`（2026-10-15）

`fly member add` 与 `fly member role` 的角色原来是位置参数，前两轮各换过一次顺序。角色与用户名都是自由字符串，`alice` 也是合法的角色名，按旧顺序写的脚本会被静默解析成另一组参数：`fly member role acme alice admin` 在上一版里把 alice 改成 admin，现在会把名为 admin 的成员改成角色 alice，以 0 退出。角色改为必填的具名选项 `--role <ROLE>`，位置参数只留租户与账户，以后不会再因顺序错位。改角色的命令后来改名 `fly member update`，见 [account-commands-and-keys](#account-commands-and-keys)。

| 改动 | 迁移 |
|---|---|
| `fly member add <tenant> <username> --role <ROLE>` 与 `fly member role <tenant> <username> --role <ROLE>`，账户仍可换成 `--id <ID>`；按位置写角色的命令以 64 退出，什么都不改 | 脚本与运维手册里的角色前加 `--role`，挪到账户之后 |
| `fly member add` 角色不同时报错给出的改法写成 `fly member role <tenant> --id <ID> --role <ROLE>` | 解析这条报错的脚本按新写法取命令 |

```bash
rg -n 'fly member (add|role)' -g '*.rs' -g '*.sh' -g '*.md'
```

改前：

```bash
./app fly member add acme admin alice
./app fly member role acme member alice
```

改后：

```bash
./app fly member add acme alice --role admin
./app fly member update acme alice --role member
```

`fly member update` 与 `remove` 后来还要保住租户里的管理员：alice 是 acme 唯一的 admin 时第二条以 1 退出、什么都不改，管理员角色的来源与 `--allow-no-manager` 见 [fly-member-guard](#fly-member-guard)。

## sdui-module-names

引入提交：`462892ef`（2026-10-16）

SDUI 字段 `AutoComplete` 的大小写与同目录的 `TagsInput`、`TreeSelect` 不一致，Mantine 与 HTML 也都写 Autocomplete。仪表盘卡片的家族模块叫 `widget`，同为组件家族的 `fields`、`actions`、`layouts` 都用复数。两处改名，渲染与行为不变。

| 改动 | 迁移 |
|---|---|
| `AutoComplete` 改名 `Autocomplete`，`AutoCompleteOption` 改名 `AutocompleteOption` | 按新名字改 `use` 与调用处 |
| 模块 `kxed_livecell_sdui::widget` 改名 `widgets`，facade 下是 `kxed::plugins::livecell::sdui::widgets`；模块里的类型仍从 crate 根导出 | 写了模块路径的 `use`（例如取 `widget_chrome_builders`）改成 `widgets` |

```bash
rg -n 'AutoComplete|sdui::widget\b|kxed_livecell_sdui::widget\b' -g '*.rs' -g '*.md'
```

改前：

```rust
use kxed::plugins::livecell::sdui::widget::widget_chrome_builders;
use kxed::plugins::livecell::sdui::{AutoComplete, AutoCompleteOption};
```

改后：

```rust
use kxed::plugins::livecell::sdui::widgets::widget_chrome_builders;
use kxed::plugins::livecell::sdui::{Autocomplete, AutocompleteOption};
```

## example-binary-names

引入提交：`462892ef`（2026-10-16）

11 个示例原来用 `[[bin]]` 把二进制改成 `kxed-<目录>`，另外 5 个沿用 package 名 `kxed-example-<目录>`，同一类产物有两套名字；`kxed-plugin-lifecycle`、`kxed-task-queues` 读起来还像框架自己的 crate。示例删掉 `[[bin]]`，二进制一律等于 package 名。

部署清单里以二进制名出现的路径与 Kubernetes 标签随之改名。image 名 `kxed-full-backend:local`、JWT 的 issuer 与 audience、`fabric.cluster_id` 不是二进制名，保持不变（键名后来改为 `fabric.cluster.id`，见 [fabric-config-names](#fabric-config-names)）。

| 改动 | 迁移 |
|---|---|
| 示例二进制 `target/<profile>/kxed-<目录>` 改为 `kxed-example-<目录>`，例如 full-backend 与 fly-tenant 的二进制改为 `kxed-example-full-backend`、`kxed-example-fly-tenant` | 脚本与 `env!("CARGO_BIN_EXE_<名字>")` 按新名字取 |
| image 内的 `/usr/local/bin/kxed-full-backend` 改为 `/usr/local/bin/kxed-example-full-backend` | `docker compose exec` 与 `kubectl exec` 的命令改路径 |
| EC2 的 `/opt/kxed/bin/kxed-full-backend` 改为 `/opt/kxed/bin/kxed-example-full-backend`，`kxed.service` 与 `kxed-command.sh` 同步 | 按 [EC2 安装应用](../deploy/ec2/README.md#安装应用) 重建 release 链接与 `kxed.sha256`，再装新的 unit |
| Kubernetes 标签 `app.kubernetes.io/name: kxed-full-backend` 改为 `kxed-example-full-backend` | Deployment 的 selector 不能原地修改：先把 overlay 内的 Deployment 缩到 0 并删除，再 apply 新清单；自有 overlay 里引用这个标签的 selector 一并改 |

```bash
rg -n 'kxed-(full-backend|fly-tenant|custom-tcp-framer|grpc|http-features|mailer|plugin-lifecycle|resident-sql|result-dispatch|search|task-queues)\b' -g '*.rs' -g '*.sh' -g '*.md' -g '*.yaml' -g '*.service' -g 'Dockerfile'
```

改前：

```bash
docker compose -f deploy/compose/n1/compose.yaml exec app /usr/local/bin/kxed-full-backend task dead list
kubectl -n kxed get pod -l app.kubernetes.io/name=kxed-full-backend
```

改后：

```bash
docker compose -f deploy/compose/n1/compose.yaml exec app /usr/local/bin/kxed-example-full-backend task dead list
kubectl -n kxed get pod -l app.kubernetes.io/name=kxed-example-full-backend
```

## benchmark-and-xtask-names

引入提交：`462892ef`（2026-10-16）

benchmark 的 `kxed-node`、`kxed-orchestrator` 缺领域词，`kxed-browser` 看不出测的是 Livecell；xtask 有三条命令的名字与实现模块或其他命令的写法对不上。这些名字只出现在仓库自己的门禁与基准脚本里，应用代码不受影响。

| 改动 | 迁移 |
|---|---|
| benchmark 二进制 `kxed-node`、`kxed-orchestrator`、`kxed-browser` 改为 `kxed-fabric-node`、`kxed-fabric-orchestrator`、`kxed-livecell-browser`；覆盖节点路径的变量 `KXED_NODE_BIN` 改为 `KXED_FABRIC_NODE_BIN`（后来与 `KXED_N` 一起改为 `KXED_BENCH_FABRIC_*`，见 [bench-variable-names](#bench-variable-names)） | 基准脚本与 AWS 分发目录按新名字取 |
| `cargo xtask k8s-runtime-prepare` 改为 `kustomize-prepare`，`cargo xtask yaml-parse` 改为 `kustomize-parse` | 改命令名，参数不变 |
| `cargo xtask db-outage postgres` 的格子名改为 `pg`，与 `services rounds --sql pg` 一致 | 单跑 PostgreSQL 格子时写 `db-outage pg` |
| 宏测试 fixture 的 package 名改为 `kxed-renamed-<x>` | `cargo check -p` 按新名字写 |

```bash
rg -n 'kxed-(node|orchestrator|browser)\b|KXED_NODE_BIN|k8s-runtime-prepare|yaml-parse|db-outage postgres|renamed-[a-z]+-consumer' -g '*.sh' -g '*.md' -g '*.rs'
```

改前：

```bash
KXED_N=10 ./target/release/kxed-orchestrator
cargo xtask db-outage postgres
```

改后：

```bash
KXED_BENCH_FABRIC_N=10 ./target/release/kxed-fabric-orchestrator
cargo xtask db-outage pg
```

## core-method-names

引入提交：`70545775`（2026-10-16）

kernel 与 facade 的几个方法和类型名不合命名规范：布尔查询没有 `is_` 前缀，作用域执行器用了表示借用视图的 `as_` 前缀，连接与地址访问器用了缩写，表示来历的枚举用了留给提供方 trait 的 `Source` 后缀，「只看本进程」的限定词放在了开头。只改名字，行为不变。下表的 `is_identity_unavailable_for` 现在叫 `is_identity_unavailable_of`，见 [select-by-name-of](#select-by-name-of)；`topic_member_count_local` 现在叫 `topic_connection_count_local`，见 [topic-connection-count](#topic-connection-count)。

| 改动 | 迁移 |
|---|---|
| `kxed::audit::as_actor(actor, future)` 改名 `within_actor`，`with_current_actor(future)` 改名 `within_current_actor` | 按新名字改调用 |
| `AppCtx`、`RequestContext`、`Ws` 的 `identity_unavailable()`、`identity_unavailable_for(guard)` 改名 `is_identity_unavailable()`、`is_identity_unavailable_for(guard)`；`IdentitySet::primary_unavailable()` 改名 `is_primary_unavailable()` | 按新名字改调用 |
| `HealthGate::degraded()` 改名 `is_degraded()` | 自己用 `HealthGate` 做依赖探测去抖的 plugin 改调用 |
| `Ws::conn_id()` 改名 `connection_id()`，`Ws::with_conn_id(id)` 改名 `with_connection_id(id)` | `.except(ws.conn_id())` 改成 `.except(ws.connection_id())` |
| `Udp::src()` 改名 `peer_addr()` | 按新名字改调用 |
| `AppCtxPresence::local_topic_member_count(topic)` 改名 `topic_member_count_local(topic)`，与 `is_online_local` 一样把限定词放在末尾 | 按新名字改调用 |
| `kxed::report::ErrorSource` 改名 `ErrorOrigin`，`kxed::config::EnvironmentSource` 改名 `EnvironmentOrigin`；`ErrorEvent::source` 字段名不变 | `match` 与 `use` 按新类型名写 |

```bash
rg -n '\b(as_actor|with_current_actor|identity_unavailable|identity_unavailable_for|primary_unavailable|conn_id|with_conn_id|local_topic_member_count|ErrorSource|EnvironmentSource)\b|\.src\(\)|\.degraded\(\)' -g '*.rs'
```

改前：

```rust
socket.broadcast(&topic, ChatPosted { .. }).except(socket.conn_id()).await?;
let members = ctx.local_topic_member_count(&topic);
if let ErrorSource::Http { route, .. } = &event.source {}
```

改后：

```rust
socket.broadcast(&topic, ChatPosted { .. }).except(socket.connection_id()).await?;
let members = ctx.topic_connection_count_local(&topic);
if let ErrorOrigin::Http { route, .. } = &event.source {}
```

## event-fanout-names

引入提交：`70545775`（2026-10-16）

`kxed-event` 与 facade 各有一个叫 `AppCtxEvents` 的扩展 trait，方法都叫 `emit`，签名与投递范围却不同：capability 层的同步发布只投递缺省与 `every_process` 订阅者，facade 的 `emit` 返回 future 并投递 durable 订阅者。capability 层的 trait 改名，与 facade 的入口区分开；宏展开用的登记项与 future 别名去掉缩写。facade 的 `AppCtxEvents::emit` 不变，经 `kxed::prelude` 发布的应用不受影响；facade 的 trait 后来改名 `AppCtxEvent`，见 [ctx-trait-names](#ctx-trait-names)；capability 层的 trait 后来改名 `AppCtxEventFanout`，见 [event-fanout-trait](#event-fanout-trait)。

| 改动 | 迁移 |
|---|---|
| `kxed_event::AppCtxEvents` 改名 `AppCtxFanout`，方法 `emit(event)` 改名 `emit_fanout(event)`，定义所在模块改为 `kxed-event` 的 `src/ctx.rs` | 直接依赖 `kxed-event` 的 host 改 `use` 与调用 |
| 隐藏项 `payload_bytes_within(value, limit)` 改名 `payload_bytes_capped` | 只有手写宏展开的代码要改 |
| 宏展开的登记项 `DispatchReg`、`EventCodecReg` 改名 `DispatchRegistration`、`EventCodecRegistration`，future 别名 `DispatchFut`、`OnFut` 改名 `DispatchFuture`、`OnFuture` | 只有手写 `inventory::submit!` 或实现 `on_ask` 的测试代码要改 |

```bash
rg -n '\b(AppCtxEvents|payload_bytes_within|DispatchFut|OnFut|DispatchReg|EventCodecReg)\b' -g '*.rs'
```

改前：

```rust
use kxed_event::AppCtxEvents;
ctx.emit(Probe { value: 1 })?;
```

改后：

```rust
use kxed_event::AppCtxEventFanout;
ctx.emit_fanout(Probe { value: 1 })?;
```

## fabric-config-names

引入提交：`70545775`（2026-10-16）

`ConfigSection` 的实现类型统一以 `Config` 结尾，经过校验、可以直接构造的运行期参数以 `Settings` 结尾；Fabric 原来把运行期参数叫 `FabricConfig`，把配置段叫 `FabricSection`，与全仓相反。Fabric 的错误类型去掉 `Err` 缩写，与 `kxed-core` 同名的内部类型加前缀。配置键按规范改：一次操作的期限叫 `*_timeout`，同一层不同时出现标量 `cluster_id` 与子表 `cluster`。

| 改动 | 迁移 |
|---|---|
| 配置键 `fabric.cluster_id` 改为 `fabric.cluster.id`，环境变量 `KXED__FABRIC__CLUSTER_ID` 改为 `KXED__FABRIC__CLUSTER__ID`；它仍是集群一致键 | 配置文件把 `cluster_id = ".."` 移进 `[cluster]` 表写成 `id = ".."`；compose、Kubernetes 与 EC2 env 改变量名。旧键按未知键启动失败 |
| 配置键 `fabric.session.retire_deadline` 改为 `fabric.session.retire_timeout`，环境变量改为 `KXED__FABRIC__SESSION__RETIRE_TIMEOUT` | 改键名，取值与范围不变 |
| `kxed_fabric::FabricConfig`（运行期参数）改名 `FabricSettings`，字段 `retire_deadline` 改名 `retire_timeout`；配置段类型 `FabricSection` 改名 `FabricConfig`，仍是 crate 私有 | direct assembly 按新名字构造 |
| `FabricSettings::from_vars` 的变量名与段路径对齐：`CLUSTER_SEEDS` 改为 `SEEDS`，`SESSION_RETIRE_DEADLINE` 改为 `SESSION_RETIRE_TIMEOUT`，删除别名 `FABRIC_PSK`、`FABRIC_PSK_ACCEPT`，只认 `PSK`、`PSK_ACCEPT` | 只有 crate 内测试使用 |
| `kxed_fabric::CodecErr`、`AskErr`、`AckErr` 改名 `CodecError`、`AskError`、`AckError`；`TopicId::as_str()`（返回 `&[u8]`）改名 `as_bytes()`；`kxed_fabric::WireShape` 改名 `FabricWireShape`，内部的 session 类型改名 `PeerSession` | 直接依赖 `kxed-fabric` 的代码按新名字改 |
| facade 内部的配置段类型 `TelemetrySection`、`HealthChecksSection`、`ServerSection`、`ResidentsSection`、`DispatchSection`、`TasksSection`、`StaticFilesSection`、`ConfigPolicySection` 改名为同名的 `*Config` | 都是 crate 私有类型，应用不受影响 |

```bash
rg -n 'cluster_id|CLUSTER_ID|retire_deadline|RETIRE_DEADLINE|\b(FabricConfig|FabricSection|CodecErr|AskErr|AckErr)\b|FABRIC_PSK' -g '*.rs' -g '*.toml' -g '*.yaml' -g '*.env'
```

改前：

```toml
cluster_id = "my-app-production"

[cluster]
bind = "0.0.0.0:7900"

[session]
retire_deadline = "3s"
```

改后：

```toml
[cluster]
id = "my-app-production"
bind = "0.0.0.0:7900"

[session]
retire_timeout = "3s"
```

## error-code-names

引入提交：`70545775`（2026-10-16）

错误码的情形词放在末尾并从固定词表选：装配时缺注册写 `_not_registered`，`_missing` 只留给缺配置值或缺请求输入；失败写 `_failed`，超过上限写 `_exceeded`。几个码只有动词或名词，看不出是哪一类失败，按这条改名。HTTP 状态、`FailureClass` 与响应体文案不变。

| 改动 | 迁移 |
|---|---|
| 未注册 state 或 plugin 时的 500 `state_missing` 改为 `state_not_registered`，`require_state` 与各官方 plugin 的访问器、extractor 同步 | 按 code 分支的客户端、告警与日志查询改码 |
| durable 订阅者找不回时的 `event_durable_handler_missing` 改为 `event_durable_handler_not_registered`；Prometheus gauge `kxed_event_durable_handler_missing` 不变（这个 gauge 后来改名，现行写法见 [count-gauge-endings](#count-gauge-endings)） | 按死信 code 筛选的脚本改码 |
| `Reject::Encode` 的 `encode` 改为 `encode_failed` | 按 code 分支的客户端改码 |
| result dispatch 的 `dispatch_encode`、`dispatch_decode`、`dispatch_reply_encode` 改为 `dispatch_encode_failed`、`dispatch_decode_failed`、`dispatch_reply_encode_failed` | 同上 |
| 未归类的数据库错误 `database_error` 改为 `database_failed` | 同上 |
| WebSocket 订阅与 SSE 的 topic 数超限 429 `topic_limit` 改为 `topic_limit_exceeded` | 浏览器端按 `error` 字段判断的代码改码 |

```bash
rg -n '\b(state_missing|event_durable_handler_missing|dispatch_encode|dispatch_decode|dispatch_reply_encode|database_error|topic_limit)\b|"encode"' -g '*.rs' -g '*.ts' -g '*.js' -g '*.yaml'
```

改前：

```rust
assert_eq!(error.code(), Some("state_missing"));
```

改后：

```rust
assert_eq!(error.code(), Some("state_not_registered"));
```

## trace-field-names

引入提交：`70545775`（2026-10-16）

tracing 的 span 名统一写成点分小写的 `<域>.<动作>`，与 OpenTelemetry 的命名风格一致；时长字段写整数加 `_ms`，不再用 Debug 格式输出 `Duration`；Fabric 的 wire kind 字段叫 `wire_kind`，`kind` 留给错误分类。JSON 日志按字段过滤的查询要改。

| 改动 | 迁移 |
|---|---|
| HTTP 请求 span `http_request` 改名 `http.request`；TCP、UDP 与 WebSocket 连接任务的 span `connection` 改名 `connection.serve`，字段不变 | 按 span 名过滤的日志查询、`RUST_LOG` 指令（如 `[http_request]`）与 trace 看板改名 |
| `startup rollback finished`、`runtime shutdown finished` 与 `authorization unavailable` 的 `elapsed`（Debug 文本）改为整数毫秒 `elapsed_ms`；`plugin managed tasks did not stop before the deadline` 的 `timeout` 改为 `timeout_ms` | 日志查询按新字段名与整数值写 |
| Fabric 与 mailbox 的 panic、拒绝日志里表示 wire kind 编号的 `kind` 改为 `wire_kind` | 同上 |

```bash
rg -n 'http_request|\[connection\]|elapsed=|timeout=|\bkind=' -g '*.yaml' -g '*.json' -g '*.toml' -g '*.env'
```

改前：

```bash
RUST_LOG='info,[http_request]=debug'
```

改后：

```bash
RUST_LOG='info,[http.request]=debug'
```

## task-resident-names

引入提交：`f29708cf`（2026-10-16）

Task 与 Resident 的几个方法和类型改用与同类 API 一致的名字：查找方法名里带对象名，冲突处置与 `UniquePolicy` 同用 `Policy`，布尔谓词带 `is_`，宏生成的登记项不再缩写。行为、存储与 wire 不变。

| 改动 | 迁移 |
|---|---|
| `ctx.lookup_schedule::<T>(id)` 与 `TaskService::lookup_schedule` 改名 `lookup_cron`；`TaskService::lookup::<T>(id)` 改名 `lookup_task`，与 `ctx.lookup_task` 同名；`TaskService::cron_schedules_named` 改名 `cron_schedules_by_name` | 按新名字改调用 |
| `ExclusiveMode` 改名 `ExclusivePolicy`，`TaskSpec::EXCLUSIVE_MODE` 改名 `EXCLUSIVE_POLICY`，`Exclusive::mode()` 改名 `policy()`，与 `UniquePolicy`、`UNIQUE_POLICY`、`Unique::policy()` 对齐；声明处的属性键后来改名 `exclusive_policy`，见 [task-registration-names](#task-registration-names) | 手写的 `TaskSpec` 常量与 `use kxed::task::ExclusiveMode` 改用新名字 |
| `ResidentCtx::stopping()` 改名 `is_stopping()`，`BatchProgress::finished()` 改名 `is_finished()`，`TaskStoreScope`、`SessionStoreScope` 与 `CacheScope` 的 `clustered()`、`acknowledged()` 改名 `is_clustered()`、`is_acknowledged()` | 按新名字改调用 |
| 宏展开的登记项 `TaskDeclaration`、`ResidentDecl`、`MessageHandlerReg` 改名 `TaskRegistration`、`ResidentRegistration`、`MessageHandlerRegistration` | 只有直接依赖 `kxed-task` 或 `kxed-resident`、手写 `inventory::submit!` 的代码要改 |

```bash
rg -n 'lookup_schedule|cron_schedules_named|\.lookup::<|ExclusiveMode|EXCLUSIVE_MODE|\.stopping\(\)|\.finished\(\)|\.clustered\(\)|\.acknowledged\(\)|TaskDeclaration|ResidentDecl|MessageHandlerReg' -g '*.rs'
```

改前：

```rust
let schedule = ctx.lookup_schedule::<Digest>(&id).await?;
let report = tasks.lookup::<Report>(task_id).await?;
const EXCLUSIVE_MODE: ExclusiveMode = ExclusiveMode::Skip;
```

改后：

```rust
let schedule = ctx.lookup_cron::<Digest>(&id).await?;
let report = tasks.lookup_task::<Report>(task_id).await?;
const EXCLUSIVE_POLICY: ExclusivePolicy = ExclusivePolicy::Skip;
```

## task-settings-fields

引入提交：`f29708cf`（2026-10-16）

`TaskSettings` 的字段改为与 `tasks.*` 配置键同名，按「组_键」扁平映射，与 `ResidentSettings` 的写法一致；一次操作的期限统一叫 `*_timeout`，`deadline` 只留给绝对时刻。配置键与默认值不变，只有直接构造 `TaskSettings` 的独立 assembly 与测试要改。

| 改动 | 迁移 |
|---|---|
| `running_concurrency`、`remote_running_concurrency`、`default_queue_concurrency` 改名 `concurrency`、`remote_concurrency`、`queues_default_concurrency` | 按新名字赋值 |
| `admission_deadline`、`control_deadline`（字段与读取方法）、`remote_execute_deadline`、`storage_startup_deadline` 改名 `admission_timeout`、`control_timeout`、`remote_execute_timeout`、`storage_startup_timeout` | 同上；`TaskSettingsError::field` 也报新名字 |
| `graph_child_items`、`graph_child_payload_bytes`、`graph_child_result_items`、`graph_child_result_bytes`、`graph_per_root_children`、`graph_per_root_in_flight`、`graph_per_root_bytes`、`graph_total_bytes`、`graph_reorder_window` 改为 `map_` 前缀，与 `tasks.map.*` 对应 | 同上 |

```bash
rg -n 'running_concurrency|default_queue_concurrency|admission_deadline|control_deadline|remote_execute_deadline|storage_startup_deadline|graph_(child|per_root|total|reorder)' -g '*.rs'
```

改前：

```rust
let mut settings = TaskSettings::default();
settings.running_concurrency = 8;
settings.control_deadline = Some(Duration::from_millis(300));
settings.graph_per_root_in_flight = 8;
```

改后：

```rust
let mut settings = TaskSettings::default();
settings.concurrency = 8;
settings.control_timeout = Some(Duration::from_millis(300));
settings.map_per_root_in_flight = 8;
```

## resident-config-keys

引入提交：`f29708cf`（2026-10-16）

Resident 放置租约与调用重试的配置键改用全仓统一的时间与次数词：租约时长叫 `lease_duration`，续约周期叫 `lease_renew_interval`，尝试次数上限叫 `max_attempts`。旧键不再识别，写了旧键的配置在启动与 `config check` 时按未知键报错；取值、默认值与校验规则不变。

| 改动 | 迁移 |
|---|---|
| `residents.placement.lease_ttl` 改为 `residents.placement.lease_duration`，环境变量 `KXED__RESIDENTS__PLACEMENT__LEASE_DURATION` | 改配置文件与部署清单里的键名 |
| `residents.placement.lease_tick` 改为 `residents.placement.lease_renew_interval`，环境变量 `KXED__RESIDENTS__PLACEMENT__LEASE_RENEW_INTERVAL` | 同上 |
| `residents.call_retry.attempts` 改为 `residents.call_retry.max_attempts`，环境变量 `KXED__RESIDENTS__CALL_RETRY__MAX_ATTEMPTS` | 同上 |
| `ResidentSettings` 的 `placement_lease_ttl`、`placement_lease_tick` 改名 `placement_lease_duration`、`placement_lease_renew_interval`，`ResidentCallRetry::attempts` 改名 `max_attempts`；上限常量 `MAX_RESIDENT_LEASE_TTL`、`MAX_RESIDENT_LEASE_TICK` 改名 `MAX_RESIDENT_LEASE_DURATION`、`MAX_RESIDENT_LEASE_RENEW_INTERVAL` | 直接构造 `ResidentSettings` 的 assembly 与读 `kxed::limits` 的代码按新名字改 |

```bash
rg -n 'lease_ttl|lease_tick|LEASE_TTL|LEASE_TICK|call_retry|CALL_RETRY__ATTEMPTS' -g '*.toml' -g '*.rs' -g '*.yaml' -g '*.env'
```

改前：

```toml
[placement]
lease_tick = "500ms"
lease_ttl = "3s"

[call_retry]
attempts = 3
```

改后：

```toml
[placement]
lease_renew_interval = "500ms"
lease_duration = "3s"

[call_retry]
max_attempts = 3
```

## task-error-codes

引入提交：`f29708cf`（2026-10-16）

Task 的三个错误码改为 `<域>_<情形>` 的写法，与 `dispatch_panic`、`resident_panic` 和其余 `task_*` 码一致；HTTP 状态、`FailureClass` 与响应体的其他字段不变。存储时钟跳变日志的字段 `drift_millis` 改名 `drift_ms`，与其余毫秒字段一致。

| 改动 | 迁移 |
|---|---|
| handler、mapper 或 reducer panic 的 `task_panicked` 改为 `task_panic`；死信 `DeadLetterFailure::code` 里新写入的记录同样是 `task_panic`，已有死信保留原值 | 按 code 分支的客户端与告警改用新值，读旧死信时两个值都认 |
| 存储确认丢失的 504 `commit_unknown` 改为 `task_commit_unknown` | 按 `error` 字段判断「结果未知、按 `task_id` 对账」的客户端改用新值 |
| Map 图容量用尽的 500 `task_map_capacity` 改为 `task_map_capacity_exceeded` | 按新值匹配 |
| warn 日志 `Task storage clock jumped ..` 的字段 `drift_millis` 改为 `drift_ms` | 按字段过滤的日志查询改字段名 |

```bash
rg -n 'task_panicked|commit_unknown|task_map_capacity\b|drift_millis' -g '*.rs' -g '*.ts' -g '*.js' -g '*.yaml'
```

改前：

```rust
if body["error"] == "commit_unknown" {
    reconcile(body["task_id"].as_str()).await?;
}
```

改后：

```rust
if body["error"] == "task_commit_unknown" {
    reconcile(body["task_id"].as_str()).await?;
}
```

## seaorm-redis-names

引入提交：`91202bf3`（2026-10-16）

SeaORM 与 Redis plugin 的几处名字和同类写法不一致：`DatabasePool` 只是 `DatabaseConnection` 的别名，同一个连接池有两个名字；类型 feature 带上游 sea-orm 的 `with-` 前缀；健康探测三个键里只有失败阈值不带 `health_check_`；Redis 的建连期限和重连退避与 Task Redis 存储的 `connect_timeout` 叫法不同；TLS feature 以实现库 rustls 命名，facade 的 `tls` 却以用途命名；Redis 没有 ctx 访问器，handler 要写 `ctx.state::<RedisPool>()`。行为与默认值不变。

| 改动 | 迁移 |
|---|---|
| 删除 `DatabasePool` | 改写 `DatabaseConnection` |
| facade feature `seaorm-rust_decimal` 改为 `seaorm-decimal`；`kxed-plugin-seaorm` 的 `with-rust_decimal`、`with-time` 改为 `decimal`、`time` | `Cargo.toml` 的 features 按新名字写，`seaorm-time` 不变 |
| `database.health_failure_threshold`、`redis.health_failure_threshold` 改为 `database.health_check_failure_threshold`、`redis.health_check_failure_threshold`，环境变量随之改为 `KXED__DATABASE__HEALTH_CHECK_FAILURE_THRESHOLD`、`KXED__REDIS__HEALTH_CHECK_FAILURE_THRESHOLD` | 改配置文件与部署变量；旧键在 section 解析期报未知键 |
| `redis.connection_timeout` 改为 `redis.connect_timeout`；`redis.reconnect_min_delay`、`redis.reconnect_max_delay` 改为 `redis.reconnect_initial_backoff`、`redis.reconnect_max_backoff` | 同上 |
| `ReplicaSection` 改名 `RedisReplicaConfig`，`redis.replica.*` 键不变 | 按新名字改 `use` |
| facade feature `redis-rustls`、`redis-rustls-ring`、`task-redis-rustls` 改为 `redis-tls`、`redis-tls-ring`、`task-redis-tls`；`kxed-plugin-redis` 的 `rustls`、`rustls-ring` 改为 `tls`、`tls-ring`，`kxed-task` 的 `storage-redis-rustls` 改为 `storage-redis-tls` | 按新名字改 features；所选 crypto provider 不变 |
| 新增 `AppCtxRedis`，随 `kxed::prelude::*` 引入，`ctx.redis()?` 返回 `Arc<RedisPool>`，没有注册 `RedisPlugin` 或 `redis.url` 为空时返回 500 | `ctx.state::<RedisPool>()` 与 `ctx.require_state::<RedisPool>()` 改写 `ctx.redis()` |
| SeaORM plugin 超时、只读节点与业务池占满的 `warn` 日志字段 `kind` 改为 `reason`，值 `timeout`、`read_only`、`pool_exhausted` 不变；数据库错误类别仍在 `kind` | 按 `kind="timeout"`、`kind="read_only"`、`kind="pool_exhausted"` 过滤的日志查询改按 `reason` |

```bash
rg -n 'DatabasePool|rust_decimal|with-time|health_failure_threshold|HEALTH_FAILURE_THRESHOLD|connection_timeout|CONNECTION_TIMEOUT|reconnect_(min|max)_delay|RECONNECT_(MIN|MAX)_DELAY|ReplicaSection|rustls|<RedisPool>|kind="(timeout|read_only|pool_exhausted)"' -g '*.rs' -g '*.toml' -g '*.yaml' -g '*.env'
```

改前：

```text
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["seaorm-postgres", "seaorm-rust_decimal", "redis-rustls"] }
```

```rust
let redis = ctx.require_state::<RedisPool>()?;
```

改后：

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["seaorm-postgres", "seaorm-decimal", "redis-tls"] }
```

```rust
let redis = ctx.redis()?;
```

## session-names

引入提交：`91202bf3`（2026-10-16）

Session plugin 的两个内置 store 以实现库命名（`MokaStore`）或缺领域词（`RedisStore`，与 Cache、限流的 Redis 后端分不开）；`SessionStoreHandle` 只读不写，名字看不出用途；Redis 后端的 feature 叫 `redis`，同 crate 的 SQL 存储却叫 `storage-*`；容量键 `max_capacity` 沿用 Moka 的叫法，与 Cache 的 `max_entries` 不一致；cookie 密钥键带编码后缀 `_base64`，与 `app.key` 写法不同；CSRF 拒绝的错误码 `csrf_token` 与取 token 的函数同名。行为与默认值不变。

| 改动 | 迁移 |
|---|---|
| `MokaStore` 改名 `MemorySessionStore`，`RedisStore` 改名 `RedisSessionStore`，`session stat` 输出的 `backend` 随之改为新类型名 | 按新名字改 `use` 与调用处；按 `backend` 字段做判断的脚本改比较值 |
| `SessionStoreHandle` 改名 `SessionReader`，方法不变 | `require_state::<SessionStoreHandle>()` 改为 `require_state::<SessionReader>()` |
| `kxed-plugin-session` 的 feature `redis` 改为 `storage-redis`；facade 的 `session-redis` 不变 | 直接依赖 `kxed-plugin-session` 的 `features = ["redis"]` 改为 `["storage-redis"]` |
| `session.memory.max_capacity`、`session.memory.anonymous_max_capacity` 改为 `session.memory.max_entries`、`session.memory.max_anonymous_entries`；`SessionMemoryConfig` 的字段同名改 | 改配置文件、环境变量与结构体字段；旧键在 section 解析期报未知键 |
| `session.cookie.protection.key_base64`、`session.cookie.protection.previous_keys_base64` 改为 `session.cookie.protection.key`、`session.cookie.protection.previous_keys`，环境变量改为 `KXED__SESSION__COOKIE__PROTECTION__KEY`、`KXED__SESSION__COOKIE__PROTECTION__PREVIOUS_KEYS`；`CookieProtection::Signed`、`Private` 的字段同名改 | 取值格式不变；改配置、部署变量与按字段解构的代码 |
| CSRF 校验失败的错误码 `csrf_token` 改为 `csrf_token_mismatch`，状态码仍是 403 | 客户端与告警按新错误码匹配 |

```bash
rg -n 'MokaStore|RedisStore|SessionStoreHandle|max_capacity|anonymous_max_capacity|key_base64|keys_base64|KEY_BASE64|KEYS_BASE64|"csrf_token"|kxed-plugin-session.*"redis"' -g '*.rs' -g '*.toml' -g '*.yaml' -g '*.env' -g '*.ts'
```

改前：

```toml
[memory]
max_capacity = 12288
anonymous_max_capacity = 4096

[cookie]
protection = { mode = "signed", key_base64 = "..." }
```

改后：

```toml
[memory]
max_entries = 12288
max_anonymous_entries = 4096

[cookie]
protection = { mode = "signed", key = "..." }
```

## cache-generation-refresh-interval

引入提交：`91202bf3`（2026-10-16）

`cache.redis.generation_refresh` 是一个时间间隔，名字却像一个开关；同类键 `tasks.storage.poll_interval`、`redis.health_check_interval` 都带 `_interval`。改名为 `cache.redis.generation_refresh_interval`，取值、范围与默认值 `1s` 不变；`CacheRedisConfig` 的字段同名改。

```bash
rg -n 'generation_refresh|GENERATION_REFRESH' -g '*.rs' -g '*.toml' -g '*.yaml' -g '*.env'
```

改前：

```toml
[redis]
generation_refresh = "1s"
```

改后：

```toml
[redis]
generation_refresh_interval = "1s"
```

## object-store-names

引入提交：`91202bf3`（2026-10-16）

对象存储 plugin 的配置类型叫 `*Settings`，而其他 plugin 的 `ConfigSection` 类型都叫 `*Config`；句柄 `ObjectStores` 只持有一个存储，复数名字让人以为是按名字取的一组 disk；plugin 的 setter `stores`、`read_buffer_bytes` 与其他 plugin 的 `with_*` 写法不同；错误码 `object_store_error` 与同族的 `*_failed` 不一致。行为不变。

| 改动 | 迁移 |
|---|---|
| `ObjectStoreSettings`、`S3Settings`、`LocalSettings` 改名 `ObjectStoreConfig`、`S3Config`、`LocalStoreConfig`，配置键不变 | 按新名字改 `use` 与 `repository.config::<T>()` |
| `ObjectStores` 改名 `ObjectStoreClient`；`AppCtxObjectStore::object_stores()` 改为 `object_store()`，trait 名不变 | `ctx.object_stores()?` 改为 `ctx.object_store()?`，类型标注与 `require_state::<ObjectStores>()` 按新名字改 |
| `ObjectStorePlugin::stores(..)`、`ObjectStorePlugin::read_buffer_bytes(..)` 改为 `with_stores(..)`、`with_read_buffer_bytes(..)` | 改调用处，参数与范围校验不变 |
| 其余存储错误的错误码 `object_store_error` 改为 `object_store_failed`，状态码仍是 500 | 客户端、测试与告警按新错误码匹配 |

```bash
rg -n 'ObjectStoreSettings|S3Settings|LocalSettings|ObjectStores|object_stores|ObjectStorePlugin::stores|\.read_buffer_bytes\(|object_store_error' -g '*.rs' -g '*.ts' -g '*.yaml'
```

改前：

```rust
let plugin = ObjectStorePlugin::stores(ObjectStores::new(store)).read_buffer_bytes(64 << 20);
let bytes = ctx.object_stores()?.get(&path).await?;
```

改后：

```rust
let plugin = ObjectStorePlugin::with_stores(ObjectStoreClient::new(store)).with_read_buffer_bytes(64 << 20);
let bytes = ctx.object_store()?.get(&path).await?;
```

## http-client-names

引入提交：`91202bf3`（2026-10-16）

出站 HTTP plugin 的配置类型叫 `HttpClientSettings`，其他 plugin 的 `ConfigSection` 类型都叫 `*Config`；错误类型 `OutboundErr` 与错误码前缀 `outbound_` 不带 crate 的领域名，`Err` 后缀也和其他 plugin 的 `*Error` 不一致。三者改为 `HttpClientConfig`、`HttpClientError` 与 `http_client_*`；变体、状态码与失败分类不变。

| 改动 | 迁移 |
|---|---|
| `HttpClientSettings` 改名 `HttpClientConfig`，配置键不变 | 按新名字改 `use` 与 `repository.config::<T>()` |
| `OutboundErr` 改名 `HttpClientError`，变体不变 | 按新名字改 `use`、`match` 与 `Result` 类型 |
| 14 个错误码的前缀 `outbound_` 改为 `http_client_`，例如 `outbound_unavailable` 改为 `http_client_unavailable`，`outbound_private_target` 改为 `http_client_private_target` | 客户端、测试与告警按新错误码匹配 |

```bash
rg -n 'HttpClientSettings|OutboundErr|outbound_(invalid_request|unavailable|private_target|private_upstream|deadline_exceeded|busy|timeout|transfer_failed|rate_limited|server_error|rejected|response_too_large|invalid_response|stray_request)' -g '*.rs' -g '*.ts' -g '*.yaml'
```

改前：

```rust
match ctx.http()?.get(url).send().await {
    Err(OutboundErr::Timeout { .. }) => retry_later(),
    other => other.map(|_| ()),
}
```

改后：

```rust
match ctx.http()?.get(url).send().await {
    Err(HttpClientError::Timeout { .. }) => retry_later(),
    other => other.map(|_| ()),
}
```

本节的 `http_client_private_target` 后来改名，现行写法见 [error-code-domains](#error-code-domains)。

## search-notify-names

引入提交：`91202bf3`（2026-10-16）

Search 与 Notify plugin 的几处写法与同族不一致：`search.engine` 的取值类型叫 `EngineKind`，没有领域词；`ElasticsearchOptions` 的 setter 是裸名，同族的 `MeilisearchEngine`、`TypesenseEngine` 都写 `with_*`；租约时长 `search.sync.lease`、`notify.lease` 与 `tasks.storage.lease_duration` 叫法不同；`search dead retry` 与 `notify dead retry` 不带参数就重放全部死信，与要求 `<id>...` 或 `--all` 二选一的 `task dead retry`、`notify dead purge` 不一致，输出字段 `replayed` 也与命令动词 retry 不同。

| 改动 | 迁移 |
|---|---|
| `EngineKind` 改名 `SearchEngineKind`，`search.engine` 的取值不变 | 按新名字改 `use` 与 `match` |
| `ElasticsearchOptions`（与别名 `OpenSearchOptions`）的 `auth`、`timeout`、`index_prefix`、`refresh`、`analyzer`、`search_analyzer`、`max_batch`、`track_total_hits` 改为 `with_auth`、`with_timeout`、`with_index_prefix`、`with_refresh`、`with_analyzer`、`with_search_analyzer`、`with_max_batch`、`with_track_total_hits` | 改调用处，参数不变 |
| `search.sync.lease`、`notify.lease` 改为 `search.sync.lease_duration`、`notify.lease_duration`，环境变量改为 `KXED__SEARCH__SYNC__LEASE_DURATION`、`KXED__NOTIFY__LEASE_DURATION`；`SyncConfig` 与 `NotifyConfig` 的字段同名改，`SyncSettings::lease` 不变 | 改配置文件、部署变量与读字段的代码；旧键在 section 解析期报未知键 |
| `search dead retry <index>` 与 `notify dead retry` 改为按 id 或 `--all` 二选一：`search dead retry <index> <id>...` 或 `<index> --all [--after <id>]`，`notify dead retry <id>...` 或 `--all [--channel <name>] [--after <id>]`；`--after` 与 `--channel` 只能与 `--all` 同用；不存在的 id 跳过 | 原来不带参数的调用加 `--all`，续接写 `--all --after <next>`；两样都没给时以 64 退出 |
| 两条命令的输出字段 `replayed` 改为 `retried`，`next` 不变 | 读 `--json` 的脚本改读 `retried` |
| `NotifyStore::replay_dead_letters(after, max_rows)` 改为 `replay_dead_letters(channel, after, max_rows)`；新增 `NotifyStore::replay_dead_letters_by_id(&ids)` 与 `Search::replay_dead_letters_by_id(index, &ids)` | 调用点补 `None` 作 `channel` |

```bash
rg -n 'EngineKind|\.(auth|timeout|index_prefix|refresh|analyzer|search_analyzer|max_batch|track_total_hits)\(|sync\.lease|notify\.lease|SYNC__LEASE|NOTIFY__LEASE|(search|notify) dead retry|replayed|replay_dead_letters\(' -g '*.rs' -g '*.toml' -g '*.sh' -g '*.yaml' -g '*.env'
```

改前：

```bash
./app notify dead retry --after 1200
./app search dead retry articles
```

改后：

```bash
./app notify dead retry --all --after 1200
./app search dead retry articles --all
```

## security-names

引入提交：`91202bf3`（2026-10-16）

Security plugin 的请求体上限键叫 `security.body_limit_bytes`，host 的同类键是 `server.http.max_body_bytes`；限流后端超时叫 `redis_timeout`，同一个键也约束进程内后端以外的判定期限，名字绑在某一种后端上，与 `session.backend_timeout` 的写法不同；`kxed_security_reject_total` 的 `reason` 取值类型叫 `SecurityReject`，读起来像一次拒绝本身。三处改名，取值与默认值不变。

| 改动 | 迁移 |
|---|---|
| `security.body_limit_bytes` 改为 `security.max_body_bytes`，环境变量 `KXED__SECURITY__MAX_BODY_BYTES` | 改配置文件与部署变量；旧键在 section 解析期报未知键 |
| `security.rate_limit.redis_timeout` 改为 `security.rate_limit.backend_timeout`，环境变量 `KXED__SECURITY__RATE_LIMIT__BACKEND_TIMEOUT` | 同上 |
| `SecurityReject` 改名 `SecurityRejectReason`，变体与 `as_str()` 取值不变 | 按新名字改 `use` 与 `SecurityMetrics::reject_total(..)` 的参数（方法名见 [counter-getter-names](#counter-getter-names)） |

```bash
rg -n 'body_limit_bytes|BODY_LIMIT_BYTES|redis_timeout|REDIS_TIMEOUT|SecurityReject\b' -g '*.rs' -g '*.toml' -g '*.yaml' -g '*.env'
```

改前：

```toml
body_limit_bytes = 4194304

[rate_limit]
backend = "redis"
redis_timeout = "200ms"
```

改后：

```toml
max_body_bytes = 4194304

[rate_limit]
backend = "redis"
backend_timeout = "200ms"
```

## livecell-ctx-names

引入提交：`3a25b567`（2026-10-16）

Livecell 组件 hook 的上下文原来叫 `MountContext`、`EventContext`、`QueryContext`、`RenderContext`，与 `AppCtx`、`TaskCtx` 和同一家族的 `ClosureCtx` 写法不一致，同一个页面里两种后缀并存。给字段追加校验错误的 `invalidate` 与 cache 的「让条目失效」同名而含义相反，改用 Laravel 与 Livewire 的 `add_error`。`LivecellRuntime` 没有不失败的 `new(limits)`，`try_new` 改为 `with_limits`；只读的指标快照 `LivecellStats` 改为 `LivecellMetricsSnapshot`。行为不变。

| 改动 | 迁移 |
|---|---|
| `MountContext`、`EventContext`、`QueryContext`、`RenderContext` 改名 `MountCtx`、`EventCtx`、`QueryCtx`、`RenderCtx`，文档与示例的参数名随之写 `ctx` | 按新名字改 `use` 与 hook 签名；参数名不影响编译，建议一并改成 `ctx` |
| `EventContext::invalidate(field, message)` 改名 `EventCtx::add_error(field, message)` | `context.invalidate(..)` 改为 `ctx.add_error(..)` |
| `LivecellRuntime::try_new(limits)` 改名 `LivecellRuntime::with_limits(limits)`，仍返回 `Result<Self, String>` | 改调用处 |
| `LivecellStats` 改名 `LivecellMetricsSnapshot`；取值方法 `LivecellRuntime::stats()` 后来改名 `metrics_snapshot()`，见 [metrics-snapshot-names](#metrics-snapshot-names) | 写了类型名的地方改名 |

```bash
rg -n '\b(MountContext|EventContext|QueryContext|RenderContext|LivecellStats)\b|LivecellRuntime::try_new|\.invalidate\(' -g '*.rs' -g '*.md'
```

改前：

```rust
async fn event(&mut self, event: ComponentEvent, context: &mut EventContext<'_>) -> LiveResult {
    context.invalidate("name", "Name is required");
    Ok(())
}
```

改后：

```rust
async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
    ctx.add_error("name", "Name is required");
    Ok(())
}
```

## livecell-config-names

引入提交：`3a25b567`（2026-10-16）

`kxed-plugin-livecell` 的配置段叫 `LivecellSection`，子段与上传段叫 `*Settings`，其余官方 plugin 的配置类型都以 `Config` 结尾。几个键名与别处的写法不一致：`max_inflight` 在别处写 `in_flight`，`source_rps` 是缩写，`recovery.mode` 与同取值域的 `forward.enabled` 不同名，上传密钥把编码写进键名。两个 feature 名与 facade 的 `livecell-fly-seaorm`、`livecell-object-store` 对不上。下表的 `LivecellI18nConfig` 后来删除，Livecell 改读 `I18nConfig`，见 [request-language](#request-language)。

| 改动 | 迁移 |
|---|---|
| `LivecellSection` 改名 `LivecellConfig`；子段 `RecoverySettings`、`ForwardSettings`、`AssetSettings`、`SessionCookieSettings`、`I18nSettings` 改名 `RecoveryConfig`、`ForwardConfig`、`AssetConfig`、`LivecellCookieConfig`、`LivecellI18nConfig`；`ObjectStoreUploadSettings` 改名 `ObjectStoreUploadConfig` | 按新名字改 `use`、`config::<T>()` 与 `App::uses_config::<T>()` |
| `livecell.recovery.mode` 改为 `livecell.recovery.enabled`（`KXED__LIVECELL__RECOVERY__ENABLED`），`RecoveryConfig::mode` 字段改为 `enabled`；标量写法 `livecell.recovery = true` 不变 | 改键名与环境变量；写旧键时 section 校验以未知字段失败 |
| `livecell.forward.max_inflight`、`livecell.forward.source_rps` 改为 `max_in_flight`、`source_requests_per_second`，环境变量随之改为 `KXED__LIVECELL__FORWARD__MAX_IN_FLIGHT`、`KXED__LIVECELL__FORWARD__SOURCE_REQUESTS_PER_SECOND`；`ForwardConfig` 的同名字段一并改名 | 改键名与环境变量，取值与范围不变 |
| `livecell.uploads.token_key_base64`、`previous_token_keys_base64` 改为 `token_key`、`previous_token_keys`（`KXED__LIVECELL__UPLOADS__TOKEN_KEY`、`KXED__LIVECELL__UPLOADS__PREVIOUS_TOKEN_KEYS`），取值与 `app.key` 同一写法：标准 base64，可带 `base64:` 前缀，空白忽略；`ObjectStoreUploadConfig::token_key(&AppConfig)` 改名 `signing_key(&AppConfig)`，字段名随键名改 | 改键名与环境变量，原值照抄即可；读密钥的代码改调 `signing_key` |
| `kxed-plugin-livecell` 的 feature `fly-database` 改名 `fly-seaorm`，`upload-object-store` 改名 `object-store`；facade 的 `livecell-fly-seaorm`、`livecell-object-store` 不变 | 直接依赖 `kxed-plugin-livecell` 的 `features` 与 `#[cfg(feature = ..)]` 改名 |
| 命令错误日志的序号字段 `operation` 改名 `operation_index`，与回执里的 `error.operation_index` 同名 | 按字段过滤日志的查询改字段名 |

```bash
rg -n 'LivecellSection|(Recovery|Forward|Asset|SessionCookie|I18n|ObjectStoreUpload)Settings|recovery\.mode|RECOVERY__MODE|max_inflight|MAX_INFLIGHT|source_rps|SOURCE_RPS|token_keys?_base64|TOKEN_KEYS?_BASE64|fly-database|upload-object-store|\.token_key\(' -g '*.rs' -g '*.toml' -g '*.yaml' -g '*.env' -g '*.md'
```

改前：

```toml
[livecell.recovery]
mode = "auto"

[livecell.forward]
max_inflight = 256
source_rps = 32

[livecell.uploads]
token_key_base64 = "..."
```

改后：

```toml
[livecell.recovery]
enabled = "auto"

[livecell.forward]
max_in_flight = 256
source_requests_per_second = 32

[livecell.uploads]
token_key = "..."
```

## account-method-names

引入提交：`4e4b1617`（2026-10-16）

auth `with_accounts()` 账户表与 Fly 管理面的同一操作原来各叫一个名字：auth 按账户 id 操作的方法以 `_of` 结尾（`delete_of`），Fly 叫 `delete_user`；按 id 读账户 auth 是 `find_of`，Fly 是 `show_user_by_id`，Fly 的 `find_user` 返回的却是 id。两步验证的用户面一半叫 two-factor（`TwoFactorLogin`、`ctx.two_factor_login()`），一半叫 second factor（`SecondFactorAccounts`、`FlySecondFactors`）。返回 `bool` 的判定有 `valid`、`session_valid`、`validate_identity` 几种写法。handler 取 Fly 句柄只能写 `ctx.require_state::<FlyAccounts>()?`，auth 一侧却有 `ctx.accounts()?`。这些名字按同一套规则改齐，行为不变。

| 改动 | 迁移 |
|---|---|
| auth `SeaOrmAccounts` 按账户 id 操作的方法与 Fly 的 `FlyAdmin` 同名：`find_of` 改 `find_by_id`，`change_password_of` 改 `set_password`，`set_disabled_of` 改 `set_disabled`，`reset_totp_of` 改 `reset_totp`，`delete_of` 改 `delete_user`，`delete_within_of` 改 `delete_user_within`，`list` 改 `list_users`；面向当前登录者的 `delete` 与 `delete_within` 改为 `delete_current` 与 `delete_current_within` | 按新名字改调用处，参数与返回值不变 |
| Fly 的 `AccountAdmin`、`AccountAdminRef`、`FlyAdmin` 与 `SeaOrmAccountService`：`find_user` 改 `user_id`（后来改名 `find_user_id`，见 [fly-accounts-operator-scope](#fly-accounts-operator-scope)），`show_user` 改 `find_by_username`，`show_user_by_id` 改 `find_by_id`，`FlyAdmin::require_user` 改 `require_user_id`；`FlyAccounts::require_admin()` 改 `admin()`，它只取管理面句柄、不做授权，新名字不再读成授权检查 | 自己实现 `AccountAdmin` 的应用同时改方法名 |
| `AppCtxLivecell` 新增 `ctx.fly_accounts()?`（`livecell-fly`）与 `ctx.fly_two_factor()?`（`livecell-fly-seaorm`），经 prelude 引入；`ctx.passwords()` 改 `ctx.password_verifier()` | `ctx.require_state::<FlyAccounts>()?` 改 `ctx.fly_accounts()?`，`ctx.require_state::<FlySecondFactors>()?` 改 `ctx.fly_two_factor()?` |
| 两步验证统一叫 two-factor：`SecondFactorAccounts` 改 `TwoFactorAccounts`，`SECOND_FACTOR_QUOTA` 改 `TWO_FACTOR_QUOTA`，`FlySecondFactors` 改 `FlyTwoFactor`，`AuthMetrics::second_factor_limit_saturated` 改 `two_factor_limit_saturated`；`kxed_auth_login_limit_saturation_total` 与 `kxed_fly_login_limit_saturation_total` 的 `limit="second_factor"` 改为 `limit="two_factor"`；限流键由 `auth-second-factor` 改为 `auth-two-factor`，升级那一刻进行中的第二步失败计数从零开始；滚动升级期间新旧进程各按自己的键计数，同一账户在 300 秒窗口内最多能失败 10 次而不是 5 次；对暴力猜测敏感的部署整批替换进程，或接受这个窗口内的上限翻倍；`TwoFactorLogin` 与 `ctx.two_factor_login()` 不变 | 改 `impl` 与 `use`；按 `limit` 过滤的自有告警与看板改标签值，仓库自带的规则已改；指标现名见 [observability-vocabulary](#observability-vocabulary) |
| 返回 `bool` 的判定以 `is_` 开头：`AuthSessionValidator::valid` 改 `is_valid`，`AuthSessions::validate_identity` 改 `is_identity_valid`，`StoredAuthSession::active` 改 `is_active`，Fly `AccountService::session_valid` 改 `is_session_valid`，`FlyAccounts::valid` 改 `is_session_valid`，`valid_account_name` 与 `valid_tenant_id` 改 `is_valid_account_name` 与 `is_valid_tenant_id` | 自己实现 validator 的应用把 `async fn valid` 改为 `async fn is_valid`，实现 `AccountService` 的应用同样改名 |
| Fly `AccountLogin::Challenge` 的载荷由 `AccountChallenge { principal }` 改为 `AccountPrincipal`，与 auth 的 `AccountLogin::Challenge(AuthPrincipal)` 同形，`AccountChallenge` 删除；`AccountService::challenge` 改收 `&AccountPrincipal` | `Challenge(challenge)` 分支里的 `challenge.principal` 改为直接用绑定的值 |
| Fly 的 `account::TotpEnrollment` 改名 `PendingTotp`，与 auth 带 setup token 的 `TotpEnrollment` 分开；SDUI 表单 `TotpSetup`、`TotpChallenge`、`TotpDisable` 改名 `TotpSetupForm`、`TotpChallengeForm`、`TotpDisableForm`，与 auth 的 `TotpSetup` 服务分开 | 实现 `AccountService::begin_totp` 的应用改返回类型，用到 SDUI 表单的页面改类型名 |

```bash
rg -n '\b(find_of|set_disabled_of|reset_totp_of|change_password_of|delete_of|delete_within_of|show_user|show_user_by_id|find_user|require_admin|session_valid|validate_identity|AccountChallenge|SecondFactorAccounts|SECOND_FACTOR_QUOTA|FlySecondFactors|valid_account_name|valid_tenant_id|TotpChallenge|TotpDisable)\b|passwords\(\)|fn valid\(|require_state::<Fly|second_factor' -g '*.rs' -g '*.md' -g '*.yaml'
```

改前：

```rust
let admin = ctx.require_state::<FlyAccounts>()?.require_admin()?;
let id = admin.require_user("alice").await?;
let factors = ctx.require_state::<FlySecondFactors>()?;
ctx.accounts()?.set_disabled_of(user.id, true).await?;
ctx.accounts()?.delete(&ctx.require_identity().await?).await?;
```

改后：

```rust
let admin = ctx.fly_accounts()?.admin()?;
let id = admin.require_user_id("alice").await?;
let accounts = ctx.fly_two_factor()?;
ctx.accounts()?.set_disabled(user.id, true).await?;
ctx.accounts()?.delete_current(&ctx.require_identity().await?).await?;
```

## account-error-codes

引入提交：`4e4b1617`（2026-10-16）

auth 与 Fly 账户的错误码原来有两种语序：同一个 `login.rs` 里 `username_invalid` 与 `invalid_credentials` 并存，TOTP 的 code 有的带 `totp_` 前缀、有的是 `two_factor_enabled`（读起来像成功状态）；handler 调认证 service 得到的 401 是 `auth_unauthorized`，中间件的同一种 401 是 `unauthorized`，调用方要为同一情形判断两个 code。改后无效输入一律写 `invalid_<物>`，情形词放在末尾，同一情形只有一个 code。状态码不变。

| 改动 | 迁移 |
|---|---|
| `AuthError` 的 code：`auth_invalid` 改 `auth_invalid_request`，`auth_unauthorized` 改 `unauthorized`（与中间件的 401 同码），`auth_capacity` 改 `auth_capacity_exceeded` | 按 code 分支的客户端改字面量 |
| 无效输入写 `invalid_<物>`：`username_invalid` 改 `invalid_username`，`password_invalid` 改 `invalid_password`，`login_challenge_invalid` 改 `invalid_login_challenge`，`second_factor_invalid` 改 `invalid_two_factor`；Fly 账户经 `FlyTwoFactor` 的 JSON 两步登录同码 | 同上 |
| TOTP 管理的 code 都带 `totp_` 前缀：`totp_code_invalid` 改 `totp_invalid_code`，`totp_setup_invalid` 改 `totp_invalid_setup`，`totp_secret_invalid` 改 `totp_invalid_secret`，`two_factor_enabled` 改 `totp_already_enabled`，`two_factor_not_enabled` 改 `totp_not_enabled` | 同上 |
| Fly 命令里的不一致情形用 `_mismatch`：`fly_role_differs` 改 `fly_role_mismatch`，`fly_tenant_name_differs` 改 `fly_tenant_name_mismatch`（现名见 [fly-accounts-actor](#fly-accounts-actor)） | 解析 `--json` 输出的脚本改字面量 |

```bash
rg -n '\b(auth_invalid|auth_unauthorized|auth_capacity|username_invalid|password_invalid|login_challenge_invalid|second_factor_invalid|totp_code_invalid|totp_setup_invalid|totp_secret_invalid|two_factor_enabled|two_factor_not_enabled|fly_role_differs|fly_tenant_name_differs)\b' -g '*.rs' -g '*.ts' -g '*.js' -g '*.sh' -g '*.md'
```

改前：

```rust
if error.code() == Some("second_factor_invalid") {
    return retry_code();
}
```

改后：

```rust
if error.code() == Some("invalid_two_factor") {
    return retry_code();
}
```

本节的 `totp_already_enabled`、`totp_not_enabled` 后来改名，现行写法见 [error-code-domains](#error-code-domains)。

## account-commands-and-keys

引入提交：`4e4b1617`（2026-10-16）

auth 的认证记录命令 `auth sessions`、`auth revoke`、`auth prune` 直接挂在域下，同一 plugin 的 `auth user ..`、`auth totp ..` 却是「域、对象、动作」三段，`auth sessions` 还用复数名词当动作；Fly 改角色的命令叫 `fly member role`，最后一段是名词；两条 rekey 命令输出的计数叫 `resealed`，与命令动词不一致。三个配置键与同类键的写法不同：闲置期限在别处都叫 `*idle_timeout`，健康检查的兄弟键是 `health_check_interval`、`health_check_timeout`，轮换旧值的键都以 `previous_` 开头。

| 改动 | 迁移 |
|---|---|
| `auth sessions <subject>`、`auth revoke <subject>`、`auth prune` 改为 `auth session list <subject>`、`auth session revoke <subject>`、`auth session prune`，选项与输出不变，`auth session revoke` 仍是破坏性命令 | 脚本与运维手册改命令名 |
| `fly member role <tenant> <username> --role <ROLE>` 改为 `fly member update`，参数不变；`fly member add` 角色不同时报错给出的改法同步改写 | 同上 |
| `fly tenant create` 第一个位置参数的帮助占位由 `<ID>` 改为 `<TENANT>`，与 `fly member` 的租户参数同名 | 不用改 |
| `auth totp rekey` 与 `fly totp rekey` 的输出字段 `resealed` 改为 `rekeyed`，auth 与 Fly 两份 `TotpRekey` 的字段同名改 | 读 `--json` 输出或 `TotpRekey` 字段的代码改名 |
| 配置键 `auth.stateful.session_idle` 改 `auth.stateful.session_idle_timeout`，`auth.stateful.health_failure_threshold` 改 `auth.stateful.health_check_failure_threshold`（`auth.guards.<guard>.stateful` 下同），`fly.accounts.totp_previous_keys` 改 `fly.accounts.previous_totp_keys`；环境变量是 `KXED__AUTH__STATEFUL__SESSION_IDLE_TIMEOUT`、`KXED__AUTH__STATEFUL__HEALTH_CHECK_FAILURE_THRESHOLD` 与 `KXED__FLY__ACCOUNTS__PREVIOUS_TOTP_KEYS` | 旧键名在 `config check` 与启动时按未知字段报错；配置文件、环境变量与部署清单改键名，`previous_totp_keys` 漏改时轮换前的 TOTP 密钥解不开 |
| `with_accounts()` 登录时写回新哈希失败的 warn 字段 `cause` 改为 `error`，与其余日志一致 | 按字段过滤日志的规则改名 |

```bash
rg -n 'auth (sessions|revoke|prune)\b|fly member role|resealed|session_idle\b|stateful\.health_failure_threshold|STATEFUL__HEALTH_FAILURE_THRESHOLD|totp_previous_keys|TOTP_PREVIOUS_KEYS' -g '*.rs' -g '*.sh' -g '*.md' -g '*.toml' -g '*.yaml' -g '*.env'
```

改前：

```bash
./app auth revoke 42 --force
./app fly member role acme alice --role member
KXED__FLY__ACCOUNTS__TOTP_PREVIOUS_KEYS='["<64 hex>"]' ./app serve
```

改后：

```bash
./app auth session revoke 42 --force
./app fly member update acme alice --role member
KXED__FLY__ACCOUNTS__PREVIOUS_TOTP_KEYS='["<64 hex>"]' ./app serve
```

`fly member update` 后来还要保住租户里的管理员，现行写法见 [fly-member-guard](#fly-member-guard)。

## observability-names

引入提交：`b85fee45`（2026-10-16）

指标名按 `kxed_<域>_<主语>[_<事件>]_<单位>` 统一：结局计数器原来同时有 `_reject_total` 与 `_rejected_total`、`_failure_total` 与 `_failures_total`、`_failed_total` 几种写法，在途 gauge 有 `_inflight` 与 `_in_flight` 两种拼法，主语单复数混用，TLS 证书过期时刻没有用 Prometheus 的 `_timestamp_seconds` 后缀，连接写出的两个指标挂在与 HTTP 客户端同名的 `outbound` 域下。标签与告警名同样只保留一种写法：操作名叫 `operation`，结局叫 `outcome`；告警名带上表达式所用指标的域，`increase(..) > 0` 的一次性事件用过去分词。指标的取值、标签取值与告警表达式的判据都不变，只有名字变化。`kxed_authz_*` 与 `kxed_placement_*`、`kxed_fabric_placement_*` 不在此列。

| 改动 | 迁移 |
|---|---|
| 下面第一个代码块列出的 46 个指标改名 | Prometheus 规则、recording rule、Grafana 看板与读 `/metrics` 的脚本按新名字改；Prometheus 里旧名字的历史序列不会改名，跨发布查询时用 `or` 同时查新旧两个名字，或接受断点；其中一部分指标与告警后来再次改名，见 [observability-vocabulary](#observability-vocabulary) |
| 标签改名：`kxed_livecell_forward_total`、`kxed_livecell_forward_seconds_total`、`kxed_livecell_forward_owner_total`、`kxed_livecell_forward_owner_seconds_total`、`kxed_session_record_reject_total` 与 `kxed_session_backend_error_total` 的操作标签改为 `operation`；`kxed_livecell_locate_total` 与 `kxed_tls_reload_total` 的结局标签改为 `outcome`；`kxed_build_info` 的 panic 策略标签改为 `panic_strategy`，取值仍是 `abort` 或 `unwind`，就绪日志 `kxed ready` 的同名字段一起改 | 规则里的 `by (..)`、`without (..)`、标签匹配与看板图例按新标签名写 |
| session backend 失败日志 `session backend call failed` 的操作字段改为 `operation` | 按字段过滤日志的规则改名 |
| 告警改名：`KxedLiveNodesDeclined` -> `KxedFabricLiveNodesDeclined`，`KxedMeshSessionMismatch` -> `KxedFabricSessionMismatch`，`KxedCronPlansRetiredAtStart` -> `KxedTaskCronReconcileRetired`，`KxedSseEventsDropped` -> `KxedHttpSseDropped`，`KxedGrpcStreamsCancelledAtDrain` -> `KxedHttpGrpcStreamDrainCancelled`，`KxedRateLimitProcessLocal` -> `KxedSecurityRateLimitProcessLocal`，`KxedFabricInboundDrop` -> `KxedFabricInboundDropped`，`KxedFabricAuthReject` -> `KxedFabricAuthRejected`，`KxedFabricGossipAuthReject` -> `KxedFabricGossipAuthRejected`，`KxedFabricMeshTickStall` -> `KxedFabricMeshTickStalled`，`KxedListenerErrors` -> `KxedListenerFailed` | 换用仓库 `deploy/observability/` 的新规则文件；Alertmanager 路由、inhibit 规则、silence 与值班手册里按告警名匹配的地方改名 |

```text
kxed_livecell_command_busy_rejected_total     -> kxed_livecell_command_busy_reject_total
kxed_livecell_forward_inflight_rejected_total -> kxed_livecell_forward_in_flight_reject_total
kxed_livecell_forward_rate_rejected_total     -> kxed_livecell_forward_rate_reject_total
kxed_livecell_mount_capacity_rejected_total   -> kxed_livecell_mount_capacity_reject_total
kxed_livecell_stream_rejected_total           -> kxed_livecell_stream_reject_total
kxed_livecell_upload_budget_rejected_total    -> kxed_livecell_upload_budget_reject_total
kxed_task_control_rejected_total              -> kxed_task_control_reject_total
kxed_error_report_dropped_total               -> kxed_error_report_drop_total
kxed_http_sse_dropped_total                   -> kxed_http_sse_drop_total
kxed_livecell_push_dropped_total              -> kxed_livecell_push_drop_total
kxed_livecell_relay_asset_dropped_total       -> kxed_livecell_relay_asset_drop_total
kxed_resident_mailbox_dropped_total           -> kxed_resident_mailbox_drop_total
kxed_resident_notify_dropped_total            -> kxed_resident_notify_drop_total
kxed_log_dropped_lines_total                  -> kxed_log_line_drop_total
kxed_task_storage_errors_total                -> kxed_task_storage_error_total
kxed_session_backend_errors_total             -> kxed_session_backend_error_total
kxed_auth_renew_failures_total                -> kxed_auth_renew_failure_total
kxed_notify_relay_round_failures_total        -> kxed_notify_relay_round_failure_total
kxed_search_sync_relay_round_failures_total   -> kxed_search_sync_relay_round_failure_total
kxed_search_sync_status_failures_total        -> kxed_search_sync_status_failure_total
kxed_session_sweep_failures_total             -> kxed_session_sweep_failure_total
kxed_tls_handshake_failures_total             -> kxed_tls_handshake_failure_total
kxed_fabric_accept_handshake_failed_total     -> kxed_fabric_accept_handshake_failure_total
kxed_fabric_dial_failed_total                 -> kxed_fabric_dial_failure_total
kxed_fabric_seed_resolve_failed_total         -> kxed_fabric_seed_resolve_failure_total
kxed_auth_store_timeouts_total                -> kxed_auth_store_timeout_total
kxed_event_handler_inflight                   -> kxed_event_handler_in_flight
kxed_event_inflight_bytes                     -> kxed_event_in_flight_bytes
kxed_fabric_ack_inflight                      -> kxed_fabric_ack_in_flight
kxed_fabric_ask_inflight                      -> kxed_fabric_ask_in_flight
kxed_fabric_remote_ask_inflight               -> kxed_fabric_remote_ask_in_flight
kxed_livecell_upload_inflight_bytes           -> kxed_livecell_upload_in_flight_bytes
kxed_resident_activate_inflight               -> kxed_resident_activate_in_flight
kxed_resident_deactivate_inflight             -> kxed_resident_deactivate_in_flight
kxed_resident_handle_inflight                 -> kxed_resident_handle_in_flight
kxed_resident_tick_inflight                   -> kxed_resident_tick_in_flight
kxed_http_requests_in_flight                  -> kxed_http_request_in_flight
kxed_http_operations_in_flight                -> kxed_http_operation_in_flight
kxed_udp_handlers_in_flight                   -> kxed_udp_handler_in_flight
kxed_http_operations_limit                    -> kxed_http_operation_limit
kxed_http_operations_admission_reject_total   -> kxed_http_operation_admission_reject_total
kxed_resident_instances_limit                 -> kxed_resident_instance_limit
kxed_task_storage_operations_total            -> kxed_task_storage_operation_total
kxed_tls_certificate_not_after_seconds        -> kxed_tls_certificate_expiry_timestamp_seconds
kxed_outbound_stall_eviction_total            -> kxed_connection_stall_eviction_total
kxed_outbound_write_timeout_total             -> kxed_connection_write_timeout_total
```

```bash
rg -n 'kxed_[a-z_]+_(rejected|dropped|errors|failures|failed|timeouts)_total|kxed_[a-z_]*inflight|kxed_(http_requests|http_operations|udp_handlers)_in_flight|kxed_http_operations_|kxed_resident_instances_limit|kxed_task_storage_operations_total|kxed_tls_certificate_not_after_seconds|kxed_outbound_|kxed_log_dropped_lines_total' -g '*.yaml' -g '*.yml' -g '*.json' -g '*.sh' -g '*.rs'
rg -n '\bop="|\(op\)|\{\{op\}\}|result="|panic="|KxedLiveNodesDeclined|KxedMeshSessionMismatch|KxedCronPlansRetiredAtStart|KxedSseEventsDropped|KxedGrpcStreamsCancelledAtDrain|KxedRateLimitProcessLocal|KxedFabricInboundDrop\b|KxedFabricAuthReject\b|KxedFabricGossipAuthReject\b|KxedFabricMeshTickStall\b|KxedListenerErrors' -g '*.yaml' -g '*.yml' -g '*.json'
```

改前：

```yaml
expr: increase(kxed_fabric_dial_failed_total[5m]) > 0
expr: sum without (op) (rate(kxed_session_backend_errors_total[5m])) > 0
- matchers: [alertname="KxedLiveNodesDeclined"]
```

改后：

```yaml
expr: increase(kxed_fabric_dial_failure_total[5m]) > 0
expr: sum without (operation) (rate(kxed_session_backend_error_total[5m])) > 0
- matchers: [alertname="KxedFabricLiveNodesDeclined"]
```

## host-variable-names

引入提交：`f0482c3f`（2026-10-16）

`deploy/compose` 的 `n1`、`nginx`、`caddy` 从 host 变量 `KXED_APP_KEY`、`KXED_AUTH_JWT_SECRET` 注入容器里的 `KXED__APP__KEY`、`KXED__AUTH__JWT__SECRET`，同一项配置在 host 与容器里是两个名字，只差一个下划线的写法被配置加载器静默忽略。benchmark 的变量也没有统一前缀：性能面 worker 用 `KXED_SURFACE_*`，同一工具的其他变量是 `KXED_SURFACES_*`；Task 与 Event 基准把领域写在 `BENCH` 前面，与 `KXED_BENCH_LAUNCHER` 等变量的顺序相反；S23 的 Meilisearch 变量写成缩写 `MEILI`。这些变量只出现在参考部署与仓库自己的基准里，应用代码不受影响。下表的 `KXED_SURFACES_*` 后来改为 `KXED_BENCH_SURFACES_*`，见 [bench-variable-names](#bench-variable-names)。

| 改动 | 迁移 |
|---|---|
| compose 的 host 变量 `KXED_APP_KEY`、`KXED_AUTH_JWT_SECRET` 改为与配置键对应的 `KXED__APP__KEY`、`KXED__AUTH__JWT__SECRET`，`deploy/compose/smoke.sh` 同步 | 启动 `n1`、`nginx`、`caddy` 前按新名字 `export`；`split` 与 `full-stack` 读 secret 文件，不受影响 |
| `KXED_SURFACE_JOB`、`KXED_SURFACE_SOAK`、`KXED_SURFACE_COST_SERVE` 改为 `KXED_SURFACES_JOB`、`KXED_SURFACES_SOAK`、`KXED_SURFACES_COST_SERVE` | 这三个变量由 `kxed-surfaces` 写给自己的 worker，手工复现 worker 时按新名字设置 |
| `KXED_TASK_BENCH_*` 改为 `KXED_BENCH_TASK_*`（`DATABASE_URL`、`SUSTAINED_MS`、`EMIT`、`NODES`、`REPS`、`POLL_INTERVAL_MS`、`LEDGER` 与 worker 内部变量），`KXED_EVENT_BENCH_*` 改为 `KXED_BENCH_EVENT_*`（`NODES`、`REPS`、`PAYLOADS` 与 worker 内部变量） | 基准脚本、AWS 分发脚本与 `cargo xtask reliability --only task-partition` 的数据源按新名字设置；`cargo xtask services env --bench` 已输出新名字 |
| `KXED_SURFACES_SEARCH_MEILI_URL`、`KXED_SURFACES_SEARCH_MEILI_KEY` 改为 `KXED_SURFACES_SEARCH_MEILISEARCH_URL`、`KXED_SURFACES_SEARCH_MEILISEARCH_KEY`，与 `KXED_TEST_SEARCH_MEILISEARCH_URL` 一致 | 同上 |

```bash
rg -n 'KXED_APP_KEY|KXED_AUTH_JWT_SECRET|KXED_SURFACE_(JOB|SOAK|COST_SERVE)|KXED_(TASK|EVENT)_BENCH_|KXED_SURFACES_SEARCH_MEILI_' -g '*.sh' -g '*.yaml' -g '*.env' -g '*.md' -g '*.rs'
```

改前：

```bash
export KXED_APP_KEY="$(openssl rand 64 | base64 | tr -d '\n')"
KXED_TASK_BENCH_DATABASE_URL=postgres://kxed@127.0.0.1/kxed_bench ./target/release/kxed-task-orchestrator
```

改后：

```bash
export KXED__APP__KEY="$(openssl rand 64 | base64 | tr -d '\n')"
KXED_BENCH_TASK_DATABASE_URL=postgres://kxed@127.0.0.1/kxed_bench ./target/release/kxed-task-orchestrator
```

## mailer-token-issue

引入提交：`f0482c3f`（2026-10-16）

mailer 示例签发演示 token 的命令只有一段 `token`，没有动作；应用命令的路径是「域、动作」，单段只留给框架内建命令。命令改为 `token issue`，参数不变。

```bash
rg -n 'kxed-example-mailer( --)? token [^i]|"token", "[0-9]' -g '*.md' -g '*.sh' -g '*.rs'
```

改前：

```bash
cargo run --quiet --locked -p kxed-example-mailer -- token 1 ada@example.com
```

改后：

```bash
cargo run --quiet --locked -p kxed-example-mailer -- token issue 1 ada@example.com
```

## command-registration-name

引入提交：`f0482c3f`（2026-10-16）

命令的静态登记 `kxed_core::command::CommandDecl` 用了缩写 `Decl`，同类登记项在 Task 与 Resident 里叫 `TaskRegistration`、`ResidentRegistration`。类型改名 `CommandRegistration`，列出全部登记的函数 `command_decls()` 改名 `command_registrations()`，字段与行为不变。`#[derive(Command)]` 的命令不用改；手写登记或在测试里按路径查登记的代码改名。

```bash
rg -n '\bCommandDecl\b|\bcommand_decls\b' -g '*.rs'
```

改前：

```rust
use kxed_core::command::{command_decls, CommandDecl};
```

改后：

```rust
use kxed_core::command::{command_registrations, CommandRegistration};
```

## error-code-domains

引入提交：`98c78fa7`（2026-10-16）

错误码按 [NAMING 第 6 节](NAMING.md#6-错误码)改为「域前缀加末尾情形词」：前缀说明错误来自哪一层，末尾说明是哪一类失败。原来有的码没有域前缀（`conflicting_credentials`、`policy_missing`），有的只写了名词（`task_codec`、`database_duplicate`），同一种无法解释的请求路径在认证层和授权层还是两个码。HTTP 状态、`FailureClass` 与响应文案不变；`docs-check` 按域词与情形词表检查生产代码里的全部码。

| 改动 | 迁移 |
|---|---|
| 认证与授权：认证层的 `ambiguous_request_path` 并入授权层的 `invalid_request_path`，两层同码；`conflicting_credentials` 改 `auth_credentials_conflict`，`reauthentication_required` 改 `auth_password_confirmation_required`，`password_confirmation_unbound` 改 `auth_password_confirmation_unsupported`，`policy_missing` 改 `policy_not_registered`，`webhook_secret_invalid` 改 `webhook_invalid_secret` | 按 code 分支的客户端改字面量；原来分别处理两个路径码的分支合成一支 |
| HTTP 与数据库：`request_body_budget_exhausted` 改 `http_request_body_budget_exhausted`；`database_duplicate` 改 `database_unique_violation`，`database_foreign_key` 改 `database_foreign_key_violation`；SeaORM 的 `stale_record` 改 `database_version_conflict`，常量 `lock_version::STALE_RECORD` 改 `VERSION_CONFLICT`，`database_connection_unknown` 改 `database_connection_missing`，常量 `DATABASE_CONNECTION_UNKNOWN` 改 `DATABASE_CONNECTION_MISSING` | 同上；用常量比较的代码改 `use` |
| Task：`task_codec` 改 `task_codec_failed`，`task_forbidden_origin` 改 `task_origin_forbidden`，`task_storage_overloaded` 改 `task_storage_busy`，`task_results_full` 改 `task_result_capacity_exceeded`，`task_process_local` 改 `task_shared_storage_required`，`task_map_duplicate_key` 改 `task_map_key_conflict`，`task_map_sealed` 改 `task_map_seal_conflict`，`task_map_not_sealed` 改 `task_map_seal_required`，`task_transaction_wrong_database` 改 `task_transaction_database_mismatch`；账户表的 `account_transaction_wrong_database` 改 `account_transaction_database_mismatch` | 按 code 筛选死信与告警的脚本改字面量 |
| Resident、Event 与其他域：`resident_codec` 改 `resident_codec_failed`，`resident_activate` 改 `resident_activate_failed`，`event_committed_not_accepted` 改 `event_committed_not_executed`，`cache_not_a_counter` 改 `cache_type_mismatch`，`http_client_private_target` 与 `http_client_private_upstream` 改 `http_client_private_target_denied` 与 `http_client_private_upstream_denied`，`http_client_stray_request` 改 `http_client_fake_route_not_found`，`totp_already_enabled` 与 `totp_not_enabled` 改 `totp_enabled_conflict` 与 `totp_disabled_conflict` | 同上 |
| 两步验证的运行期文本统一写 two-factor：warn `second-factor failures reached the limit` 改为 `two-factor failures reached the limit`，`second-factor failure count was not cleared` 改为 `two-factor failure count was not cleared`，401 文案 `invalid second factor` 改为 `invalid two-factor code`；`kxed_auth_login_limit_saturation_total` 的 HELP、`auth totp reset`、`fly totp reset` 与 `fly user delete` 的帮助随之改 | 按日志文本建的告警与查询改关键字，见下面的搜索式 |

`busy`、`source_busy` 与 `maintenance` 是不属于某一个域的接入与维护结论，登记在 HTTP 通用白名单里不改；Livecell 回执里的 `page_gone`、`revision_conflict` 与 `finalization_error` 是浏览器 runtime 按字面量分支的 wire 合同，不在本节改名。

```bash
rg -n '\b(ambiguous_request_path|conflicting_credentials|reauthentication_required|password_confirmation_unbound|policy_missing|webhook_secret_invalid|request_body_budget_exhausted|database_duplicate|database_foreign_key|stale_record|STALE_RECORD|database_connection_unknown|DATABASE_CONNECTION_UNKNOWN|task_codec|task_forbidden_origin|task_storage_overloaded|task_results_full|task_process_local|task_map_duplicate_key|task_map_sealed|task_map_not_sealed|task_transaction_wrong_database|account_transaction_wrong_database|resident_codec|resident_activate|event_committed_not_accepted|cache_not_a_counter|http_client_private_target|http_client_private_upstream|http_client_stray_request|totp_already_enabled|totp_not_enabled)\b|second-factor|invalid second factor' -g '*.rs' -g '*.ts' -g '*.js' -g '*.yaml' -g '*.sh'
```

改前：

```rust
use kxed::lock_version::STALE_RECORD;

if error.code() == Some(STALE_RECORD) || error.code() == Some("policy_missing") {
    return reload();
}
```

改后：

```rust
use kxed::lock_version::VERSION_CONFLICT;

if error.code() == Some(VERSION_CONFLICT) || error.code() == Some("policy_not_registered") {
    return reload();
}
```

## observability-vocabulary

引入提交：`7952a1d6`（2026-10-16）、`130df272`（2026-10-21）、`62abbc38`（2026-10-21）

[observability-names](#observability-names) 之后仍有一批指标的结局写成过去分词（`_evicted_total`、`_retried_total`、`_started_total`），与 `_evict_total` 一类的原形并存；标签名有词表外的 `status`、`stage`、`cause`、`dest`、`plugin`、`listener`、`lifecycle`、`path`、`ring`、`kind`；告警名的结尾不在状态词表里（`KxedBuildSkew`、`KxedRuntimePanic`）。现在三者都按 [命名规范第 7 节](NAMING.md#7-指标告警日志与-span) 的词表书写，`docs-check` 拦截词表外的结尾。指标取值、标签取值与告警判据都不变，只有名字变化。

| 改动 | 迁移 |
|---|---|
| 下面第一个代码块列出的 34 个指标改名 | Prometheus 规则、recording rule、Grafana 看板与读 `/metrics` 的脚本按新名字改；旧名字的历史序列不会改名，跨发布查询时用 `or` 同时查新旧两个名字 |
| 第二个代码块列出的标签改名，取值不变 | 规则里的 `by (..)`、`without (..)`、标签匹配、`$labels.<名>` 与看板图例按新标签名写 |
| 日志字段随标签改名：`authentication unavailable` 的 `cause` 改为 `reason`，Task panic 的 ERROR 日志 `stage` 改为 `phase` | 按字段过滤日志的规则改名 |
| 第三个代码块列出的 21 条告警改名，`KxedSearchSyncStatusStale` 也在其中 | 换用仓库 `deploy/observability/` 的新规则文件；Alertmanager 路由、inhibit 规则、silence 与值班手册里按告警名匹配的地方改名 |
| `AuthMetrics::login_limit_saturated()`、`AuthMetrics::two_factor_limit_saturated()` 与 `AuthMetrics::store_pool_exhausted()` 改名 `login_limit_saturation_total()`、`two_factor_limit_saturation_total()` 与 `store_pool_exhaustion_total()` | 读这三个计数的测试与自检代码按新方法名改 |
| `SecurityMetrics::forwarded_headers_ignored()` 改名 `forwarded_header_ignore_total()`；`SessionMetrics` 与 `MemorySessionStore` 的 `evicted()`、`anonymous_evicted()` 改名 `evict_total()`、`anonymous_evict_total()` | 读这些计数的测试与自检代码按新方法名改 |

```text
kxed_auth_login_limit_saturated_total          -> kxed_auth_login_limit_saturation_total
kxed_fly_login_limit_saturated_total           -> kxed_fly_login_limit_saturation_total
kxed_auth_store_pool_exhausted_total           -> kxed_auth_store_pool_exhaustion_total
kxed_database_pool_exhausted_total             -> kxed_database_pool_exhaustion_total
kxed_database_release_closed_total             -> kxed_database_release_close_total
kxed_event_durable_skipped_total               -> kxed_event_durable_skip_total
kxed_fabric_ask_cancel_sent_total              -> kxed_fabric_ask_cancel_send_total
kxed_fabric_ask_cancel_received_total          -> kxed_fabric_ask_cancel_receive_total
kxed_fabric_ask_cancel_tombstone_evicted_total -> kxed_fabric_ask_cancel_tombstone_evict_total
kxed_fabric_gossip_accepted_total              -> kxed_fabric_gossip_accept_total
kxed_fabric_psk_accepted_total                 -> kxed_fabric_psk_accept_total
kxed_fabric_session_closed_total               -> kxed_fabric_session_close_total
kxed_fabric_silent_session_reaped_total        -> kxed_fabric_silent_session_reap_total
kxed_fabric_user_convergence_suppressed_total  -> kxed_fabric_user_convergence_suppression_total
kxed_http_linger_skipped_total                 -> kxed_http_linger_skip_total
kxed_http_requests_abandoned_total             -> kxed_http_request_abandon_total
kxed_livecell_session_push_lagged_total        -> kxed_livecell_session_push_lag_total
kxed_placement_lease_expired_total             -> kxed_placement_lease_expire_total
kxed_placement_left_at_evicted_total           -> kxed_placement_left_at_evict_total
kxed_resident_call_abandoned_total             -> kxed_resident_call_abandon_total
kxed_resident_call_retried_total               -> kxed_resident_call_retry_total
kxed_resident_deactivate_forced_total          -> kxed_resident_deactivate_force_total
kxed_resident_notify_forwarded_total           -> kxed_resident_notify_forward_total
kxed_resident_superseded_total                 -> kxed_resident_supersede_total
kxed_search_sync_rebuilds_abandoned_total      -> kxed_search_sync_rebuild_abandon_total
kxed_security_forwarded_header_ignored_total   -> kxed_security_forwarded_header_ignore_total
kxed_session_anonymous_evicted_total           -> kxed_session_anonymous_evict_total
kxed_session_evicted_total                     -> kxed_session_evict_total
kxed_task_cron_reconcile_retired_total         -> kxed_task_cron_reconcile_retire_total
kxed_task_cron_tombstone_evicted_total         -> kxed_task_cron_tombstone_evict_total
kxed_task_settlement_ignored_total             -> kxed_task_settlement_ignore_total
kxed_task_started_total                        -> kxed_task_start_total
kxed_connection_stall_eviction_total           -> kxed_connection_stall_evict_total
kxed_task_unexplained_total                    -> kxed_task_unexplained_records_total
```

```text
kxed_task_terminal_total{status}                  -> {state}
kxed_task_duration_seconds{status}                -> {state}
kxed_task_panic_total{stage}                      -> {phase}
kxed_fabric_tell_ok_total{dest}                   -> {target}
kxed_fabric_tell_busy_total{dest}                 -> {target}
kxed_auth_unavailable_total{cause}                -> {reason}
kxed_auth_store_timeout_total{path}               -> {source}
kxed_plugin_ready{plugin}                         -> {name}
kxed_plugin_failure_total{plugin}                 -> {name}
kxed_tls_handshake_failure_total{listener}        -> {protocol}
kxed_connection_write_timeout_total{lifecycle}    -> {phase}
kxed_presence_peer_decode_reject_total{kind}      -> {operation}
kxed_livecell_replay_bytes{ring}                  -> {name}
kxed_database_query_duration_seconds{kind}        -> {operation}
```

```text
KxedTaskStorageSlow             -> KxedTaskStorageLatencyHigh
KxedFabricUserConvergenceFanout -> KxedFabricUserConvergenceFanoutRatioHigh
KxedRuntimePanic                -> KxedRuntimePanicked
KxedLivecellForwardFailureHigh  -> KxedLivecellForwardFailing
KxedFabricForeignSettle         -> KxedFabricForeignSettled
KxedPlacementSilentPeers        -> KxedPlacementPeerSilent
KxedPlacementFenceSkew          -> KxedPlacementFenceSkewed
KxedPlacementClaimBackpressure  -> KxedPlacementClaimBackpressureRatioHigh
KxedHttpRequestsAbandoned       -> KxedHttpRequestAbandonRatioHigh
KxedFabricHelloVersionMismatch  -> KxedFabricHelloVersionMismatched
KxedBuildSkew                   -> KxedBuildRevisionMismatch
KxedTaskResultUnreadable        -> KxedTaskUnexplainedSettled
KxedTaskForeignEnvelopeFormat   -> KxedTaskForeignFormatReleased
KxedTaskStorageClockJump        -> KxedTaskStorageClockJumped
KxedAdmissionSaturated          -> KxedHttpAdmissionSaturated
KxedDatabasePoolExhausted       -> KxedDatabasePoolSaturated
KxedDatabaseSlowQueries         -> KxedDatabaseQueryLatencyHigh
KxedLivecellRejecting           -> KxedLivecellAdmissionSaturated
KxedTaskUnregisteredNameRecords -> KxedTaskUnregisteredNameStuck
KxedHttpSseDropped              -> KxedHttpSseDropSustained
KxedSearchSyncStatusStale       -> KxedSearchSyncStatusStalled
```

```bash
rg -n 'kxed_[a-z_]+_(saturated|exhausted|closed|skipped|sent|received|evicted|accepted|reaped|suppressed|abandoned|lagged|expired|retried|forced|forwarded|superseded|retired|ignored|started|eviction|unexplained)_total' -g '*.yaml' -g '*.yml' -g '*.json' -g '*.sh' -g '*.rs'
rg -n '\b(status|stage|cause|dest|plugin|listener|lifecycle|path|ring|kind)="|\((stage|cause|dest|plugin|listener|lifecycle|ring)\)|\$labels\.(plugin|kind)' -g '*.yaml' -g '*.yml' -g '*.json'
rg -n 'KxedTaskStorageSlow|KxedFabricUserConvergenceFanout\b|KxedRuntimePanic\b|KxedLivecellForwardFailureHigh|KxedFabricForeignSettle\b|KxedPlacementSilentPeers|KxedPlacementFenceSkew\b|KxedPlacementClaimBackpressure\b|KxedHttpRequestsAbandoned|KxedFabricHelloVersionMismatch\b|KxedBuildSkew|KxedTaskResultUnreadable|KxedTaskForeignEnvelopeFormat|KxedTaskStorageClockJump\b|\bKxedAdmissionSaturated|KxedDatabasePoolExhausted|KxedDatabaseSlowQueries|KxedLivecellRejecting|KxedTaskUnregisteredNameRecords|KxedHttpSseDropped|KxedSearchSyncStatusStale\b' -g '*.yaml' -g '*.yml' -g '*.json'
```

改前：

```yaml
expr: increase(kxed_task_terminal_total{status="dead"}[10m]) > 0
expr: sum by (dest) (rate(kxed_fabric_tell_busy_total[5m]))
- matchers: [alertname="KxedBuildSkew"]
```

改后：

```yaml
expr: increase(kxed_task_terminal_total{state="dead"}[10m]) > 0
expr: sum by (target) (rate(kxed_fabric_tell_busy_total[5m]))
- matchers: [alertname="KxedBuildRevisionMismatch"]
```

## prelude-source-prefix

引入提交：`bdcef4ac`（2026-10-16）

prelude 同时引入了 `ClientIp` 与 `source_prefix`，按来源组限流 key 有 `client.bucket()` 与 `source_prefix(ip)` 两种写法，结果相同。`source_prefix` 移出 `kxed::prelude`，handler 只用 `ClientIp::bucket()`；函数本身留在 `kxed::http::source_prefix`，只有 `IpAddr` 的代码写全路径。

```bash
rg -nw 'source_prefix' -g '*.rs'
```

改前：

```rust
use kxed::prelude::*;

async fn sign_in(ClientIp(ip): ClientIp) -> String {
    source_prefix(ip).to_string()
}
```

改后：

```rust
use kxed::prelude::*;

async fn sign_in(client: ClientIp) -> String {
    client.bucket().to_string()
}
```

## metrics-snapshot-names

引入提交：`2d4c4199`（2026-10-16）

类型化指标快照的取值方法有三种写法：Resident 是 `metrics_snapshot()`，Livecell 是 `LivecellRuntime::stats()`，Event 是 `EventService::metrics()`。快照与限额的公开字段写 `inflight`，对应的指标、配置键与 `ForwardConfig` 字段写 `in_flight`。取值方法统一为 `metrics_snapshot()`（placement 仍是 `placement_metrics_snapshot()`），字段统一写 `in_flight`，取值与语义不变。

| 改动 | 迁移 |
|---|---|
| `LivecellRuntime::stats()`、`EventService::metrics()` 改名 `metrics_snapshot()` | 测试与宿主采集代码改方法名 |
| `ResidentMetricsSnapshot` 的 `tick_inflight`、`activate_inflight`、`handle_call_inflight`、`handle_notify_inflight`、`deactivate_inflight` 改名 `tick_in_flight`、`activate_in_flight`、`handle_call_in_flight`、`handle_notify_in_flight`、`deactivate_in_flight` | 改字段名 |
| `EventMetricsSnapshot` 的 `inflight_bytes`、`handler_inflight` 改名 `in_flight_bytes`、`handler_in_flight` | 改字段名 |
| `LivecellMetricsSnapshot::upload_inflight_bytes` 改名 `upload_in_flight_bytes` | 改字段名 |
| `LivecellLimits` 的 `max_inflight_upload_bytes`、`max_inflight_uploads` 改名 `max_in_flight_upload_bytes`、`max_in_flight_uploads`，越界时的 build 报错随之改写 | 构造 `LivecellLimits` 的结构体字面量改字段名 |

```bash
rg -n '\.stats\(\)|\.metrics\(\)|\binflight_bytes\b|[a-z]_inflight\b|max_inflight_upload' -g '*.rs'
```

改前：

```rust
let busy = runtime.stats().command_busy_rejected;
let limits = LivecellLimits { max_inflight_uploads: 64, ..LivecellLimits::default() };
```

改后：

```rust
let busy = runtime.metrics_snapshot().command_busy_reject_total;
let limits = LivecellLimits { max_in_flight_uploads: 64, ..LivecellLimits::default() };
```

## task-registration-names

引入提交：`2d4c4199`（2026-10-16）

`#[task]` 的处置属性键叫 `exclusive_mode`，它设置的类型、常量与方法已经叫 `ExclusivePolicy`、`TaskSpec::EXCLUSIVE_POLICY` 与 `Exclusive::policy`。`kxed-task` 的 `TaskRegistrationError` 是 `TaskRegister` 函数往 service 里登记单个类型时的失败，与登记项 `TaskRegistration` 无关，和校验全部登记项的 `TaskRegistryError` 只差一个词。跨进程控制面的 `TaskControlOp` 用了缩写。三处按作用对象改名，变体与行为不变；存储列 `exclusive_mode` 不变。

| 改动 | 迁移 |
|---|---|
| `#[task(exclusive_mode = "skip")]` 改为 `#[task(exclusive_policy = "skip")]`，旧键编译失败，报错列出可用参数 | 改属性键 |
| `kxed_task::TaskRegistrationError` 改名 `TaskRegisterError` | 直接依赖 `kxed-task` 的自定义 assembly 改类型名 |
| `kxed_task::TaskControlOp` 改名 `TaskControlOperation` | 实现 `TaskControlAdapter` 的宿主改类型名 |
| Task 与 Resident 的 `declaration` 模块改名 `registration`，命令登记的 `decl` 模块改名 `registration` | 类型仍从 crate 根导出，`use` 不用改 |

```bash
rg -n 'exclusive_mode\s*=|\bTaskRegistrationError\b|\bTaskControlOp\b' -g '*.rs'
```

改前：

```rust
#[task(exclusive = "account:{account_id}", exclusive_mode = "skip")]
```

改后：

```rust
#[task(exclusive = "account:{account_id}", exclusive_policy = "skip")]
```

## fly-admin-ref

引入提交：`2d4c4199`（2026-10-16）

Fly 里有两个 `admin()`：`FlyAccounts::admin()` 返回 `Result<FlyAdmin, AppErr>`，账户 service 契约的 `AccountService::admin()` 返回 `Option<AccountAdminRef>`，[fly-admin](#fly-admin) 当初为这个冲突删过一次同名方法。契约一侧改名 `admin_ref()`，与返回类型对应，`SharedAccountService::admin()` 同步改名；handler 与命令里的 `ctx.fly_accounts()?.admin()?` 不变。`FlyAdmin::set_password` 的密码参数由 `&str` 改为 `SecretString`，与 auth 账户表的 `set_password` 同型。

| 改动 | 迁移 |
|---|---|
| `AccountService::admin()` 改名 `admin_ref()` | 自己实现 `AccountService` 的类型改方法名，旧名按「不是 trait 成员」编译失败；直接持有 service 的调用方写 `FlyAdmin::from(service.admin_ref().ok_or(..)?)` |
| `SharedAccountService::admin()` 改名 `admin_ref()` | 改方法名 |
| `FlyAdmin::set_password(user, &str)` 改收 `SecretString` | 传 `prompt_password` 返回的 `SecretString`，或 `SecretString::from(text)` |

```bash
rg -n 'fn admin\(&self\)|\.admin\(\)\.(ok_or|map|expect|unwrap)|set_password\(' -g '*.rs'
```

改前：

```rust
fn admin(&self) -> Option<AccountAdminRef<'_>> {
    Some(AccountAdminRef::new(self))
}
admin.set_password(user, password.expose_secret()).await?;
```

改后：

```rust
fn admin_ref(&self) -> Option<AccountAdminRef<'_>> {
    Some(AccountAdminRef::new(self))
}
admin.set_password(user, password).await?;
```

## search-engine-names

引入提交：`2d4c4199`（2026-10-16）

search plugin 的公开类型与能力方法带缩写（`EngineCaps`、`IndexOp`、`OpOutcome`、`caps()`），按 `search.engine` 选出的引擎枚举叫 `SearchBackend`，与配置枚举 `SearchEngineKind`、trait `SearchEngine` 用了两个域词。改名后只用 engine 一个词，字段、变体与行为不变。

| 改动 | 迁移 |
|---|---|
| `EngineCaps` 改名 `EngineCapabilities`，`Engine::caps()` 与 `Search::caps()` 改名 `capabilities()` | 自己实现 `Engine` 的类型改方法名与返回类型名 |
| `IndexOp`、`OpOutcome` 改名 `IndexOperation`、`OperationOutcome` | 自己实现 `IndexWriter` 的类型改类型名 |
| `SearchBackend` 改名 `ConfiguredSearchEngine`，`Search` 的缺省类型参数随之改名 | 写出 `Search<SearchBackend>` 的地方改名 |

```bash
rg -n '\bEngineCaps\b|\bIndexOp\b|\bOpOutcome\b|\bSearchBackend\b|\bcaps\(' -g '*.rs'
```

改前：

```rust
use kxed::plugins::search::{EngineCaps, IndexOp, OpOutcome, SearchBackend};
let raw_sql = search.caps().raw_sql;
```

改后：

```rust
use kxed::plugins::search::{ConfiguredSearchEngine, EngineCapabilities, IndexOperation, OperationOutcome};
let raw_sql = search.capabilities().raw_sql;
```

## predicate-names

引入提交：`2d4c4199`（2026-10-16）

两个返回 `bool` 的公开方法没有谓词前缀：`ResidentRef::owned_locally()` 与 SeaORM 回滚错误的 `RollbackError::missing_down()`。改名 `is_owned_locally()` 与 `is_missing_down()`，返回值不变；前者现名见 [online-local-shared-names](#online-local-shared-names)。

```bash
rg -n '\.owned_locally\(|\.missing_down\(' -g '*.rs'
```

改前：

```rust
let mine = reference.owned_locally()?;
let unsupported = failure.missing_down();
```

改后：

```rust
let mine = reference.is_owned_local()?;
let unsupported = failure.is_missing_down();
```

## h2-send-buffer-bytes

引入提交：`2d4c4199`（2026-10-16）

配置键 `server.http.h2.max_send_buf_size` 照抄 hyper builder 的参数名，带缩写 `buf`，值又是字节数；它不是 HTTP/2 SETTINGS，不在照抄上游名的范围内。改名 `server.http.h2.max_send_buffer_bytes`，环境变量随之改为 `KXED__SERVER__HTTP__H2__MAX_SEND_BUFFER_BYTES`，取值与范围不变；旧键按未知键启动失败。

```bash
rg -n 'max_send_buf_size|MAX_SEND_BUF_SIZE' -g '*.toml' -g '*.yaml' -g '*.env' -g '*.sh'
```

改前：

```toml
[server.http.h2]
enabled = true
max_send_buf_size = 1048576
```

改后：

```toml
[server.http.h2]
enabled = true
max_send_buffer_bytes = 1048576
```

## username-or-id-command

引入提交：`2d4c4199`（2026-10-16）

`username_or_id_command!` 的花括号字段后要多写一个分号（`struct Name { .. };`），`id` 写死为 `i64`。花括号现在与普通 struct 写法相同，末尾不写分号；主键不是 `i64` 的应用在最前面写 `id: <类型>,`，缺省仍是 `i64`。`struct Name;` 的写法不变。

```bash
rg -n -U 'username_or_id_command!|account_command!' -g '*.rs'
```

改前：

```rust
kxed::username_or_id_command! {
    "Customer id from orders customer list",
    #[command(name = "orders customer update")]
    struct UpdateCustomer {
        #[arg(help = "Queue name")]
        queue: String,
    };
}
```

改后：

```rust
kxed::username_or_id_command! {
    id: uuid::Uuid,
    "Customer id from orders customer list",
    #[command(name = "orders customer update")]
    struct UpdateCustomer {
        #[arg(help = "Queue name")]
        queue: String,
    }
}
```

## k8s-template-labels

引入提交：`8740397f`（2026-10-16）

Kubernetes 通用基座 `deploy/k8s/template` 与 `deploy/k8s/base` 的 `app.kubernetes.io/name` 由示例名 `kxed-example-full-backend` 改为中性名 `kxed-app`，占位 image 由 `kxed-full-backend:local` 改为 `kxed-app:local`。示例 overlay 经 `deploy/k8s/full-backend` component 的 `labels` 与 `images` 换回示例名，渲染结果的选择器与 image 不变。引用基座的自有应用 overlay 里 `images` 的 `name` 要改成 `kxed-app`，否则 image 不会被替换、Pod 拉不到 `kxed-app:local`；按 `app.kubernetes.io/name=kxed-example-full-backend` 选 Pod 的脚本、告警与 NetworkPolicy 改按应用自己的标签。

```bash
rg -n 'kxed-example-full-backend|name: kxed-full-backend|set image kxed-full-backend' -g '*.yaml' -g '*.sh' -g '*.md'
```

改前：

```yaml
images:
  - name: kxed-full-backend
    newName: registry.example.com/my-app
```

改后：

```yaml
labels:
  - pairs:
      app.kubernetes.io/name: my-app
    includeSelectors: true
images:
  - name: kxed-app
    newName: registry.example.com/my-app
```

## cache-security-storage-features

引入提交：`2e4b7b85`（2026-10-16）

`kxed-plugin-cache` 与 `kxed-plugin-security` 选 Redis 后端的 feature 叫 `redis`，同类的 `kxed-plugin-session`、`kxed-plugin-auth` 与 `kxed-task` 叫 `storage-redis`。两个 feature 改为 `storage-redis`，facade 的 `cache-redis`、`security-redis` 与 `cluster-backends` 不变，只经 facade 使用的应用不用改。

| 改动 | 迁移 |
|---|---|
| `kxed-plugin-cache` 与 `kxed-plugin-security` 的 feature `redis` 改为 `storage-redis` | 直接依赖这两个 crate 时，`features = ["redis"]` 改为 `["storage-redis"]`，`cargo -p kxed-plugin-cache --features redis` 改为 `--features storage-redis` |

```bash
rg -n 'kxed-plugin-(cache|security).*"redis"|kxed-plugin-(cache|security)\??/redis|plugin-(cache|security) --features redis' -g '*.toml' -g '*.sh' -g '*.md'
```

改前：

```toml
kxed-plugin-cache = { git = "https://github.com/StringKe/kxed.git", features = ["redis"] }
```

改后：

```toml
kxed-plugin-cache = { git = "https://github.com/StringKe/kxed.git", features = ["storage-redis"] }
```

## bench-variable-names

引入提交：`2e4b7b85`（2026-10-16）

`benchmark/` 的环境变量有七种前缀：`KXED_SURFACES_*`、`KXED_DISPATCH_*`、`KXED_CAPACITY_*`、`KXED_SATURATE_*`、`KXED_RESIDENT_*`、`KXED_AWS_*` 与不带工具名的 `KXED_N`、`KXED_ANNOUNCE`，同一类 orchestrator 的子进程变量在 Task 与 Event 里已是 `KXED_BENCH_<工具>_*`。全部改为 `KXED_BENCH_<工具或域>_*`，同一个二进制的变量共用一个前缀，`code-shape` 拦截 `benchmark/` 下其他前缀的单下划线变量。本机 Chrome 路径 `KXED_BROWSER_CHROME` 同时给 doctor、gate 与 Livecell 浏览器用例使用，属于宿主专属项，不改。这些变量只出现在仓库自己的基准与 AWS 脚本里，应用代码不受影响。

| 改动 | 迁移 |
|---|---|
| `kxed-fabric-orchestrator` 的 `KXED_N`、`KXED_FABRIC_NODE_BIN` 与 `kxed-fabric-node` 的 `KXED_ANNOUNCE`、`KXED_STATUS`、`KXED_COMMAND` 改为 `KXED_BENCH_FABRIC_N`、`KXED_BENCH_FABRIC_NODE_BIN`、`KXED_BENCH_FABRIC_ANNOUNCE`、`KXED_BENCH_FABRIC_STATUS`、`KXED_BENCH_FABRIC_COMMAND` | 手工运行 orchestrator 时按新名字设置进程数与节点路径 |
| `kxed-resident-orchestrator` 与 `kxed-resident-node` 的 `KXED_RESIDENT_NODE_BIN`、`KXED_RESIDENT_READYZ`、`KXED_RESIDENT_STORE`、`KXED_ACCOUNT_UPSTREAM` 改为 `KXED_BENCH_RESIDENT_*`（`ACCOUNT_UPSTREAM` 改为 `KXED_BENCH_RESIDENT_ACCOUNT_UPSTREAM`） | 同上 |
| `kxed-surfaces` 的 `KXED_SURFACES_*` 改为 `KXED_BENCH_SURFACES_*`，soak 的 `KXED_SOAK_HOSTS`、`KXED_SOAK_SECS`、`KXED_SOAK_WINDOW_SECS` 改为 `KXED_BENCH_SURFACES_SOAK_*` | 数据源变量由 `cargo xtask services env` 按新名字输出，AWS 参考环境的 soak 按新名字传主机数 |
| `kxed-dispatch-orchestrator` 的 `KXED_DISPATCH_*` 改为 `KXED_BENCH_DISPATCH_*`；`kxed-saturate` 的 `KXED_SATURATE_*` 改为 `KXED_BENCH_SATURATE_*` | 同上 |
| `kxed-gates` 的 `KXED_CAPACITY_*`、`KXED_HTTP_CONTROL_*`、`KXED_NETWORK_CONTROL_*` 与 `KXED_CHANNEL_DURATION_MS` 改为 `KXED_BENCH_GATES_CAPACITY_*`、`KXED_BENCH_GATES_HTTP_CONTROL_*`、`KXED_BENCH_GATES_NETWORK_CONTROL_*` 与 `KXED_BENCH_GATES_CHANNEL_CONTROL_DURATION_MS` | 采样运行延长发送阶段时按新名字设置 |
| `benchmark/aws` 脚本的 `KXED_AWS_*` 改为 `KXED_BENCH_AWS_*` | `benchmark/aws/env.sh` 已按新名字读取，本机覆盖值按新名字导出 |

```bash
rg -n '\bKXED_(N|ANNOUNCE|STATUS|COMMAND|FABRIC_NODE_BIN|ACCOUNT_UPSTREAM|CHANNEL_DURATION_MS)\b|\bKXED_(SURFACES|SOAK|DISPATCH|CAPACITY|HTTP_CONTROL|NETWORK_CONTROL|SATURATE|RESIDENT|AWS)_' -g '*.sh' -g '*.md' -g '*.rs'
```

改前：

```bash
KXED_N=10 ./target/release/kxed-fabric-orchestrator
KXED_SOAK_HOSTS=10 benchmark/aws/run.sh multi s21 surfaces soak
```

改后：

```bash
KXED_BENCH_FABRIC_N=10 ./target/release/kxed-fabric-orchestrator
KXED_BENCH_SURFACES_SOAK_HOSTS=10 benchmark/aws/run.sh multi s21 surfaces soak
```

## sdui-size-and-default-color

引入提交：`6162a0ad`（2026-10-16）

SDUI 的尺寸原来只有按钮的 `Size::Small/Medium/Large`，经 `kxed-button-*` class 生效，其他组件各写一套 `data-size` 或尺寸 class，同一行控件高度对不齐。`Size` 改为全部组件共用的四档 `Xs`、`Sm`、`Md`、`Lg`，写成 `data-kxed-size="xs|sm|lg"`，`Md` 不写属性，四档高度见 [SDUI 尺寸体系](SDUI.md#尺寸体系)。`ActionChrome` 的缺省颜色原来是 `Color::Primary`，没写颜色的按钮、动作与链接全是主色，一个按钮区出现多个主按钮；缺省改为 `Color::Default`，主按钮显式写 `primary()`。正文里的 `Link` 仍显示主色文字。

命令在途时 runtime 原来给按钮设原生 `disabled`，按钮立即变灰并丢掉焦点；现在只写 `aria-busy="true"` 与 `aria-disabled="true"`，重复点击由委托层拦下，忙碌外观在 `--kxed-delay-busy`（0.3 秒）之后才出现。

| 改动 | 迁移 |
|---|---|
| `Size::Small`、`Size::Medium`、`Size::Large` 改名 `Size::Sm`、`Size::Md`、`Size::Lg`，新增 `Size::Xs`；`match` 要补 `Xs` 分支 | 改调用处；需要字符串时用 `Size::name()` |
| `Size::class()` 删除，`kxed-button-sm`、`kxed-button-md`、`kxed-button-lg` class 不再有样式 | 自绘按钮改写 `data-kxed-size`：`Size::apply(attributes)`，或在元素 builder 上 `.data(Size::DATA, value)`，`value` 取 `Size::data_value()`；手写 class 字符串里的 `kxed-button-md` 直接删掉 |
| `Button`、`Action`、`Link` 与 `ActionChrome::new` 的缺省颜色改为 `Color::Default` | 要主色的地方加 `.primary()` 或 `.color(Color::Primary)` |
| 忙碌的按钮不再带 `disabled`，改带 `aria-busy="true"` 与 `aria-disabled="true"` | 应用 CSS 里用 `:disabled` 或 `[data-kxed-busy="true"]` 画忙碌态的，改用 `[aria-busy="true"]`，并加 `transition-delay: var(--kxed-delay-busy)` |
| `--kxed-default-hover` 由 gray-0 改为 gray-1（暗色仍是 dark-5） | 覆盖过它的主题不用改 |

```bash
rg -n 'Size::(Small|Medium|Large)\b|\.class\(\)|kxed-button-(sm|md|lg)|Button::make|Action::make|ActionChrome::new|data-kxed-busy|:disabled' -g '*.rs' -g '*.css'
```

改前：

```rust
let save = Button::make("Save").action("save").size(Size::Small);
```

改后：

```rust
let save = Button::make("Save").action("save").size(Size::Sm).primary();
```

## task-postgres-index-key

引入提交：`3a72dc7e`（2026-09-28）、`6d3ac394`（2026-09-29）

PostgreSQL 上新建的 Task 表把 `kxed_task_due` 建成只收录未结束状态的部分索引（`WHERE state < 6`），`kxed_task_records` 与 `kxed_cron_schedules` 的主键改为 `(id, namespace)`，理由见 [Task 存储协议的连接与 schema](../capabilities/task/STORAGE.md#连接与-schema)。已有部署的表保留原索引与主键，启动时不做 DDL；这类表在新 namespace 的统计过期时，领取会在 due 索引与以 namespace 开头的主键之间翻转，MapReduce 与 Normal 吞吐出现高低两档，测量见 [2026-09-29 AWS 记录](verification/2026-09-29-aws-b633-6d3ac394.md)。MySQL、TiDB 与 SQLite 的旧表没有观测到这个双峰，不需要迁移。

在 PostgreSQL 上确认是否是旧表：主键列以 `namespace` 开头，或 `kxed_task_due` 没有 `WHERE` 谓词。

```sql
SELECT indexname, indexdef FROM pg_indexes WHERE tablename IN ('kxed_task_records', 'kxed_cron_schedules') AND indexname IN ('kxed_task_due', 'kxed_task_records_pkey', 'kxed_cron_schedules_pkey');
```

先用新 binary 启动一次，让迁移补齐后加的列（含 `priority`），再在维护窗口依次执行（下面语句里的 `due_unix_millis` 现名 `due_unix_ms`，见 [duration-suffixes](#duration-suffixes)；列已改名的表把它写成 `due_unix_ms`）：

```sql
CREATE INDEX CONCURRENTLY kxed_task_due_pending ON kxed_task_records (namespace, state, priority, due_unix_millis, id) WHERE state < 6;
DROP INDEX CONCURRENTLY kxed_task_due;
ALTER INDEX kxed_task_due_pending RENAME TO kxed_task_due;
CREATE UNIQUE INDEX CONCURRENTLY kxed_task_records_id_key ON kxed_task_records (id, namespace);
ALTER TABLE kxed_task_records DROP CONSTRAINT kxed_task_records_pkey, ADD CONSTRAINT kxed_task_records_pkey PRIMARY KEY USING INDEX kxed_task_records_id_key;
CREATE UNIQUE INDEX CONCURRENTLY kxed_cron_schedules_id_key ON kxed_cron_schedules (id, namespace);
ALTER TABLE kxed_cron_schedules DROP CONSTRAINT kxed_cron_schedules_pkey, ADD CONSTRAINT kxed_cron_schedules_pkey PRIMARY KEY USING INDEX kxed_cron_schedules_id_key;
```

`CONCURRENTLY` 的语句不能放在事务块里，逐条执行。两条 `ALTER TABLE` 各自短暂持有 ACCESS EXCLUSIVE 锁。会话的 `client_connection_check_interval` 非 0 时，执行语句的客户端断开会中止构建，留下 INVALID 索引，删掉后重建即可。

## sdui-component-markup

引入提交：`6162a0ad`（2026-10-16）、`9bde6d58`（2026-10-16）

SDUI 的浮层、表格、分页、字段外壳、主题切换与 Fly 行操作改为同一套组件结构：Drawer 与 Modal 共用一个宽度阶梯，动作组、页头与表格行的「更多」都渲染 `Menu`，表格与列表的翻页都用 `Pagination`，字段尺寸统一写在 `.kxed-field` 外壳上。各组件原来自带的尺寸枚举、class 与主题槽位随之删除，覆盖它们的自定义 CSS 与主题不再生效。尺寸属性 `data-kxed-size` 本身见 [sdui-size-and-default-color](#sdui-size-and-default-color)。

| 改动 | 迁移 |
|---|---|
| `DrawerSize` 删除，Drawer 与新增的 `Modal::size` 都取 `OverlaySize`（`Sm`、`Md`、`Lg`、`Xl`、`Full`） | `DrawerSize::Small`、`Medium`、`Large`、`ExtraLarge` 改为 `OverlaySize::Sm`、`Md`、`Lg`、`Xl`，`Full` 不变 |
| `ActionGroup` 的 dropdown 形态改为渲染 `Menu`（`role="menu"`），`.kxed-action-group-panel` 与 `ElementKind::ACTION_GROUP_PANEL`、`ACTION_GROUP_TRIGGER` 删除 | 对面板的样式改写到 `.kxed-menu-panel`；键盘操作改为菜单的方向键 |
| `Affix` 的容器 class 由 `kxed-affix` 改为 `kxed-affix-container`；输入框前后缀仍是 `kxed-affix` | 吸附容器的自定义 CSS 改选择器 |
| Tooltip 默认开、关延时由 300ms、0ms 改为 100ms、100ms，HoverCard 由 150ms、150ms 改为 100ms、100ms，Tooltip 新增 `close_delay`；缺省延时不再写进 `x-data`，由 runtime 读 `--kxed-delay-hover-open` 与 `--kxed-delay-hover-close` | 依赖旧延时的写 `open_delay`、`close_delay`，或在主题里改这两个 token；断言 `kxedHover({openDelay: 100, closeDelay: 100})` 的测试改认 `kxedHover()` |
| `Pagination::small()` 删除；表格与列表的翻页改为 `Pagination` 结构，条数选项文字改为「N / page」 | 改写 `size(Size::Sm)`；`kxed-table-page-link`、`kxed-table-page-gap`、`kxed-list-page-link`、`kxed-pagination-sm` 的样式改写到 `.kxed-pagination-item` 与 `.kxed-pagination-ellipsis` |
| 主题槽位 `ElementKind::TABLE_PAGE_LINK`、`TABLE_PAGE_GAP`、`TABLE_BADGE`、`INFOLIST_BADGE` 删除，`TextColumn::badge` 与 Infolist 徽章改输出 `.kxed-badge` | 主题覆盖改到 `PAGINATION_ITEM` 与 `.kxed-badge`；`kxed-table-badge`、`kxed-infolist-badge` 的样式改写到 `.kxed-badge` |
| `kxed-infolist-sm`、`kxed-infolist-lg` 删除，带边框 Descriptions 按 `size` 换算成 `data-density`，留白由 16/24、12/24、8/16 改为 16/16、12/8、8/8；`List` 总是写 `data-density`，缺省 `middle` | 按 `[data-density]` 写样式；格子疏密之后改由 `density(TableDensity)` 设定，见 [sdui-size-vocabulary](#sdui-size-vocabulary) |
| Picker 类字段与 `SegmentedControl` 的 `data-kxed-size` 由 `.kxed-picker-root`、`.kxed-segmented` 移到 `.kxed-field` 外壳 | 选择器改为 `.kxed-field[data-kxed-size] .kxed-picker-root` |
| 账户表单的 `kxed-account-field`、`kxed-account-check`、`kxed-account-field-error` class 删除，改用 `.kxed-field` 结构；次要账户按钮不再是描边 | 自定义账户页样式改写到 `.kxed-field` |
| `ThemeSwitch` 由一组 `aria-pressed` 按钮改为 `role="radiogroup"`，每档是包着 radio 的 label | 断言或样式改认 `[role=radio]` 与 `.kxed-segmented-item`；`data-kxed-theme-option` 仍在 label 上 |
| Fly `ResourceAction` 缺省 `Color::Default`；行内动作、删除与「更多」是 compact 高的 ghost 按钮，行内删除确认向行首展开 | 要强调的动作在 `configure` 里显式改色 |
| motion.css 的 `kxed-motion-modal-*`、`kxed-motion-tooltip-*`、`kxed-motion-drawer-*`、`kxed-motion-notification-enter` 与变量 `--kxed-motion-from-x/y/opacity`、`--kxed-motion-origin` 删除；`kxed-motion-fade-enter` 保留，与 `kxed-motion-fade-leave` 成对；token `--kxed-radius-lg`、`--kxed-icon-button-lg`、`--kxed-ease-in-quint` 删除 | 自定义浮层的开合改用 `kxed-motion-zoom-*`、`kxed-motion-slide-*` 或组件自己的 `transition`，窄屏侧栏遮罩这类只需淡入淡出的元素用 `kxed-motion-fade-enter` 与 `kxed-motion-fade-leave`；三个 token 改用相邻档 `--kxed-radius-md` 或 `-xl`、`--kxed-icon-button-md`、`--kxed-ease-in` |

```bash
rg -n 'DrawerSize|Pagination::small|TABLE_PAGE_LINK|TABLE_PAGE_GAP|TABLE_BADGE|INFOLIST_BADGE|ACTION_GROUP_PANEL|ACTION_GROUP_TRIGGER' -g '*.rs'
rg -n 'kxed-action-group-panel|kxed-table-page-(link|gap)|kxed-list-page-link|kxed-pagination-sm|kxed-(table|infolist)-badge|kxed-infolist-(sm|lg)|kxed-account-(field|check)|\.kxed-affix\b|kxed-picker-root\[data-kxed-size|kxed-segmented\[data-kxed-size' -g '*.css'
```

改前：

```rust
let panel = Drawer::make("filters").size(DrawerSize::Large);
let pages = Pagination::make(&self.pager).small();
```

改后：

```rust
let panel = Drawer::make("filters").size(OverlaySize::Lg);
let pages = Pagination::make(&self.pager).size(Size::Sm);
```

## fly-panel-tools-render-ctx

引入提交：`a0082c6e`（2026-10-16）

`Panel::tools` 的闭包原来只收 `&Viewer`，在 render 里调用却拿不到页面语言，顶栏菜单只能写死一种语言的文案；现在收 `(&RenderCtx, &Viewer)`，用 `ctx.render(..)` 渲染 `UserMenu` 这类组件，标签闭包按 page locale 解析。`ResourceError::message_key` 不再是 `const fn`，带目录文案的失败可以来自应用自己的 `Builtin` 目录（`ResourceError::translated`）。资源名翻译经新增的 `ResourceContract::localized_label` 与 `localized_plural_label`，不实现时行为不变。顶栏的现行写法见 [fly-topbar-ctx](#fly-topbar-ctx)。

| 改动 | 迁移 |
|---|---|
| `Panel::tools(impl Fn(&Viewer) -> Html)` 改为 `Panel::tools(impl Fn(&RenderCtx<'_>, &Viewer) -> Html)` | 闭包加第一个参数；里面的组件改用 `ctx.render(component)`，不再调用 `component.render()` |
| `ResourceError::message_key` 不再是 `const fn` | 在 `const` 上下文里调用它的改成普通调用 |

```bash
rg -n '\.tools\(' -g '*.rs'
```

改前：

```rust
let panel = Panel::new("admin", "/t/{tenant}", accounts).tools(|viewer| UserMenu::make(viewer.subject().unwrap_or_default().to_string()).render());
```

改后：

```rust
let panel = Panel::new("admin", "/t/{tenant}", accounts).tools(|ctx, viewer| ctx.render(UserMenu::make(viewer.subject().unwrap_or_default().to_string())));
```

## dead-letter-shapes

引入提交：`033ece11`（2026-10-17）

Task、notify 与 search 各有一个 `DeadLetter` 和 `DeadLetterReplay`，同一含义的字段原来叫法不同：Task 死信的时刻叫 `dead_at`，另两处叫 `failed_at`；Task 重放结果里已重放的部分叫 `requeued`，另两处叫 `replayed`；中途的存储错误在 Task 叫 `interrupted`，另两处叫 `error`；`task dead retry --json` 也没有 notify 与 search 的 retry 都有的 `retried`。现在共有字段同名，对照见 [GLOSSARY 的平行类型](GLOSSARY.md#平行类型)。三张死信表的 SQL 结构不变。

| 改动 | 迁移 |
|---|---|
| `kxed::task::DeadLetter` 的 `dead_at` 改为 `failed_at`，JSON 键 `dead_at_ms` 改为 `failed_at_ms`；`task dead list` 的列 `dead_at` 改为 `failed_at`，`--json` 里是 `failed_at_ms` | 改字段访问与结构体字面量；读 `task dead list --json` 或运维路由 JSON 的脚本改读 `failed_at_ms` |
| `kxed::task::DeadLetterReplay` 的 `requeued` 改为 `replayed`，JSON 键同样改名 | 改字段访问与结构体字面量；读 JSON 的调用方改读 `replayed` |
| notify 与 search 的 `DeadLetterReplay` 的 `error` 改为 `interrupted` | 改字段访问与结构体字面量 |
| `task dead retry --json` 在 `items`、`next` 之外新增 `retried`，即重投成功的行数；文本模式在表后多一行 `retried: <n>` | 不需要改；统计重投条数的脚本可以直接读 `retried` |

```bash
rg -n 'dead_at|requeued|DeadLetterReplay|replay_dead_letters' -g '*.rs' -g '*.sh'
```

改前：

```rust
let page = service.requeue_dead_letters(query).await?;
let replaced: Vec<TaskId> = page.requeued.iter().map(|(_, task)| *task).collect();
let oldest = letters.first().map(|letter| letter.dead_at);
let replay = search.replay_dead_letters("articles", None, MAX_REPLAY_ROWS).await;
if let Some(error) = replay.error {
    return Err(error.into());
}
```

改后：

```rust
let page = service.requeue_dead_letters(query).await?;
let replaced: Vec<TaskId> = page.replayed.iter().map(|(_, task)| *task).collect();
let oldest = letters.first().map(|letter| letter.failed_at);
let replay = search.replay_dead_letters("articles", None, MAX_REPLAY_ROWS).await;
if let Some(error) = replay.interrupted {
    return Err(error.into());
}
```

## ctx-trait-names

引入提交：`e6963441`（2026-10-17）

扩展 trait 按 NAMING 第 4 节放进所属 crate 的 `src/ctx.rs`，名字用单数域词。facade 发布事件的 `kxed::event::AppCtxEvents` 改名 `AppCtxEvent`，方法 `emit` 与返回的 `Emit` 不变。`AppCtxPush`、`AppCtxPresence`、`AppCtxAccess` 与 `AppCtxCrypto` 只换了定义所在的文件，公开路径不变；`ctx.crypto()` 与 `ctx.signer()` 在 `app.key` 缺失时的 500 日志改记业务调用行。

| 改动 | 迁移 |
|---|---|
| `kxed::event::AppCtxEvents` 改名 `kxed::event::AppCtxEvent` | 经 `kxed::prelude` 匿名引入的应用不用改；写出 trait 名的 `use` 改名 |

```bash
rg -n '\bAppCtxEvents\b' -g '*.rs'
```

改前：

```rust
use kxed::event::AppCtxEvents as _;
```

改后：

```rust
use kxed::event::AppCtxEvent as _;
```

## lookup-get-names

引入提交：`e6963441`（2026-10-17）

NAMING 第 3 节把 `lookup` 留给「把 id 解析成句柄、找不到算错误变体」的方法，查不到返回 `Option` 的读取写 `get`。i18n 目录与路径前缀表的可选查找按这条改名，参数、返回值与查找顺序不变。

| 改动 | 迁移 |
|---|---|
| `kxed_i18n::Catalog::lookup`、`Catalog::lookup_exact` 改名 `get`、`get_exact` | 改方法名 |
| `kxed_i18n::I18n::lookup` 改名 `get` | 改方法名 |
| `kxed_core::PathPrefixTable::lookup` 改名 `get` | 改方法名 |

```bash
rg -n '\.lookup(_exact)?\(' -g '*.rs'
```

改前：

```rust
let label = i18n.lookup(&locale, "field-email", &[]);
let guard = table.lookup(&path);
```

改后：

```rust
let label = i18n.get(&locale, "field-email", &[]);
let guard = table.get(&path);
```

## plugin-setter-names

引入提交：`e6963441`（2026-10-17）

NAMING 第 3 节规定 plugin 的配置项写 `with_x`，`AuthPlugin::with_accounts()`、`ObjectStorePlugin::with_stores(..)` 都是这种写法；`SecurityPlugin` 选限流 key 的 setter 是裸名。改名后闭包签名与行为不变。

| 改动 | 迁移 |
|---|---|
| `SecurityPlugin::rate_limit_key(f)` 改名 `with_rate_limit_key(f)` | 改方法名 |

```bash
rg -n '\.rate_limit_key\(' -g '*.rs'
```

改前：

```rust
let security = SecurityPlugin::new().rate_limit_key(|headers| headers.get("x-tenant").and_then(|value| value.to_str().ok()).map(str::to_owned));
```

改后：

```rust
let security = SecurityPlugin::new().with_rate_limit_key(|headers| headers.get("x-tenant").and_then(|value| value.to_str().ok()).map(str::to_owned));
```

## bool-method-names

引入提交：`e6963441`（2026-10-17）

[predicate-names](#predicate-names) 之后仍有返回 `bool` 的公开方法没有 NAMING 第 3 节的谓词前缀。按同一规则改名，返回值不变；Task 状态机里两个返回「是否迁移成功」的方法按动作改名，与同组的 `begin_mapping`、`put_retry` 一致。

| 改动 | 迁移 |
|---|---|
| `EventService::in_command_process` 改名 `is_in_command_process` | 改方法名 |
| `ConfigSources::implicit_environment_overlay` 改名 `has_implicit_environment_overlay` | 改方法名 |
| `PluginReadiness::plugins_ready` 改名 `is_every_plugin_ready` | 改方法名 |
| `SectionCheck::read_by` 改名 `is_read_by`，`CommandRegistration::visible` 改名 `is_visible_to` | 改方法名 |
| `SqlDialect::mysql_family` 改名 `is_mysql_family` | 改方法名 |
| `SecurityMetrics::process_local_clustered` 改名 `is_process_local_clustered` | 改方法名 |
| `DatabaseEngine::full_text_available` 改名 `is_full_text_available` | 改方法名 |
| `FabricHandle` 的 `resident_hosting`、`in_cluster`、`work_intake_open`、`within_node_limit`、`local_task_eligible`、`local_task_capable`、`placement_quorum_undersized`、`peer_accepting` 加 `is_` 前缀，`peer_departed` 改名 `has_peer_departed` | 直接使用 `kxed-fabric` 句柄的 host 改方法名 |
| capability 内部类型：`PresenceRuntime::single_connection`、`ConnMap::empty_for` 加 `is_`，Task 的 `Entry::panicked` 改名 `has_panicked`，`Entry::waiting_children` 与 `retry_ready` 改名 `begin_waiting_children` 与 `queue_retry`，租约的 `checkpoint_unconfirmed`、`stalled` 与 Cron 模板的 `same_plan` 加 `is_` | 只经 facade 使用的应用不受影响 |

```bash
rg -n '\.(in_command_process|implicit_environment_overlay|plugins_ready|read_by|mysql_family|process_local_clustered|full_text_available|resident_hosting|in_cluster|work_intake_open|within_node_limit|local_task_eligible|local_task_capable|placement_quorum_undersized|peer_accepting|peer_departed)\(' -g '*.rs'
```

改前：

```rust
let warn = repository.sources().implicit_environment_overlay();
let mysql = dialect.mysql_family();
```

改后：

```rust
let warn = repository.sources().has_implicit_environment_overlay();
let mysql = dialect.is_mysql_family();
```

## log-error-fields

引入提交：`b08635e1`（2026-10-17）、`35849087`（2026-10-22）
tracing 字段按 [NAMING 第 7 节](NAMING.md#7-指标告警日志与-span)收口：错误原文的字段叫 `error`，操作名叫 `operation`，时长写整数毫秒，不再用 Debug 文本。按字段过滤 JSON 日志的查询要改；日志消息与级别不变。

| 改动 | 迁移 |
|---|---|
| Livecell 组件失败、topic 消息失败、错误脱敏、命令回执与 mailbox 的 handler 外失败日志，`detail` 字段改为 `error` | 日志查询按 `error` 字段写 |
| Livecell 跨节点转发失败日志的 `op` 改为 `operation` | 同上 |
| Livecell 命令、mount 与 topic 消息超时日志的 `limit`（Debug 时长）改为整数毫秒 `timeout_ms`，命令超时日志里丢弃页面时的错误改为 `error` | 按数值比较 `timeout_ms` |
| Task store 领取超时日志的 `deadline` 改为 `timeout_ms`，放弃领取收尾日志的 `elapsed` 改为 `elapsed_ms`，名字普查超时日志的 `budget` 改为 `timeout_ms` | 同上 |
| Fly 数据库提交超时日志的 `limit` 改为 `timeout_ms`；templates autoreload 提示的 `recheck` 改为 `recheck_ms` | 同上 |
| SeaORM 连接与探测日志、search 与 notify 的数据库失败日志里 `ErrorCause` 的系统描述，`authentication unavailable` 与 `authentication activity renewal failed` 的错误文本，`detail` 字段改为 `error` | 日志查询按 `error` 字段写 |

```bash
rg -n '\b(detail|op|limit|deadline|budget|recheck)=|\belapsed=' -g '*.yaml' -g '*.json' -g '*.toml' -g '*.env'
```

改前：

```bash
jq 'select(.fields.detail != null)' app.log
```

改后：

```bash
jq 'select(.fields.error != null)' app.log
```

## error-type-names

引入提交：`b08635e1`（2026-10-17）

公开错误类型统一以 `Error` 结尾，按 `Error` 后缀能搜出全部错误类型；这四个类型原来用失败条件命名。只改类型名，错误码、HTTP 状态、`CallFailure` 分类与消息不变。

| 改动 | 迁移 |
|---|---|
| `kxed::crypto::InvalidWebhookSecret` 改名 `WebhookSecretError`，`Webhook::new` 返回 `Result<Webhook, WebhookSecretError>`，`WebhookConfigError::Secret` 包装它；code 仍是 `webhook_invalid_secret` | `match` 与类型标注按新名字写 |
| `kxed::plugins::security::InvalidRateQuota` 改名 `RateQuotaError`，`RateQuota::try_per` 返回 `Result<RateQuota, RateQuotaError>` | 同上 |
| `kxed_livecell_fly::seaorm::account::InvalidTotpKey` 改名 `TotpKeyError`，`TotpKey::from_hex` 返回 `Result<TotpKey, TotpKeyError>` | 同上 |
| `kxed_fabric::LocalPushInstalled` 改名 `LocalPushError`，`FabricHandle::set_local_push` 返回 `Result<(), LocalPushError>` | 只有直接依赖 `kxed-fabric` 的 host 要改 |

```bash
rg -n '\b(InvalidWebhookSecret|InvalidRateQuota|InvalidTotpKey|LocalPushInstalled)\b' -g '*.rs'
```

改前：

```rust
let quota: Result<RateQuota, InvalidRateQuota> = RateQuota::try_per(name, 10, Duration::from_secs(60), 10);
```

改后：

```rust
let quota: Result<RateQuota, RateQuotaError> = RateQuota::try_per(name, 10, Duration::from_secs(60), 10);
```

## fly-admin-unsupported

引入提交：`b08635e1`（2026-10-17）

`_unavailable` 只表示依赖暂时不可用、稍后重试可能成功的 503。Fly 账户 service 没有管理面是应用接线错误，重试不会成功，code 改用表示「不支持这种用法」的 `_unsupported`，HTTP 状态 500 与命令退出码 1 不变。

| 改动 | 迁移 |
|---|---|
| `FlyAccounts::admin()` 遇到 `AccountService::admin_ref()` 返回 `None` 的 service 时，code 由 `fly_admin_unavailable` 改为 `fly_admin_unsupported` | 按 code 分支的脚本、测试与告警查询改码 |

```bash
rg -n 'fly_admin_unavailable' -g '*.rs' -g '*.ts' -g '*.yaml' -g '*.sh'
```

改前：

```rust
assert_eq!(error.code(), Some("fly_admin_unavailable"));
```

改后：

```rust
assert_eq!(error.code(), Some("fly_admin_unsupported"));
```

## sdui-active-attribute

引入提交：`b08635e1`（2026-10-17）

SDUI 的激活态只有一个属性名：全局搜索的高亮结果与有取值的轻量筛选触发器原来写 `data-active="true"`，导航、组合框与选择器写 `data-kxed-active`；前两处改为 `data-kxed-active`，命名规则见 [NAMING 的浏览器侧名字](NAMING.md#10-浏览器侧名字)。

| 改动 | 迁移 |
|---|---|
| `.kxed-global-search-result` 与 `.kxed-light-filter-trigger` 的激活态属性 `data-active` 改为 `data-kxed-active` | 应用主题与浏览器用例里的选择器改为 `[data-kxed-active="true"]` |

```bash
rg -n 'data-active' -g '*.css' -g '*.ts' -g '*.js' -g '*.mjs' -g '*.rs'
```

改前：

```css
.kxed-global-search-result[data-active="true"] { font-weight: var(--kxed-font-weight-medium); }
```

改后：

```css
.kxed-global-search-result[data-kxed-active="true"] { font-weight: var(--kxed-font-weight-medium); }
```

## sdui-size-vocabulary

引入提交：`13dcc575`（2026-10-17）

SDUI 原来有四套尺寸词汇：`Size` 的 `Xs/Sm/Md/Lg`、`OverlaySize` 的同名档位却用另一个取值方法、entry 字号的 `EntrySize::Small/Medium/Large`、表格密度的 `TableDensity::Default/Middle/Small`，其中 `Default` 自批 f 起已经不是缺省值。同一行控件里 ColorInput、表格搜索框、筛选 summary 与 LightFilter 触发器写死 md 高度，Wizard 用尺寸 class 且 lg 不生效，表格读取失败的重试按钮被行内操作规则压成 22px。现在 `Size` 是唯一的尺寸词表，档名与 `data-kxed-size` 取值一一对应；疏密只用 `TableDensity` 的 `Large`、`Middle`（缺省）、`Small`；渲染组件的构造器统一叫 `make`；时长参数统一收 `Duration`。各档取值见 [SDUI 尺寸体系](SDUI.md#尺寸体系)。

| 改动 | 迁移 |
|---|---|
| `TableDensity::Default` 改名 `TableDensity::Large`；URL `<表>_density` 与 `data-density` 的取值 `default` 改为 `large`；`parse` 只认 `large`、`middle`、`small`，`medium`、`compact` 与 `default` 不再识别，按无法识别处理并保留原状态 | `TableDensity::Default` 改为 `TableDensity::Large`；书签与分享链接里的 `_density=default` 改为 `_density=large`；样式里的 `[data-density="default"]` 改为 `[data-density="large"]` |
| `Table` 缺省密度是 `Middle`（行高 47），表格元素总是写 `data-density`；`List` 同样 | 要原来 55 的留白写 `density(TableDensity::Large)`；靠 `data-density` 缺失写的样式改按 `[data-density]` 写，行高断言改认 47 |
| 带边框 Descriptions 的格子疏密由 `Infolist::size` 换算改为 `Infolist::density(TableDensity)`，缺省 `Middle`；`size` 只调无边框条目之间的间距 | `bordered().size(Size::Lg)` 改为 `bordered().density(TableDensity::Large)`，`bordered().size(Size::Sm)` 改为 `bordered().density(TableDensity::Small)` |
| `EntrySize` 删除，entry 与列的 `size(EntrySize)` 改为 `text_size(Size)`；字号改读 token：xs 与 sm 是 12，md 跟随正文，lg 是 16（原 Small 13、Large 18） | `size(EntrySize::Small)` 改为 `text_size(Size::Sm)`，`size(EntrySize::Large)` 改为 `text_size(Size::Lg)`；内置文案 key `sdui-table-density-default` 改为 `sdui-table-density-large`，覆盖过它的应用目录同步改名 |
| `OverlaySize::attribute` 改名 `OverlaySize::data_value`，与 `Size::data_value` 同名 | 改调用处 |
| `Image::size(w, h)` 与 `ImageColumn::size(w, h)` 改名 `dimensions`，`SemiCircleProgress::size(px)` 改名 `width`；`size` 只收尺寸档位 | 改调用处 |
| Avatar、AvatarGroup、Progress、RingProgress 与 Spin 的 `Md` 档不再写 `data-kxed-size="md"` | 按 `[data-kxed-size="md"]` 写的样式改为不带属性的基础选择器 |
| Wizard 的尺寸由 `.kxed-wizard-small` 改为 `data-kxed-size`，新增 lg 档（序号 40、标题 20） | 自定义样式里的 `.kxed-wizard-small` 改为 `.kxed-wizard[data-kxed-size="sm"]` |
| 表格搜索框、筛选与列设置 summary、LightFilter 触发器与 ColorInput 的高度改读 `--kxed-input-height`；新增 `Table::toolbar_size(Size)`，工具条内置控件与下拉一起取同一档 | small 密度的嵌套表写 `toolbar_size(Size::Sm)`；工具条里的自定义按钮写同一档 `size` |
| 表格空态与读取失败的动作区由 `.kxed-table-row-actions` 改为 `.kxed-table-state-actions`，重试按钮按自身档位显示，不再是 22px | 针对 `.kxed-table-error > .kxed-table-row-actions` 或空态里 `.kxed-table-row-actions` 的样式改写到 `.kxed-table-state-actions` |
| `Dashboard::new`、`ResourcePage::new`、`JsonView::new`、`ThemeSwitch::new`、`Widgets::new`、`Breadcrumb::new` 改名 `make`；值类型、选项与状态（`TableState::new`、`Navigation::new`、`SelectOption::new`）仍是 `new` | 改调用处 |
| `Dashboard` 的 JSON 根 `state(Value)`、`set_state(Value)` 改为 `data`、`set_data`；`Dashboard::status`、`Dashboard::set_status`、`Dashboard::current_status` 改为 `state(ViewState)`、`set_state(ViewState)`、`view_state()`；`Dashboard::empty` 与 `Dashboard::retry` 删除，改由 `status_view(|view| ..)` 配置，`retry` 因此收 `IntoClosure<String>` | 先把 JSON 的 `state`、`set_state` 改成 `data`、`set_data`，再把 `status`、`set_status` 改成 `state`、`set_state`；`.empty(e).retry(a)` 改为 `.status_view(move \|view\| view.empty(e.clone()).retry(a.clone()))` |
| `EventAction::debounce/throttle`、`LiveBinding::debounce/throttle`、字段 `debounce`、可编辑列 `debounce` 与 `ColumnEdit::new`、`Table::search_debounce/column_search_debounce`、`GlobalSearch::debounce`、`Tooltip`/`HoverCard` 的 `open_delay/close_delay` 由毫秒整数改收 `Duration`；`DEFAULT_SEARCH_DEBOUNCE` 改为 `Duration` | `debounce(300)` 改为 `debounce(Duration::from_millis(300))`；HTML 里的 `data-livecell-debounce` 仍是毫秒整数 |
| `Notification::seconds`、`Notification::milliseconds` 删除，`duration` 改收 `impl Into<NotificationDuration>`（`Duration` 可直接传）；`NotificationDuration::Milliseconds(u64)` 改为 `After(Duration)`，`NotificationDuration::milliseconds`、`NotificationDuration::seconds` 改为 `after(Duration)`，`auto_dismiss_milliseconds` 改为 `auto_dismiss`，`DEFAULT_MILLISECONDS` 改为 `NotificationDuration::DEFAULT` | `.seconds(8)` 改为 `.duration(Duration::from_secs(8))`，`.milliseconds(0)` 改为 `.persistent()` |

```bash
rg -n 'TableDensity::Default|EntrySize|OverlaySize::attribute|(Dashboard|ResourcePage|JsonView|ThemeSwitch|Widgets|Breadcrumb)::new|Dashboard[^;]*\.(set_status|current_status|status)\(|NotificationDuration::(Milliseconds|milliseconds|seconds)|auto_dismiss_milliseconds|DEFAULT_MILLISECONDS|\.(seconds|milliseconds)\(|\.(debounce|throttle|open_delay|close_delay|search_debounce|column_search_debounce)\([0-9]' -g '*.rs'
rg -n 'kxed-table|data-density|kxed-wizard-small|kxed-table-row-actions|data-kxed-size="md"' -g '*.css'
rg -n '_density=default|sdui-table-density-default' -g '*.ftl' -g '*.rs' -g '*.html'
```

改前：

```rust
let table = Table::make(&self.orders).density(TableDensity::Default).search_debounce(500);
let tip = Tooltip::make("Delete permanently", Button::make("Delete")).open_delay(400);
let dashboard = Dashboard::new("Overview").state(totals).status(ViewState::Loading).retry("reload");
```

改后：

```rust
let table = Table::make(&self.orders).density(TableDensity::Large).search_debounce(Duration::from_millis(500)).toolbar_size(Size::Sm);
let tip = Tooltip::make("Delete permanently", Button::make("Delete")).open_delay(Duration::from_millis(400));
let dashboard = Dashboard::make("Overview").data(totals).state(ViewState::Loading).status_view(|view| view.retry("reload"));
```

## sdui-fly-messages-inputs

引入提交：`e4a34bb0`（2026-10-17）、`211273ad`（2026-10-17）、`353a2191`（2026-10-17）

Fly 的 `ResourceError` 与 SDUI 的 `RecordError` 都是「带目录条目的错误文案」，原来一边读 `message_key()`、一边读 `builtin_message()`，同名的 `localized_message` 一个收 `&Locale`、一个收 `&ClosureCtx`。现在两者用同一组方法：`with_builtin_message(message)` 带上条目，`builtin_message()` 读回，`localized_message(&Locale)` 在 render 之外取文案，`localized_message_in(&ClosureCtx)` 在 render 里取。两者后来收成一个 `localized_message`，见 [livecell-page-language](#livecell-page-language)。

原生账户表单原来与 schema 字段方向相反：`AccountInput` 缺省必填，靠 `optional()` 放松，`password` 的第三个参数是看不出含义的 `bool`。现在缺省可选，`.required()` 收紧，两种密码输入各有构造器。只读字段原来照常提交，浏览器去掉 `readonly` 属性改的值会写进 `create` 与 `update`；现在与 disabled 一样缺省排除。

| 改动 | 迁移 |
|---|---|
| `ResourceError::message_key()` 删除 | 改写 `builtin_message().map(\|message\| message.key())` |
| `RecordError::localized_message(&ClosureCtx)` 改名 `localized_message_in` | render 里的调用改名；`localized_message` 现在收 `&Locale` |
| `AccountInput` 缺省由必填改为可选，`optional()` 删除 | 必填的输入补 `.required()`，原来写 `.optional()` 的删掉这一调用 |
| `AccountInput::password(name, label, new)` 删除 | `true` 改写 `new_password(name, label)`，`false` 改写 `current_password(name, label)` |
| `readonly()` 与 `readonly_if` 为真的字段缺省不进提交面 | 依赖只读字段随表单提交的，加 `.saved(true)` 并在 service 里按记录原值复核；只读展示的字段不用改 |
| 内置失败文案改成业务说法，`ResourceError::message()` 与 `AccountError` 的 `Display` 随英文目录变化；`AccountError::WrongDatabase` 的 `Display` 只写联系管理员 | 测试断言、日志告警规则里按文案原文匹配的改按 `ResourceError::builtin_message()`、`AccountError::message_key()` 或 variant 判断 |

```bash
rg -n 'message_key\(\)|localized_message\(|AccountInput::|readonly' -g '*.rs'
rg -n '(ResourceError|AccountError)[^;]*(to_string|message)\(\)' -g '*.rs'
```

改前：

```rust
let key = error.message_key();
let text = record_error.localized_message(ctx);
let password = AccountInput::password("password", "Password", false);
```

改后：

```rust
let key = error.builtin_message().map(|message| message.key());
let text = record_error.localized_message(ctx);
let password = AccountInput::current_password("password", "Password").required();
```

## fly-panel-tools-profile

引入提交：`6d28f9c8`（2026-10-17）

顶栏账户菜单要显示用户名与租户名称，而 `Panel::tools` 在 render 里不能查询 service。`PanelAccess` 增加带缺省实现的 `profile(viewer)`，Panel 在 mount 授权通过后取一次 `ViewerProfile` 交给 `tools`；`FlyAccounts` 填入显示名、当前租户里的成员角色与成员租户的显示名称，自定义 `PanelAccess` 不实现时得到空资料。顶栏的现行写法见 [fly-topbar-ctx](#fly-topbar-ctx)。

| 改动 | 迁移 |
|---|---|
| `Panel::tools(impl Fn(&RenderCtx<'_>, &Viewer) -> Html)` 改为 `Panel::tools(impl Fn(&RenderCtx<'_>, &Viewer, &ViewerProfile) -> Html)` | 闭包加第三个参数；显示名用 `profile.display_name`，租户名称用 `profile.current_tenant()` |
| `PanelAccess` 新增 `profile` | 有缺省实现，不需要改；要在顶栏显示资料的实现方返回 `ViewerProfile` |

```bash
rg -n '\.tools\(' -g '*.rs'
```

改前：

```rust
let panel = Panel::new("admin", "/t/{tenant}", accounts).tools(|ctx, viewer| ctx.render(UserMenu::make(viewer.subject().unwrap_or_default().to_string())));
```

改后：

```rust
let panel = Panel::new("admin", "/t/{tenant}", accounts).tools(|ctx, _viewer, profile| ctx.render(UserMenu::from_profile(profile)));
```

## fly-record-label-locale

引入提交：`6d28f9c8`（2026-10-17）

`ResourceContract::record_label` 原来没有 locale 参数，缺省返回未翻译的 `label()`，只实现 `localized_label` 的资源在中文界面下详情页头是「Order」、编辑页头是「编辑Order」。现在收 `(record, locale)`，缺省返回 `localized_label(locale)`。

| 改动 | 迁移 |
|---|---|
| `fn record_label(record: &Value) -> String` 改为 `fn record_label(record: &Value, locale: &Locale) -> String` | 实现方加第二个参数；称呼不随语言变化时写成 `_locale` |

```bash
rg -n 'fn record_label' -g '*.rs'
```

改前：

```rust
fn record_label(record: &Value) -> String {
    cell_text(record.get("title"))
}
```

改后：

```rust
fn record_label(record: &Value, _locale: &Locale) -> String {
    cell_text(record.get("title"))
}
```

## fly-store-find-option

引入提交：`bcc0a849`（2026-10-17）

Fly 的 SeaORM 数据服务原来在记录不存在或落在 scope 之外时让 `find` 返回 `NotFound` 错误，与 NAMING 第 3 节「`find_*` 返回 `Result<Option<Record>>`」和同 crate 的 `find_by_id` 不一致。现在三个 `find` 都返回 `Option`，`None` 表示 viewer 看不到这条记录；scope 解析失败、父记录不可见与数据库失败仍是错误。`update`、`delete` 与关联写入找不到记录时照旧返回 `NotFound`。

| 改动 | 迁移 |
|---|---|
| `SeaOrmStore::find` 由 `StoreResult<E::Model>` 改为 `StoreResult<Option<E::Model>>` | Resource 的 `find` 写 `.await?.ok_or_else(\|\| ResourceError::operation(ResourceErrorKind::NotFound))`；测试里的 `.await.unwrap()` 改为 `.await.unwrap().unwrap()`，`.await.is_err()` 改为 `matches!(.., Ok(None))` |
| `HasMany::find` 由 `StoreResult<R::Model>` 改为 `StoreResult<Option<R::Model>>` | 同上 |
| `ManyToMany::find` 由 `StoreResult<(R::Model, J::Model)>` 改为 `StoreResult<Option<(R::Model, J::Model)>>`，目标或关联不可见时是 `None` | 同上 |

```bash
rg -n '\.find\(&?viewer' -g '*.rs'
```

改前：

```rust
async fn find(&self, viewer: &Viewer, id: &Self::Id) -> Result<note::Model, ResourceError> {
    Ok(self.0.find(viewer, id.0).await?)
}
```

改后：

```rust
async fn find(&self, viewer: &Viewer, id: &Self::Id) -> Result<note::Model, ResourceError> {
    self.0
        .find(viewer, id.0)
        .await?
        .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))
}
```

## event-fanout-trait

引入提交：`bcc0a849`（2026-10-17）

capability 层的同步扇出 trait 叫 `AppCtxFanout`，不带 Event 的域词，与 facade 的 `AppCtxEvent` 读不出是同一能力的两层入口。按 NAMING 第 2 节「`AppCtxD` 用域词 D」改名，方法 `emit_fanout` 不变。

| 改动 | 迁移 |
|---|---|
| `kxed_event::AppCtxFanout` 改名 `kxed_event::AppCtxEventFanout` | 直接依赖 `kxed-event` 的 host 改 `use`；经 `kxed::prelude` 的应用不受影响 |

```bash
rg -n 'AppCtxFanout' -g '*.rs'
```

改前：

```rust
use kxed_event::AppCtxFanout;
ctx.emit_fanout(Probe { value: 1 })?;
```

改后：

```rust
use kxed_event::AppCtxEventFanout;
ctx.emit_fanout(Probe { value: 1 })?;
```

## bool-predicate-check

引入提交：`bcc0a849`（2026-10-17）

[bool-method-names](#bool-method-names) 之后，code-shape 改为机械检查：生产代码里返回 `bool` 的 `pub fn` 以 `is_`、`has_`、`can_`、`should_`、`may_` 开头，或首词是第三人称动词，或以动作动词开头报告是否生效。检查找出的后端名字按同一规则改名，返回值不变。

| 改动 | 迁移 |
|---|---|
| `ParsedArgs::flag` 改名 `has_flag` | 命令里的 `args.flag("json")` 改为 `args.has_flag("json")` |
| `CommandProcess::active`、`CommandProcess::offline` 改名 `is_active`、`is_offline` | plugin 的 `start` 里改调用 |
| `ProcessLocalProbe::registered::<P>()` 改名 `is_registered::<P>()` | 实现 `check_config` 或拓扑判定的 plugin 改调用 |
| `PluginActivation::activated` 改名 `is_activated` | 改调用 |
| `kxed_core::access::permission_matches(grant, permission)` 改名 `matches_permission`，参数顺序不变 | 改调用 |
| `kxed_core::database` 的 `connection_sqlstate`、`connection_number`、`transient_sqlstate`、`transient_number`、`transient_sqlite` 加 `is_` 前缀 | 自己分类数据库错误的代码改调用 |
| `kxed_core::peer_departed_io` 改名 `is_peer_departure` | 改调用 |
| `kxed_event::in_event_handler` 改名 `is_in_event_handler` | 改调用 |
| capability 内部：`MapReport::all_succeeded` 改名 `has_all_succeeded`，`FabricHandle::work_intake_of(node)` 改名 `is_work_intake_open_on(node)`，`FinishAttempts::won` 改名 `has_won` | 只经 facade 使用的应用不受影响 |
| Livecell 恢复开关的三个读取口 `RenderCtx::restore`、`ClosureCtx::restore_enabled`、`LivecellRuntime::recovery_enabled` 统一为 `is_recovery_enabled`；`kxed_livecell::url::safe_href` 改名 `is_safe_href`，`protocol::command_ack_requested` 改名 `is_command_ack_requested` | 自写 schema 控件、链接与 transport 的代码改调用 |
| SDUI：`kxed_livecell_sdui::truthy` 改名 `is_truthy`；`TableState::location_matches`、`FilterState::location_matches` 改名 `matches_location`；`TableState::selection_is_stale`、`filters_open` 改名 `is_selection_stale`、`are_filters_open`；`TableQuery::column_visible`、`same_data` 改名 `is_column_visible`、`has_same_data`；`BuiltinMessage::defined_by` 改名 `is_defined_by` | 页面里 `!state.location_matches()` 改为 `!state.matches_location()`，其余改调用 |
| `LivecellMesh::cluster_configured`、`cluster_observed` 改名 `is_cluster_configured`、`is_cluster_observed` | 自己实现 `LivecellMesh` 的 host 改方法名 |

本节的 `are_filters_open` 后来改名，现行写法见 [table-filters-open](#table-filters-open)。

```bash
rg -n '\.(flag|registered::<[^>]*>|activated|all_succeeded|work_intake_of)\(|CommandProcess::(active|offline)|permission_matches|(connection|transient)_(sqlstate|number|sqlite)|peer_departed_io|in_event_handler' -g '*.rs'
rg -n '\.(restore|restore_enabled|recovery_enabled|location_matches|selection_is_stale|filters_open|column_visible|same_data|defined_by)\(|\b(safe_href|truthy|command_ack_requested|cluster_configured|cluster_observed)\b' -g '*.rs'
```

改前：

```rust
if CommandProcess::active(&ctx.app_state()) || args.flag("json") {}
```

改后：

```rust
if CommandProcess::is_active(&ctx.app_state()) || args.has_flag("json") {}
```

## connection-metric-names

引入提交：`bcc0a849`（2026-10-17）

连接与 UDP 绑定的上限写作单数主语 `kxed_connection_limit`、`kxed_udp_binding_limit`，占用量却是复数 `kxed_connections_open`、`kxed_udp_bindings`，`_open` 还会被读成 1/0 开关；另一个 gauge `kxed_connections` 与占用量只差一个后缀，含义却是含 HTTP 请求与运维端口请求的全部登记连接。三者按 NAMING 第 7 节改为单数主语，取值与标签不变。

| 改动 | 迁移 |
|---|---|
| `kxed_connections_open` 改名 `kxed_connection_in_flight`（WebSocket、业务 TCP、SSE 与流式 gRPC 占用的 `server.connections.max` 槽位） | 告警、看板与脚本里的 `kxed_connections_open` 改为 `kxed_connection_in_flight` |
| `kxed_udp_bindings` 改名 `kxed_udp_binding_in_flight` | 不需要改，现行名见下文 |
| `kxed_connections` 改名 `kxed_connection_registered`（connection registry 里的全部连接，含 HTTP 请求的活动期） | 告警、看板与部署 smoke 里的 `kxed_connections` 改为 [object-count-gauges](#object-count-gauges) 给出的现行名 |

本节的 `kxed_connection_registered`、`kxed_udp_binding_in_flight` 后来改名，`kxed_udp_bindings` 恢复为现行名，见 [object-count-gauges](#object-count-gauges)。

```bash
rg -n 'kxed_connections|kxed_udp_bindings' -g '*.yaml' -g '*.yml' -g '*.json' -g '*.sh' -g '*.rs'
```

改前：

```promql
kxed_connections_open / kxed_connection_limit > 0.9
```

改后：

```promql
kxed_connection_in_flight / kxed_connection_limit > 0.9
```

## time-word-config-keys

引入提交：`bcc0a849`（2026-10-17）

NAMING 第 5 节的 `ttl` 只用于存储记录的到期。第二因素挑战由 `app.key` 签名、不进存储，是凭据有效期；Livecell 转发的连接窗口按距最近一次 keepalive 的时长判定，是闲置期限。两个键按固定词改名，取值、缺省与范围不变，旧键按未知键启动失败；docs-check 拒绝带前缀的 `*_ttl` 键。

| 改动 | 迁移 |
|---|---|
| `fly.accounts.challenge_ttl` 改名 `fly.accounts.challenge_lifetime`（`KXED__FLY__ACCOUNTS__CHALLENGE_TTL` 改为 `KXED__FLY__ACCOUNTS__CHALLENGE_LIFETIME`），`FlyAccountConfig` 的字段同名 | 配置文件、环境变量与读这个字段的代码改名 |
| `kxed_plugin_auth::LOGIN_CHALLENGE_TTL` 改名 `LOGIN_CHALLENGE_LIFETIME` | 改常量名 |
| `livecell.forward.connection_ttl` 改名 `livecell.forward.connection_idle_timeout`（`KXED__LIVECELL__FORWARD__CONNECTION_TTL` 改为 `KXED__LIVECELL__FORWARD__CONNECTION_IDLE_TIMEOUT`），`LivecellLimits` 与 `ForwardConfig` 的字段同名 | 配置文件、环境变量与构造 `LivecellLimits` 的代码改名 |

```bash
rg -n 'challenge_ttl|connection_ttl|CHALLENGE_TTL|CONNECTION_TTL' -g '*.toml' -g '*.yaml' -g '*.yml' -g '*.env' -g '*.rs'
```

改前：

```toml
[fly.accounts]
challenge_ttl = "5m"

[livecell.forward]
connection_ttl = "30s"
```

改后：

```toml
[fly.accounts]
challenge_lifetime = "5m"

[livecell.forward]
connection_idle_timeout = "30s"
```

## seaorm-keep-database-variable

引入提交：`bcc0a849`（2026-10-17）

NAMING 第 5 节的测试变量写 `KXED_TEST_<域或工具>_*`。`TestDatabase` 丢弃时保留测试库的开关原来叫 `KXED_TEST_KEEP_DATABASE`，不带 SeaORM 的域词，按规则猜 `KXED_TEST_SEAORM_KEEP_DATABASE` 的应用设了不生效也不报错。现在改为这个名字，取值规则不变。

| 改动 | 迁移 |
|---|---|
| `KXED_TEST_KEEP_DATABASE` 改名 `KXED_TEST_SEAORM_KEEP_DATABASE` | 本机脚本与调试命令里设置的变量改名 |

```bash
rg -n 'KXED_TEST_KEEP_DATABASE' -g '*.sh' -g '*.toml' -g '*.md' -g '*.env'
```

改前：

```bash
KXED_TEST_KEEP_DATABASE=1 cargo test --locked -p orders
```

改后：

```bash
KXED_TEST_SEAORM_KEEP_DATABASE=1 cargo test --locked -p orders
```

## sdui-link-button

引入提交：`211273ad`（2026-10-17）、`353a2191`（2026-10-17）

Fly 的 `ADMIN_STYLE` 原来按位置改画链接：`.kxed-resource-page-actions` 下的直接子 `.kxed-link` 与 `.kxed-resource-form-actions` 里的 `.kxed-link` 被画成 default 或带颜色的按钮。这条规则只认这两个容器，别处按钮区里的 `Link` 仍是文字链，同一个组件在不同位置外观不同。现在外观由组件自己声明：`Link::button()` 输出与 `Button` 相同的 class，`ADMIN_STYLE` 删掉了按位置改画的规则，Fly 自带页面已改用 `.button()`。

| 改动 | 迁移 |
|---|---|
| `ADMIN_STYLE` 不再把页头动作区与表单动作区里的 `.kxed-link` 画成按钮，这些链接按普通文字链显示 | 应用自建页面里放在按钮区的 `Link` 补 `.button()`，主入口再加 `.primary()` |
| 样式里针对 `.kxed-resource-page-actions > .kxed-link` 或 `.kxed-resource-form-actions .kxed-link` 写的覆盖不再命中，按钮外观的链接不带 `kxed-link` class | 覆盖改写到 `.kxed-button` |

```bash
rg -n 'Link::make' -g '*.rs'
rg -n 'kxed-resource-(page|form)-actions[^{]*kxed-link' -g '*.css'
```

改前：

```rust
let back = Link::make("Back to orders", "/t/acme/orders");
let create = Link::make("New order", "/t/acme/orders/create").primary();
```

改后：

```rust
let back = Link::make("Back to orders", "/t/acme/orders").button();
let create = Link::make("New order", "/t/acme/orders/create").button().primary();
```

## account-error-not-found

引入提交：`8ce79cbe`（2026-10-17）

`AccountError::Denied` 原来同时表示无权、账户不存在、已停用、不是租户成员与 CSRF 令牌失效，同一个值在 `FlyAdmin` 是 404、在账户页与 Resource 页是 403。现在拆成各自的变体，`Denied` 只留「当前登录状态不能执行这个账户操作」；已停用账户的登录改为与错误密码相同的 `InvalidCredentials`，与 auth `with_accounts()` 一致，不再确认猜中的密码。

| 改动 | 迁移 |
|---|---|
| 新增 `AccountError::NotFound`：`AccountAdmin` 按 id 操作的 `set_disabled`、`set_password`、`delete_user`、`import_totp`、`reset_totp` 与 `SeaOrmAccountService::delete_user_within` 在账户不存在时返回它，登录者的账户行在会话校验之后、service 调用之前被删除时账户页同样返回它（会话已失效的下一次请求见 [fly-account-signed-out](#fly-account-signed-out)）；`FlyAdmin` 404 `the account does not exist`，账户页 404，Resource 页 `ResourceErrorKind::NotFound` | 自己实现 `AccountAdmin` 的应用在账户不存在时改返回 `NotFound`；按 `Denied` 判断账户不存在的代码改按 `NotFound` |
| 新增 `AccountError::NotMember`：`set_role` 与 `select_tenant` 对不是成员的账户返回它；`FlyAdmin` 404 `the account is not a member of the tenant`（code `fly_member_not_found`），`fly member` 命令的「不是成员」报错带同一个 code，账户页 404，Resource 页 `NotFound` | 自己实现 `AccountService` 或 `AccountAdmin` 的应用在不是成员时改返回 `NotMember`；断言租户切换被拒为 403 的用例改为 404 |
| 新增 `AccountError::CsrfRejected`：账户页表单的 CSRF 令牌缺失或失效时由宿主返回，403，失败页说明页面已过期，恢复入口刷新提交表单的那一页 | 按 403 与「Account access denied」判断 CSRF 失败的用例改按新文案与恢复入口 |
| 停用账户密码正确时登录返回 `InvalidCredentials`，原来是 `Denied` | 按 `Denied` 提示「账户已停用」的登录页改为与凭据错误同一提示 |
| `FlyAdmin` 把 `Denied` 映射为 403，原来是 404；表单在提取阶段被拒（413、415、422）的账户失败页改为说明表单无法处理、恢复入口重新打开提交表单的那一页，不再借用 `Denied` 的文案与登录入口 | 按 404 判断 `Denied` 的 handler 改按变体判断 |
| `AccountError` 的 `Display` 与 Fly 目录文案：`Denied`、`InvalidName`、`fly-account-request-failed`、`fly-invalid-request` 与 `fly-error-database-failed` 改成写明对象与下一步的说法 | 按原文匹配的代码改按 `AccountError::message_key()`、`ResourceError::builtin_message()` 或变体判断 |

```bash
rg -n 'AccountError::Denied|Account access denied' -g '*.rs' -g '*.ts'
```

改前：

```rust
match accounts.set_role(user, tenant, role).await {
    Err(AccountError::Denied) => println!("not a member"),
    other => other?,
}
```

改后：

```rust
match accounts.set_role(user, tenant, role).await {
    Err(AccountError::NotMember) => println!("not a member"),
    other => other?,
}
```

## fly-page-make

引入提交：`c54ad4d9`（2026-10-17）

NAMING 第 3 节规定实现 `LiveComponent` 的渲染组件用 `make` 构造。Fly 的四个 Resource 页面原来写 `new`，与同一 Panel 里的 `Brand::make`、`Dashboard::make` 不一致。行为不变。

| 改动 | 迁移 |
|---|---|
| `ListPage::new`、`CreatePage::new`、`EditPage::new`、`ViewPage::new` 改名 `make`；`with_routes(resource, routes)` 不变 | 改调用处 |

```bash
rg -n '(ListPage|CreatePage|EditPage|ViewPage)::new' -g '*.rs'
```

改前：

```rust
runtime.page("/catalog/{id}", || ViewPage::new(Catalog).without_edit())?;
```

改后：

```rust
runtime.page("/catalog/{id}", || ViewPage::make(Catalog).without_edit())?;
```

## livecell-plugin-setters

引入提交：`c54ad4d9`（2026-10-17）

NAMING 第 3 节规定 plugin 的配置项写 `with_x`，同 crate 的 `FlyDatabaseAccountPlugin::with_access`、`ObjectStoreUploads::with_timeout` 与 `AuthPlugin::with_accounts()` 都是这种写法；`LivecellPlugin` 的七个配置 setter 原来是裸名。参数与行为不变；`page`、`limits`、`runtime`、`app_ctx` 不是配置项，不改。直接操作 `LivecellRuntime` 的 `upload_handler`、`notification_renderer`、`topic_authorizer` 也不改；它们与 `Layout` 的配置项后来改名，现行写法见 [livecell-runtime-installers](#livecell-runtime-installers)。

| 改动 | 迁移 |
|---|---|
| `LivecellPlugin` 的 `catalog`、`object_store_uploads`、`endpoint`、`layout`、`notification_renderer`、`topic_authorizer`、`upload_handler` 加 `with_` 前缀 | 改方法名 |

```bash
rg -n -U 'LivecellPlugin::new\(\)\s*\.(catalog|object_store_uploads|endpoint|layout|notification_renderer|topic_authorizer|upload_handler)\(' -g '*.rs'
```

改前：

```rust
let livecell = LivecellPlugin::new().endpoint("/live").layout(Layout::new().styles([style!(file: "assets/app.css")]));
```

改后：

```rust
let livecell = LivecellPlugin::new().with_endpoint("/live").with_layout(Layout::new().with_styles([style!(file: "assets/app.css")]));
```

## sdui-forbidden-names

引入提交：`c54ad4d9`（2026-10-17）

「当前 viewer 无权」在 runtime 与 SDUI 跟随 HTTP 403 叫 `Forbidden`（`LiveError::forbidden`、`ViewState::Forbidden`、`ResultView::forbidden`），SDUI 的表格与列表原来叫 `denied`，同一页上两个词并存。现在 SDUI 只用 `forbidden`；Fly 业务层仍叫 `Denied`（`ResourceErrorKind::Denied`、`ResourceError::denied`），见 [GLOSSARY 的多义词](GLOSSARY.md#denied-与-forbidden)。渲染结构与文案内容不变。

| 改动 | 迁移 |
|---|---|
| `RecordError::denied(message)` 改名 `RecordError::forbidden(message)`，`is_denied()` 改名 `is_forbidden()` | 改调用处 |
| `Table::denied_heading(..)` 改名 `forbidden_heading(..)`，`TableView` 的字段同名改 | 改调用处 |
| `ListState::deny(message)` 与 `ListState::denied()` 改名 `forbid(message)` 与 `forbidden()`，`ListTexts.denied` 改名 `forbidden` | 改调用处 |
| `ElementKind::TABLE_DENIED` 改名 `TABLE_FORBIDDEN`；class `kxed-table-denied`、`kxed-list-denied` 改为 `kxed-table-forbidden`、`kxed-list-forbidden`；表格无权限行的 `data-state="denied"` 与列表的 `data-list-state="denied"` 改为 `forbidden` | 按这些 class 与属性写的样式和测试同步改 |
| 内置文案 key `sdui-table-denied`、`sdui-list-denied` 改为 `sdui-table-forbidden`、`sdui-list-forbidden` | 覆盖过这两个 key 的应用目录同步改名 |

```bash
rg -n 'RecordError::denied|is_denied|denied_heading|\.deny\(|\.denied\(\)|TABLE_DENIED' -g '*.rs'
rg -n 'kxed-(table|list)-denied|data-(list-)?state="denied"|sdui-(table|list)-denied' -g '*.css' -g '*.ftl' -g '*.rs' -g '*.ts'
```

改前：

```rust
Err(RecordError::denied("Ask an owner for access"))
let table = Table::make(&self.orders).denied_heading("Restricted");
```

改后：

```rust
Err(RecordError::forbidden("Ask an owner for access"))
let table = Table::make(&self.orders).forbidden_heading("Restricted");
```

## livecell-log-target

引入提交：`c54ad4d9`（2026-10-17）

Livecell 一部分日志原来写显式 target `kxed::livecell`，另一部分落在缺省的模块路径（`kxed_livecell::..`、`kxed_livecell_fly::..`、`kxed_plugin_livecell::..`）下，按 `kxed::livecell` 过滤会漏掉组件回收失败、重挂快照不符、上传清理与 Fly 数据库、账户 service 的 warn 与 error。现在 `plugins/livecell` 下的日志都写 `kxed::livecell`，只有代理部署提示仍是 `kxed::runtime`，清单见 [NAMING 第 7 节](NAMING.md#7-指标告警日志与-span)。日志内容与字段不变。

| 改动 | 迁移 |
|---|---|
| Livecell runtime、Fly 与 host adapter 的日志 target 统一为 `kxed::livecell` | `RUST_LOG`、日志采集规则与告警里按 `kxed_livecell`、`kxed_livecell_fly`、`kxed_plugin_livecell` 写的过滤改成 `kxed::livecell` |

```bash
rg -n 'kxed_livecell(_fly)?=|kxed_plugin_livecell=' -g '*.toml' -g '*.yaml' -g '*.env' -g '*.rs' -g '*.sh'
```

改前：

```bash
RUST_LOG=info,kxed_livecell_fly=debug,kxed::livecell=debug
```

改后：

```bash
RUST_LOG=info,kxed::livecell=debug
```

## viewer-profile-single-source

引入提交：`536011a3`（2026-10-17）

`ViewerProfile` 原来有两个互不相通的来源：engine 的进程级 `ViewerProfileSource` 与 Fly 的 `PanelAccess::profile`。官方 `FlyAccounts` 只实现后者，组件里 `Viewer::profile()` 在 Fly 下恒为空且不报错。现在只剩宿主在 mount 里取数这一条路：宿主组件经 `MountCtx::set_viewer_profile` 写入，组件读 `MountCtx::viewer_profile()` 与 `RenderCtx::viewer_profile()`。Fly 的 Panel 自动完成这一步，来源是 `PanelAccess::profile`；资料只用于显示，取失败时按空资料出页，不再回 503。locale 协商在 mount 之前，取不到资料，账户偏好一档随之删除。

| 改动 | 迁移 |
|---|---|
| `ViewerProfileSource` 与 `install_viewer_profile_source` 删除 | Fly 应用实现 `PanelAccess::profile`（`FlyAccounts` 已实现）；不用 Fly 的宿主组件在 mount 内层组件前调 `ctx.set_viewer_profile(profile)`，render 时用 `ctx.with_viewer_profile(&profile)` 交下去 |
| `Viewer::profile()` 删除 | mount 里读 `ctx.viewer_profile()`，render 里读 `ctx.viewer_profile()` |
| `Viewer::preferred_locale()` 与 `ViewerProfileSource::locale` 删除，Livecell 协商只看 `kxed_locale` cookie 与 `Accept-Language` | 界面切换语言经 `POST {endpoint}/locale` 写 cookie；Fly 内置登录不下发账户语言，自建登录路由在成功响应里加 `Set-Cookie`，值取 `kxed::plugins::i18n::locale_set_cookie`（`i18n` feature）或 `kxed_livecell::i18n::locale_set_cookie`，见 [LIVECELL 界面语言](LIVECELL.md#界面语言) |
| `PanelAccess::profile` 返回 `Err` 时 Panel 不再回 503 | 不需要改；失败按窗口合并写 target 为 `kxed::livecell` 的 warn |

```bash
rg -n 'ViewerProfileSource|install_viewer_profile_source|\.profile\(\)|preferred_locale' -g '*.rs'
```

改前：

```rust
install_viewer_profile_source(Arc::new(Directory));
let menu = UserMenu::from_profile(&ctx.viewer().unwrap().profile());
```

改后：

```rust
let menu = UserMenu::from_profile(ctx.viewer_profile());
```

## credential-lifetime-names

引入提交：`dca045f5`（2026-10-17）

NAMING 第 5 节的 `ttl` 只用于存储记录的到期。TOTP 启用时的 setup token 与密码确认 token 都由 `app.key` 签名、不进存储，是凭据有效期，与 `LOGIN_CHALLENGE_LIFETIME` 同类；`LivecellLimits` 的两个 page 保留窗口按距最近一次活动的时长判定，是闲置期限，与同一结构体的 `connection_idle_timeout` 同类。四个名字按固定词改名，取值与语义不变。

| 改动 | 迁移 |
|---|---|
| `kxed_plugin_auth::TOTP_SETUP_TTL` 改名 `TOTP_SETUP_LIFETIME`，`RECENT_AUTH_TTL` 改名 `RECENT_AUTH_LIFETIME`；facade `kxed::plugins::auth` 的导出同名 | 读这两个常量的代码改名 |
| `LivecellLimits::resume_ttl` 改名 `resume_idle_timeout`，`unconnected_ttl` 改名 `unconnected_idle_timeout`；校验失败的报错里写新字段名 | 构造 `LivecellLimits` 的代码改字段名 |

```bash
rg -n 'TOTP_SETUP_TTL|RECENT_AUTH_TTL|resume_ttl|unconnected_ttl' -g '*.rs'
```

改前：

```rust
let limits = LivecellLimits { resume_ttl: Duration::from_secs(600), unconnected_ttl: Duration::from_secs(30), ..LivecellLimits::default() };
```

改后：

```rust
let limits = LivecellLimits { resume_idle_timeout: Duration::from_secs(600), unconnected_idle_timeout: Duration::from_secs(30), ..LivecellLimits::default() };
```

## object-count-gauges

引入提交：`dca045f5`（2026-10-17）

当前对象数的 gauge 原来有形容词、分词、`_in_flight` 与名词复数四种结尾，`kxed_resident_active` 这类名字会被读成 1/0 开关，写出 `== 0` 的告警。现在 NAMING 第 7 节只留三种 gauge 写法：在途的请求、操作、handler 与长连接写 `_in_flight`，当前持有的对象数以名词复数结尾（与 `<主语>_limit` 成对时也是复数），形容词结尾只表示 1/0 状态。下列指标按这条规则改名，取值、HELP 含义与标签不变；docs-check 拒绝以 `active`、`registered`、`open`、`running`、`pending` 结尾的 gauge。

| 改动 | 迁移 |
|---|---|
| `kxed_connection_registered` 改名 `kxed_connection_registry_entries`（connection registry 里的全部登记，含 HTTP 请求与运维端口请求的活动期） | 告警、看板与部署 smoke 里的 `kxed_connection_registered` 改为 `kxed_connection_registry_entries` |
| `kxed_udp_binding_in_flight` 改名 `kxed_udp_bindings`，与 `kxed_udp_binding_limit` 成对 | `kxed_udp_binding_in_flight` 改为 `kxed_udp_bindings` |
| `kxed_resident_active` 改名 `kxed_resident_instances`，与 `kxed_resident_instance_limit` 成对 | `kxed_resident_active` 改为 `kxed_resident_instances` |
| `kxed_http_linger_active` 改名 `kxed_http_linger_connections`，`kxed_livecell_stream_active` 改名 `kxed_livecell_streams` | 按新名查询 |
| `kxed_task_running` 改名 `kxed_task_running_items`，与 `kxed_task_ready_items`、`kxed_task_scheduled_items` 同形 | 看板与脚本里的 `kxed_task_running` 改为 `kxed_task_running_items` |
| `kxed_search_sync_pending` 改名 `kxed_search_sync_pending_rows{index}`，`kxed_notify_outbox_pending` 改名 `kxed_notify_outbox_pending_rows{channel}` | 告警与看板里的旧名改为 `*_pending_rows` |

```bash
rg -n 'kxed_connection_registered|kxed_udp_binding_in_flight|kxed_resident_active|kxed_http_linger_active|kxed_livecell_stream_active|kxed_task_running\b|kxed_search_sync_pending\b|kxed_notify_outbox_pending\b' -g '*.yaml' -g '*.yml' -g '*.json' -g '*.sh' -g '*.rs'
```

改前：

```promql
sum by (job) (kxed_resident_active) / sum by (job) (kxed_resident_instance_limit) > 0.9
```

改后：

```promql
sum by (job) (kxed_resident_instances) / sum by (job) (kxed_resident_instance_limit) > 0.9
```

## error-code-domain-objects

引入提交：`dca045f5`（2026-10-17）

NAMING 第 6 节规定对象属于某个域时写 `<域>_invalid_<物>`，对象就是域本身时写 `<域>_invalid`；`signature` 与 `tenant` 都在域词表里，原来的 `invalid_signature` 与 `invalid_tenant_route` 按前缀归不到所属的域，与同一函数里的 `signature_unsignable`、同一域的 `tenant_required` 也不一致。两个码改名，HTTP 状态、失败分类与报错文案不变；docs-check 拒绝 `invalid_` 之后以域词开头的码，账户表单字段 `invalid_password` 除外。

| 改动 | 迁移 |
|---|---|
| 签名无效、过期或载荷不符（`SignatureError` 转 `AppErr`、`require_signature()`、`VerifiedWebhook`）的 403 code `invalid_signature` 改为 `signature_invalid` | 按 code 分支的客户端与测试改认 `signature_invalid` |
| `tenant_route` 的参数名不在路由模板里时的 500 code `invalid_tenant_route` 改为 `tenant_invalid_route` | 按 code 断言的测试改认 `tenant_invalid_route` |

```bash
rg -n 'invalid_signature|invalid_tenant_route' -g '*.rs' -g '*.ts' -g '*.json'
```

改前：

```rust
assert_eq!(rejected.code(), Some("invalid_signature"));
```

改后：

```rust
assert_eq!(rejected.code(), Some("signature_invalid"));
```

## livecell-plugin-with-limits

引入提交：`dca045f5`（2026-10-17）

NAMING 第 3 节规定带参数的失败构造器写返回 `Result` 的 `new` 或 `with_x`；`LivecellRuntime::with_limits` 是这种写法，`LivecellPlugin` 的同一个构造器原来叫 `limits`，与同一 impl 里的 `with_catalog`、`with_endpoint` 也不同形。现在改为 `with_limits`，参数、返回的 `Result<Self, String>` 与校验不变。

| 改动 | 迁移 |
|---|---|
| `LivecellPlugin::limits(limits)` 改名 `LivecellPlugin::with_limits(limits)` | 改调用处 |

```bash
rg -n 'LivecellPlugin::limits' -g '*.rs'
```

改前：

```rust
let livecell = LivecellPlugin::limits(limits)?.with_endpoint("/live");
```

改后：

```rust
let livecell = LivecellPlugin::with_limits(limits)?.with_endpoint("/live");
```

## table-filters-expanded

引入提交：`dca045f5`（2026-10-17）

code-shape 的谓词检查原来放行 NAMING 没有列出的 `are_` 前缀，唯一的用户是 SDUI 表格查询表单的展开状态。现在检查只认 NAMING 第 3 节的 `is_`、`has_`、`can_`、`should_`、`may_`，这个方法改名为与 `aria-expanded` 同义的 `is_filters_expanded`，返回值与 store 路径 `$table.<表>.filters_open` 不变。

| 改动 | 迁移 |
|---|---|
| `TableState::are_filters_open` 改名 `TableState::is_filters_expanded` | 改调用处 |

本节的 `is_filters_expanded` 后来改名，现行写法见 [table-filters-open](#table-filters-open)。

```bash
rg -n 'are_filters_open' -g '*.rs'
```

改前：

```rust
let open = state.are_filters_open();
```

改后：

```rust
let open = state.is_filters_open();
```

## notification-level-danger

引入提交：`dca045f5`（2026-10-17）

通知的危险级只有 `danger` 一个名字：`Notification::danger` 与 browser runtime 的失败提示都写它，文档也只写它。SDUI 原来另外把 `level("error")` 当作危险级打断读屏，`notification.css` 也给 `[data-level="error"]` 配了危险色，这个取值不在合同里。现在两处别名删除，level 只有 `info`、`success`、`warning`、`danger` 四个取值。

| 改动 | 迁移 |
|---|---|
| `Notification::level("error")` 不再按危险级推断 `assertive`，也没有危险色 | 改用 `Notification::danger(title)` 或 `level(LEVEL_DANGER)` |
| `notification.css` 删除 `.kxed-notification[data-level="error"]` 选择器 | 自写 `NotificationRenderer` 输出 `data-level="error"` 的改为 `data-level="danger"`；主题样式里针对 `error` 的覆盖改写到 `danger` |

```bash
rg -n 'level\("error"\)|data-level="error"' -g '*.rs' -g '*.css' -g '*.ts'
```

改前：

```rust
Notification::make("Payment failed").level("error").send(ctx);
```

改后：

```rust
Notification::danger("Payment failed").send(ctx);
```

## sdui-size-closures

引入提交：`dca045f5`（2026-10-17）

SDUI 的 `size` 原来有两种签名：Button、Action 与 Link 收 `impl IntoClosure<Size>`，展示类组件只收 `Size`，同一个 Tag 上 `color` 收闭包、`size` 只收值，表格单元格里按行数据决定尺寸的 `.size(|ctx| ..)` 只在按钮上能编译。现在全部组件的 `size` 收 `impl IntoClosure<Size>`，Modal 与 Drawer 收 `impl IntoClosure<OverlaySize>`，`Avatar::color` 与其他组件的 `color` 一样收 `impl IntoClosure<Color>`；`Size::Sm` 这类值的写法照常编译，渲染结果不变。

| 改动 | 迁移 |
|---|---|
| Tag、Badge、Avatar、Progress、RingProgress、Spin、Skeleton、Pagination、Wizard、Infolist 与 schema 字段的 `size` 改收 `impl IntoClosure<Size>`；Modal 与 Drawer 的 `size` 改收 `impl IntoClosure<OverlaySize>`；`Avatar::color` 改收 `impl IntoClosure<Color>` | 传值的调用不需要改；把这些方法当作 `fn(Self, Size) -> Self` 函数指针传递的代码改写成闭包 |
| 公开字段 `Field::size` 的类型由 `Size` 改为 `Closure<Size>` | 自定义字段直接读写 `field.size` 的代码改为 `field.size.get(ctx)` 读取、`Closure::value(size)` 写入，或改用 `size(..)` builder |

```bash
rg -n '\.size\b[^(]' -g '*.rs'
```

改前：

```rust
let tag = Tag::make(status.label()).color(move |_: &ClosureCtx| status.color());
```

改后：

```rust
let tag = Tag::make(status.label()).color(move |_: &ClosureCtx| status.color()).size(move |_: &ClosureCtx| status.size());
```

## test-child-variables

引入提交：`dca045f5`（2026-10-17）

测试父进程交给子进程的变量原来与服务变量同形，`KXED_TEST_TASK_WORKER_HOST` 读起来像本机要设的 worker 地址。现在这类只由测试父进程写入、子进程读取的变量在域词后带 `_CHILD_`；服务变量（如 `KXED_TEST_TASK_DATABASE_URL`）不变。

| 改动 | 迁移 |
|---|---|
| `KXED_TEST_TASK_WORKER_HOST`、`KXED_TEST_TASK_WORKER_DIRECTORY`、`KXED_TEST_TASK_WORKER_NAMESPACE`、`KXED_TEST_TASK_WORKER_SHUTDOWN_MS` 改名 `KXED_TEST_TASK_CHILD_WORKER_*` | 复制了 kxed 多进程测试写法的应用测试改用新名 |
| `KXED_TEST_TASK_CRON_WORKER` 改名 `KXED_TEST_TASK_CHILD_CRON_WORKER`，`KXED_TEST_TASK_REMOTE_RECEIVER` 改名 `KXED_TEST_TASK_CHILD_REMOTE_RECEIVER` | 同上 |
| `KXED_TEST_PRESENCE_CRASH_STORAGE`、`KXED_TEST_PRESENCE_CRASH_ADDR`、`KXED_TEST_PRESENCE_CRASH_NAME`、`KXED_TEST_PRESENCE_CRASH_SEED` 改名 `KXED_TEST_PRESENCE_CHILD_*` | 同上 |

```bash
rg -n 'KXED_TEST_TASK_WORKER_|KXED_TEST_TASK_CRON_WORKER|KXED_TEST_TASK_REMOTE_RECEIVER|KXED_TEST_PRESENCE_CRASH_' -g '*.rs' -g '*.sh'
```

改前：

```rust
let host: u32 = std::env::var("KXED_TEST_TASK_WORKER_HOST")?.parse()?;
```

改后：

```rust
let host: u32 = std::env::var("KXED_TEST_TASK_CHILD_WORKER_HOST")?.parse()?;
```

## fly-account-signed-out

引入提交：`e9dba68e`（2026-10-17）

登录中的会话已不成立（账户被删除或停用、安全戳已更换、认证记录被撤销）时，Fly 账户页的资料、改密、TOTP 与租户切换表单原来报 401 `InvalidCredentials`（「用户名或密码错误」），用户这次并没有输入凭据。现在这条路径是新变体 `AccountError::SignedOut`：仍是 401，结论页说明登录已结束、链接到登录页。`fly user delete` 在删除后撤销认证记录，账户页分不出会话是被删除、撤销还是到期结束的，三者同一结论；`NotFound` 只在会话校验之后、service 调用之前账户被删除的竞态窗口出现。三个出口的状态码集中在 [FLY 的 AccountError 的出口](FLY.md#accounterror-的出口)。

| 改动 | 迁移 |
|---|---|
| 新增 `AccountError::SignedOut`，只由宿主账户页产生，service 实现不返回；认证层的 `AuthError::Unauthorized`（已签发的记录或身份不再成立，例如换租户时记录已被撤销）在账户页也转成它，原来是 `InvalidCredentials`；账户页 401，`FlyAdmin` 401，Resource 页 `ResourceErrorKind::Denied` | 按 `Invalid credentials` 文案断言「会话失效后提交账户表单」的用例改按 `Your sign-in has ended`；自己 `match` `AccountError` 的代码给新变体一个分支 |
| 租户切换表单提交空的或超长的租户 id 时返回 404 `NotMember`，原来是 401 `InvalidCredentials` | 按 401 断言这种输入的用例改按 404 |
| `FlyAdmin` 与 `fly` 命令对 `InvalidCredentials` 的 422 改为显式映射，未知变体落到 500，原来未列出的变体一律 422 | 不需要改；自写 `AccountService` 的管理面仍按表里的状态码处理 |

```bash
rg -n 'Invalid credentials|AccountError::' -g '*.rs'
```

改前：

```rust
assert!(page.html.contains("Invalid credentials"));
```

改后：

```rust
assert!(page.html.contains("Your sign-in has ended"));
```

## livecell-runtime-notice-copy

引入提交：`bc12a8f2`（2026-10-17）

浏览器 runtime 自建的五个提示（page 失效、离开守卫、提交超限、命令失败与新增的仍在等待）原来各有一种文案写法：失效提示经 `Layout::expired_notice` 写一种语言，其余三个靠 Fly 手写 data 属性，缺项回到中文，只用 runtime 或 SDUI 的英文页面因此弹出中文提示。现在 `Layout::document` 按 page locale 从 engine 内置目录（en 与 zh-CN，其他语言用英文）把五组文案写到 page root，属性 `data-livecell-<组>-<项>`、FTL key `livecell-<组>-<项>` 与元素 id、class 用同一组名字，runtime 缺省改为英文；更近的祖先写同名属性只覆盖那一项。规则见 [LIVECELL 内置提示的文案](LIVECELL.md#内置提示的文案)。命令失败通知改挂进页面已有的通知栈，收起时播放离场动画。离开守卫一组的属性、key 与 id 随后改名，现行写法见 [livecell-leave-names](#livecell-leave-names)。

| 改动 | 迁移 |
|---|---|
| `Layout::expired_notice(title, message, action)` 删除 | 不写也会按 page locale 给出英文或中文；要换全站文案时用 `Layout::with_document` 改写 `main` slot 上的 `data-livecell-expired-title`、`-message` 与 `-action` |
| 命令失败文案属性 `data-livecell-failed-*` 改为 `data-livecell-command-failed-*`，通知 id `lc-livecell-failed` 改为 `lc-livecell-command-failed`，通知不再包一层自己的 `.kxed-notifications`，内部 class `kxed-command-failed-content`、`-title`、`-message`、`-actions` 改为 `kxed-command-notice-*` | 属性、选择器与样式覆盖按新名字改；只为本地化而写的属性可以删掉 |
| 离开守卫的说明从 `data-livecell-guard-leave` 的值移到 `data-livecell-guard-message`，`data-livecell-guard-leave` 只作布尔标记；确认对话框 id `lc-livecell-leave` 改为 `lc-livecell-guard` | 守卫元素写布尔标记，要特化说明时另写说明属性；两者与对话框 id 的现行名字见 [livecell-leave-names](#livecell-leave-names) |
| 四个提示的 runtime 缺省文案由中文改为英文 | 中文页面的 page locale 为 `zh-CN` 时文案仍是中文，不需要改；依赖中文缺省的其他语言页面在 page root 或祖先上写属性 |
| Fly 目录删除 `fly-leave-unsaved-title`、`fly-leave-unsaved`、`fly-leave-stay`、`fly-leave-discard`、`fly-form-limit-title`、`fly-form-limit-dismiss` 与 `fly-command-failed*` 四个 key，Panel 与表单不再写这些属性 | 应用目录里这些 key 的条目不再被读取，可以删除；要换文案时在页面元素上写对应属性 |
| `[data-livecell-offline]` 断开超过 1 s 才显示；Fly 断线提示条从页面顶部的 sticky 条改为视口底部的覆盖层 | 依赖提示条占位或位置的自定义样式按新位置调整 |

```bash
rg -n 'expired_notice|livecell-failed|lc-livecell-leave|guard-leave|kxed-command-failed-|fly-leave-|fly-form-limit-|fly-command-failed|kxed-fly-offline' -g '*.rs' -g '*.ftl' -g '*.css' -g '*.ts' -g '*.js' -g '*.mjs'
```

改前：

```rust
let layout = Layout::new().expired_notice("页面已失效", "请重新加载页面。", "重新加载");
let form = HtmlDiv::new()
    .data("livecell-guard-leave", "离开后修改会丢失。")
    .data("livecell-failed-title", "保存没有完成");
```

改后：

```rust
let layout = Layout::new();
let form = HtmlDiv::new()
    .data("livecell-confirm-leave", "")
    .data("livecell-leave-message", "离开后修改会丢失。")
    .data("livecell-command-failed-title", "保存没有完成");
```

## count-gauge-endings

引入提交：`3f5d158b`（2026-10-17）

NAMING 第 7 节规定当前对象数的 gauge 以名词复数结尾，形容词或分词结尾只表示 1/0 状态，上限写 `_limit`。四个 gauge 不符合：放置视图的两个成员数以分词结尾，会被读成「quorum 是否达成」的开关；死信启动扫描的条数以 `missing` 结尾；连接池上限写成 `_max_connections`，按 `_limit` 找不到。下列指标改名，取值、HELP 含义与标签不变；docs-check 拒绝非 `_total` 指标以 `active`、`open`、`required` 或 `ed`、`ing` 结尾的词收尾（`metric_names.rs` 的 `SWITCHES` 登记的 1/0 gauge 除外），也拒绝 `_max_<名词>` 写法的上限。

| 改动 | 迁移 |
|---|---|
| `kxed_placement_quorum_agreeing` 改名 `kxed_placement_quorum_agreeing_members`，`kxed_placement_quorum_required` 改名 `kxed_placement_quorum_size` | 看板与告警按新名查询；`stat` 输出的同名字段随后也改名，见 [stat-count-fields](#stat-count-fields) |
| `kxed_event_durable_handler_missing` 改名 `kxed_event_durable_handler_missing_records` | 告警与看板按新名查询 |
| `kxed_database_pool_max_connections` 改名 `kxed_database_pool_connection_limit` | 自写的连接池占用比改用新名作分母；仓库自带的 `KxedDatabasePoolNearLimit` 已同步 |

```bash
rg -n 'kxed_placement_quorum_(agreeing|required)\b|kxed_event_durable_handler_missing\b|kxed_database_pool_max_connections' -g '*.yaml' -g '*.yml' -g '*.json' -g '*.rs'
```

改前：

```promql
kxed_database_pool_connections{state="in_use"} / ignoring (state) kxed_database_pool_max_connections >= 0.9
```

改后：

```promql
kxed_database_pool_connections{state="in_use"} / ignoring (state) kxed_database_pool_connection_limit >= 0.9
```

## table-filters-open

引入提交：`3f5d158b`（2026-10-17）

SDUI 表格查询表单的展开状态原来用两个词：store 路径 `$table.<表>.filters_open`、`KEY_FILTERS_OPEN`、`TableState::filters_open_target` 写 open，谓词写 expanded。field path 是 wire 合同，按它推断谓词的读者找不到方法。现在谓词改名为与 field path 同词的 `is_filters_open`，返回值、store 路径与常量不变。

| 改动 | 迁移 |
|---|---|
| `TableState::is_filters_expanded` 改名 `TableState::is_filters_open` | 改调用处 |

```bash
rg -n 'is_filters_expanded|are_filters_open' -g '*.rs'
```

改前：

```rust
let open = state.is_filters_expanded();
```

改后：

```rust
let open = state.is_filters_open();
```

## livecell-runtime-installers

引入提交：`3f5d158b`（2026-10-17）

`LivecellRuntime` 收 `&self` 的安装器原来是裸名，`runtime.notification_renderer(r)` 读起来像取值，`LivecellPlugin` 上的同一配置项又叫 `with_notification_renderer`；`Layout` 同一个 impl 里 `endpoint`、`styles`、`scripts`、`asset_base_url` 是裸名，`with_html`、`with_document` 带 `with_`，构造器 `for_endpoint` 与 setter `endpoint` 重复。现在 NAMING 第 3 节规定消耗 `self` 的配置项写 `with_x`，收 `&self`、经内部可变性换掉已装组件的安装器写 `set_x`，下列方法按这条改名，参数与行为不变。

| 改动 | 迁移 |
|---|---|
| `LivecellRuntime` 的 `recovery(enabled)` 改名 `set_recovery_enabled(enabled)`，与 `is_recovery_enabled` 成对 | 改调用处 |
| `LivecellRuntime` 的 `host_limits`、`addressing`、`cluster_relay`、`navigation_authorizer`、`notification_renderer`、`topic_authorizer`、`upload_handler` 加 `set_` 前缀 | 改方法名；经 `LivecellPlugin` 配置的应用不受影响 |
| `Layout` 的 `endpoint`、`styles`、`scripts`、`asset_base_url` 加 `with_` 前缀；`Layout::for_endpoint(e)` 删除 | 改方法名；`Layout::for_endpoint(e)` 改为 `Layout::new().with_endpoint(e)` |

```bash
rg -n -U 'runtime(\(\))?\s*\.(recovery|host_limits|addressing|cluster_relay|navigation_authorizer|notification_renderer|topic_authorizer|upload_handler)\(|Layout::for_endpoint|Layout::new\(\)[^;]*?\.(endpoint|styles|scripts|asset_base_url)\(' -g '*.rs'
```

改前：

```rust
runtime.recovery(true);
runtime.upload_handler(handler);
let layout = Layout::new().styles([style!(file: "assets/app.css")]).asset_base_url("https://cdn.example.com/kxed");
```

改后：

```rust
runtime.set_recovery_enabled(true);
runtime.set_upload_handler(handler);
let layout = Layout::new().with_styles([style!(file: "assets/app.css")]).with_asset_base_url("https://cdn.example.com/kxed");
```

## livecell-leave-names

引入提交：`035509e5`（2026-10-17）

离开未保存表单的确认原来与认证 guard 共用 `guard` 一词：page root 上的 `data-livecell-guard` 是页面所属的认证 guard，同一元素上的 `data-livecell-guard-title` 等是离开确认的文案，表单上的 `data-livecell-guard-leave` 与 `data-livecell-guard-active` 又是两个标记。现在 `guard` 只指认证 guard；离开确认的文案组改名 `leave`，表单的开关与未保存状态各用一个不含文案前缀的名字。规则见 [LIVECELL 内置提示的文案](LIVECELL.md#内置提示的文案)。

| 改动 | 迁移 |
|---|---|
| 文案属性 `data-livecell-guard-title`、`-message`、`-stay`、`-discard` 改为 `data-livecell-leave-*`，FTL key `livecell-guard-*` 改为 `livecell-leave-*` | 页面元素上特化的文案属性与应用目录里的这几条 key 按新名字改 |
| 表单开关 `data-livecell-guard-leave` 改为 `data-livecell-confirm-leave` | 自建表单声明离开前确认时写新名字 |
| 表单的未保存状态 `data-livecell-guard-active` 改为 `data-kxed-unsaved` | 服务端写这个状态的自建表单与按它选择元素的用例、样式按新名字改 |
| 确认对话框 id `lc-livecell-guard` 改为 `lc-livecell-leave` | 选择器换成新 id |

```bash
rg -n 'livecell-guard-|lc-livecell-guard|livecellGuard(Leave|Active|Title|Message|Stay|Discard)' -g '*.rs' -g '*.ftl' -g '*.css' -g '*.ts' -g '*.js' -g '*.mjs'
```

改前：

```rust
let form = HtmlDiv::new()
    .data("livecell-guard-leave", "")
    .data("livecell-guard-message", "离开后修改会丢失。");
```

改后：

```rust
let form = HtmlDiv::new()
    .data("livecell-confirm-leave", "")
    .data("livecell-leave-message", "离开后修改会丢失。");
```

## livecell-notice-catalog

引入提交：`035509e5`（2026-10-17）

runtime 自建提示原来只取 engine 内置目录，应用为第三种语言写的 `livecell-*` 条目不生效，原地重挂切换语言后 page root 上的文案停在旧语言。现在 mount 按 page locale 逐项解析一份 `NoticeCopy`，先查应用目录里这一种语言的同名 key，再取 engine 内置目录，结果放进 `MountedPage` 的新字段 `notices`，`Layout::document` 照它写 page root；`POST {endpoint}/locale` 的响应带回新语言的同一份，浏览器在原地重挂成功后写回。规则见 [LIVECELL 内置提示的文案](LIVECELL.md#内置提示的文案)。

| 改动 | 迁移 |
|---|---|
| `MountedPage` 新增公开字段 `notices: NoticeCopy` | 自己用结构体字面量构造 `MountedPage` 的测试补上这一项，按语言取文案写 `NoticeCopy::resolve(catalog, &locale)`，不关心文案时写 `NoticeCopy::default()` |
| 应用目录里与 page locale 同语言的 `livecell-<组>-<项>` 条目覆盖内置文案 | 为替换文案写的 `Layout::with_document` 改写可以删掉，改在应用 FTL 里写同名 key |
| engine 默认通知渲染器的关闭键按 page locale 取 `livecell-notification-close`，zh-CN 页面是「关闭通知」 | 按英文 `Close notification` 断言中文页面的用例改按中文 |

```bash
rg -n 'MountedPage \{|Close notification|with_document' -g '*.rs'
```

改前：

```rust
let mounted = MountedPage { page, connection, csrf, session, guard: None, revision: 1, html, topics: Vec::new(), assets, chrome: PageChrome::default(), locale: Locale::en() };
```

改后：

```rust
let mounted = MountedPage { page, connection, csrf, session, guard: None, revision: 1, html, topics: Vec::new(), assets, chrome: PageChrome::default(), locale: Locale::en(), notices: NoticeCopy::resolve(None, &Locale::en()) };
```

## sdui-offline-notice

引入提交：`035509e5`（2026-10-17）

断线提示条原来只在 Fly 的 Panel 骨架里实现，不用 Fly 的 SDUI 页面只有 `OFFLINE_ATTRIBUTE` 常量，要自己拼外壳与样式。现在 SDUI 提供 `OfflineNotice`，Fly 的骨架改用它，文案与样式随之从 Fly 移到 SDUI。窄屏（40rem 以下）的通知栈从右上角改到视口底部，不再盖住顶栏。组件说明见 [SDUI 反馈](SDUI.md#反馈)。

| 改动 | 迁移 |
|---|---|
| 断线提示条的 class `kxed-fly-offline` 改为 `kxed-offline-notice`，样式从 Fly 的 `admin.css` 移到 SDUI 的 `offline-notice.css` | 覆盖断线条样式或按 class 选择它的代码改用 `.kxed-offline-notice` |
| Fly 目录的 `fly-offline`、`fly-offline-detail` 改为 SDUI 目录的 `sdui-offline`、`sdui-offline-detail` | 应用目录里为第三种语言写的这两条 key 改用新名字 |
| 40rem 以下 `.kxed-notifications` 贴视口底部，`OfflineNotice` 显示期间回到顶部 | 依赖窄屏通知栈贴顶的自定义样式按新位置调整 |

```bash
rg -n 'kxed-fly-offline|fly-offline' -g '*.rs' -g '*.ftl' -g '*.css' -g '*.mjs'
```

改前：

```rust
let mut banner = HtmlDiv::new().class("kxed-fly-offline");
for (name, value) in StateAttrs::offline().pairs() {
    banner = banner.attr(name, value);
}
let banner = banner.hidden(true).aria("hidden", "true").child(ctx.render(Alert::warning(title).banner()));
```

改后：

```rust
let banner = ctx.render(OfflineNotice::make());
```

## fly-panel-account-menu

引入提交：`ff8eeeae`（2026-10-17）

Fly Panel 原来不设 `tools` 时顶栏末端是空的，每个应用都要自己拼一份用户菜单；SDUI 的 `TenantSwitcher` 只能生成导航链接，接不上 Fly 只收 POST 的租户切换路由，在 Panel 里点了只得到 403 结果页。现在 `PanelAccess::account_links` 给出地址时，Panel 缺省渲染用户菜单，成员租户多于一个时另挂租户切换器，条目链到新增的切换确认页，确认表单 POST 后才经账户 service 变更可信身份；`FlyAccounts` 给出自己的账户路由。规则见 [FLY 的 Panel](FLY.md#panel) 与 [SDUI 的页面文案与 Document](SDUI.md#页面文案与-document)。

| 改动 | 迁移 |
|---|---|
| `UserMenu::role(..)`、`roles(..)` 改名 `subtitle(..)`、`subtitles(..)`，含义不变：菜单头显示名下方的说明文字，避免与 ARIA 的 `role` 同名 | 调用处改名 |
| 用 `FlyAccounts` 的 Panel 不设 `tools` 时顶栏多出缺省账户菜单：用户菜单链到账户页与退出确认页，多租户时加租户切换器 | 用 `tools` 手写账户菜单的应用可以删掉它改用缺省菜单；仍设 `tools` 时它替换缺省菜单；不要顶栏菜单时调 `Panel::without_account_menu()` |
| `PanelAccess` 新增有缺省实现（`None`）的 `account_links`，返回 `AccountLinks` | 自写的 `PanelAccess` 不需要改；要缺省菜单时返回账户页、退出确认页与切换确认页的地址 |
| `{base}/tenant` 新增 GET：`?tenant=<id>` 是切换确认页，`routes` 命令对它列出 GET 与 POST | 不需要改；应用不要在这个路径上挂自己的 GET |
| `TenantSwitcher` 新增提交式条目 `submit_to(TenantSubmit::new(action, csrf))` 与导航式条目的 `external()` | 不需要改；提交式条目只用于宿主自己渲染、能在同一个请求里取得 session CSRF 令牌的普通 HTTP 页面，Fly Panel 里切换租户走确认页，见 [fly-panel-account-links](#fly-panel-account-links) |
| `TenantSwitcher` 标识不合法的条目由无角色的 `<span aria-disabled>` 改为 `role="menuitem"`、`tabindex="-1"`；有标题时条目包进 `role="group"` 的 `.kxed-tenant-switcher-group`，标题是分组的名字；空态、`UserMenu` 的菜单头与条目容器写 `role="none"`，分隔线写 `role="separator"` | 按面板直接子元素写的选择器与样式覆盖改按新结构 |

```bash
rg -n 'UserMenu|TenantSwitcher|\.roles?\(|\.tools\(|kxed-tenant-switcher-panel >' -g '*.rs' -g '*.css' -g '*.mjs'
```

改前：

```rust
let panel = Panel::new("admin", "/t/{tenant}", accounts.clone()).tools(move |ctx, _viewer, profile| {
    ctx.render(UserMenu::from_profile(profile).role("Owner").link(Link::make("Account", "/account/profile").external()))
});
```

改后，改用缺省账户菜单：

```rust
let panel = Panel::new("admin", "/t/{tenant}", accounts.clone());
```

改后，仍用 `tools` 自己拼菜单：

```rust
let panel = Panel::new("admin", "/t/{tenant}", accounts.clone()).tools(move |ctx, _viewer, profile| {
    ctx.render(UserMenu::from_profile(profile).subtitle("Owner").link(Link::make("Account", "/account/profile").external()))
});
```

## fly-account-challenge-expired

引入提交：`ff8eeeae`（2026-10-17）

Fly 两步验证挑战失效时原来报 401 `InvalidCredentials`（「Invalid credentials」），用户这次没有输错密码或验证码，却以为是自己输错了；auth JSON 两步登录的同一情形是 401 `invalid_login_challenge`。现在这条路径是新变体 `AccountError::ChallengeExpired`：仍是 401，结论页说明验证已过期或账户状态已变化、链接到登录页重新输入密码。规则见 [FLY 的账户与会话](FLY.md#账户与会话)，三个出口的状态码见 [AccountError 的出口](FLY.md#accounterror-的出口)。这个变体后来改名 `ChallengeInvalid`，见 [fly-account-challenge-invalid](#fly-account-challenge-invalid)。

| 改动 | 迁移 |
|---|---|
| 新增 `AccountError::ChallengeExpired`，只由宿主账户页产生，service 实现不返回；挑战页在 session 里没有挑战、挑战过期、签发后账户被删除、停用或换了安全戳时返回它，原来是 `InvalidCredentials`；账户页 401，`FlyAdmin` 401 code `invalid_login_challenge`，Resource 页 `ResourceErrorKind::Denied` | 按 `Invalid credentials` 断言挑战失效的用例改按 `The sign-in verification has expired`；`AccountError` 带 `#[non_exhaustive]`，应用里 `match` 它的通配分支会接住新变体，要单独呈现时再加分支 |
| service 的 `challenge` 返回 `Denied`（核对之后安全戳才被换）时，挑战页作废挑战并呈现 `ChallengeExpired`，原来留在挑战表单上显示 403 | 不需要改；自写 service 照旧在安全戳不符时返回 `Denied` |
| 签发认证记录时 auth 的 validator 不再接受 principal（service 放行之后账户才被停用、删除或换了安全戳）：登录页由 401 `SignedOut` 结论页改为留在登录表单上的 `InvalidCredentials`，挑战页由保留已通过挑战的「继续登录」改为作废挑战的 `ChallengeExpired` | 不需要改 |
| auth `invalid_login_challenge` 的消息由 `login challenge is invalid or expired` 改为 `login challenge is invalid or expired, or the account has changed; sign in again`，code 与状态码不变 | 按消息全文断言的用例改按 code 判断 |

```bash
rg -n 'Invalid credentials|AccountError::|login challenge is invalid' -g '*.rs'
```

改前：

```rust
assert!(page.html.contains("Invalid credentials"));
```

改后：

```rust
assert!(page.html.contains("The sign-in verification has expired"));
```

## stat-count-fields

引入提交：`ef6fe9ce`（2026-10-18）

[count-gauge-endings](#count-gauge-endings) 与 [connection-metric-names](#connection-metric-names) 改了 gauge 名，`stat --remote` 的节点快照与 Resident 的指标快照仍用改名前的词：`resident.active` 对应的指标已是 `kxed_resident_instances`，`quorum_required` 读起来像 1/0 开关，实际是 `kxed_placement_quorum_size`。现在 NAMING 第 7 节规定快照里与 gauge 读同一个值的计数与上限字段用该 gauge 的名词，下列字段改名，取值不变。

| 改动 | 迁移 |
|---|---|
| `/stat` 与 `stat --remote --json` 的节点快照：`connections.open` 改为 `connections.in_flight`，`resident.active`、`resident.instances_limit` 改为 `resident.instances`、`resident.instance_limit`，`resident.placement.quorum_agreeing`、`quorum_required` 改为 `quorum_agreeing_members`、`quorum_size` | 读这些键的脚本与 jq 表达式改用新键；滚动升级期间新旧版本混跑时，新版命令读到旧版进程的快照会把该节点显示为错误行，`--cluster` 由新版进程收集时旧版成员同样是错误行、由旧版进程收集时整条命令失败，全部进程升级后恢复 |
| `stat --remote` 的表格列与 `--json` 的 `total.conn_open` 改为 conn_in_flight，现名 `connections_in_flight`，见 [stat-total-keys](#stat-total-keys) | 按列名或 `total` 键取值的脚本改名 |
| `ResidentMetricsSnapshot` 的 `active`、`instances_limit` 改为 `instances`、`instance_limit`；`PlacementMetricsSnapshot` 的 `quorum_agreeing`、`quorum_required` 改为 `quorum_agreeing_members`、`quorum_size` | 改字段访问 |

```bash
rg -n '\b(instances_limit|quorum_agreeing|quorum_required|conn_open)\b|resident\.active\b|connections\.open\b|metrics_snapshot\(\)\s*\.active\b' -g '*.rs' -g '*.sh' -g '*.json' -g '*.yaml' -g '*.yml'
```

改前：

```bash
./app stat --remote --json | jq '.nodes[].stat | [.connections.open, .resident.active, .resident.placement.quorum_required]'
```

改后：

```bash
./app stat --remote --json | jq '.nodes[].stat | [.connections.in_flight, .resident.instances, .resident.placement.quorum_size]'
```

## livecell-builtin-copy-lookup

引入提交：`6cecc2fb`（2026-10-18）、`7ec720c0`（2026-10-18）

内置文案原来有两种查找顺序：`livecell-*` 先查应用目录，`sdui-*` 与 `fly-*` 先查内置目录，应用为 en 或 zh-CN 写的同名 key 在 `with_messages` 里报 `I18nError::Duplicate`；两个通知渲染器的关闭键只读内置目录，词序也不一致。现在三类 key 走同一种顺序：应用目录里 page locale 这一种语言的同名 key，再查内置目录，最后回到英文，实现是 `kxed_livecell::i18n::builtin_text`。窄屏断线时通知栈停在断线条上方，不再跳回顶部盖住顶栏。规则见 [LIVECELL 内置提示的文案](LIVECELL.md#内置提示的文案)与 [SDUI 界面语言](SDUI.md#界面语言)。下表 render 之外的取值方法后来收成一种参数，见 [livecell-page-language](#livecell-page-language)；`livecell.i18n.default_locale` 后来并入 `i18n.default_locale`，见 [request-language](#request-language)。

| 改动 | 迁移 |
|---|---|
| `sdui-*` 与 `fly-*` 在 render 里先查应用目录里 page locale 的同名 key；`with_messages` 用新增的 `CatalogBuilder::override_sources` 装入应用 FTL，同名内置 key 由应用条目替换 | 不需要改；为替换内置文案写的 `close_label`、`title` 这类组件参数可以改写成应用 FTL 里的同名 key |
| 内置目录不覆盖的语言（如 fr）里应用没写的 `sdui-*`、`fly-*` 项回到内置英文，不再沿 runtime 目录的回退链取 `livecell.i18n.default_locale` 那种语言的内置译文 | 默认语言是 zh-CN、又要第三种语言的页面显示中文缺省文案的应用，在这种语言的 FTL 里写出需要的条目 |
| `NotificationRenderer::localized` 的回调与 `NotificationRenderer::render`、`NotificationTheme::render_in` 的第二个参数由 `&Locale` 改为 `&RenderCtx`，带着 page locale 与应用目录；三者后来改为 `new_localized`、`render(.., &Language)` 与 `render_localized`，见 [livecell-request-language](#livecell-request-language) | 回调改用 `NotificationRenderer::new_localized(\|records, language\| ..)`，`locale` 改为 `language.locale()`；直接调用的代码传 `Language`，带应用目录时取 `runtime.language(locale)` |
| SDUI 关闭键 key `sdui-close-notification` 改名 `sdui-notification-close`；engine 默认渲染器的 `livecell-notification-close` 与 SDUI 的关闭键都先查应用目录 | 应用 FTL 里写的旧 key 改名 |
| 新增 `MountCtx::catalog()`（应用目录的共享句柄，来自新增的 `I18n::shared_catalog`）、`Builtin::text_in(catalog, locale, key, args)` 与 `BuiltinMessage::text_in(catalog, locale)`；Fly 的 Panel 与 Resource 页面在 mount 时记下目录，事件里的通知、mount 期页头与错误也先查应用目录；`Panel::build_catalog` 里应用条目替换同名内置条目，应用追加的 FTL 之间重复定义仍报 `I18nError::Duplicate` | 不需要改；自写组件在事件里取内置文案时同样在 mount 时记下目录 |
| `ResourceError::localized_message` 与 `RecordError::localized_message` 的参数由 `&Locale` 改为 `(Option<&Catalog>, &Locale)` | 调用处传 mount 时记下的 `MountCtx::catalog()`，没有目录时传 `None` |
| `MountedPage::notices` 只在 `MountReason::Initial` 解析，站内导航与重挂为 `NoticeCopy::default()` | 读导航或重挂结果里 `notices` 的代码改按 `NoticeCopy::resolve(&runtime.language(locale))` 取 |
| 40rem 以下 `OfflineNotice` 的标题与说明各占一行、超出省略，高度为 `--kxed-offline-notice-block-size`；它显示时 `.kxed-notifications` 的 `bottom` 让出这个高度停在断线条上方，各浏览器相同，`bottom` 带 `--kxed-duration-mid` 过渡；窄屏通知自下而上进入；语义色条宽由 4px 改为 `--kxed-notification-bar-width`（6px） | 依赖断线时通知栈贴顶、窄屏断线条多行显示或色条 4px 的自定义样式按新值调整 |

```bash
rg -n 'sdui-close-notification|NotificationRenderer|NotificationTheme|render_in\(|\.notices|localized_message\(' -g '*.rs' -g '*.ftl'
rg -n 'kxed-notification|kxed-offline-notice|kxed-alert' -g '*.css'
```

改前：

```rust
let renderer = NotificationRenderer::localized(|records, locale| render(records, locale));
```

改后：

```rust
let renderer = NotificationRenderer::new_localized(|records, language| render(records, language.locale()));
```

## fly-account-challenge-invalid

引入提交：`7ec720c0`（2026-10-18）

`AccountError::ChallengeExpired` 覆盖的情形不只是过期：session 里没有挑战、签发后账户被删除、停用或换了安全戳、service 的 `challenge` 核对时返回 `Denied`，挑战页都呈现为它；它转成 `AppErr` 的 code 与 auth JSON 两步登录的同一结论都叫 `invalid_login_challenge`。变体改名 `ChallengeInvalid`，与 code 同一读法；状态码、文案与恢复入口不变。规则见 [FLY 的账户与会话](FLY.md#账户与会话)。

| 改动 | 迁移 |
|---|---|
| `AccountError::ChallengeExpired` 改名 `AccountError::ChallengeInvalid` | 调用处与 `match` 分支改名 |
| Fly 目录 key `fly-account-challenge-expired` 改为 `fly-account-challenge-invalid`，en 与 zh-CN 文案不变 | 应用目录里为第三种语言写的这条 key 改用新名字 |

```bash
rg -n 'ChallengeExpired|fly-account-challenge-expired' -g '*.rs' -g '*.ftl'
```

改前：

```rust
let invalid = matches!(error, AccountError::ChallengeExpired);
```

改后：

```rust
let invalid = matches!(error, AccountError::ChallengeInvalid);
```

## fly-panel-account-links

引入提交：`7ec720c0`（2026-10-18）

`AccountLinks` 的字段原来叫 `sign_out` 与 `switch_tenant`，与 `FlyAccounts` 的路由段 `logout`、`tenant` 不同名；只想在顶栏多放一个入口时，`tools` 要连缺省菜单一起重写；退出与切换确认页的「Back to panel」只回到租户首页，切换确认页也不写当前租户；缺省菜单把全部成员租户放进每次 render，切换确认页为核对一个租户拉取全部成员资格。现在字段与路由段同名，`topbar_item` 追加条目，确认页回到打开菜单时的页面并写出当前租户，顶栏只列一部分租户，确认页按租户单条核对。Fly Panel 里切换租户统一走确认页，`TenantSwitcher::submit_to` 只用于宿主自己渲染的普通 HTTP 页面。规则见 [FLY 的 Panel](FLY.md#panel) 与 [FLY-DESIGN 的账户、租户与管理设置](FLY-DESIGN.md#账户租户与管理设置)；顶栏条目、成员租户核对与账户页租户组的现行写法见 [fly-topbar-ctx](#fly-topbar-ctx)。

| 改动 | 迁移 |
|---|---|
| `AccountLinks` 的字段 `sign_out`、`switch_tenant` 改名 `logout`、`tenant` | 自写 `PanelAccess::account_links` 的构造处与读这两个字段的代码改字段名 |
| 新增 `Panel::topbar_item(..)`，在缺省账户菜单（或 `tools`）之前追加顶栏条目；新增 `AccountLinks::menu(ctx, profile, return_to)`，给出缺省菜单的顶栏槽位 | 只为多放一个入口而用 `tools` 重写整个菜单的应用改用 `topbar_item`；仍用 `tools` 时可以组合缺省菜单的槽位 |
| 缺省菜单的退出与切换链接带 `return_to=<当前页>`；`{base}/logout` 与 `{base}/tenant` 的 GET 确认页「Back to panel」回到它，只接受本站绝对路径，其余回落到租户首页；切换确认页写出当前租户 | 不需要改 |
| 顶栏切换器最多列 5 个租户，当前租户排最前，更多时末项「View all tenants」链到账户页；SDUI `TenantSwitcher` 新增 `more(Link)` | 不需要改 |
| `AccountService` 新增有缺省实现的 `find_tenant(viewer, tenant)`，切换确认页只经它核对所选与当前租户；`SeaOrmAccountService` 按主键单条查询 | 自写 service 不需要改；成员租户很多时覆写成单条查询 |
| 账户页的租户组带「Tenants」标题，当前租户写在组内，组内的切换按钮之间不画分隔线；退出表单带「Session」标题，没有别的租户时当前租户写在这一组；SDUI `AccountForm` 新增 `note(..)` 与 `continues()`，Fly 目录新增 `fly-account-all-tenants` 与 `fly-account-session` | 按账户页结构写的断言与样式覆盖按新结构调整；应用目录里为第三种语言补这两条 key |
| 租户切换条目的悬停与键盘焦点底色不再作用于当前租户与不可用租户，当前租户悬停用 `--kxed-primary-light-hover` | 覆盖 `.kxed-tenant-switcher-item:hover` 的样式按新选择器调整 |

```bash
rg -n 'AccountLinks|sign_out|switch_tenant|\.tools\(|kxed-tenant-switcher-item' -g '*.rs' -g '*.css'
```

改前：

```rust
let links = AccountLinks { profile: "/account/profile".into(), sign_out: "/account/logout".into(), switch_tenant: "/account/tenant".into() };
let panel = Panel::new("admin", "/t/{tenant}", accounts.clone()).tools(move |ctx, _viewer, profile| ctx.render(UserMenu::from_profile(profile).link(Link::make("Help", "/help"))));
```

改后：

```rust
let links = AccountLinks { profile: "/account/profile".into(), logout: "/account/logout".into(), tenant: "/account/tenant".into() };
let panel = Panel::new("admin", "/t/{tenant}", accounts.clone()).topbar_item(|ctx, _viewer, _profile| ctx.render(Link::make("Help", "/help").external()));
```

## fly-account-landing

引入提交：`7ec720c0`（2026-10-18）

Fly 登录（含两步验证）完成后原来总是去 `home(None)`：home 含 `{tenant}` 时落在账户页，用户要先手动选租户，未登录时打开的页面也找不回来。现在未登录的浏览器打开要求身份的地址时被送到带 `return_to` 的登录页，登录完成回到原地址，地址写的租户经账户 service 进入；没有原地址且账户只属于一个租户时直接进入它。规则见 [FLY 的账户与会话](FLY.md#账户与会话)；登录页的登记入口与 guard 范围的现行写法见 [auth-login-page](#auth-login-page)。

| 改动 | 迁移 |
|---|---|
| 登录与挑战通过后的 303 落点：有原地址时去原地址；没有原地址、账户只属于一个租户时去那个租户的 home 并写入会话租户；其余仍去 `home(None)` | 按 `/account/profile` 断言登录跳转的用例与脚本改按新落点；只属于一个租户的账户登录后不必再提交 `{base}/tenant` |
| `{base}/login` 的 GET 接受 `?return_to=<站内地址>`，只认本站绝对路径，账户路由本身与站外地址忽略 | 应用自己的登录链接可以带上它 |
| `required` 路径上不带 bearer token 的 GET、HEAD 页面导航（`Accept` 含 `text/html`）在未登录时由认证层 302 到 `{base}/login?return_to=<原路径与查询串>`，不再是 401 JSON；`FlyAccountPlugin` 在 build 期经新增的 `AnonymousPaths::redirect_guests_to` 登记这个登录页，接口请求、表单提交与带 bearer 的请求仍是 401 | 断言浏览器打开后台地址得到 401 的用例改按 302 与 `Location` 断言 |
| 首屏结果页在 Fly 账户路由已装、访客未登录且状态是 401 或 403 时，第一个出口是「Sign in to continue」，链到带本页地址的登录页；未登录访客不再得到去账户页换租户的出口；结果页目录新增 `livecell-failure-sign-in` | 按结果页出口写的断言按新出口调整 |

```bash
rg -n '/account/profile|account/tenant|livecell-failure-' -g '*.rs' -g '*.sh' -g '*.mjs'
rg -n 'StatusCode::UNAUTHORIZED|\b401\b' -g '**/tests/**' -g '*tests.rs' -g '*.sh' -g '*.mjs'
```

改前：

```rust
assert_eq!(signed_in.location.as_deref(), Some("/account/profile"));
```

改后：

```rust
assert_eq!(signed_in.location.as_deref(), Some("/t/acme/orders"));
```

## auth-login-page

引入提交：`b1ba3aad`（2026-10-18）

未登录跳转原来有两个同名入口：路由 layer `redirect_guests_to(login)` 只用在 anonymous 路径上、对任何方法的 HTML 请求 302 并带 `next`；`AnonymousPaths::redirect_guests_to(login, parameter)` 只能在 plugin 的 `build` 里调用，全应用只有一个登录页，不区分 guard，登录页漏登记匿名时每次打开都 302 回自己。auth README 的登录后跳回示例也放过 `/%09/evil.example` 这类被浏览器删掉 TAB 后变成 `//evil.example` 的地址。现在只有一种语义：登录页按 guard 登记，应用一行 `AuthPlugin::redirect_guests_to(login)`，plugin 用 `AnonymousPaths::register_login_page(guard, login)`，回原地址的参数统一为 `return_to`，回跳地址用 `kxed_core::local_return_path` 校验。规则见 [AUTH 的签发与使用](AUTH.md#签发与使用) 与 [auth README 的未登录跳转](../plugins/auth/README.md#服务端渲染页面的未登录跳转)；应用侧入口后来改名 `with_login_page`，回原页的 session 写法见 [login-page-intended](#login-page-intended)；plugin 侧后来改为在 `declare` 里发布登录页，见 [login-page-registration](#login-page-registration)。

| 改动 | 迁移 |
|---|---|
| 路由 layer `kxed_plugin_auth::redirect_guests_to(login)` 与 `RedirectGuests`、`RedirectGuestsService` 删除；`AuthPlugin::redirect_guests_to(login)`（`auth.default_guard`）与 `AuthGuard::redirect_guests_to(login)` 登记 guard 的登录页，这个 guard 的 `required` 路径上未登录的 GET、HEAD 页面导航由认证层 302 | 删掉页面路由组上的 layer，在 `AuthPlugin` 或对应的 `AuthGuard` 上登记登录页；为挂 layer 放进 `auth.anonymous_paths` 的页面路径移出，保持 `required` |
| 回原地址的查询参数由 `next` 改为 `return_to`；浏览器表单提交（POST）不再 302 到不带原地址的登录页，而是 401 | 登录 handler 改读 `return_to`，跳回前用 `local_return_path` 校验，不合格时回落到缺省页；结构体字段、`Query<HashMap>` 的键、表单隐藏字段与模板里的 `next` 一并改名，旧名不会编译失败，只是每次都回落到缺省页 |
| `AnonymousPaths::redirect_guests_to(login, parameter)` 改名 `AnonymousPaths::register_login_page(guard, login)`，`guard` 为 `None` 时是 `auth.default_guard`，参数名固定为 `return_to`，每个 guard 至多一个登录页，登录页自动按精确路径匿名 | 自写 plugin 改调新名字并传入登录页所属 guard，删掉只为登录页写的 `register_exact` |
| 登录页与 `auth.required_paths` 的某一条同名时 `config check` 与启动报同一个配置错误；登录页登记给未声明的 guard 时启动失败 | 从 `auth.required_paths` 删掉登录页 |
| 某个路径的 primary guard 没有登录页时，未登录的页面导航由 302 改回 401：Fly 登录页只接住账户所属 guard 的路径，已登录 Fly 的管理员打开另一个 guard 的页面不再 302 到 Fly 登录页再被送回、形成重定向循环 | 另一个 guard 也要跳转时为它登记自己的登录页 |

```bash
rg -n 'redirect_guests_to|RedirectGuests|\bnext\b' -g '*.rs' -g '*.html' -g '*.ts'
```

改前：

```rust
let pages = Router::new().route("/orders", get(orders)).layer(redirect_guests_to("/login"));
fn after_login(next: Option<&str>) -> Redirect { Redirect::to(next.filter(|path| path.starts_with('/') && !path.starts_with("//")).unwrap_or("/dashboard")) }
```

改后：

```rust
let auth = AuthPlugin::new().with_database(accounts).with_sessions().with_login_page("/login");
fn after_login(return_to: Option<&str>) -> Redirect { Redirect::to(return_to.and_then(local_return_path).unwrap_or("/dashboard")) }
```

## fly-topbar-ctx

引入提交：`b1ba3aad`（2026-10-18）

顶栏末端原来有 `tools`（替换缺省菜单）与 `topbar_item`（追加）两个名词，闭包都拿不到当前页地址，自己组合 `AccountLinks::menu` 时只能传 `None`，确认页的「返回」退回租户首页；会话过期后打开确认页或账户页转到不带原页地址的登录页；`AccountService::find_tenant(viewer, tenant)` 核对成员资格，管理面同名的 `find_tenant(id)` 却只看租户是否存在；Panel 每次 mount 与登录落点都全量读取成员租户，账户页为每个租户各渲染一张切换表单。现在顶栏只有 `topbar_item` 一种写法，闭包收 `TopbarCtx`；成员核对改名 `find_member_tenant`；成员租户按上限读取，账户页的租户组有上限与搜索。规则见 [FLY 的 Panel](FLY.md#panel) 与 [FLY 的账户与会话](FLY.md#账户与会话)；`ViewerProfile` 租户字段与搜索框文案 key 的现行写法见 [login-page-intended](#login-page-intended)。

| 改动 | 迁移 |
|---|---|
| `Panel::tools` 删除；`Panel::topbar_item` 的闭包由 `(&RenderCtx, &Viewer, &ViewerProfile)` 改为 `(&RenderCtx, &TopbarCtx)`，`TopbarCtx` 给出 `viewer()`、`profile()`、本页地址 `return_to()` 与 `account_menu(ctx)` | 追加条目的闭包改收 `topbar`，从它取 viewer 与资料；原来用 `tools` 替换菜单的写 `.without_account_menu().topbar_item(..)` |
| `AccountLinks::menu(ctx, profile, return_to)` 不再公开，改用 `TopbarCtx::account_menu(ctx)`，槽位里的链接总是带回本页地址；`without_account_menu()` 之后仍能取到 | 自己组合缺省菜单的顶栏改调 `topbar.account_menu(ctx)` |
| 缺省菜单的「Account」链接带 `?return_to=<当前页>`；`{base}/profile` 接受 `return_to`，「Back to panel」回到它 | 按 `href="/account/profile"` 断言顶栏的用例改按带 `return_to` 的地址断言 |
| 会话已失效时 `{base}/tenant`、`{base}/logout` 与 `{base}/profile` 的 GET 转到 `{base}/login?return_to=<原页>`（原页地址通过校验时），不再是不带参数的登录页 | 按 `Location: /account/login` 断言这三个页面的用例在请求带 `return_to` 时改按新地址断言 |
| `AccountService::find_tenant(viewer, tenant)` 改名 `AccountService::find_member_tenant(viewer, tenant)`，`SharedAccountService` 同步；管理面的 `find_tenant(id)` 不变 | 自写 service 覆写的方法与调用处改名 |
| `AccountService` 新增有缺省实现的 `tenants_capped(viewer, search, limit)` 与筛选函数 `cap_tenants`；`FlyAccounts` 的 `ViewerProfile` 只带当前租户与另外至多 `MENU_TENANT_LIMIT + 1` 个成员租户，登录落点判定单一租户只取两个 | 自写 service 不需要改；成员租户多时覆写成带上限的查询；读 `ViewerProfile::menu_tenants` 当作全部成员租户的代码改调 `tenants` |
| 账户页的租户组至多列 20 个可切换的租户，更多或带 `?search=` 时给出搜索框；Fly 目录新增 `fly-account-search-tenants`、`fly-account-tenant-search`、`fly-account-tenants-capped` 与 `fly-account-no-tenant-match` | 应用目录里为第三种语言补这四条 key |

```bash
rg -n '\.tools\(|topbar_item\(|links\.menu\(|find_tenant\(' -g '*.rs'
```

改前：

```rust
let panel = Panel::new("admin", "/t/{tenant}", accounts).tools(move |ctx, _viewer, profile| Html::fragment(links.menu(ctx, profile, None)));
let chosen = accounts.find_tenant(&viewer, "acme").await?;
```

改后：

```rust
let panel = Panel::new("admin", "/t/{tenant}", accounts).without_account_menu().topbar_item(|ctx, topbar| Html::fragment(topbar.account_menu(ctx)));
let chosen = accounts.find_member_tenant(&viewer, "acme").await?;
```

## livecell-page-language

引入提交：`17bb7bee`（2026-10-18）

render 之外取文案原来有三种参数形状：`Builtin::text_in(catalog, locale, ..)` 与 `ResourceError::localized_message(catalog, locale)` 收目录加 locale，`Validator::run_localized` 与 `FormState::submit_localized` 只收 locale，render 里另有 `Builtin::resolve(ctx, ..)` 与 `localized_message_in(ctx)`。组件因此要把 `MountCtx::catalog()` 与 locale 分存两个字段逐处传，事件期校验固定不带应用目录，应用改写的 `sdui-rule-*` 在表单提交时不生效。Fly 应用文案另有 `Panel::catalog` 加 `build_catalog`、`kxed_livecell_fly::i18n::catalog()` 加 `with_catalog`、`with_messages` 三种接线。现在取文案只收一种参数 `&impl PageLanguage`：`RenderCtx`、`ClosureCtx`、`MountCtx` 与 `EventCtx` 都实现它（`Locale` 不实现它，见 [livecell-language-carrier](#livecell-language-carrier)），`EventCtx` 带着 page 的 locale 与应用目录；要在 `title`、`heading` 这类没有 ctx 的方法里取文案的组件存一份 `MountCtx::language()` 给出的 `Language`。Fly 应用文案只经 `LivecellPlugin::with_messages` 接入。规则见 [LIVECELL 内置提示的文案](LIVECELL.md#内置提示的文案)与 [SDUI 界面语言](SDUI.md#界面语言)。

| 改动 | 迁移 |
|---|---|
| `Builtin::text(locale, key)`、`text_with(locale, key, args)` 与 `text_in(catalog, locale, key, args)` 收成 `text(page, key)` 与 `text_with(page, key, args)`；`Builtin::resolve(ctx, key, args)` 与 `ClosureCtx::builtin(builtin, key, args)` 删除 | `text_in(catalog, locale, ..)`、`resolve(ctx, ..)` 与 `ctx.builtin(builtin, ..)` 改写 `builtin.text_with(ctx, ..)`，`ctx` 是所在的 `RenderCtx`、`ClosureCtx`、`MountCtx` 或 `EventCtx`；ctx 之外传 `Language`，见 [livecell-language-carrier](#livecell-language-carrier) |
| `BuiltinMessage::text(locale)`、`text_in(catalog, locale)` 与 `resolve(ctx)` 收成 `text(page)` | 同上 |
| `ResourceError::localized_message(catalog, locale)` 与 `localized_message_in(ctx)`，以及 `RecordError` 的同名两个方法，收成 `localized_message(page)` | render、mount、事件与 query 里传 `&ctx`，闭包里传 `ctx`，ctx 之外传 `Language` |
| `Text::resolve_in(catalog, locale)` 删除，`Text::resolve` 改收 `&impl PageLanguage` | 改写 `resolve(ctx)` |
| `kxed_livecell::i18n::builtin_text(app, builtin, locale, key, args)` 改为 `builtin_text(page, builtin, key, args)`，新增 `app_text(page, key, args)`；`NoticeCopy::resolve(catalog, locale)` 改为 `NoticeCopy::resolve(page)` | 调用处传 ctx；手里只有 locale 时传 `LivecellRuntime::language(locale)` 给出的 `Language`，测试里写 `NoticeCopy::resolve(&Language::from(locale))` |
| `MountCtx::catalog()` 返回 `Option<&Catalog>`，与 `RenderCtx::catalog()`、`EventCtx::catalog()` 同型；新增 `MountCtx::language()`、`EventCtx::locale()` 与 `EventCtx::catalog()` | 存 `ctx.catalog().cloned()` 与 locale 两个字段的组件删掉它们，mount 与事件里直接传 `ctx`；要在同步方法里取文案的组件改存一个 `Language` |
| `FormState::submit_localized` 删除，`FormState::submit` 与 `Validator::report` 的失败文案按 `EventCtx` 的 page locale 与应用目录取；`Validator::run_localized` 与 `ResourceError::validate_localized` 的最后一个参数由 `&Locale` 改为 `&impl PageLanguage` | `submit_localized(validator, dehydrator, ctx, &locale)` 改写 `submit(validator, dehydrator, ctx)`；`run_localized` 在事件里传 `&ctx`，API handler 传 handler 参数 `RequestLanguage`，都带上应用目录；依赖 `submit` 与 `report` 固定英文的断言按页面语言调整 |
| 首屏结果页的 `livecell-failure-*` 改按同一顺序取：应用目录里这种语言的同名 key 优先，再取结果页内置目录，第三种语言可由应用 FTL 补齐 | 不需要改；按结果页英文文案写的断言在应用改写这些 key 后按应用文案调整 |
| Fly `Panel::catalog(locale, ftl)` 与 `Panel::build_catalog()` 删除；`kxed_livecell_sdui::i18n::catalog()` 与 `kxed_livecell_fly::i18n::catalog()` 改名 `catalog_builder()` | 应用 FTL 编进 `static MESSAGES: LazyLock<Builtin>` 交给 `LivecellPlugin::with_messages(&MESSAGES)`，同名 key 替换内置条目、源表之间的重复定义由 `Builtin::new` 报 `I18nError::Duplicate`；不经 plugin 直接装 runtime 的测试写 `catalog_builder()?.override_sources(&MESSAGES.sources())?.build()` |

```bash
rg -n 'text_in\(|resolve_in\(|localized_message|submit_localized|run_localized|validate_localized|builtin_text\(|NoticeCopy::resolve|\.builtin\(|build_catalog|\.catalog\(|i18n::catalog\(\)' -g '*.rs'
```

改前：

```rust
self.catalog = ctx.catalog().cloned();
let saved = MESSAGES.text_in(self.catalog.as_deref(), &self.locale, "order-saved", &[]);
let data = form.submit_localized(&validator, &dehydrator, ctx, &self.locale);
let livecell = LivecellPlugin::new().with_catalog(panel.catalog("ja", JA_FTL).build_catalog()?);
```

改后：

```rust
let saved = MESSAGES.text(&ctx, "order-saved");
let data = form.submit(&validator, &dehydrator, ctx);
let livecell = LivecellPlugin::new().with_messages(&MESSAGES)?;
```

## livecell-language-carrier

引入提交：`6598f6f6`（2026-10-18）

page 语言原来有几种载体：`Locale` 实现 `PageLanguage` 但不带应用目录，API handler 照文档传 `&locale` 时应用改写的 `sdui-rule-*` 与 `sdui-*` 文案静默不生效；框架内部与文档用 `RenderCtx::new("", 0).with_locale(..)` 临时造一个渲染上下文充当语言；Fly 的资源名钩子只收 `&Locale`，`QueryCtx` 不带语言。只用组件库内置中文时，文档给出造空 `Builtin` 与 `with_catalog` 两种互相矛盾的写法。SDUI 的代码块与代码编辑器又把编程语言也叫 `language`。现在 ctx 之外只有 `Language` 一种值，`LivecellRuntime::language(locale)` 给出带应用目录的那份；资源名钩子与 `QueryCtx` 同收 `PageLanguage`；开了 `sdui` 的 `LivecellPlugin` 缺省装内置文案；代码语法改叫 `syntax`。规则见 [LIVECELL 的界面语言](LIVECELL.md#界面语言)与 [SDUI 界面语言](SDUI.md#界面语言)。

| 改动 | 迁移 |
|---|---|
| `Locale` 不再实现 `PageLanguage`；新增 `LivecellRuntime::language(locale)`、`Language::locale()`、`Language::catalog()` 与 `EventCtx::language()` | 传 `&locale` 取文案的地方，API handler 改用 handler 参数 `RequestLanguage`，Task 与命令改传 `&runtime.language(locale)`；测试与不需要应用目录的地方写 `&Language::from(locale)`，英文写 `&Language::default()` |
| `ResourceContract::localized_label`、`localized_plural_label` 与 `record_label` 的语言参数由 `&Locale` 改为 `&impl PageLanguage` | 实现里把参数改成 `page: &impl PageLanguage`，`MESSAGES.text(locale, key)` 改为 `MESSAGES.text(page, key)`，读语言标签写 `page.locale()` |
| `QueryCtx` 带 page 的 locale 与应用目录，实现 `PageLanguage`，新增 `locale()`、`catalog()` 与 `language()` | 在 query 里取文案直接传 `&ctx`，不必在 mount 里另存 `Language` |
| 开了 `sdui` 的 `LivecellPlugin::new()` 不接线也装组件库内置的 `en` 与 `zh-CN`（开了 `fly` 时含 Fly）；`supported` 有目录缺的语言时报错写明用 `with_messages` 补齐 | 只为装内置文案写的 `with_messages(&Builtin::new(&[])?)` 删掉；`with_catalog` 仍整份替换目录 |
| `Code::language(name)` 与 `CodeEntry::language(name)` 改名 `syntax(name)`；`CodeEditor::language(CodeLanguage)` 改为 `CodeEditor::syntax(CodeSyntax)`；HTML 上的 `data-language` 与 Prism 的 `language-*` class 不变 | 调用处与 `use` 改名 |
| `ClosureCtx::localized` 不再是 `const fn`（后来改名 `with_page_language`，见 [livecell-request-language](#livecell-request-language)） | 不需要改，除非在 `const` 上下文里调用它 |

```bash
rg -n 'record_label|localized_label|localized_plural_label|CodeLanguage|\.language\(|Locale::en\(\)\)|RenderCtx::new\(""' -g '*.rs'
```

改前：

```rust
fn localized_label(locale: &Locale) -> String { MESSAGES.text(locale, "order-label") }
let errors = ResourceError::validate_localized(&validator, &data, &viewer, &locale);
CodeEditor::make("config").language(CodeLanguage::Toml);
```

改后：

```rust
fn localized_label(page: &impl PageLanguage) -> String { MESSAGES.text(page, "order-label") }
let errors = ResourceError::validate_localized(&validator, &data, &viewer, &language);
CodeEditor::make("config").syntax(CodeSyntax::Toml);
```

## task-admit-within

引入提交：`6598f6f6`（2026-10-18）

`SqlTaskStore::admit_in` 在调用方的连接或事务里接纳，含义与 `.within(&txn)`、`delete_user_within` 相同，后缀却是 `_in`；`_in` 在别处表示「在给定的上下文、租户或范围里求值」。现在调用方事务里执行的方法统一写 `_within`，规则见 [NAMING 第 3 节](NAMING.md#3-方法与函数)。原来带截止时刻的 `TaskStore::admit_within(task, deadline)` 与 `cancel_within(.., deadline)` 按同一节「截止时刻写 `x_by(Instant)`」改名 `admit_by` 与 `cancel_by`，`within` 不再表示期限。

| 改动 | 迁移 |
|---|---|
| `TaskStore::admit_within(task, deadline)` 改名 `admit_by(task, deadline)`，`TaskStore::cancel_within(id, result, retention, actor, deadline)` 改名 `cancel_by`，行为不变 | 自己实现 `TaskStore` 或包装 store 的代码先改这两个方法名与调用处，再改下一行 |
| `SqlTaskStore::admit_in(&connection, admission)` 改名 `admit_within(&connection, admission)`，行为不变 | 调用处改名；经 `ctx.submit(task).within(&txn)` 提交的代码不需要改 |

```bash
rg -n 'admit_within\(|cancel_within\(' -g '*.rs'
rg -n 'admit_in\(' -g '*.rs'
```

改前：

```rust
let id = store.admit_in(&txn, admission).await?;
```

改后：

```rust
let id = store.admit_within(&txn, admission).await?;
```

## login-page-intended

引入提交：`f9848c3a`（2026-10-18）

登录页原来有两个名字：应用写 `AuthPlugin::redirect_guests_to(login)` 或 `AuthGuard::redirect_guests_to(login)`，plugin 写 `AnonymousPaths::register_login_page`；plugin 登记的登录页被 `auth.required_paths` 收紧时 `config check` 查不出来，只在启动时报错。不用 Fly 的 session 站点没有把 `return_to` 从 GET 登录页带到登录 POST 的写法，`AuthSessions::login` 又会清空 session，登录前存进去的原地址登录后读不到。首屏结果页的「Sign in to continue」不分 guard，装了 Fly 时一律链到 Fly 登录页，没装 Fly 时没有登录出口。Fly 账户页带搜索词时读全部成员租户再在内存里过滤，`ViewerProfile::tenants` 与 `AccountService::tenants` 同名却只带顶栏要列的几个。现在应用侧写 `with_login_page`，plugin 登记后在 `check_config` 里调 `AuthConfig::check_login_page`；登录后回原页对应 Laravel 的 `redirect()->intended()`，登录保留这一个 session key；结果页的登录出口按本页 guard 的登录页给出。规则见 [AUTH 的签发与使用](AUTH.md#签发与使用)、[auth README 的未登录跳转](../plugins/auth/README.md#服务端渲染页面的未登录跳转) 与 [FLY 的账户与会话](FLY.md#账户与会话)。plugin 登记登录页的现行写法见 [login-page-registration](#login-page-registration)，回原页的现行写法见 [login-page-auto-intended](#login-page-auto-intended)。

| 改动 | 迁移 |
|---|---|
| `AuthPlugin::redirect_guests_to(login)` 与 `AuthGuard::redirect_guests_to(login)` 改名 `with_login_page(login)`；plugin 侧仍是 `AnonymousPaths::register_login_page(guard, login)` | `.redirect_guests_to(` 改为 `.with_login_page(` |
| 新增 `AuthConfig::check_login_page(login)`：登录页不是 `is_path_rule` 接受的路径，或与 `auth.required_paths` 的某一条同名时返回配置错误；AuthPlugin 的预检与启动、Fly 的预检都用它 | 自写 plugin 的登录页改为在 `declare` 里发布，预检由 AuthPlugin 完成，见 login-page-registration 小节 |
| kxed-core 新增 `PluginDeclaration::publish(value)` 与 `ProcessLocalProbe::published::<T>()`：`declare` 里发布的值在预检与启动的 probe 里都能读到；AuthPlugin 发布 `DeclaredGuards`，`FlyAccounts::with_guard` 写了未声明的 guard 时 `config check` 与启动报同一个配置错误 | 给某个 guard 登记登录页的自写 plugin 按 login-page-registration 小节改写；自建 host 构造预检 probe 时补 `.with_published(registry.published())` |
| auth 的 `session` feature 新增登录后回原页的 session 存取（要开 `auth-session`），`AuthSessions::login` 清空 session 时保留原地址这个 key；新增 `login_url(login, target)`，`AuthGuards::login_page(guard)` 改为公开 | 自写登录页用查询串或隐藏字段把 `return_to` 带到 POST 的，改为登录成功后取回原地址，现行写法见 [login-page-auto-intended](#login-page-auto-intended)；handler、表单隐藏字段与模板里还读 `next` 的一并改掉 |
| 首屏结果页的「Sign in to continue」改链到本页 primary guard 登记的登录页，这个 guard 没有登录页时不给登录出口；只用 `with_login_page`、不装 Fly 的站点也得到这个出口 | 按结果页出口写的断言按本页 guard 调整 |
| `ViewerProfile::tenants` 改名 `ViewerProfile::menu_tenants`，字段文档写明宿主可以只给出顶栏要列的一部分 | 构造与读取处改名；要全部成员租户时调 `AccountService::tenants` |
| SeaORM 参考实现的 `tenants_capped` 带搜索词时在库里按 id 或名称过滤并截取；账户页的搜索框移到租户组标题下、列表之前，没有匹配时标题、当前租户与「Clear search」照常显示；目录 key `fly-account-tenant-search` 改名 `fly-account-tenant-name-or-id`，新增 `fly-account-clear-search` 与 `fly-account-password-changed`，改密成功后的登录页显示一次「密码已修改，请用新密码登录」 | 应用目录里改写过 `fly-account-tenant-search` 的改名，第三种语言补这三条 key；按搜索框在列表之后写的断言调整 |

```bash
rg -n 'redirect_guests_to|register_login_page|\.tenants\b|fly-account-tenant-search|\bnext\b' -g '*.rs' -g '*.ftl' -g '*.html'
```

改前：

```rust
let auth = AuthPlugin::new().with_database(accounts).with_sessions().redirect_guests_to("/login");
let shown = profile.tenants.len();
```

改后：

```rust
let auth = AuthPlugin::new().with_database(accounts).with_sessions().with_login_page("/login");
let shown = profile.menu_tenants.len();
```

## livecell-request-language

引入提交：`ad7c7b49`（2026-10-18）

页面之外取界面语言原来只写到 `LivecellRuntime::language(locale)`：API handler 要自己读请求头拼 `LocaleInputs` 再调 `negotiate_locale`，`language(locale)` 也不按 `livecell.i18n.supported` 收窄，传入集合外的语言时与页面不一致。通知渲染仍收 `&RenderCtx`，脱离 runtime 调用时要造一个空的 `RenderCtx::new("", 0)`；`LivecellRuntime::notice_copy` 收 `&Locale`；不带应用目录的语言要写 `Language::new(locale, None)`；`localized` 一个名字同时是构造器、setter 与转换。现在 HTTP handler 写参数 `RequestLanguage`，Task 与命令写 `ctx.livecell()?.language(locale)`，两者与页面同一协商、同一应用目录；通知渲染收 `Language`；`Language::from(locale)` 与 `Language::parse(tag)` 给出不带目录的一份。规则见 [Livecell 页面之外的界面语言](LIVECELL.md#页面之外的界面语言)与 [NAMING 第 3 节](NAMING.md#3-方法与函数)。`RequestLanguage` 后来移到 `kxed-plugin-i18n`，`livecell.i18n` 段并入 `i18n`，见 [request-language](#request-language)。

| 改动 | 迁移 |
|---|---|
| 新增 handler 参数 `RequestLanguage`（`kxed::plugins::livecell`），按 `kxed_locale` cookie 与 `Accept-Language` 在 `livecell.i18n.supported` 里协商，实现 `PageLanguage` | 自己读请求头再调 `runtime.language(..)` 的 handler 改为收 `language: RequestLanguage`，取文案传 `&language` |
| `LivecellRuntime::language(locale)` 先按可协商集合收窄，集合外的语言回到默认语言，与 mount 相同 | 依赖它原样保留集合外语言的代码把这种语言加进 `i18n.supported` |
| `LivecellRuntime::notice_copy(&locale)` 删除 | 改写 `NoticeCopy::resolve(&runtime.language(locale))` |
| 新增 `impl From<Locale> for Language` 与 `Language::parse(tag)` | `Language::new(locale, None)` 可以改写 `Language::from(locale)`，旧写法仍可编译 |
| `NotificationRenderer::localized` 改名 `new_localized`，回调的第二个参数由 `&RenderCtx` 改为 `&Language`；`NotificationRenderer::render` 的第二个参数同样改为 `&Language` | 回调里的 `ctx.locale()` 改为 `language.locale()`，`ctx.t(key)` 改为 `kxed_livecell::i18n::app_text(language, key, &[])`；直接调用 `render` 的代码传 `&Language::default()` 或 `&runtime.language(locale)` |
| SDUI `NotificationTheme::render_in(records, ctx)` 改名 `render_localized(records, page)`，收 `&impl PageLanguage` | 调用处改名；`render(records)` 仍固定取英文 |
| SDUI `ClosureCtx::localized(render_ctx)` 改名 `with_page_language(render_ctx)` | 调用处改名 |

```bash
rg -n 'notice_copy|NotificationRenderer::localized|render_in\(|\.localized\(|Language::new\(' -g '*.rs'
```

改前：

```rust
let renderer = NotificationRenderer::localized(|records, ctx| render(records, ctx.locale()));
let notices = runtime.notice_copy(&locale);
let html = theme.render_in(&records, &RenderCtx::new("", 0).with_locale(&locale, None));
```

改后：

```rust
let renderer = NotificationRenderer::new_localized(|records, language| render(records, language.locale()));
let notices = NoticeCopy::resolve(&runtime.language(locale.clone()));
let html = theme.render_localized(&records, &Language::from(locale));
```

## builder-and-error-names

引入提交：`ad7c7b49`（2026-10-18）

plugin 与值类型上消耗 `self` 的配置项按 [NAMING 第 3 节](NAMING.md#3-方法与函数)写 `with_x`，`FlyDatabaseAccountPlugin::panels` 与 `MigrationLock::wait` 仍是裸名；`AuthPlugin::guard`、`SeaOrmPlugin::migrate` 与 `seed` 每次登记一个业务组件，属于 [NAMING 例外表](NAMING.md#11-例外表)里的装配动词，不改。`AuthError::unavailable_by(cause, detail)` 的 `_by` 按同一节表示截止时刻，这里却是附带详情。kxed-fabric 的 `is_within_node_limit` 把 `within` 用作上限，`within` 只表示调用方事务或作用域。

| 改动 | 迁移 |
|---|---|
| `FlyDatabaseAccountPlugin::panels(register)` 改名 `with_panels(register)` | `FlyAccountPlugin::seaorm(..)?.panels(` 改为 `.with_panels(` |
| `MigrationLock::wait(duration)` 改名 `with_wait(duration)` | 调用处改名 |
| `AuthError::unavailable_by(cause, detail)` 改名 `unavailable_detailed(cause, detail)`，计数与日志不变 | 自写账户 service 或认证存储里的调用处改名 |
| kxed-fabric 的 `FabricHandle::is_within_node_limit()` 改名 `is_under_node_limit()` | 调用处改名 |

```bash
rg -n '\.panels\(|\.wait\(Duration|unavailable_by|is_within_node_limit' -g '*.rs'
```

改前：

```rust
let accounts = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/orders")?.panels(register);
let lock = MigrationLock::new("app.migrations").wait(Duration::from_secs(120));
let error = AuthError::unavailable_by(UnavailableCause::StoreQuery, error);
```

改后：

```rust
let accounts = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/orders")?.with_panels(register);
let lock = MigrationLock::new("app.migrations").with_wait(Duration::from_secs(120));
let error = AuthError::unavailable_detailed(UnavailableCause::StoreQuery, error);
```

## login-page-registration

引入提交：`81b2ac03`（2026-10-18）

自己挂载登录页的 plugin 原来要在 `build` 里调 `AnonymousPaths::register_login_page`，再在 `check_config` 里手写两段预检：`AuthConfig::check_login_page` 判 `auth.required_paths`，遍历 `probe.published::<DeclaredGuards>()` 判 guard 是否已声明；漏写一段时 `config check` 通过、启动才失败，同一 guard 经 `None` 与显式名各登记一页也只在启动时报出。现在 plugin 只在 `declare` 里发布 `LoginPageRegistration`，AuthPlugin 的 `check_config` 与启动封存用同一个判定核对应用与 plugin 登记的全部登录页（路径规则、`auth.required_paths` 收紧、未声明的 guard、同一 guard 两个登录页），再把它们按精确路径登记为匿名。登录后回原页原来只有一个不分 guard 的 session key，取出时不再校验，也不排除登录页与退出这类账户路由：一个 guard 的登录页存下的地址会被另一个 guard 的登录取走，`?return_to=/logout` 登录后立即退出，Fly 登录页带不合格的 `return_to` 时留下上一次的地址。现在原地址按本 guard 存取，写入与取出都经新增的 `return_path(raw, account_routes)` 校验，回原页的现行写法见 [login-page-auto-intended](#login-page-auto-intended)。`Published`、`ProcessLocalProbe::with_published` 与 `PluginRegistry::published` 不再从 rustdoc 隐藏，自建 host 的预检写法见 [PLUGIN 的挂进应用](PLUGIN.md#12-挂进应用)。规则见 [AUTH 的签发与使用](AUTH.md#签发与使用) 与 [auth README 的未登录跳转](../plugins/auth/README.md#服务端渲染页面的未登录跳转)。

| 改动 | 迁移 |
|---|---|
| `AnonymousPaths::register_login_page(guard, login)` 删除，plugin 改为在 `declare` 里 `publish(LoginPageRegistration::new(guard, login))`；`AuthConfig::check_login_page` 与 `DeclaredGuards` 删除，AuthPlugin 不再发布 `DeclaredGuards` | 把 `build` 里的 `register_login_page` 移到 `declare` 的 `publish(LoginPageRegistration::new(..))`，删掉 `check_config` 里为登录页写的 `check_login_page` 与遍历 `DeclaredGuards` 的两段 |
| 同一 guard 的两个登录页、不是路径规则的登录页由只在启动时报错改为 `config check` 同样报出，都是配置错误；`FlyAccountPlugin` 的 `{base}/login` 被 `auth.required_paths` 收紧时的报错改由 AuthPlugin 给出 | 按报错来源写的断言改为找 AuthPlugin 的那一条 |
| 自由函数 `remember_intended` 与 `take_intended` 改为 `AuthSessions` 的方法，原地址按 guard 存，`INTENDED_SESSION_KEY` 删除；新增 `return_path(raw, account_routes)`（facade 在 `kxed::plugins::auth`）。这两个方法的签名随后又改过，现行写法见 [login-page-auto-intended](#login-page-auto-intended) | 按 login-page-auto-intended 改写登录页与登录 handler；直接读写 `INTENDED_SESSION_KEY` 的代码改用 `take_intended`；升级前存下的原地址不再取出，登录后回到缺省页 |
| Fly 启用验证器、停用验证器与主动退出后转到的登录页和改密一样显示一次结果提示，目录新增 `fly-account-totp-enabled`、`fly-account-totp-disabled` 与 `fly-account-signed-out-by-you` | 应用目录有第三种语言的补这三条 key；按这几条路径登录页没有提示写的断言调整 |

```bash
rg -n 'register_login_page|check_login_page|DeclaredGuards|remember_intended|take_intended|INTENDED_SESSION_KEY' -g '*.rs'
```

改前：

```rust
fn declare(&self, declaration: &mut PluginDeclaration) { declaration.require_capability::<AuthCapability>(); }
fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult { ctx.require_state::<AnonymousPaths>()?.register_login_page(None, "/sign-in") }
fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult { probe.config::<AuthConfig>()?.check_login_page("/sign-in") }
if let Some(return_to) = back.return_to.as_deref() { remember_intended(&session, return_to).await?; }
let target = take_intended(&session).await?;
```

改后：

```rust
fn declare(&self, declaration: &mut PluginDeclaration) { declaration.require_capability::<AuthCapability>().publish(LoginPageRegistration::new(None, "/sign-in")); }
let target = ctx.auth_sessions()?.take_intended(&session).await?;
```

## snapshot-counter-fields

引入提交：`c0719a42`（2026-10-18）

[stat-count-fields](#stat-count-fields) 让快照里与 gauge 读同一个值的字段跟随 gauge 名，与计数器读同一个值的字段仍是改名前的指标名或过去分词：`EventMetricsSnapshot::durable_skipped_total` 对应的指标已是 `kxed_event_durable_skip_total`，`LivecellMetricsSnapshot` 里 `_reject_total` 与 `_rejected` 两种写法并存。现在 NAMING 第 7 节把这条规则扩到计数器：字段用指标名去掉 `kxed_<域>_` 前缀后的词，保留 `_total`。下列字段改名，取值不变。

| 改动 | 迁移 |
|---|---|
| `EventMetricsSnapshot::durable_skipped_total` 改名 `durable_skip_total` | 改字段访问 |
| `PlacementMetricsSnapshot` 的 `lease_expired_total`、`left_at_evicted_total` 改名 `lease_expire_total`、`left_at_evict_total` | 改字段访问 |
| `LivecellMetricsSnapshot` 的 `capacity_rejected`、`command_busy_rejected`、`upload_budget_rejected`、`session_push_lagged` 改名 `mount_capacity_reject_total`、`command_busy_reject_total`、`upload_budget_reject_total`、`session_push_lag_total` | 改字段访问 |
| management `/stat` 的 `plugins.livecell` 段：`capacity_rejected`、`command_busy_rejected` 改为 `mount_capacity_reject_total`、`command_busy_reject_total` | 读这两个键的脚本与 jq 表达式改用新键；滚动升级期间旧版进程的快照仍是旧键，全部进程升级后统一 |

```bash
rg -n '\b(durable_skipped_total|lease_expired_total|left_at_evicted_total|capacity_rejected|command_busy_rejected|upload_budget_rejected|session_push_lagged)\b' -g '*.rs' -g '*.sh' -g '*.json'
```

改前：

```rust
let skipped = events.metrics_snapshot().durable_skipped_total;
let busy = runtime.metrics_snapshot().command_busy_rejected;
```

改后：

```rust
let skipped = events.metrics_snapshot().durable_skip_total;
let busy = runtime.metrics_snapshot().command_busy_reject_total;
```

## fly-command-result-fields

引入提交：`c0719a42`（2026-10-18）

`fly tenant create`、`fly member add` 与 `fly member update` 的结果字段都叫 `changed`，NAMING 第 8 节规定动作结果字段用本动作动词的过去分词，同仓的 `retried`、`purged`、`rekeyed` 都是这样写的。三条命令的结果字段改为各自的过去分词，取值不变：这次写入了为 true，目标已是请求的状态为 false。规则见 [NAMING 第 8 节](NAMING.md#8-运维命令与参数)，命令表见 [FLY 的账户运维命令](FLY.md#账户运维命令)。

| 改动 | 迁移 |
|---|---|
| `fly tenant create` 的结果字段改为 `created` | 读 `--json` 结果的脚本改按 `created` 取值 |
| `fly member add` 的结果字段改为 `added` | 改按 `added` 取值 |
| `fly member update` 的结果字段改为 `updated` | 改按 `updated` 取值 |

```bash
rg -n 'fly (tenant create|member add|member update)' -g '*.sh' -g '*.rs' -g '*.yaml' -g '*.yml'
```

改前：

```bash
./app fly tenant create initech Initech --json | jq .changed
```

改后：

```bash
./app fly tenant create initech Initech --json | jq .created
```

## fly-storage-features

引入提交：`c0719a42`（2026-10-18）

`kxed-livecell-fly` 选 SQL 驱动的 feature 叫 `seaorm-postgres`、`seaorm-mysql`、`seaorm-sqlite`，同类的 `kxed-plugin-auth`、`kxed-plugin-session` 与 `kxed-task` 叫 `storage-<db>`。facade 的 `seaorm-<db>` 也没有转发它们，经 facade 构建的 Fly SeaORM 数据服务读不到驱动错误：数据库明确回滚的事务与连接池拒绝都按「可能已生效」提示。现在三个 feature 改为 `storage-postgres`、`storage-mysql`、`storage-sqlite`，facade 的 `seaorm-<db>` 同时打开 `kxed-livecell-fly?/storage-<db>`，`manifest-check` 拦住 crate 内以后端名结尾却不写 `storage-` 的 feature。规则见 [NAMING 第 1 节](NAMING.md#1-cratepackage二进制与目录)。

| 改动 | 迁移 |
|---|---|
| `kxed-livecell-fly` 的 feature `seaorm-postgres`、`seaorm-mysql`、`seaorm-sqlite` 改为 `storage-postgres`、`storage-mysql`、`storage-sqlite`，`seaorm` 不变 | 直接依赖 `kxed-livecell-fly` 时改 `features` 里的名字；只经 facade 使用的应用不用改 |
| facade 的 `seaorm-postgres`、`seaorm-mysql`、`seaorm-sqlite` 在开了 `livecell-fly` 时打开 Fly 的同名 `storage-<db>`：`livecell-fly-seaorm` 的 Resource 服务把回滚与连接池拒绝报为可重试的 `Failed`（`fly-error-database-failed`），日志带数据库错误码；只开 `livecell-fly` 加 `seaorm-<db>` 时 Fly 的 SeaORM 模块也随之编译 | 不需要改；按 `Unconfirmed` 断言回滚结局的用例改按 `Failed` |

```bash
rg -n 'kxed-livecell-fly.*seaorm-(postgres|mysql|sqlite)' -g '*.toml'
```

改前：

```toml
kxed-livecell-fly = { git = "https://github.com/StringKe/kxed.git", features = ["seaorm-sqlite"] }
```

改后：

```toml
kxed-livecell-fly = { git = "https://github.com/StringKe/kxed.git", features = ["storage-sqlite"] }
```

## task-declared-name-fields

引入提交：`c0719a42`（2026-10-18）

[declared-names-report](#declared-names-report) 把跨进程声明名的用户面统一叫 `name`，`kxed-task` 内部、宏生成的登记项与 `TaskRouteAdapter` SPI 仍叫 `identity`，与认证身份 `kxed::identity::Identity` 撞词：实现 SPI 的 host 作者会把 `RemoteExecuteRequest::identity` 读成认证身份。现在这些 Rust 字段与 Task 日志字段统一叫 `name`；Cron 的内部结构里任务名叫 `task`，与公开的 `CronScheduleRow::task` 一致，`name` 留给计划名。远端执行帧与控制帧按字段顺序用 postcard 编码，字段改名不改变 wire 字节，新旧版本照常混跑；SQL 表的 `identity` 列与 Redis 记录里的 `identity` 字段随后也改名，见 [task-storage-name-column](#task-storage-name-column)。

| 改动 | 迁移 |
|---|---|
| `RemoteExecuteRequest::identity` 改名 `name`，类型与位置不变 | 自己实现 `TaskRouteAdapter` 或构造这个请求的 host 与测试改字段名 |
| `#[doc(hidden)]` 的 `TaskRegistration::identity` 改名 `name`，`#[task]` 展开随之改；`CronTarget::identity` 改名 `name` | 只经 `#[task]` 声明的应用不用改；手写 `inventory::submit!` 登记 Task 或读 `Tasks` 字段的代码改字段名 |
| 日志 `Task panicked`、`remote Task handler panicked`，以及持久记录信封格式不符、无法按本版本解释的两条 error 日志，字段 `identity` 改为 `name` | 按 JSON 日志字段过滤的查询改用 `name` |

```bash
rg -n '\.identity\b|identity:' -g '*.rs' | rg -i 'RemoteExecuteRequest|TaskRegistration|declaration'
rg -n '"identity"|\.identity\b' -g '*.json' -g '*.yaml' -g '*.yml'
```

改前：

```rust
let request = RemoteExecuteRequest { kind: Report::KEY, identity: Report::NAME.to_owned(), ..request };
```

改后：

```rust
let request = RemoteExecuteRequest { kind: Report::KEY, name: Report::NAME.to_owned(), ..request };
```

## maintenance-bypass-secret

引入提交：`4c04a53d`（2026-10-18）

维护放行口令原来由运维自选、写在 `down --secret <SECRET>` 的 argv 里，最短 16 个字符，放行入口不限流：`maintenance-2026` 这类好猜的口令能被反复试，argv 还会留在 `ps`、shell history 与 `kubectl exec` 的审计日志里。现在口令不经 argv，最短 32 个字符，放行入口按进程限流。规则见 [维护模式](../crates/kxed/src/protocol/http/maintenance/README.md)。

| 改动 | 迁移 |
|---|---|
| `down --secret` 不再带值，改为生成 64 个十六进制字符的随机口令，输出的 `bypass` 字段给出一次放行路径；自选口令改用 `--secret-stdin`，终端上不回显地提示输入，否则读 stdin 的第一行 | 脚本里的 `--secret "$SECRET"` 改为 `--secret`，从输出的 `bypass` 取放行路径；要用自己的口令时写 `--secret-stdin < secret.txt`，`kubectl exec` 加 `-i` |
| `Maintenance::with_bypass_secret` 与 `--secret-stdin` 的口令最短 32 个字符（原 16），新增 `Maintenance::generate_bypass_secret()` | 短于 32 个字符的口令返回 `MaintenanceError::InvalidBypassSecret`，换成更长的口令或调用 `generate_bypass_secret()` |
| 放行入口每个进程一分钟内收到 10 次错误口令后，到这一分钟结束一律回 429 `rate_limited`，带 `Retry-After` | 不需要改；按错误口令回 503 写的断言在连续猜测超过 10 次时改为 429 |

```bash
rg -n 'down .*--secret |with_bypass_secret' -g '*.rs' -g '*.sh' -g '*.yaml' -g '*.md'
```

改前：

```bash
./app down --force --secret "$MAINTENANCE_SECRET"
```

改后：

```bash
./app down --force --secret
./app down --force --secret-stdin < maintenance-secret.txt
```

## crypto-purpose

引入提交：`4c04a53d`（2026-10-18）

`Crypto` 的 `encrypt`、`encrypt_string`、`encrypt_json` 原来以空上下文加密：同一把 `app.key` 下，应用加密的「邀请」载荷可以贴到「重置密码」处，两列敏感字段的密文可以互换，载荷形状兼容时会被当作合法值使用。现在加解密都带用途，用途写进 AES-GCM 的认证数据，与 `Signer::sign_token` 的 `purpose` 同一写法。规则见 [crypto README 的格式](../crates/core/src/crypto/README.md#格式)。

| 改动 | 迁移 |
|---|---|
| `encrypt(plaintext)`、`encrypt_string(text)`、`encrypt_json(value)` 与 `decrypt(token)`、`decrypt_string(token)`、`decrypt_json(token)` 都改为第一个参数收 `purpose: &str` | 每个加密字段或场景取一个固定的用途串（如 `"users.phone"`、`"invite"`），加密与解密写同一个 |
| 旧版本以空上下文写下的密文在新版本上返回 `CryptoError::Invalid`（400 `decrypt_failed`） | 存库的密文按下面的步骤用旧 revision 导出、新 revision 带 `purpose` 写回；`with_accounts()` 账户表里的 TOTP 密钥见本节末尾的 TOTP 一段 |
| fuzz target `app_signed_token` 的密文输入改为 `purpose`、`0` 字节与密文 | 不需要改 |

```bash
rg -n '\.(encrypt|decrypt)(_string|_json)?(::<[^>]*>)?\(' -g '*.rs'
```

改前：

```rust
let sealed = ctx.crypto()?.encrypt_json(&invite)?;
let invite: Invite = ctx.crypto()?.decrypt_json(&sealed)?;
```

改后：

```rust
let sealed = ctx.crypto()?.encrypt_json("invite", &invite)?;
let invite: Invite = ctx.crypto()?.decrypt_json("invite", &sealed)?;
```

没有发布过、库里没有存过 `encrypt*` 密文的应用不受影响，只需要改调用。已上线、库里有旧密文的应用，新旧 revision 的 `Crypto` 不能在同一个 binary 里同时存在，存量密文按下面的步骤分两次部署迁移，`app.key` 全程不变：

1. 在旧 revision 上加一条一次性应用命令（`#[derive(Command)]`，写法见 [运维命令](guide/09-commands.md)），逐行读出旧密文，用 `ctx.crypto()?.decrypt_string(&sealed)?`（JSON 用 `decrypt_json`）解开，按行 id 与明文写到标准输出的 JSON Lines。用 `umask 077` 重定向到只有自己可读的文件，不放进共享目录，不写进日志。
2. 部署新 revision，同时把调用处改成带 `purpose` 的写法。加一条一次性命令读这个文件，对每行用 `ctx.crypto()?.encrypt_string("users.phone", &plain)?` 写回原列，`purpose` 与业务代码解密时的串逐字相同。命令按行 id 覆盖，失败后可整体重跑。
3. 抽查几行：新代码读出的值与迁移前一致；再用 `rg` 确认没有遗留的不带 `purpose` 的调用。确认后安全删除明文文件，两条一次性命令一并删掉。
4. 新 revision 开始服务到迁移命令跑完之间，读这些列的请求会返回 400 `decrypt_failed`。第 1 步导出后用 `./app down` 进入维护模式，第 2 步跑完再 `./app up`。

`AuthPlugin::with_accounts()` 账户表里已绑定的 TOTP 密钥在内部用途 `auth totp secret` 下加密，旧密文解不开，`auth totp rekey` 也救不回来，这些账户要清除两步验证后重新绑定。账户多时在新 revision 上批量执行 `auth totp reset`，它只清 TOTP 密钥与恢复码，账户随后只凭密码登录，通知用户尽快重新绑定：

```bash
./app auth user list --json --limit 256 | jq -r '.items[] | select(.totp) | .user' | while read -r id; do ./app auth totp reset --id "$id" --force; done
```

账户超过一页时，用输出里的 `next` 作为 `--after` 继续读下一页，直到没有 `next`。Fly 账户（`FlyAccountPlugin`）的 TOTP 密钥不经 `Crypto` 加密，不受这一节影响。

## livecell-session-notify

引入提交：`75c05849`（2026-10-18）

已并入 [livecell-recipient-notify](#livecell-recipient-notify)，`LivecellFanout`、`notify_local` 与 SDUI `Notification::push` 按该节改。

## connection-uid-guard

引入提交：`75c05849`（2026-10-18）、`b1d88d00`（2026-10-18）

框架给登录用户的连接登记的 uid 原来只取 subject：多个 guard 的账户表 id 重叠时，推送、频道订阅、presence 成员与撤销断连会落到另一个 guard 的同名用户上。现在登录用户的 uid 带 guard，`Identity::uid()` 与 `Uid::of(guard, subject)` 给出同一个 `<guard>:<subject>`，两个 guard 的同名 subject 是两个 uid。

| 改动 | 迁移 |
|---|---|
| `kxed::net::channels()` 与 `Sse::from_topic` 按 `identity.uid()` 自动登记，presence channel 的成员 `id`、`topic_members` 与 `topic_presence` 返回的 uid 也是这个形状，例如 `user:42` | 给这些连接推送写 `ctx.push(identity.uid(), ..)` 或 `ctx.push(Uid::of(&guard, id), ..)`；客户端按成员 `id` 查用户的代码去掉 `<guard>:` 前缀再查 |
| `revoke(subject, RevokeScope::All)` 在每个 guard 上都断开 `Uid::of(该 guard, subject)` 的连接，原来只在默认 guard 上、按裸 subject 断开 | 自己 `bind` 的连接写 `bind(identity.uid())`，撤销才能断开它；`disconnect_user(subject, ..)` 改为 `disconnect_user(identity.uid(), ..)` 或 `Uid::of(&guard, subject)` |
| notify 的 `Recipient::user(id)` 改为 `Recipient::user(&identity)`，新增 `Recipient::user_of(&guard, subject)`；用户收件人存为种类 `identity`、id `<guard>:<subject>`，升级前的行是种类 `user`、裸 subject，新版本读不到 | `Recipient::user(subject)` 改为两者之一；Task、Cron 与命令里只有账户 id 时写 `Recipient::user_of(&ctx.default_guard()?, id)`；已落库的行按下面的步骤用 `notify recipient update` 改写 |
| `Recipient::of("user", id)` 与 `Recipient::of("identity", id)` 在发送与读站内信时返回 `InvalidRequest`；`Recipient::of` 后来改名 `Recipient::entity`，见 [notify-recipient-entity](#notify-recipient-entity) | 用户收件人改用 `Recipient::user` 或 `user_of` |
| 收件人 id 上限 `MAX_RECIPIENT_ID_BYTES` 从 255 改为 289，`NotifyStore::migrations()` 多一条迁移 `m20261018_000001_kxed_notify_recipient_id_width`，把三张表的 `recipient_id` 加宽 | 应用 Migrator 照旧并入 `NotifyStore::migrations()`，`migrate up` 或服务启动的自动迁移执行它 |
| `App::channel` 的规则示例同时比较 `identity.guard()` 与 subject | 多个 guard 都开频道时，规则里加上 guard 判断 |

```bash
rg -n 'Recipient::user\(|Recipient::of\("(user|identity)"|disconnect_user\(|\.bind\(.*subject\(\)|"id":' -g '*.rs' -g '*.ts' -g '*.js'
```

站内信、outbox 与死信里升级前的用户行由 `./app notify recipient update --guard <name>` 改写，`<name>` 是写入这些行时的 `auth.default_guard`（没改过就是 `user`）。命令输出 `{updated, more}`，一次至多 10000 行，`more` 为 true 时重跑同一条命令。改写后的行种类变为 `identity`，不再匹配，所以命令可以重跑，不会写成 `user:user:42`；subject 本身含 `:` 的行同样只改写一次。代码里同样的操作是 `NotifyStore::update_legacy_recipients(&guard, max_rows)`。命令进程不跑迁移，先让新版本完成加宽 `recipient_id` 的迁移（服务启动的自动迁移或 `migrate up`）再执行它；PostgreSQL、MySQL 与 TiDB 上列还是 `VARCHAR(255)` 时，接近 255 字节的 subject 加上前缀后写不下，那一批改写失败并报错，迁移后重跑即可。

执行时机：

| 部署 | 步骤 |
|---|---|
| N=1，或可以停机整批替换 | 停掉旧进程，启动新版本（自动迁移加宽列），执行 `notify recipient update --guard <name>` 直到 `more` 为 false |
| N>1 逐台滚动 | 滚动期间旧进程继续写种类 `user` 的行，新进程读不到这些行与升级前的旧行，旧进程也读不到已改写的行；在线推送里新进程按 `<guard>:<subject>` 推，旧进程上的连接按裸 subject 登记，两边互相收不到。全部旧进程退出后执行 `notify recipient update`，此前滚动期间写下的行一并改写；要避免这个窗口就按上一行整批替换 |

还没改写的 outbox 与重放的死信行照旧按裸 subject 推送，只送到旧进程按裸 subject 登记的连接；改写之后按 `<guard>:<subject>` 推送。旧行后来改为不推送、记成死信，见 [notify-legacy-push](#notify-legacy-push)。逐台滚动下的混跑还没有 upgrade-mix 证据，见 [KNOWN-ISSUES 的 notify-uid-guard-rolling](KNOWN-ISSUES.md#notify-uid-guard-rolling)。

改前：

```rust
socket.bind(identity.subject())?;
ctx.notify(&Recipient::user(identity.subject()), InvoicePaid { invoice }).await?;
ctx.disconnect_user(identity.subject(), CloseReason::Unauthorized)?;
```

改后：

```rust
socket.bind(identity.uid())?;
ctx.notify(&Recipient::user(&identity), InvoicePaid { invoice }).await?;
ctx.notify(&Recipient::user_of(&ctx.default_guard()?, buyer_id), InvoicePaid { invoice }).await?;
ctx.disconnect_user(identity.uid(), CloseReason::Unauthorized)?;
```

## sdui-count-messages

引入提交：`431b021c`（2026-10-18）

SDUI 带数量的内置文案原来把数字与目录里的单位拼在一起：List 的选中计数读成「3 项已选」，与 Table 操作条的「已选 3 项」语序不同；JsonView 的截断说明是「+25 项未显示」「(240 个字符)」，语序只能是数字在前。现在这几条都是带 `$count` 参数的目录条目，语序由各语言的条目决定。规则见 [SDUI 批量操作条](SDUI.md#批量操作条)。

| 改动 | 迁移 |
|---|---|
| `ListTexts::selected_count` 不再是跟在数字后面的单位，而是整句文案，求值根与批量动作相同（`{"selected": [...], "count": n, "available": m}`），缺省与 Table 同为 `sdui-action-bar-selected`；目录 key `sdui-list-selected` 删除 | 自定义 `selected_count` 的闭包改为从求值根读 `count` 写出整句；应用目录里写过 `sdui-list-selected` 的改写 `sdui-action-bar-selected` |
| `JsonView` 的字段 `more_label`、`chars_label` 与方法 `more_label` 删除；`sdui-json-more` 与 `sdui-json-chars` 改为带 `$count` 的整句（en `+{ $count } more`、`({ $count } chars)`） | 改用应用目录覆盖这两条 key，条目里写 `{ $count }` |

```bash
rg -n 'selected_count|more_label|chars_label|sdui-list-selected|sdui-json-more|sdui-json-chars' -g '*.rs' -g '*.ftl'
```

改前：

```rust
let view = JsonView::make().more_label("more rows");
```

改后：

```text
sdui-json-more = +{ $count } more rows
```

## sdui-richtext-indent-icons

引入提交：`431b021c`（2026-10-18）

富文本工具栏的减少与增加缩进按钮原来显示目录里的「<-」「->」，读起来像代码而不是工具栏图标。现在这两个按钮画内联 SVG，可访问名称仍是 `aria-label` 与 `title` 上的「减少缩进」「增加缩进」。

| 改动 | 迁移 |
|---|---|
| `RichTextTool::symbol_key` 改为返回 `Option<&'static str>`，`Outdent` 与 `Indent` 返回 `None` | 调用处按 `Option` 处理；为两个缩进按钮取短文本的代码改用 `label_key` |
| 目录 key `sdui-richtext-outdent-symbol` 与 `sdui-richtext-indent-symbol` 删除 | 应用目录里写过这两条 key 的删掉 |

```bash
rg -n 'symbol_key|sdui-richtext-(out|in)dent-symbol' -g '*.rs' -g '*.ftl'
```

改前：

```rust
let symbol: &str = RichTextTool::Indent.symbol_key();
```

改后：

```rust
let symbol: Option<&str> = RichTextTool::Indent.symbol_key();
```

## resident-snapshot-counter-fields

引入提交：`b7c2d313`（2026-10-18）

[snapshot-counter-fields](#snapshot-counter-fields) 让 Event、Placement 与 Livecell 快照里读计数器的字段跟随指标名，`ResidentMetricsSnapshot` 的同类字段仍是指标改名前的过去分词：`call_retried_total` 读的是 `kxed_resident_call_retry_total`。现在这些字段按 NAMING 第 7 节改为指标名去掉 `kxed_resident_` 前缀后的词，保留 `_total`；按 `reason` 拆分的通知丢弃计数写 `notify_drop_<reason>`。取值不变。

| 改动 | 迁移 |
|---|---|
| `call_retried_total`、`call_abandoned_total`、`superseded_total` 改名 `call_retry_total`、`call_abandon_total`、`supersede_total` | 改字段访问 |
| `mailbox_dropped`、`notify_forwarded`、`deactivate_forced` 改名 `mailbox_drop_total`、`notify_forward_total`、`deactivate_force_total` | 改字段访问 |
| `notify_dropped_total` 与 `notify_dropped_relocated`、`notify_dropped_forward_failed`、`notify_dropped_capacity`、`notify_dropped_bootstrapping` 改名 `notify_drop_total` 与 `notify_drop_<reason>` | 改字段访问 |

```bash
rg -n '\b(call_retried_total|call_abandoned_total|superseded_total|mailbox_dropped|notify_forwarded|deactivate_forced|notify_dropped_\w+)\b' -g '*.rs'
```

改前：

```rust
let retried = residents.metrics_snapshot().call_retried_total;
let dropped = residents.metrics_snapshot().notify_dropped_capacity;
```

改后：

```rust
let retried = residents.metrics_snapshot().call_retry_total;
let dropped = residents.metrics_snapshot().notify_drop_capacity;
```

## time-limited-variants

引入提交：`b7c2d313`（2026-10-18）

NAMING 第 3 节规定限时变体写 `x_for(Duration)`、截止时刻写 `x_by(Instant)`，`TaskService::drain_for` 与 `FabricHandle::shutdown_by` 照此命名，Presence 与 search 的同类方法却写成 `drain_with_timeout`，或用裸名 `drain` 收 `Duration`，读者不能从名字判断参数是时长还是截止时刻。现在这些方法统一为 `_for`，行为与参数不变；`code-shape` 拦住新声明的 `_with_timeout` 函数与第一个参数是 `Instant` 的 `_for` 函数。规则见 [NAMING 第 3 节](NAMING.md#3-方法与函数)。

| 改动 | 迁移 |
|---|---|
| `PresenceRuntime::drain_with_timeout`、`PresenceRuntime::shutdown_with_timeout` 改名 `drain_for`、`shutdown_for` | 改调用处的方法名；不带期限的 `drain()` 与 `shutdown()` 不变 |
| `SyncRelay::drain(timeout)` 改名 `drain_for(timeout)` | 改调用处的方法名 |

```bash
rg -n '\.(drain|shutdown)_with_timeout\(|relay\.drain\(' -g '*.rs'
```

改前：

```rust
presence.shutdown_with_timeout(Duration::from_secs(5)).await?;
relay.drain(Duration::from_secs(10)).await?;
```

改后：

```rust
presence.shutdown_for(Duration::from_secs(5)).await?;
relay.drain_for(Duration::from_secs(10)).await?;
```

## task-storage-name-column

引入提交：`b7c2d313`（2026-10-18）

[task-declared-name-fields](#task-declared-name-fields) 把 Task 声明名在 Rust 字段、SPI 与日志里统一叫 `name`，存储里的同一个值仍叫 `identity`：SQL 列 `identity`，Redis/Valkey 记录字段 `identity`，读表或写运维 SQL 的人要知道它存的是声明名。现在存储格式也叫 `name`，子 Task 的声明名列叫 `child_name`，取值不变。启动迁移只补后加的列与索引，不改已有列名，已有的表要先手工改名。

| 改动 | 迁移 |
|---|---|
| `kxed_task_records` 与 `kxed_cron_schedules` 的列 `identity` 改名 `name`，`kxed_cron_declared` 索引随之改为 `(namespace, kind, name, version, state, id)` | 升级前停掉全部进程，执行下面的 `ALTER TABLE`；索引随列改名，不必重建 |
| `kxed_task_graphs` 的列 `child_identity` 改名 `child_name` | 同上 |
| Redis/Valkey 的 Task、Cron、图记录与声明登记里的字段 `identity`、`child_identity` 改为 `name`、`child_name`，死信过滤请求的字段同样改为 `name` | 存量记录不能原地改写：升级前让队列排空，再换一个新的 `tasks.storage.namespace` 启动，Cron 计划在新 namespace 里由声明重新建立 |

```bash
rg -n '\b(identity|child_identity)\b' -g '*.sql' -g '*.sh' -g '*.yaml' -g '*.yml'
```

改前：

```sql
SELECT identity, COUNT(*) FROM kxed_task_records WHERE state = 11 GROUP BY identity;
```

改后：

```sql
ALTER TABLE kxed_task_records RENAME COLUMN identity TO name;
ALTER TABLE kxed_cron_schedules RENAME COLUMN identity TO name;
ALTER TABLE kxed_task_graphs RENAME COLUMN child_identity TO child_name;
SELECT name, COUNT(*) FROM kxed_task_records WHERE state = 11 GROUP BY name;
```

## service-store-setters

引入提交：`b7c2d313`（2026-10-18）

NAMING 第 3 节规定 plugin、service、options 与值类型消耗 `self` 的配置项写 `with_x`，业务 TCP、UDP 监听声明与 Fly 的 SeaORM 数据服务却写裸名：`TcpService::bind(addr)` 设监听地址，同在 `kxed::net` 下的 `Tcp::bind(uid)` 把连接绑定到用户，一个名字两种含义；`SeaOrmStore::audited(a)?` 这类返回 `Result<Self, _>` 的失败 setter 也不经机械检查。现在这些 setter 改为 `with_x`，行为不变；`code-shape` 对 `*Service` 与 `*Store` 也按 `with_x` 检查，返回 `Result<Self, _>` 的方法同样算 setter。`ConfigLoader` 与 `App` 同属 fluent DSL，保持裸名。规则见 [NAMING 第 3 节](NAMING.md#3-方法与函数)。

| 改动 | 迁移 |
|---|---|
| `TcpService::codec`、`TcpService::max_frame_len` 改名 `with_codec`、`with_max_frame_len` | 改调用处的方法名 |
| `TcpService::bind(addr)`、`UdpService::bind(addr)` 改名 `with_bind_addr(addr)`；`Tcp::bind(uid)` 与 `Udp::bind(uid)` 不变 | 改调用处的方法名；`config check` 的报错文本随之写 `TcpService::with_max_frame_len` |
| `SeaOrmStore::key_field`、`SeaOrmStore::audited` 改名 `with_key_field`、`with_audit`；`HasMany` 与 `ManyToMany` 的同名方法同样改名，`ManyToMany::pivot_field` 改名 `with_pivot_field` | 改调用处的方法名 |
| `SeaOrmAccountService::password_params` 改名 `with_password_params` | 改调用处的方法名 |

```bash
rg -n '\.(codec|max_frame_len|key_field|audited|pivot_field|password_params)\(' -g '*.rs'
```

改前：

```rust
let tcp = TcpService::new(echo).codec(NewlineCodec::default).max_frame_len(4096);
let store = SeaOrmStore::new(db, columns, scope, project)?.audited(audit)?;
```

改后：

```rust
let tcp = TcpService::new(echo).with_codec(NewlineCodec::default).with_max_frame_len(4096);
let store = SeaOrmStore::new(db, columns, scope, project)?.with_audit(audit)?;
```

## sdui-disabled-wording

引入提交：`b7c2d313`（2026-10-18）

SDUI 的禁用开关多数写形容词 `disabled()` 加 `disabled_if(..)`，`RangePicker` 的单端禁用与 `Textarea` 关掉 Grammarly 的开关却写动词 `disable_*`，读者要记两种词形。现在单端禁用写 `disabled_<部分>_if`，关掉一项默认行为的开关写 `without_x()` 与 `without_x_if(..)`，与 `Pagination::without_controls` 一致；参数与行为不变。规则见 [NAMING 第 3 节](NAMING.md#3-方法与函数)。

| 改动 | 迁移 |
|---|---|
| `RangePicker::disable_start_if`、`RangePicker::disable_end_if` 改名 `disabled_start_if`、`disabled_end_if` | 改调用处的方法名 |
| `Textarea::disable_grammarly` 改名 `without_grammarly`，带条件的变体改名 `without_grammarly_if` | 改调用处的方法名 |

```bash
rg -n '\.disable_(start_if|end_if|grammarly)' -g '*.rs'
```

改前：

```rust
let stay = RangePicker::make("stay").disable_start_if(true);
let notes = Textarea::make("notes").disable_grammarly();
```

改后：

```rust
let stay = RangePicker::make("stay").disabled_start_if(true);
let notes = Textarea::make("notes").without_grammarly();
```

## notify-pending-gauge-cap

引入提交：`b1d88d00`（2026-10-18）

relay 每 5 秒刷新的 `kxed_notify_outbox_pending_rows{channel}` 原来对整张 outbox 做 `COUNT(*) GROUP BY channel`，积压越多每次扫得越多，数据库故障恢复时 N 个进程一起放大压力。现在每个通道至多数到 `MAX_COUNTED_PENDING_ROWS`（100000）行，最早一条按 `(channel, created_at)` 索引取首行，单次刷新的成本有上界。

| 改动 | 迁移 |
|---|---|
| 积压超过 100000 行时 `kxed_notify_outbox_pending_rows` 报 100000，不再报精确数 | 阈值高于 100000 的告警改为不超过它，或改看 `kxed_notify_outbox_oldest_age_seconds`；要精确数时运行 `notify status` |
| gauge 只列本进程认识的通道（`push`）；滚动发布期间新版本写入的未知通道只在 `notify status` 里出现 | 不需要处理 |

```bash
rg -n 'kxed_notify_outbox_pending_rows' -g '*.yaml' -g '*.yml' -g '*.json' -g '*.rs'
```

## livecell-recipient-notify

引入提交：`75c05849`（2026-10-18）、`f06215dc`（2026-10-18）、`ccacaaa5`（2026-10-18）

事件之外的会话通知原来按浏览器的 session token 寻址：handler、Task 与订阅都拿不到 token，N>1 下会话在别的进程时要从 state 里取 `LivecellFanout` 转交，`RuntimeError` 也不能在返回 `AppErr` 的上下文里 `?`。现在只有一种写法：`ctx.livecell()?.notify(uid, notice).await?`，收件人是登录用户的 `Uid`，通知写进该用户在全集群的全部会话，`notice` 是 `(level, message)` 或 SDUI 的 `&Notification`，错误已是 `AppErr`。句柄后来不再解引用到 `LivecellRuntime`，现行的句柄方法见 [livecell-handle-addressing](#livecell-handle-addressing)。

| 改动 | 迁移 |
|---|---|
| `AppCtxLivecell::livecell()` 改为返回句柄 `Livecell`，它解引用到 `LivecellRuntime`；`Livecell::notify(to, notice)` 的 `to` 收 `impl Into<Uid>`，`notice` 收 `impl Into<LiveNotice>`，返回本进程写入的会话数与 `AppErr` | handler 写 `ctx.livecell()?.notify(identity.uid(), ("success", "Saved")).await?`，Task 与订阅写 `Uid::of(&ctx.default_guard()?, &user)`；要 `Arc<LivecellRuntime>` 的代码改写 `ctx.require_state::<LivecellRuntime>()?` |
| `LivecellFanout` 删除，`kxed_plugin_livecell` 与 `kxed::plugins::livecell` 不再导出它 | `state::<LivecellFanout>()` 或 `require_state::<LivecellFanout>()` 改为 `ctx.livecell()?`，按上一行写 `notify` |
| `to` 是不带 guard 的裸连接 uid 时与 `ctx.push` 一样按无人在线返回 `Ok(0)`，并写一条 warn | 收件人一律写 `identity.uid()` 或 `Uid::of(&guard, subject)` |
| engine 的会话通知改名 `LivecellRuntime::notify_viewer(&viewer, notice)`，按 guard 与 subject 匹配会话，会话表按两者建索引；N>1 经 relay tell 扇出到其余节点，不再按 session token 单跳转交，不再返回 `OutcomeUnknown` 或 `Addressing` | 不经 kxed 宿主的代码写 `runtime.notify_viewer(&Viewer::authenticated(subject).with_guard(guard), (level, message)).await?` |
| engine 新增 `LiveNotice`，`(level, message)` 与 SDUI 的 `Notification` 都转成它；SDUI `Notification::push(runtime, session)` 删除 | 事件里照旧 `notification.send(ctx)`，事件之外写 `ctx.livecell()?.notify(uid, &notification).await?` |
| 本进程版本不再公开，`SessionRelay` 只剩 `notification_action`，`notification_action` 改为 `async`；新增 `SessionFuture`、`ClusterRelay::with_sessions` 与 `ClusterRelay::with_notify` | 应用不调用它们；自写宿主在 `with_notify` 里扇出，接收侧调 `notify_relayed` |
| 新增 `runtime_error_of(RuntimeError) -> AppErr`；`RuntimeError` 实现到 `LiveError` 的 `From` | `publish` 等其余方法在返回 `AppErr` 的上下文里写 `.map_err(runtime_error_of)?`，组件里直接 `?`；分类见 [livecell-runtime-error-class](#livecell-runtime-error-class) |
| `kxed_livecell_forward_total` 与 owner 侧计数不再有 `operation="notify"`，`kxed_livecell_relay_total` 新增 `target="notify"` | 看板与告警改按 `relay_total{target="notify"}` 观察会话通知 |
| N>1 逐台滚动时旧节点按畸形帧丢弃 `notify` relay：已升级进程发的通知到不了仍在旧版本进程上的会话，全部升级后恢复 | 不能接受这个窗口就整批替换 |

```bash
rg -n 'LivecellFanout|livecell\(\)\?\.notify|\.notify\(&session|Notification::.*\.push\(|notify_local|SessionRelay|operation="notify"' -g '*.rs' -g '*.yaml' -g '*.json'
```

改前：

```rust
let fanout = ctx.as_ref().require_state::<LivecellFanout>()?;
fanout.notify(&session, "success", "Export ready").await?;
Notification::success("Saved").push(&runtime, &session)?;
```

改后：

```rust
ctx.livecell()?.notify(identity.uid(), ("success", "Export ready")).await?;
ctx.livecell()?.notify(Uid::of(&ctx.default_guard()?, &user), &Notification::success("Saved")).await?;
```

## livecell-runtime-error-class

引入提交：`ccacaaa5`（2026-10-18）

`runtime_error_of` 原来把会话不存在的 `SessionNotFound` 映射为 500、分类 `Indeterminate`，调用方会去核对一件确知没有发生的事；没装上传 handler 的 `UploadUnavailable` 是 503，调用方按暂时状态退避重试，它却永远不会好转。`RuntimeError` 也没有 `#[non_exhaustive]`，engine 新增变体会让下游的穷尽 `match` 编译失败。分类规则见 [LIVECELL 的运行期错误](LIVECELL.md#运行期错误转成-apperr-与-liveerror)。

| 改动 | 迁移 |
|---|---|
| `SessionNotFound` 改为 404、分类 `Settled`，与 `PageNotFound`、`NotificationNotFound` 同级 | 按 500 或 `Indeterminate` 判断会话失效的代码改按 404 |
| `UploadUnavailable` 改为 500、分类 `Settled`，不带 `Retry-After`；mesh 转发不再回 `LcReply::Busy` | 不再对它退避重试，部署时装上传 handler |
| `RuntimeError` 加 `#[non_exhaustive]` | 下游按变体 `match` 时加通配臂 |

```bash
rg -n 'RuntimeError::' -g '*.rs'
```

改前：

```rust
match error {
    RuntimeError::PageNotFound => gone(),
    RuntimeError::Busy { .. } => retry(),
}
```

改后：

```rust
match error {
    RuntimeError::PageNotFound | RuntimeError::SessionNotFound => gone(),
    RuntimeError::Busy { .. } => retry(),
    _ => fail(),
}
```

## login-page-auto-intended

引入提交：`3929411c`（2026-10-18）

回原页原来要在登录页 GET 里手调 `AuthSessions::remember_intended(&session, return_to, account_routes)`，登录 POST 再传一次同一份账户路由给 `take_intended`：漏写 GET 里那一行、或两处传了不同的清单时，登录后总回缺省页，没有报错。现在认证层在本 guard 未登录的浏览器 GET 登录页时自动存下 `return_to`（不带或不合格时删掉上一次的值），账户路由与登录页一起用 `with_account_routes` 登记一次，登录页本身总被排除。规则见 [AUTH 的签发与使用](AUTH.md#签发与使用) 与 [auth README 的未登录跳转](../plugins/auth/README.md#服务端渲染页面的未登录跳转)。

| 改动 | 迁移 |
|---|---|
| `AuthSessions::remember_intended` 删除，认证层在登录页 GET 上自动记录；写 session 失败时这次请求回 503 `authentication_unavailable` | 删掉登录页 handler 里的 `remember_intended` 调用与只为它读的 `return_to` 查询参数 |
| `AuthSessions::take_intended(&session, account_routes)` 改为 `take_intended(&session)`，按登记的账户路由校验 | 去掉第二个参数，把原来传的退出、注册等路由（登录页不必写）登记到 `AuthPlugin::with_account_routes`、`AuthGuard::with_account_routes` 或 `LoginPageRegistration::with_account_routes`；非缺省 guard 的登录 POST 改用 `ctx.auth_sessions_of(guard)?` 取它的 `AuthSessions` |
| 新增 `with_account_routes`，账户路由不是路径规则时 `config check` 与启动报同一个配置错误；同一登录页的几次登记合并账户路由 | 无 |
| Fly 登录页不再自己记原地址，`FlyAccountPlugin` 登记登录页时一并登记 `{base}` 为账户路由，落点不变 | 无 |

```bash
rg -n 'remember_intended|take_intended\(' -g '*.rs'
```

改前：

```rust
AuthPlugin::new().with_sessions().with_login_page("/login");
ctx.auth_sessions()?.remember_intended(&session, back.return_to.as_deref(), &["/login", "/logout"]).await?;
let target = ctx.auth_sessions()?.take_intended(&session, &["/login", "/logout"]).await?;
```

改后：

```rust
AuthPlugin::new().with_sessions().with_login_page("/login").with_account_routes(["/logout"]);
let target = ctx.auth_sessions()?.take_intended(&session).await?;
```

## sdui-pin-cell-label

引入提交：`e0544ac7`（2026-10-18）

PinInput 每格的读屏文案原来是一段带 `{index}`、`{length}` 占位的字符串，目录里要用 `{"{"}index{"}"}` 转义出花括号；照 Fluent 习惯写成 `{ $index }` 的译文读出来是缺参数的占位。现在 `sdui-pin-cell` 是带 `$index` 与 `$length` 参数的目录条目，渲染时按格传参；自定义文案改用闭包。规则见 [SDUI 的 PinInput](SDUI.md#pininput-与-maskinput)。

| 改动 | 迁移 |
|---|---|
| `PinInput::cell_label` 由接收模板字符串改为接收 `Fn(usize, usize) -> String`，两个参数是从 1 起的格序号与格数 | 模板字符串改写成闭包；只为换语言或措辞写的模板删掉，改在应用目录覆盖 `sdui-pin-cell` |
| 目录条目 `sdui-pin-cell` 改为 `第 { $index } 位，共 { $length } 位`、`Character { $index } of { $length }` | 应用目录里覆盖过这条的，把 `{"{"}index{"}"}` 与 `{"{"}length{"}"}` 改成 `{ $index }` 与 `{ $length }` |

```bash
rg -n 'cell_label|sdui-pin-cell' -g '*.rs' -g '*.ftl'
```

改前：

```rust
let pin = PinInput::make("code").cell_label("Digit {index} of {length}");
```

改后：

```rust
let pin = PinInput::make("code").cell_label(|index, length| format!("Digit {index} of {length}"));
```

## resident-deactivate-panic-total

引入提交：`c50a6eb3`（2026-10-18）

`ResidentMetricsSnapshot::deactivate_panic` 读的是不带标签的计数器 `kxed_resident_deactivate_panic_total`，同一快照里的 `deactivate_force_total` 与 `tick_error_total` 都保留了 `_total`，只有这个字段漏掉，按字段名到 Prometheus 里找不到同名指标。现在字段改名 `deactivate_panic_total`，取值不变。规则见 [NAMING 第 7 节](NAMING.md#7-指标告警日志与-span)。

| 改动 | 迁移 |
|---|---|
| `ResidentMetricsSnapshot::deactivate_panic` 改名 `deactivate_panic_total` | 改字段访问 |

```bash
rg -n '\bdeactivate_panic\b' -g '*.rs'
```

改前：

```rust
let panicked = residents.metrics_snapshot().deactivate_panic;
```

改后：

```rust
let panicked = residents.metrics_snapshot().deactivate_panic_total;
```

## sdui-summarize-with

引入提交：`c50a6eb3`（2026-10-18）

NAMING 第 3 节规定同名操作收闭包的变体写后缀 `_with`（`Select::options` 与 `options_with`），表格列的汇总却是 `summarize()` 加 `summarize_using(..)`，读者按 `_with` 推出的写法编译不过。现在闭包变体改名 `summarize_with`，参数与行为不变。`_using` 只留给没有同名裸操作、整个值由闭包算出的声明（`format_state_using`、`dehydrate_state_using`、`DateColumn::datetime_using`、`TenantSwitcher::url_using`；其中 `datetime_using` 的现行写法见 [sdui-date-column-datetime](#sdui-date-column-datetime)），`code-shape` 拦住同一个 impl 里并存的 `x` 与 `x_using`。规则见 [NAMING 第 3 节](NAMING.md#3-方法与函数)。

| 改动 | 迁移 |
|---|---|
| 表格列的 `summarize_using(text)` 改名 `summarize_with(text)` | 改调用处的方法名 |

```bash
rg -n '\.summarize_using\(' -g '*.rs'
```

改前：

```rust
let total = TextColumn::make("amount").summarize_using(|ctx: &ClosureCtx| format!("{} 元", cell_text(ctx.get("amount"))));
```

改后：

```rust
let total = TextColumn::make("amount").summarize_with(|ctx: &ClosureCtx| format!("{} 元", cell_text(ctx.get("amount"))));
```

## fly-password-concurrency

引入提交：`025912c5`（2026-10-18）

Fly 参考账户 service 的密码运算并发原来固定为 4，构造与 `with_password_params` 各在 async 线程里同步算一次占位哈希，`with_password_params` 因此返回 `Result`。现在并发缺省取可用核数（至少 1、至多 8），由新增的 `SeaOrmAccountService::with_password_concurrency(n)` 改写；构造与换参数都不做 argon2 运算，用户名不存在时按当前参数把输入哈希一次，与校验一个当前参数的哈希同成本，规则见 [Fly 的账户与会话](FLY.md#账户与会话)。

| 改动 | 迁移 |
|---|---|
| `SeaOrmAccountService::with_password_params` 返回 `Self`，不再返回 `Result<Self, AccountError>` | 删掉调用后面的 `?`、`.unwrap()` 或 `.expect(..)` |
| 密码哈希与校验的并发缺省从 4 改为可用核数（1 到 8） | 要保持 4 时写 `.with_password_concurrency(4)`；内存紧张的主机按 `m_cost` 乘并发估算后调小 |

```bash
rg -n 'with_password_params' -g '*.rs'
```

改前：

```rust
let accounts = SeaOrmAccountService::new(db, key, "acme").await?.with_password_params(params)?;
```

改后：

```rust
let accounts = SeaOrmAccountService::new(db, key, "acme").await?.with_password_params(params);
```

## request-language

引入提交：`025912c5`（2026-10-18）

请求语言原来有两个 handler 参数与两份语言清单：I18nPlugin 的 `RequestLocale` 读 `i18n.supported`（缺省 `[]`，表示 `i18n.dir` 下的全部语言），Livecell 的 `RequestLanguage` 读 `livecell.i18n.supported`（缺省 `["en"]`）；两份配得不一致时，同一个请求在 API 与页面上得到不同语言而不报错。现在只剩一个 handler 参数 `RequestLanguage`（定义在 `kxed-plugin-i18n`，`kxed::plugins::livecell::RequestLanguage` 是同一个类型）与一份清单 `i18n.default_locale`、`i18n.supported`，`I18nPlugin` 与 `LivecellPlugin` 都读它。`RequestLanguage` 带 `t`、`t_with`、`prefer`、`switch_cookie`，并实现 `PageLanguage`；它的目录来自 `LanguageSetup`：注册了 `I18nPlugin` 时是 `i18n.dir` 的目录，只注册 `LivecellPlugin` 时是页面的应用目录。`PageLanguage` 与 `Language` 移到 `kxed-i18n`，原路径照常再导出。规则见 [kxed-plugin-i18n 的配置](../plugins/i18n/README.md#配置)与 [Livecell 页面之外的界面语言](LIVECELL.md#页面之外的界面语言)。

| 改动 | 迁移 |
|---|---|
| `RequestLocale` 删除，改名 `RequestLanguage`；`RequestLocale::i18n()` 删除 | 改类型名；要 `I18n` 时写 `ctx.i18n()?` |
| `livecell.i18n.default_locale`、`livecell.i18n.supported`（`KXED__LIVECELL__I18N__*`）删除，写了时 `livecell` section 以未知键失败 | 移到 `i18n.default_locale`、`i18n.supported`（`config/i18n.toml`，`KXED__I18N__DEFAULT_LOCALE`、`KXED__I18N__SUPPORTED`） |
| `LivecellI18nConfig` 与 `LivecellConfig::i18n()` 删除 | 读 `I18nConfig`（`kxed::plugins::i18n::I18nConfig`）的 `locales()` |
| `i18n.supported` 缺省从 `[]` 改为 `["en"]`，空列表与不含默认语言的列表都以配置错误失败，不再表示「`i18n.dir` 下的全部语言」 | 把要协商的语言全部列进 `i18n.supported` |
| facade feature `livecell` 隐含 `i18n` | 无需改动；`kxed::plugins::i18n` 在开了 `livecell` 的应用里也可用 |
| Livecell 缺目录的报错前缀从 `livecell.i18n:` 改为 `livecell: i18n.supported:` | 按报错文本匹配的脚本改成新前缀 |

```bash
rg -n 'RequestLocale|livecell\.i18n|LivecellI18nConfig|KXED__LIVECELL__I18N' -g '*.rs' -g '*.toml' -g '*.env' -g '*.yaml'
rg -n '^\[i18n\]' -g 'livecell.toml'
```

改前：

```rust
async fn greeting(locale: RequestLocale) -> String {
    locale.t("greeting")
}
```

```toml
# config/livecell.toml
[i18n]
supported = ["en", "zh-CN"]
```

改后：

```rust
async fn greeting(language: RequestLanguage) -> String {
    language.t("greeting")
}
```

```toml
# config/i18n.toml
supported = ["en", "zh-CN"]
```

## fly-two-factor-guard

引入提交：`92993516`（2026-10-18）

Fly 账户的 JSON 两步登录原来只能写 `ctx.two_factor_login()?` 与 `ctx.auth_sessions()?`，两者固定是缺省 guard：账户挂在非缺省 guard 上时，challenge 签在缺省 guard 的用途下，失败计数记在缺省 guard 名下，签出的 token 也属于缺省 guard。现在 auth 的 `AppCtxAuth` 新增 `ctx.two_factor_login_of(guard)` 与 `ctx.totp_setup_of(guard, accounts)`，与 `auth_sessions_of` 成对；`FlyTwoFactor` 记着账户所属的 guard，经 `guard()` 读出。写法见 [Fly 的账户与会话](FLY.md#账户与会话)。

| 改动 | 迁移 |
|---|---|
| `FlyTwoFactor::new(service)` 改为 `FlyTwoFactor::new(service, guard)`，`guard` 是 `GuardName` | 自己构造 `FlyTwoFactor` 的应用传入与 `FlyAccounts::with_guard` 相同的 guard，没写 `with_guard` 时传 `auth.default_guard`（`ctx.default_guard()?`）；用 `FlyAccountPlugin::seaorm` 发布的不用改 |
| JSON 两步登录与签发按 `FlyTwoFactor::guard()` 取 | 账户挂在缺省 guard 上的应用照旧可用；挂在别的 guard 上的把 `ctx.two_factor_login()?` 与 `ctx.auth_sessions()?` 换成 `ctx.two_factor_login_of(guard)?` 与 `ctx.auth_sessions_of(guard)?` |

```bash
rg -n 'FlyTwoFactor::new|fly_two_factor\(\)' -g '*.rs'
```

改前：

```rust
let accounts = ctx.fly_two_factor()?;
let principal = ctx.two_factor_login()?.open(challenge)?.verify(&accounts, code).await?;
let issued = ctx.auth_sessions()?.issue_token(principal, LoginOptions::default()).await?;
```

改后：

```rust
let accounts = ctx.fly_two_factor()?;
let guard = accounts.guard().as_str();
let principal = ctx.two_factor_login_of(guard)?.open(challenge)?.verify(&accounts, code).await?;
let issued = ctx.auth_sessions_of(guard)?.issue_token(principal, LoginOptions::default()).await?;
```

## sdui-overlay-size-attribute

引入提交：`e4f38c28`（2026-10-18）

Modal、Drawer 与 Wizard 原来把档位写在根上的 `data-kxed-size`，它同时是控件档位：sm 或 lg 的 Drawer 里，表格搜索框、筛选与列设置 summary、LightFilter 触发器跟着变高变矮，同一工具条的按钮不变，一行高度不齐。现在容器的档位不传给其中的控件，工具条里的按钮随工具条取档。规则见 [SDUI 的尺寸体系](SDUI.md#尺寸体系)。

| 改动 | 迁移 |
|---|---|
| Modal 与 Drawer 的宽度阶梯改写 `data-kxed-overlay-size`（`OverlaySize::DATA`），runtime 自建的离开确认框同样改写 | 主题或应用 CSS 里按 `.kxed-modal[data-kxed-size=..]`、`.kxed-drawer[data-kxed-size=..]` 写的选择器改按 `data-kxed-overlay-size` |
| Wizard 的 `size` 写在步骤条 `kxed-wizard-list` 上，根上不再有 `data-kxed-size` | 按 `.kxed-wizard[data-kxed-size=..]` 写的样式改按 `.kxed-wizard-list[data-kxed-size=..]` |
| 表格工具条里没有显式 `size` 的按钮读工具条的 `--kxed-input-height`，`toolbar_size(Size::Sm)` 时一起取 sm | 只为对齐工具条而给 `toolbar(..)` 里的按钮写的 `size(..)` 可以删掉；显式写了的按钮保留自己的档 |

```bash
rg -n 'kxed-(modal|drawer|wizard)\[data-kxed-size' -g '*.css'
```

改前：

```css
.kxed-drawer[data-kxed-size="lg"] { --kxed-overlay-size: 45rem; }
```

改后：

```css
.kxed-drawer[data-kxed-overlay-size="lg"] { --kxed-overlay-size: 45rem; }
```

## sdui-hover-tooltips

引入提交：`e4f38c28`（2026-10-18）

组件库的悬停说明原来有两种写法：导航徽章、富文本与 Markdown 工具栏按钮、面包屑省略号写原生 `title`，其他纯图标控件用 SDUI `Tooltip`，外观与延时都不一致；桌面折叠侧栏后条目只剩一列空白。现在这些说明都走 `Tooltip`，折叠侧栏的条目显示图标或标签首字并带名称说明。规则见 [SDUI 的布局与导航](SDUI.md#布局与导航)。

| 改动 | 迁移 |
|---|---|
| 侧栏导航的条目链接与分组头外层多一层 `div.kxed-tooltip.kxed-nav-tooltip`，`li` 的直接子元素不再是 `.kxed-nav-item` | 应用 CSS 里 `li > .kxed-nav-item` 这类直接子选择器改成后代选择器，或写成 `li > .kxed-nav-tooltip > .kxed-nav-item` |
| 可折叠分组的 Alpine 状态由 `open` 改名 `expanded` | 自己往分组里放、读写这个状态的模板表达式改用 `expanded` |
| 导航徽章、富文本与 Markdown 工具栏按钮、面包屑省略号去掉 `title`，说明改为相邻的 `role="tooltip"` 面板；按钮的 `aria-label` 不变 | 按 `title` 属性定位这些元素的浏览器用例改按 `aria-label` 或 `role="tooltip"` 的文字 |
| 面包屑与二级导航的样式从 `panel-navigation.css` 移到 `panel-page-nav.css` | 无，样式随组件 `Html` 上浮 |

```bash
rg -n 'li > \.kxed-nav-item|kxed-nav-group.*open|\[title=' -g '*.css' -g '*.mjs' -g '*.ts'
```

改前：

```css
.kxed-navigation li > .kxed-nav-item { font-weight: 600; }
```

改后：

```css
.kxed-navigation li > .kxed-nav-tooltip > .kxed-nav-item { font-weight: 600; }
```

## select-by-name-of

引入提交：`0e2cb22a`（2026-10-19）

按名字选实例的方法原来有两种后缀：seaorm 与 auth 的 `ctx.db_of(name)`、`ctx.auth_sessions_of(guard)` 写 `_of`，`kxed-core` 的身份与权限方法写 `_for`，同一类入口要分别记。现在统一为 `_of`：`x_of(name)` 是缺省实例 `x()` 的具名版本，行为与参数不变；`code-shape` 拦住有 receiver、第一个参数叫 `guard` 或 `name`、不另收 `Duration` 的 `_for` 方法。规则见 [NAMING 第 3 节](NAMING.md#3-方法与函数)。

| 改动 | 迁移 |
|---|---|
| `AppCtx`、`RequestContext`、`Ws` 与 `ConnectionSink` 的 `identity_for(guard)` 改名 `identity_of(guard)` | 改调用处的方法名 |
| `AppCtx` 与 `AppCtxAccess` 的 `require_identity_for(guard)`、`grants_for(guard)` 改名 `require_identity_of(guard)`、`grants_of(guard)` | 改调用处的方法名，`.await` 不变 |
| `AppCtx`、`RequestContext` 与 `Ws` 的 `is_identity_unavailable_for(guard)` 改名 `is_identity_unavailable_of(guard)` | 改调用处的方法名 |
| `AuthConfig::stateful_for(guard)` 改名 `stateful_of(guard)` | 改调用处的方法名 |

```bash
rg -n '\b(identity_for|require_identity_for|grants_for|is_identity_unavailable_for|stateful_for)\(' -g '*.rs'
```

改前：

```rust
let admin = ctx.require_identity_for("admin").await?;
let grants = ctx.grants_for("admin").await?;
```

改后：

```rust
let admin = ctx.require_identity_of("admin").await?;
let grants = ctx.grants_of("admin").await?;
```

## seaorm-as-connection

引入提交：`0e2cb22a`（2026-10-19）、`eaab6d51`（2026-10-23）
`AsConnection` 原来只用在 `audit::soft_delete`、`restore` 与 `force_delete` 上，分页、租户写入、乐观锁与 `dialect` 仍收泛型 `C: ConnectionTrait`，传 `ctx.db()?` 返回的 `Arc` 时要写 `&*db`。现在 `kxed-plugin-seaorm` 收连接的公开入口都收 `&impl AsConnection`，`Arc`、事务与迁移里的 `manager.get_connection()` 直接传引用；`AsConnection` 要求 `Sync`，并新增迁移连接 `DatabaseExecutor` 的实现。入口清单见 [SeaORM plugin 的连接句柄](../plugins/seaorm/README.md#连接句柄)。

| 改动 | 迁移 |
|---|---|
| `PaginateJson` 的 `paginate_json`、`cursor_json`、`cursor_json_desc`，`tenant::insert_in`、`update_in`、`save_in`、`update_checked_in`、`delete_in`，`lock_version::update_checked`，`#[tenant]` 与 `#[lock_version]` 生成的方法，`dialect`、`schema_current`、`lock_for_ddl`、`fence::FencedTable::commit` 与 `testing::FactoryBuilder` 的 `create`、`create_one`，连接参数由 `&C`（`C: ConnectionTrait`）改为 `&impl AsConnection` | `&*db` 照旧能传，改写成 `&db`；自己的泛型函数收 `C: ConnectionTrait` 再转给这些入口的，改收 `&impl AsConnection` |
| `audit::add_columns` 与 `fence::FencedTable::claim` 的连接参数改为 `&impl AsConnection<Connection: TransactionTrait>` | 同上 |
| `kxed-plugin-search` 的 `Search::record_change`、`record_changes` 与 `record` 的连接参数由 `&C`（`C: ConnectionTrait`）改为 `&impl AsConnection` | `ctx.transaction` 闭包里的 `&*txn` 改写 `&txn`；`record::<M, _>(..)` 改为 `record::<M>(..)`，`record_changes::<C, I, K>` 去掉连接类型参数 |
| 写了显式泛型参数的调用少了连接类型参数 | `insert_in::<A, C>(..)` 改为 `insert_in::<A>(..)`，其余入口同理 |
| 应用自己为包装类型实现 `AsConnection` 时要满足 `Sync` | 包装的连接本身是 `Sync`，通常不用改 |

```bash
rg -n '&\*(db|txn)\b|C: ConnectionTrait' -g '*.rs'
```

改前：

```rust
let db = ctx.db()?;
let page = note::Entity::find().paginate_json(&*db, &query).await?;
change.update_checked(&ctx, &*db).await?;
```

改后：

```rust
let db = ctx.db()?;
let page = note::Entity::find().paginate_json(&db, &query).await?;
change.update_checked(&ctx, &db).await?;
```

## livecell-handle-addressing

引入提交：`1daa273d`（2026-10-19）

`ctx.livecell()?` 的句柄 `Livecell` 原来解引用到 `LivecellRuntime`：同一个值上 `notify` 返回 `AppErr`，经解引用调到的 `push`、`broadcast`、`publish` 与 `notify_viewer` 返回 `RuntimeError`，要另写 `.map_err(runtime_error_of)?`；runtime 的 `push` 按 topic、`broadcast` 不带目标，与按 uid 的 `ctx.push`、按 topic 的 `ctx.broadcast` 同名而寻址错开，把 uid 当 topic 传给 `push` 时投给 0 个页面、不报错。站内信的 `ctx.notify` 只收 `&Recipient`，同一个登录用户要为站内信与会话通知各拼一次收件人；会话通知收到裸 uid 时每次调用都写一条 warn。现在句柄不再解引用，只有 `notify`、`broadcast(topic, effect)`、`broadcast_all(effect)`、`publish` 与 `language`，错误都已是 `AppErr`，寻址与 `ctx.push`、`ctx.broadcast` 一致；`ctx.notify` 与 `ctx.notifications` 收 `impl Into<Recipient>`，登录用户的 `Uid` 直接传入；裸 uid 的 warn 按进程级窗口合并。规则见 [LIVECELL 的在 handler 与 Task 里投递](LIVECELL.md#在-handler-与-task-里投递)。

| 改动 | 迁移 |
|---|---|
| `Livecell` 不再实现 `Deref<Target = LivecellRuntime>`；新增返回 `AppErr` 的 `broadcast(topic, effect)`，它就是原来经解引用的 `push(topic, effect)` | `ctx.livecell()?.push(topic, effect).await.map_err(runtime_error_of)?` 改为 `ctx.livecell()?.broadcast(topic, effect).await?` |
| 推给全部页面的写法改名 `broadcast_all(effect)`，返回 `AppErr` | 原来的 `ctx.livecell()?.broadcast(effect).map_err(runtime_error_of)?` 改为 `ctx.livecell()?.broadcast_all(effect)?` |
| 句柄上的 `publish(topic, name, payload)` 返回 `AppErr` | 删掉 `.map_err(runtime_error_of)` |
| `realtime`、`notification_action`、`notify_viewer` 等其余 runtime 方法不能再经句柄调用 | 组件与 plugin 取 `ctx.require_state::<LivecellRuntime>()?` 再调，错误写 `.map_err(runtime_error_of)?` |
| notify 的 `ctx.notify(to, n)` 与 `ctx.notifications(of)` 的收件人参数由 `&Recipient` 改为 `impl Into<Recipient>`；`Recipient` 新增 `From<Uid>`、`From<&Uid>`、`From<&Identity>` 与 `From<&Recipient>`，不带 guard 的 uid 转成的收件人在发送与读站内信时返回 `InvalidRequest` | 现有 `ctx.notify(&recipient, n)` 不用改；登录用户直接写 `ctx.notify(identity.uid(), n)` 或 `ctx.notify(&Uid::of(&guard, id), n)`；带 turbofish 的 `ctx.notify::<N>(..)` 去掉 `::<N>` |
| 会话通知收到裸 uid 时的 warn 按进程级窗口合并，带 `suppressed` 字段 | 按 warn 条数告警的规则改为加上 `suppressed` |

```bash
rg -n -U 'livecell\(\)\?\s*\.(push|broadcast|realtime|notify_viewer|notification_action)\(|notify::<' -g '*.rs'
```

改前：

```rust
let pushed = ctx.livecell()?.push("orders", effect).await.map_err(runtime_error_of)?;
let everyone = ctx.livecell()?.broadcast(announcement).map_err(runtime_error_of)?;
ctx.notify(&Recipient::user_of(&guard, &user), InvoicePaid { invoice }).await?;
ctx.livecell()?.notify(Uid::of(&guard, &user), ("success", "Paid")).await?;
```

改后：

```rust
let pushed = ctx.livecell()?.broadcast("orders", effect).await?;
let everyone = ctx.livecell()?.broadcast_all(announcement)?;
let to = Uid::of(&guard, &user);
ctx.notify(&to, InvoicePaid { invoice }).await?;
ctx.livecell()?.notify(&to, ("success", "Paid")).await?;
```

## fly-dashboard-widget-data

引入提交：`5a833cdf`（2026-10-19）

Fly 仪表盘卡片原来经 `serde_json::Value` 在 `load` 与组装之间传读数：`load` 返回 `WidgetData::new(json!({..}))`，组装方法收 `&Value`，非就绪时是 `Value::Null`，键名拼错时卡片静默显示 0；同一个模块里 `widget` 既是加卡片也是组装卡片。现在读数是卡片的关联类型 `Data`，组装方法改名 `build`，只在就绪时收到 `Some(&data)`。Panel 的 `page` 与 `dashboard` 的导航条目与 Resource 用同一种标签与图标模型。合同见 [Fly 的仪表盘](FLY.md#仪表盘) 与 [Fly 的 Panel](FLY.md#panel)。

| 改动 | 迁移 |
|---|---|
| `DashboardWidget` 新增关联类型 `type Data: Send + Sync + 'static`，`load` 返回 `Result<WidgetData<Self::Data>, ResourceError>` | 把 `json!` 里的字段写成一个结构体作 `Data`，`WidgetData::new(json!({..}))` 改成 `WidgetData::new(reading)` |
| 组装方法 `fn widget(&self, data: &Value)` 改为 `fn build(&self, data: Option<&Self::Data>)` | 改名，`None` 时只返回带标题的 widget，`data[key].as_f64().unwrap_or_default()` 改成读结构体字段 |
| `WidgetData` 带类型参数 `WidgetData<T>` | 写出类型的地方改成 `WidgetData<Self::Data>` 或具体类型 |
| SDUI `WidgetStatus` 多了一个私有的重试字段，不能再用结构体字面量构造 | 改用 `WidgetStatus::new(state).with_updated_at(..).with_stale(..)`，要重试按钮时加 `.with_retry(action, arguments)` |
| `Panel::page` 的 `label` 由 `impl Into<String>` 改为 `impl IntoLabel` | `&str`、`String` 与 `&String` 照旧；传 `Cow<str>` 这类别的 `Into<String>` 类型时先 `.to_string()`；要按语言变或带图标时传 `Label::new(|page| ..).icon(icon)`，现行写法见 [fly-panel-label-language](#fly-panel-label-language) |

```bash
rg -n 'impl DashboardWidget|WidgetData::new\(|WidgetStatus \{|\.page\(' -g '*.rs'
```

改前：

```rust
impl DashboardWidget for TenantOrders {
    type Widget = StatWidget;

    async fn load(&self, viewer: &Viewer) -> Result<WidgetData, ResourceError> {
        let summary = self.0.summary(viewer).await?;
        Ok(WidgetData::new(json!({ "orders": summary.orders })))
    }

    fn widget(&self, data: &Value) -> StatWidget {
        let orders = data["orders"].as_f64().unwrap_or_default();
        StatWidget::make().heading("Orders").stat(Stat::number("Orders", orders))
    }
}
```

改后：

```rust
impl DashboardWidget for TenantOrders {
    type Data = Summary;
    type Widget = StatWidget;

    async fn load(&self, viewer: &Viewer) -> Result<WidgetData<Summary>, ResourceError> {
        Ok(WidgetData::new(self.0.summary(viewer).await?))
    }

    fn build(&self, summary: Option<&Summary>) -> StatWidget {
        let card = StatWidget::make().heading("Orders");
        let Some(summary) = summary else { return card };
        card.stat(Stat::number("Orders", summary.orders as f64))
    }
}
```

## sdui-date-column-datetime

引入提交：`22cdba39`（2026-10-19）

`DateColumn` 写 `<time datetime>` 机器读值的方法叫 `datetime_using`，`TimelineItem` 上同一含义、同一参数类型（`impl IntoClosure<String>`）的方法叫 `datetime`，在时间线上写过 `.datetime(..)` 的人换到日期列照写编译不过；参数本来就收静态值，`_using` 的「整个值由闭包算出」也不贴切。现在改名 `DateColumn::datetime`，参数与行为不变。规则见 [NAMING 第 3 节](NAMING.md#3-方法与函数)。

| 改动 | 迁移 |
|---|---|
| `DateColumn::datetime_using(value)` 改名 `DateColumn::datetime(value)` | 改调用处的方法名 |

```bash
rg -n '\.datetime_using\(' -g '*.rs'
```

改前：

```rust
let created = DateColumn::make("created_at").datetime_using(|ctx: &ClosureCtx| cell_text(ctx.get("created_at_utc")));
```

改后：

```rust
let created = DateColumn::make("created_at").datetime(|ctx: &ClosureCtx| cell_text(ctx.get("created_at_utc")));
```

## sdui-tooltip-only

引入提交：`22cdba39`（2026-10-19）

[sdui-hover-tooltips](#sdui-hover-tooltips) 之后，组件库仍有一半悬停说明写原生 `title`：action 家族的 `tooltip`、字段的 `tooltip`、`ToggleButtons::tooltips`、表格列的 `tooltip` 与截断原文、表头整页选择框、`AvatarGroup` 折叠徽标与日历标题按钮；Infolist entry 的 `tooltip` 是第三种只靠 CSS 悬停的面板。两套外观与延时不一致，键盘与触屏用户看不到原生 `title`。现在这些说明都是 SDUI `Tooltip`，原生 `title` 只留在 `<option>` 与 SVG `<title>`。规则见 [SDUI 的反馈](SDUI.md#反馈)。

| 改动 | 迁移 |
|---|---|
| `ActionChrome::attributes` 不再写 `title`；内置 action 把说明包在控件外，下拉、Popover、Popconfirm、带 modal 的 Action 与 Drawer 包在整个组件外、`aria-describedby` 写在触发按钮上 | 自定义 action 渲染完控件后调用 `chrome.wrap_tooltip(ctx, html)`（名字见 [sdui-wrap-tooltip](#sdui-wrap-tooltip)）；按 `.kxed-button` 直接子选择器写的样式，带说明的按钮外多了一层 `div.kxed-tooltip.kxed-action-tooltip` |
| 字段 `tooltip` 改成 label 后的问号标记 `button.kxed-field-tooltip`（外包 `span.kxed-field-title`），控件的 `aria-describedby` 由 `{name}-tooltip` 改为说明面板 id `kxed-tooltip-field-{name}`，读屏专用的 `#{name}-tooltip` 删除 | 按 `#{name}-tooltip` 或控件 `title` 定位的用例改按 `role="tooltip"` 的文字；新目录 key `sdui-field-tooltip` 是问号标记的可访问名 |
| 表格单元格不再带 `title`，列 `tooltip` 与截断原文包在单元格内容外；Infolist entry 的 `.kxed-infolist-entry-tooltip` 从说明面板改成包在值外的 Tooltip 锚点，值不是链接时补 `tabindex="0"` | 主题里给 `.kxed-infolist-entry-tooltip` 写的面板外观改写到 `.kxed-tooltip-panel`；按 `td[title]` 取原文的脚本改读 `role="tooltip"` 面板 |
| `ToggleButtons` 带说明的选项外多一层 Tooltip 锚点，输入框的 `aria-describedby` 追加说明面板 id | 按 `.kxed-toggle-buttons > .kxed-toggle-button` 写的样式改按后代选择器 |

```bash
rg -n 'kxed-infolist-entry-tooltip|-tooltip"|td\[title|\[title=|\.kxed-toggle-buttons > ' -g '*.css' -g '*.mjs' -g '*.ts' -g '*.rs'
```

改前：

```css
.kxed-infolist-entry-tooltip { background: var(--brand-ink); }
```

改后：

```css
.kxed-infolist-entry-tooltip > .kxed-tooltip-panel { background: var(--brand-ink); }
```

## livecell-runtime-addressing

引入提交：`9e8acb40`（2026-10-19）

[livecell-handle-addressing](#livecell-handle-addressing) 让 `ctx.livecell()?` 句柄的 `broadcast(topic, effect)` 按 topic、`broadcast_all(effect)` 投给全部页面，`LivecellRuntime` 上却仍是 `push(topic, effect)` 按 topic、`broadcast(effect)` 投给全部页面：同一个 `broadcast` 在两个类型上含义相反，`push` 在 core 是按 uid 投递，照 `ctx.push` 的习惯给 runtime 传 uid 文本时按名为 uid 的 topic 投递、返回 0、不报错。现在 runtime 的方法与句柄同名同义，同步异步也相同：`broadcast(topic, effect)` 是 `async`，`broadcast_all(effect)` 是同步。会话通知 `ctx.livecell()?.notify` 收到不带 guard 的裸 uid 时原来返回 `Ok(0)` 并写一条限频 warn，站内信 `ctx.notify` 收到同一个值返回 400，同一个错误输入在两个 `notify` 上结局不同；登录用户的 uid 一定带 guard，裸 uid 只会是调用错误，现在两边都返回 400。规则见 [LIVECELL 的在 handler 与 Task 里投递](LIVECELL.md#在-handler-与-task-里投递) 与 [事件之外通知用户](LIVECELL.md#事件之外通知用户)。

| 改动 | 迁移 |
|---|---|
| `LivecellRuntime::push(topic, effect)` 改名 `LivecellRuntime::broadcast(topic, effect)`，参数、返回值与 `async` 不变 | 先把原来的 `runtime.broadcast(effect)` 改成 `runtime.broadcast_all(effect)`，再把 `runtime.push(topic, effect)` 改成 `runtime.broadcast(topic, effect)`；顺序反了，按 topic 的调用会被一起改成 `broadcast_all` |
| 原来投给全部页面的 `LivecellRuntime::broadcast(effect)` 改名 `broadcast_all(effect)`，仍是同步方法 | 同上 |
| `ctx.livecell()?.notify(to, notice)` 的 `to` 不带 guard 时返回 400、code `notify_invalid_request`，文案与站内信相同，不再返回 `Ok(0)`，那条 warn 删除 | 收件人写 `identity.uid()` 或 `Uid::of(&guard, subject)`；按 `livecell notify was given a uid without a guard` 这条日志告警的规则改为看 400 响应 |

```bash
rg -n -U 'runtime\w*\s*\.(push|broadcast)\(|livecell\(\)\?\s*\.notify\(\s*"' -g '*.rs'
```

改前：

```rust
let pushed = runtime.push("public:clock", clock(tick)).await?;
let everyone = runtime.broadcast(announcement)?;
```

改后：

```rust
let pushed = runtime.broadcast("public:clock", clock(tick)).await?;
let everyone = runtime.broadcast_all(announcement)?;
```

## notify-recipient-entity

引入提交：`9e8acb40`（2026-10-19）

notify 的 `Recipient::of(kind, id)` 表示用户之外的实体（团队、门店），core 的 `Uid::of(guard, subject)` 表示登录用户，两者形状相同、含义相反：照 `Uid::of` 顺手写 `Recipient::of("user", id)` 指定用户时编译通过，到发送才返回 `InvalidRequest`。现在非用户实体的构造器改名 `Recipient::entity(kind, id)`，参数、校验与返回值不变；用户收件人仍是 `Uid`、`Recipient::user` 与 `Recipient::user_of`。规则见 [Notify README](../plugins/notify/README.md) 与 [通知教程的通道与事务](guide/17-notifications.md#通道与事务)。

| 改动 | 迁移 |
|---|---|
| `Recipient::of(kind, id)` 改名 `Recipient::entity(kind, id)` | 改调用处的方法名 |

```bash
rg -n 'Recipient::of\(' -g '*.rs'
```

改前：

```rust
ctx.notify(Recipient::of("team", team_id), InvoicePaid { invoice }).await?;
```

改后：

```rust
ctx.notify(Recipient::entity("team", team_id), InvoicePaid { invoice }).await?;
```

## fly-json-login-entry

引入提交：`0fc50ecf`（2026-10-19）

Fly 账户的 JSON 两步登录原来要拼四到五步：`accounts.service().login(..)` 后手写 `.map_err(login_error_of)?`，自己把 `AccountPrincipal` 转成带安全戳与租户的 `AuthPrincipal`，再经 `two_factor_login(ctx)?` 签 challenge；第二步写 `two_factor_login(ctx)?.open(challenge)?.verify(&accounts, code)`，账户句柄传两次。`FlyAccountPlugin::seaorm` 还给 `FlyAccounts` 与 `FlyTwoFactor` 各构造一份 `SeaOrmAccountService`，两份各有一个密码运算名额池，网页登录与 JSON 登录同时满载时 argon2 并发与内存是标称上界的两倍。现在密码一步是 `FlyTwoFactor::login`，第二步是 `FlyTwoFactor::verify`，错误都已是 `AppErr`；两个入口共用一份 service，并发缺省至多 8、内存上界按并发乘 `m_cost` 计。写法见 [Fly 的账户与会话](FLY.md#账户与会话)。

| 改动 | 迁移 |
|---|---|
| `login_error_of` 不再公开，映射并入 `FlyTwoFactor::login(ctx, username, password, tenant)`，状态码与 code 不变 | 密码一步改写 `accounts.login(..)`，按返回的结论分支：`Authenticated(principal)` 交给签发，`Challenge(challenge)` 交给客户端；principal 已带安全戳与租户，删掉自己拼 `AuthPrincipal` 的代码。参数与结论类型的现行写法见 [json-login-step](#json-login-step) |
| 新增 `FlyTwoFactor::verify(ctx, challenge, code)` | 第二步改写 `accounts.verify(ctx, challenge, code).await?` |
| `FlyTwoFactor::new(service, guard)` 改收 `Arc<SeaOrmAccountService>` 与 `impl AsRef<str>` 的 guard，返回 `Result<Self, String>` | 自己构造 service 的应用先 `Arc::new(service)`，把同一个 `Arc` 交给 `FlyAccounts::new` 与 `FlyTwoFactor::new(..)?`，两个入口才共用一个名额池 |

```bash
rg -n 'login_error_of|FlyTwoFactor::new|two_factor_login\(ctx\)\?\.open' -g '*.rs'
```

改前：

```rust
let accounts = ctx.fly_two_factor()?;
let result = accounts.service().login(username, password, ctx.client_ip()).await;
match result.map_err(login_error_of)? {
    AccountLogin::Authenticated(account) => {
        let principal = AuthPrincipal::new(account.subject).with_security_stamp(account.security_stamp).with_tenant(tenant);
        let issued = accounts.auth_sessions(ctx)?.issue_token(principal, LoginOptions::default()).await?;
        Ok(serde_json::json!({ "token": issued.token.expose_secret() }))
    }
    AccountLogin::Challenge(account) => {
        let principal = AuthPrincipal::new(account.subject).with_security_stamp(account.security_stamp).with_tenant(tenant);
        Ok(serde_json::json!({ "two_factor": accounts.two_factor_login(ctx)?.challenge(&principal)? }))
    }
}
let principal = accounts.two_factor_login(ctx)?.open(challenge)?.verify(&accounts, code).await?;
```

改后：

```rust
let accounts = ctx.fly_two_factor()?;
match accounts.login(username, password, Some(tenant)).await? {
    LoginStep::Authenticated(principal) => {
        let issued = accounts.auth_sessions().issue_token(principal, LoginOptions::default()).await?;
        Ok(serde_json::json!({ "token": issued.token.expose_secret() }))
    }
    LoginStep::Challenge(challenge) => Ok(serde_json::json!({ "two_factor": challenge })),
}
let principal = accounts.verify(challenge, code).await?;
```

## error-mapping-direction

引入提交：`0fc50ecf`（2026-10-19）

错误映射函数都写 `x_error_of(err)`，`x` 是映射里 `AppErr` 之外的那一侧：进 `AppErr` 的写来源（`redis_error_of`、`runtime_error_of`），从 `AppErr` 出去的写目标（`live_error_of` 得到 `LiveError`，`resource_error_of` 得到 `ResourceError`）。`kxed-core` 的 `app_err_of(failure, otherwise)` 把 `CallFailure` 变成 `AppErr`，却写了 `AppErr` 这一侧，和规则相反。现在它改名 `call_failure_error_of`，签名、状态码与映射都不变；`code-shape` 拒绝两侧都不是 `AppErr` 的公开 `x_error_of` 与 `x_error_from` 后缀。从 `AppErr` 出去的两个映射后来改名，现行规则见 [into-error-mappings](#into-error-mappings)。

| 改动 | 迁移 |
|---|---|
| `app_err_of(failure, otherwise)` 改名 `call_failure_error_of(failure, otherwise)`，facade 路径 `kxed::error::call_failure_error_of` | 改调用处与 `use` 的函数名 |

```bash
rg -n '\bapp_err_of\b' -g '*.rs'
```

改前：

```rust
use kxed::error::app_err_of;

let error = app_err_of(&failure, StatusCode::INTERNAL_SERVER_ERROR);
```

改后：

```rust
use kxed::error::call_failure_error_of;

let error = call_failure_error_of(&failure, StatusCode::INTERNAL_SERVER_ERROR);
```

## sdui-arguments-closure

引入提交：`77336e06`（2026-10-19）

`Button`、`Action` 与 `Popconfirm` 各有两个参数入口：`arguments(impl IntoIterator<Item = Value>)` 与 `arguments_with(impl IntoClosure<Vec<Value>>)`。后者同样收静态值，两个入口做同一件事，NAMING 规定参数是 `impl IntoClosure<T>` 时静态值与闭包走同一个入口。现在只留 `arguments(impl IntoClosure<Vec<Value>>)`，它收 `[Value; N]` 数组、`Vec<Value>` 与 `|ctx: &ClosureCtx| Vec<Value>` 闭包，`metadata` 本来就是这个形状。规则见 [NAMING 第 3 节](NAMING.md#3-方法与函数)。

| 改动 | 迁移 |
|---|---|
| `Button::arguments_with`、`Action::arguments_with` 与 `Popconfirm::arguments_with` 删除 | 改写 `arguments(..)`，闭包原样传入 |
| `arguments` 不再收任意迭代器 | 数组字面量与 `Vec<Value>` 照写；传 `iter().map(..)` 的调用末尾加 `.collect::<Vec<_>>()` |

```bash
rg -n '\.arguments_with\(|\.arguments\([a-z_]+\.(iter|into_iter)\(' -g '*.rs'
```

改前：

```rust
Button::make("Edit").action("edit").arguments_with(|ctx: &ClosureCtx| vec![ctx.get("id").cloned().unwrap_or(Value::Null)])
```

改后：

```rust
Button::make("Edit").action("edit").arguments(|ctx: &ClosureCtx| vec![ctx.get("id").cloned().unwrap_or(Value::Null)])
```

## sdui-wrap-tooltip

引入提交：`77336e06`（2026-10-19）

NAMING 规定前缀 `with_` 只用于消耗 `self` 的 setter，SDUI 却有两个收 `&self`、把渲染好的控件包上说明并返回 `Html` 的公开方法叫 `with_`，读者会以为是在设置一个 tooltip。现在包装方法用动词 `wrap_`。表格单元格的包装改到 `PreparedColumn` 上，因为说明 id 要按本行本列区分：之前 `TextColumn::make("note").tooltip("Explain")` 在 N 行里输出 N 个同 id 的说明面板，action 的说明在每行动作上也是同一个 id。规则见 [NAMING 第 3 节](NAMING.md#3-方法与函数)与 [SDUI 的反馈](SDUI.md#反馈)。

| 改动 | 迁移 |
|---|---|
| `ActionChrome::with_tooltip(ctx, html)` 改名 `ActionChrome::wrap_tooltip(ctx, html)` | 改调用处的方法名 |
| `Column::with_cell_tooltip(ctx, body)` 删除，改为 `PreparedColumn::wrap_cell_tooltip(body)` | 自定义表格渲染里用手上的 `PreparedColumn` 调用，ctx 由它给出 |
| 表格单元格、表头整页选择框、Infolist entry 与 action 的说明面板 id 改由表、行键、列名、entry 名或控件 markup 导出 | 按 `kxed-tooltip-<说明文字哈希>` 定位这些面板的用例改按 `role="tooltip"` 的文字或目标的 `aria-describedby` 定位 |

```bash
rg -n '\.with_tooltip\(|with_cell_tooltip' -g '*.rs'
```

改前：

```rust
let body = column.column().with_cell_tooltip(prepared.ctx(), column.cell(&prepared));
```

改后：

```rust
let body = prepared.wrap_cell_tooltip(column.cell(&prepared));
```

## config-section-owners

引入提交：`000e9928`（2026-10-19）

声明「哪些 plugin 读这段配置」原来有两种拼写：`#[derive(ConfigSection)]` 写单数 `#[config(owner = P)]`、每个 owner 写一次，隐藏宏 `config_section!` 写复数列表 `owners = [P]`（更早叫 `plugins = [..]`）。现在两处都写 `owners = [..]`，多个 owner 写在同一个列表里；derive 不再接受 `owner = P`，编译报 `unsupported #[config] argument on the struct`。另一个 crate 的 plugin 也读同一个 section 类型时，在它自己的 crate 里写 `kxed_core::config_section!(T, owners = [P]);` 追加登记，同一类型的多次登记合并 owner。规则见 [CONFIGURATION 的 section 的归属](CONFIGURATION.md#section-的归属)。

| 改动 | 迁移 |
|---|---|
| derive 的 owner 属性改写列表形式 | 每个 owner 并进同一个 `owners = [..]` |
| `config_section!` 的参数 `plugins = [..]` 改名 `owners = [..]` | 改参数名，列表内容不变 |

```bash
rg -n '#\[config\([^]]*\bowner\s*=|config_section!\(.*plugins\s*=' -g '*.rs'
```

改前：

```rust
#[derive(Deserialize, ConfigSection)]
#[config(namespace = "plugins.mail", owner = MailPlugin, owner = DigestPlugin)]
pub struct MailConfig {
    pub endpoint: String,
}
```

改后：

```rust
#[derive(Deserialize, ConfigSection)]
#[config(namespace = "plugins.mail", owners = [MailPlugin, DigestPlugin])]
pub struct MailConfig {
    pub endpoint: String,
}
```

## search-sync-operations-total

引入提交：`000e9928`（2026-10-19）

搜索同步 relay 按结局计数的指标名缩写了 operations，与其他指标不缩写的写法不一致。现在改名 `kxed_search_sync_operations_total`，标签 `index`、`outcome` 与取值不变。指标表见 [search 的同步合同](../plugins/search/SYNC.md)。

| 改动 | 迁移 |
|---|---|
| 原名 kxed_search_sync_ops_total 改名 `kxed_search_sync_operations_total{index,outcome}` | 告警规则、看板与查询改用新名字 |

```bash
rg -n 'kxed_search_sync_ops_total' -g '*.yaml' -g '*.yml' -g '*.json' -g '*.rs' -g '*.md'
```

## borrowing-with-names

引入提交：`000e9928`（2026-10-19）

[NAMING 第 3 节](NAMING.md#3-方法与函数)规定前缀 `with_` 只用于 setter，`code-shape` 拒绝收 `&self` 又不返回 `Self` 的公开 `with_x`。两个方法不符：测试的 `TestApp::with_token(&self, token)` 返回另一个类型 `TestClient`，与消耗 `self` 的 `TestRequest::with_token` 同名不同义；Fly 的 `ResourceRoutes::with_return_to(&self, url, list)` 是把列表地址拼进子页地址的转换。现在带 token 的客户端写 `app.client().with_token(token)`，`TestClient::with_token` 是消耗 `self` 的 setter；拼地址的方法改名 `append_return_to`，参数与结果不变。

| 改动 | 迁移 |
|---|---|
| `TestApp::with_token(token)` 删除，新增 setter `TestClient::with_token(token)` | 改写 `app.client().with_token(token)` |
| `ResourceRoutes::with_return_to(url, list)` 改名 `append_return_to(url, list)` | 改调用处的方法名 |

```bash
rg -n '\.with_token\(|with_return_to' -g '*.rs'
```

改前：

```rust
let user = app.with_token(token);
let edit = routes.with_return_to(routes.edit("1"), &list);
```

改后：

```rust
let user = app.client().with_token(token);
let edit = routes.append_return_to(routes.edit("1"), &list);
```

## fly-dashboard-updated-time

引入提交：`0c8b1625`（2026-10-19）

Fly 仪表盘卡片的「更新于」原来只收应用写好的字符串，每个应用都要自己把 `SystemTime` 格式化成文本；计数卡片要逐个写 `as f64`。现在 `WidgetData::with_updated_at` 收 `SystemTime`，页面按 page 语言写成页脚文本，时刻按 UTC 写到分钟；`Stat::number` 收 `impl Into<StatNumber>`，整数与浮点都直接传。卡片取数超时与读取失败的文案也分开了，期限改为每块卡片从开始取数时各自计算。合同见 [Fly 的仪表盘](FLY.md#仪表盘)。

| 改动 | 迁移 |
|---|---|
| `WidgetData::with_updated_at(time: impl Into<String>)` 改为 `with_updated_at(time: SystemTime)` | 传取数时刻 `SystemTime::now()`，删掉应用自己的时间格式化；页脚在英文下写 `Updated 2026-10-19 10:42 UTC`，按页脚原文断言的用例跟着改 |
| `Stat::number(label, value: f64)` 改为 `value: impl Into<StatNumber>` | `u64`、`i64`、`usize` 与 `f32` 直接传，删掉 `as f64`；值的类型原来靠这个 `f64` 参数推断的（例如 `parse()` 的结果）要写出类型 |
| 超时的卡片显示 `fly-dashboard-timeout`（「Loading timed out」「加载超时」），不再与读取失败共用 `sdui-status-error` | 按 `Unable to load` 断言超时卡片的用例改按新文案；目录里覆盖过通用失败文案的应用另给 `fly-dashboard-timeout` 写译文 |
| `WIDGET_LOAD_TIMEOUT` 从「一轮取数共用的期限」改为每块卡片从开始取数起各自的期限，限流改为不保序，先取完的卡片立即让出名额 | 不用改代码；要换期限或并发上限时在 `DashboardContract` 上覆盖 `load_timeout()` 与 `load_concurrency()` |

```bash
rg -n 'with_updated_at\(|Stat::number\(|Unable to load' -g '*.rs'
```

改前：

```rust
async fn load(&self, viewer: &Viewer) -> Result<WidgetData<Summary>, ResourceError> {
    let millis = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as i64);
    Ok(WidgetData::new(self.0.summary(viewer).await?).with_updated_at(format!("{} UTC", &iso_utc(millis)[..16])))
}

fn build(&self, summary: Option<&Summary>) -> StatWidget {
    let card = StatWidget::make().heading("Orders");
    let Some(summary) = summary else { return card };
    card.stat(Stat::number("Orders", summary.orders as f64))
}
```

改后：

```rust
async fn load(&self, viewer: &Viewer) -> Result<WidgetData<Summary>, ResourceError> {
    Ok(WidgetData::new(self.0.summary(viewer).await?).with_updated_at(SystemTime::now()))
}

fn build(&self, summary: Option<&Summary>) -> StatWidget {
    let card = StatWidget::make().heading("Orders");
    let Some(summary) = summary else { return card };
    card.stat(Stat::number("Orders", summary.orders))
}
```

## fly-panel-label-language

引入提交：`0c8b1625`（2026-10-19）

`Panel::page` 按语言取名字的闭包原来收 `&MountCtx`，与 `DashboardContract::label(page)` 收的 page 语言不同形；闭包经 `IntoLabel` 的泛型实现传入，编译器推断不出参数类型，不写 `|ctx: &MountCtx|` 就报 E0282。图标 setter `Label::navigation_icon(icon)` 与契约上由应用实现的 `navigation_icon()` 同名、形状相反。现在闭包统一经 `Label::new(|page| ..)` 传入，收 `&Language`，参数不写类型标注；图标 setter 改名 `Label::icon`，与 SDUI `NavigationItem::icon` 同名；`IntoLabel` 另收 `&String`。合同见 [Fly 的 Panel](FLY.md#panel)。仪表盘契约的名字方法后来改名 `localized_label(page)`，见 [fly-contract-names](#fly-contract-names)。

| 改动 | 迁移 |
|---|---|
| `IntoLabel` 不再为闭包实现，`.page(path, \|ctx: &MountCtx\| .., factory)` 编译不过 | 改写 `.page(path, Label::new(\|page\| ..), factory)`，闭包体里原来传 `ctx` 的地方传 `page` |
| `Label::new` 只收 `Fn(&Language) -> impl Into<String>` 闭包，不再收 `impl IntoLabel` | 固定文案直接传给 `page`；固定文案要带图标时写 `Label::new(\|_page\| "Reports").icon(icon)` |
| `Label::navigation_icon(icon)` 改名 `Label::icon(icon)` | 改方法名 |
| `IntoLabel` 新增 `&String` 的实现 | 删掉为传参写的 `.clone()` 或 `.to_string()` |

```bash
rg -n 'Label::new\(|\.navigation_icon\(Html|\|ctx: &MountCtx' -g '*.rs'
```

改前：

```rust
let reports = Label::new(|ctx: &MountCtx| MESSAGES.text(ctx, "nav-reports")).navigation_icon(icon);
panel.page("reports", reports, || Reports)
```

改后：

```rust
let reports = Label::new(|page| MESSAGES.text(page, "nav-reports")).icon(icon);
panel.page("reports", reports, || Reports)
```

## command-owners

引入提交：`ea7597ee`（2026-10-19）

「只在某个 plugin 注册时生效」原来在两个宏上拼法不同：`#[derive(Command)]` 写可重复的 `plugin = P`，`#[derive(ConfigSection)]` 写 `owners = [P]`。现在命令也写 `owners = [..]`，多个 owner 写在同一个列表里，任一 owner 已注册、按类型声明或被内嵌时命令出现，过滤规则不变。旧写法编译失败，报错给出改写方式。规则见 [运维命令教程的写一条命令](guide/09-commands.md#写一条命令)。

| 改动 | 迁移 |
|---|---|
| `#[command(..)]` 不再接受 `plugin = P` | 改写 `owners = [P]`；原来写了多个 `plugin = ..` 的，并进同一个 `owners = [P, Q]` |

```bash
rg -n -U '#\[command\([^]]*\bplugin\s*=' -g '*.rs'
```

改前：

```rust
#[derive(Command)]
#[command(name = "mail queue stat", plugin = MailPlugin, plugin = DigestPlugin)]
pub struct MailPending;
```

改后：

```rust
#[derive(Command)]
#[command(name = "mail queue stat", owners = [MailPlugin, DigestPlugin])]
pub struct MailPending;
```

## pure-predicate-names

引入提交：`ea7597ee`（2026-10-19）

动作动词只给会改状态的方法，`verify`、`authorize` 不再算返回 `bool` 时可用的动作首词。三个只做判定、没有副作用的公开函数按谓词改名，参数与返回值不变；code-shape 拦住新写的 `verify_*() -> bool` 与 `authorize*() -> bool`。命名规则见 [NAMING 第 3 节](NAMING.md#3-方法与函数)。

| 改动 | 迁移 |
|---|---|
| `kxed_plugin_auth::verify_recovery_code(code, stored)` 改名 `matches_recovery_code` | 改调用，仍只判定不删除 |
| `TopicAuthorizer::authorize(viewer, topic)` 改名 `allows` | 自己调用 topic 鉴权的 host 改方法名；`TopicAuthorizer::new(..)` 的写法不变 |
| `ObjectStoreUploads::verify(token, viewer)` 改名 `accepts` | 改调用；`verifier()` 不变 |

```bash
rg -n 'verify_recovery_code|\.authorize\(&?viewer, |uploads\.verify\(' -g '*.rs'
```

改前：

```rust
let used = stored.iter().position(|digest| verify_recovery_code(code, digest));
if !uploads.verify(&file.token, &viewer) {
    return Err(AppErr::not_found());
}
```

改后：

```rust
let used = stored.iter().position(|digest| matches_recovery_code(code, digest));
if !uploads.accepts(&file.token, &viewer) {
    return Err(AppErr::not_found());
}
```

## crypto-ciphertext-limit

引入提交：`ea7597ee`（2026-10-19）

`Signer::verify_token` 与签名 URL 原来就有 16KiB 上限，`Crypto::decrypt*` 却先整串 base64 解码再判长度，接近请求体上限的密文每次都多分配一份缓冲并做一次 AES-GCM。现在密文整串至多 65536 字符：`decrypt`、`decrypt_string`、`decrypt_json` 在解码之前拒绝更长的输入，返回 `CryptoError::Malformed`（400 `decrypt_failed`）；`encrypt`、`encrypt_string`、`encrypt_json` 遇到会产出超长密文的明文（超过 49119 字节）返回 `CryptoError::Encode`（500 `encrypt_failed`），加密成功的密文总能解开。private cookie 用同一格式，受浏览器 4KiB 限制，不受影响。格式见 [crypto README 的格式](../crates/core/src/crypto/README.md#格式)。

| 改动 | 迁移 |
|---|---|
| 超过 65536 字符的密文解不开 | 升级前用旧版本解开已存的超长密文，明文改存对象存储或拆成多列后再加密；`length(列) > 65536` 查出这些行 |
| 超过 49119 字节的明文加密失败 | 大块数据放对象存储，只加密对象 key 或其中的敏感字段 |

```bash
rg -n '\.(encrypt|encrypt_string|encrypt_json|decrypt|decrypt_string|decrypt_json)\(' -g '*.rs'
```

## object-store-csp-sandbox

引入提交：`ea7597ee`（2026-10-19）

`ObjectStoreClient::inline` 内联下发的 PDF 原来不带 CSP，没注册 SecurityPlugin 时浏览器按应用的源打开它，带脚本或表单动作的 PDF 拿到的能力比沙箱里多。现在 `download` 与 `inline` 的响应都带 `Content-Security-Policy: sandbox`，SecurityPlugin 保留这条响应自带的 CSP。图片、`<video>` 与 `<audio>` 照常显示；Chrome 155 实测带 `sandbox` 的 PDF 在顶层、`<iframe>` 与 `<embed>` 里都照常渲染，PDF 里的脚本与表单动作不再运行。规则见 [object-store README 的下载与内联显示](../plugins/object-store/README.md#下载与内联显示)。

| 改动 | 迁移 |
|---|---|
| 响应多一个 `Content-Security-Policy` 头 | 断言响应头完全相等的测试补上这一项 |
| 依赖 PDF 内脚本或表单提交的文档不再工作 | 这类文档改由应用页面实现交互，或作为附件 `download` 下发 |

## shell-variable-names

引入提交：`ea7597ee`（2026-10-19）

单下划线的 `KXED_*` 变量只留给测试（`KXED_TEST_*`）与仓库工具，配置项一律写 `KXED__<段>__<键>`。部署文档与示例里原来有几个单下划线变量，读起来像框架读取的配置；测试脚本与浏览器用例的变量也不带 `KXED_TEST_`。规则见 [NAMING 第 5 节](NAMING.md#5-配置键环境变量与-feature)。

| 改动 | 迁移 |
|---|---|
| EC2 README 的 `KXED_REDIS_URL` 改为 shell 局部值 `REDIS_URL` | 照抄过这段脚本的部署改用 `REDIS_URL`，或直接导出 `KXED__REDIS__URL` |
| Kubernetes README 的 `KXED_TASK_URL_FILE`、`KXED_RESOURCE_CONFIG_DIR` 改为 `TASK_URL_FILE`、`RESOURCE_CONFIG_DIR` | 照抄过的脚本同样改名，它们只在 shell 里使用 |
| livecell-cluster 示例的 `KXED_EXAMPLE_UPLOAD_KEY` 删除 | 直接导出 `KXED__LIVECELL__UPLOADS__TOKEN_KEY` |
| kind 冒烟的 `KXED_RUNTIME_CONTEXT`、`KXED_SCHEMA_CONTEXT` 改名 `KXED_TEST_DEPLOY_RUNTIME_CONTEXT`、`KXED_TEST_DEPLOY_SCHEMA_CONTEXT` | 本机跑 kind 冒烟时用新名 |
| 浏览器用例基址 `KXED_BROWSER_BASE_URL` 改名 `KXED_TEST_BROWSER_BASE_URL` | 本机对已启动的示例跑 browser-regression 时用新名 |

```bash
rg -n 'KXED_(REDIS_URL|TASK_URL_FILE|RESOURCE_CONFIG_DIR|EXAMPLE_UPLOAD_KEY|RUNTIME_CONTEXT|SCHEMA_CONTEXT|BROWSER_BASE_URL)\b' -g '*.sh' -g '*.md' -g '*.mjs' -g '*.yaml'
```

## guard-name-constructors

引入提交：`0b61f150`（2026-10-19）

收 guard 名的入口原来有两种参数类型、两种校验结论：`auth_sessions_of` 这类入口收 `impl AsRef<str>`，`Uid::of` 与 `Recipient::user_of` 只收 `&GuardName`，同一个 Task 里前一行写 `"admin"`、下一行要写 `&GuardName::new("admin")?`；auth 的 `TwoFactorLogin::new` 与 `TotpSetup::new` 不校验名字、直接返回 `Self`，拼错的 guard 名让 challenge 签在不存在的 guard 用途下，Fly 的 `FlyAccounts::with_guard` 却校验并返回 `Result<Self, String>`。现在寻址值的构造器也收 `impl AsRef<str>`；构造绑定 guard 对象的入口都按 `GuardName` 规则校验，返回 `Result<_, GuardNameError>`，与 `AuthGuard::new` 一致；`GuardNameError` 实现了到 `PluginError`（配置错误）与 `AppErr`（500）的 `From`。规则见 [AUTH 的 guard](AUTH.md)。

| 改动 | 迁移 |
|---|---|
| `Uid::of(guard, subject)` 与 `Recipient::user_of(guard, subject)` 的 guard 改收 `impl AsRef<str>` | 原写法照常编译；可以把 `&GuardName::new("admin")?` 改写 `"admin"`。名字不合规则时得到裸 uid，notify 与 Livecell 会话通知在使用处返回 400 |
| `TwoFactorLogin::new` 与 `TotpSetup::new` 返回 `Result<_, GuardNameError>` | 调用处加 `?`；在返回 `PluginResult` 或 `Result<_, AppErr>` 的函数里直接 `?` |
| `FlyAccounts::with_guard` 的错误类型由 `String` 改为 `GuardNameError` | 原来 `.map_err(PluginError::config)?` 或 `.map_err(\|e\| e.to_string())?` 的地方改写 `?` |

```bash
rg -n 'TwoFactorLogin::new|TotpSetup::new|with_guard\(|GuardName::new\(' -g '*.rs'
```

改前：

```rust
let login = TwoFactorLogin::new(ctx.signer()?, "admin", limiter);
let to = Uid::of(&GuardName::new("admin").map_err(|error| error.to_string())?, &id);
```

改后：

```rust
let login = TwoFactorLogin::new(ctx.signer()?, "admin", limiter)?;
let to = Uid::of("admin", &id);
```

## json-login-step

引入提交：`0b61f150`（2026-10-19）

两套账户表的 JSON 两步登录原来写法不同：auth `with_accounts()` 的 `ctx.accounts()?.login` 返回 `AccountLogin::Challenge(principal)`，应用还要自己经 `ctx.two_factor_login()?` 签 challenge，第二步写 `ctx.two_factor_login()?.open(challenge)?.verify(&ctx.accounts()?, code)`；Fly 的 `FlyTwoFactor` 两步就够，但每个方法另收 `ctx`，密码收 `&str`，结论叫 `FlyLoginStep`。自己构造 service 走 `FlyAccountPlugin::database` 的应用还要手工构造并发布 `FlyTwoFactor`，guard 写两次，框架不核对两处一致。现在两边同名同形：`login` 收 `SecretString` 密码、返回 auth 的 `LoginStep`（`Authenticated(AuthPrincipal)` 或 `Challenge(String)`），`verify(challenge, code)` 做第二步，`auth_sessions()` 签发；`ctx.fly_two_factor()?` 每次从 `FlyAccounts` 取那一份 service 与 guard，`seaorm` 与 `database` 两种接线都不必另外构造或发布。写法见 [auth README 的 SeaORM 账户表](../plugins/auth/README.md#seaorm-账户表) 与 [Fly 的账户与会话](FLY.md#账户与会话)。

| 改动 | 迁移 |
|---|---|
| auth 的 `AccountLogin` 删除，`SeaOrmAccounts::login` 返回 `LoginStep`，启用了 TOTP 的账户直接得到签好的 challenge | 分支改写 `LoginStep::Authenticated(principal)` 与 `LoginStep::Challenge(challenge)`，删掉 `ctx.two_factor_login()?.challenge(&principal)?` |
| 新增 `SeaOrmAccounts::verify(challenge, code)` 与 `SeaOrmAccounts::auth_sessions()` | 第二步改写 `ctx.accounts()?.verify(challenge, code).await?` |
| `FlyLoginStep` 删除，`FlyTwoFactor::login(username, password, tenant)` 返回 `LoginStep`，`password` 改收 `SecretString`，不再收 `ctx` | 改写 `accounts.login(username, password, Some(tenant))`；请求体里的密码字段声明成 `SecretString` |
| `FlyTwoFactor::verify(challenge, code)` 与 `FlyTwoFactor::auth_sessions()` 不再收 `ctx`，`auth_sessions()` 不返回 `Result`；`two_factor_login(ctx)` 不再公开 | 删掉 `ctx` 参数与 `auth_sessions` 后的 `?` |
| `ctx.fly_two_factor()` 返回 `FlyTwoFactor` 本身而不是 `Arc`，`FlyTwoFactor::new` 删除，`service()` 返回 `Result`；账户 service 不是 `SeaOrmAccountService` 时 500 `fly_account_service_mismatch` | 删掉自己构造并 `provide` `FlyTwoFactor` 的代码，guard 只在 `FlyAccounts::with_guard` 写 |

```bash
rg -n 'AccountLogin|FlyLoginStep|FlyTwoFactor::new|fly_two_factor|two_factor_login\(\)\?\.(challenge|open)' -g '*.rs'
```

改前：

```rust
match ctx.accounts()?.login(username, password).await? {
    AccountLogin::Authenticated(principal) => issue(ctx, principal).await,
    AccountLogin::Challenge(principal) => Ok(json!({ "two_factor": ctx.two_factor_login()?.challenge(&principal)? })),
}
let principal = ctx.two_factor_login()?.open(challenge)?.verify(&ctx.accounts()?, code).await?;
```

改后：

```rust
let accounts = ctx.accounts()?;
match accounts.login(username, password).await? {
    LoginStep::Authenticated(principal) => issue(ctx, principal).await,
    LoginStep::Challenge(challenge) => Ok(json!({ "two_factor": challenge })),
}
let principal = accounts.verify(challenge, code).await?;
```

## into-error-mappings

引入提交：`0b61f150`（2026-10-19）

同一个 crate 里 `live_error_of` 把 `AppErr` 转成 `LiveError`，`runtime_error_of` 却把 `RuntimeError` 转成 `AppErr`，两个名字形状相同、方向相反，读 `.map_err(f)` 要查签名才知道是转进还是转出。现在名字读得出方向：进 `AppErr` 的仍写 `<来源>_error_of(err)`（`runtime_error_of`、`redis_error_of`、`call_failure_error_of` 不变），出 `AppErr` 的自由函数写 `into_<目标>_error(err)`，参数、返回值与归类不变；`code-shape` 拒绝不返回 `AppErr` 的 `x_error_of` 与不收 `AppErr` 或返回 `AppErr` 的 `into_x_error`。规则见 [NAMING 第 3 节](NAMING.md#3-方法与函数)。

| 改动 | 迁移 |
|---|---|
| `live_error_of(error)` 改名 `into_live_error(error)`，facade 路径 `kxed::plugins::livecell::into_live_error` | 改调用处与 `use` 的函数名 |
| Fly 的 `resource_error_of(error)` 改名 `into_resource_error(error)`，facade 路径 `kxed::plugins::livecell::into_resource_error`，后来移到 `fly` 模块下，见 [fly-resource-error-path](#fly-resource-error-path) | 改调用处与 `use` 的函数名 |

```bash
rg -n '\b(live|resource)_error_of\b' -g '*.rs'
```

改前：

```rust
let error = ResourceError::new(resource_error_of(error).kind(), "The export could not start.");
app.submit(task).await.map_err(live_error_of)?;
```

改后：

```rust
let error = ResourceError::new(into_resource_error(error).kind(), "The export could not start.");
app.submit(task).await.map_err(into_live_error)?;
```

## notify-legacy-push

引入提交：`0b61f150`（2026-10-19）

连接 uid 带 guard 之前写下的 outbox 行（种类 `user`、id 是裸 subject）原来照旧按裸 subject 推送。多 guard 应用里同一个 subject 在别的 guard 下也可能有在线连接，这条提示会推给那个人。现在 relay 不推这类行，把它原样记成死信，原因写明先跑 `notify recipient update --guard <name>`；改写同时覆盖这些死信，之后 `notify dead retry` 按 `<guard>:<subject>` 重新投递。站内信不受影响，仍按收件人隔离。命令见 [Notify README](../plugins/notify/README.md)。

| 改动 | 迁移 |
|---|---|
| 种类 `user` 的 outbox 行不再推送，进死信，原因含 `notify recipient update` | 升级后执行 `notify recipient update --guard <name>` 直到 `more` 为 false，再执行 `notify dead retry` 重放这批死信；不想补推的直接 `notify dead purge` |

```bash
rg -n 'recipient update|dead retry' -g '*.sh' -g '*.yaml' -g '*.md'
```

改前：

```text
notify recipient update --guard user   # 旧行此前已按裸 subject 推送过
```

改后：

```text
notify recipient update --guard user
notify dead retry
```

## sdui-widget-time

引入提交：`a5da528d`（2026-10-19）

同一块卡片里原来有三种时刻类型：SDUI 外壳的更新时间收应用写好的文本，`Stat::countdown` 收 Unix 毫秒，Fly 的 `WidgetData::with_updated_at` 收 `SystemTime`；页脚固定按 UTC 显示，查看者要自己换算。现在卡片里的时刻都收 `SystemTime`，页脚的更新时间写成带 `data-livecell-local-time="datetime"` 的 `<time>`：服务端文本是到分钟的 UTC，browser runtime 按查看者的时区改写，与 `DateColumn::viewer_time_zone` 同一机制，脚本未执行时保留 UTC。合同见 [SDUI 只读详情与仪表盘](SDUI.md#只读详情与仪表盘) 与 [Fly 的仪表盘](FLY.md#仪表盘)。

| 改动 | 迁移 |
|---|---|
| `WidgetChrome::updated_at(time: impl IntoClosure<String>)` 与自定义 widget 经 `widget_chrome_builders!` 生成的同名 builder 改为收 `impl IntoClosure<SystemTime>` | 传取数时刻，删掉应用自己的时间格式化；要按固定的业务时区写时间时，把文本放进 `footer(..)` |
| `WidgetStatus::with_updated_at(time: impl Into<String>)` 改为 `with_updated_at(time: SystemTime)`，字段 `updated_at` 改为 `Option<SystemTime>` | 传取数时刻 |
| `Stat::countdown(label, deadline_unix_ms: i64)` 改为 `Stat::countdown(label, deadline: SystemTime)` | 传截止时刻，例如 `SystemTime::now() + Duration::from_secs(300)`，删掉换算毫秒的代码 |
| `widgets::iso_utc(unix_ms: i64)` 改为 `iso_utc(time: SystemTime)` | 传 `SystemTime`；手里只有毫秒时写 `UNIX_EPOCH + Duration::from_millis(ms)` |
| 页脚改为「更新于」加 `<time>`，英文首屏是 `Updated 2026-10-19 10:42 UTC`，浏览器里显示查看者时区的本地时间，例如 `Updated 2026-10-19 18:42 GMT+8` | 按页脚原文断言的用例改为核对 `<time>` 的 `datetime` 与 `data-livecell-local-time`；浏览器回归按指定时区核对改写后的文本 |
| 目录 key `sdui-widget-updated` 与 `sdui-widget-stale-since` 去掉 `$time` 参数，时刻跟在文案后面；Fly 目录 key `fly-dashboard-time` 删除 | 覆盖过这两条译文的应用删掉其中的 `{ $time }`；覆盖过 `fly-dashboard-time` 的应用删掉这条 |

```bash
rg -n 'updated_at\(|with_updated_at\(|Stat::countdown\(|iso_utc\(|sdui-widget-updated|sdui-widget-stale-since|fly-dashboard-time' -g '*.rs' -g '*.ftl'
```

改前：

```rust
StatWidget::make()
    .heading("Orders")
    .updated_at(format!("{} UTC", &iso_utc(now_ms)[..16]))
    .stat(Stat::countdown("Export closes in", now_ms + 300_000))
```

改后：

```rust
StatWidget::make()
    .heading("Orders")
    .updated_at(SystemTime::now())
    .stat(Stat::countdown("Export closes in", SystemTime::now() + Duration::from_secs(300)))
```

## fly-contract-names

引入提交：`a5da528d`（2026-10-19）

同一个概念在相邻的两个契约上原来有两种名字：`ResourceContract::label()` 是默认路由与日志用的稳定名字，按语言显示的是 `localized_label(page)`，`DashboardContract::label(page)` 却是按语言显示的名字；侧栏图标在契约上叫 `navigation_icon()`，在 `Label` 与 SDUI `NavigationItem` 上叫 `icon`。现在按语言显示的名字都叫 `localized_label`，侧栏图标都叫 `icon`。合同见 [Fly 的 Panel](FLY.md#panel) 与 [Fly 的仪表盘](FLY.md#仪表盘)。

| 改动 | 迁移 |
|---|---|
| `DashboardContract::label(page)` 改名 `DashboardContract::localized_label(page)` | 改实现的方法名，签名不变 |
| `DashboardContract::navigation_icon()` 改名 `DashboardContract::icon()` | 改实现的方法名 |
| `ResourceContract::navigation_icon()` 改名 `ResourceContract::icon()` | 改实现的方法名；`label()` 与 `localized_label(page)` 不变 |
| `Label::icon(icon: Html)` 改收 `impl IntoClosure<Html>`，与 SDUI `NavigationItem::icon` 同形 | 不用改代码，`Html` 照常传；要按渲染上下文取图标时传 `\|ctx: &ClosureCtx\| ..` |

```bash
rg -n 'fn navigation_icon\(|impl DashboardContract' -g '*.rs'
```

改前：

```rust
impl DashboardContract for Home {
    fn label(page: &impl PageLanguage) -> String {
        MESSAGES.text(page, "nav-home")
    }

    fn navigation_icon() -> Option<Html> {
        Some(Html::text("H"))
    }
}
```

改后：

```rust
impl DashboardContract for Home {
    fn localized_label(page: &impl PageLanguage) -> String {
        MESSAGES.text(page, "nav-home")
    }

    fn icon() -> Option<Html> {
        Some(Html::text("H"))
    }
}
```

## sdui-condition-setters

引入提交：`086c7b44`（2026-10-19）

SDUI 的同一个开关原来在不同组件上有两三种签名：字段与 Infolist 写 `hidden()` 加 `hidden_if(c)`，Action 却是收闭包的 `hidden(c)`；FileUpload 与 KeyValue 写 `reorderable()` 加 `reorderable_if(c)`，Repeater 收 `reorderable(c)`；Modal 的 `close_on_escape` 收闭包，Drawer 的只收 `bool`；默认已开的 `Select::wrap_option_labels()` 无参调用不起作用。现在收 `IntoClosure<bool>` 的开关只有两种形状：打开一项行为写 `x()` 加 `x_if(c)`，关掉一项默认行为写 `without_x()` 加 `without_x_if(c)`；由闭包算出的状态值（`visible`、`authorize`、`checked`、`loading`、`has_more`、`stale`、`expanded`、`open`、`spinning`、`saved`）照旧直接收闭包。消耗 `self` 的 setter 也不再用 `&self` 包装方法的前缀 `wrap_`、`append_`。`code-shape` 拒绝第一个参数收 `IntoClosure<bool>` 又不以 `_if` 结尾的公开 setter（状态词除外）与 `wrap_`、`append_` 开头的 setter。规则见 [NAMING 第 3 节](NAMING.md#3-方法与函数)。

| 改动 | 迁移 |
|---|---|
| `action_chrome_builders!` 生成的 `hidden(c)`（Action、Button、Link、ActionGroup、Menu、Popover、Popconfirm、UserMenu、TenantSwitcher 与自定义 action）改为 `hidden()` 加 `hidden_if(c)` | `.hidden(true)` 改写 `.hidden()`，传闭包或变量的改写 `.hidden_if(..)` |
| `ActionGroup::dropdown(c)` 删除，`inline()` 新增 `inline_if(c)` | `.dropdown(false)` 改写 `.inline()`，`.dropdown(true)` 直接删掉，按条件的改写 `.inline_if(..)` 并取反条件 |
| `Repeater::reorderable(c)` 改为 `without_reordering()` 加 `without_reordering_if(c)` | `.reorderable(false)` 改写 `.without_reordering()`，传闭包或变量的改写 `.without_reordering_if(..)` 并取反条件，`.reorderable(true)` 直接删掉 |
| `Tab::closable(c)` 改为 `without_close_button()` 加 `without_close_button_if(c)`，与 Drawer、Modal 的 `without_close_button` 同名 | `.closable(false)` 改写 `.without_close_button()`，传闭包或变量的改写 `.without_close_button_if(..)` 并取反条件 |
| `Table::reorderable()` 新增 `reorderable_if(c)` | 不需要改 |
| `Modal::close_on_escape(c)`、`Drawer::close_on_escape(bool)` 与 `Drawer::close_on_backdrop(bool)` 改为 `without_close_on_escape()`、`without_close_on_backdrop()` 与各自收闭包的 `_if` | `.close_on_escape(false)` 改写 `.without_close_on_escape()`，`.close_on_backdrop(false)` 改写 `.without_close_on_backdrop()`，传闭包或变量的改写 `.without_close_on_escape_if(..)` 与 `.without_close_on_backdrop_if(..)` 并取反条件 |
| `Select::wrap_option_labels()` 与 `wrap_option_labels_if(c)` 改为 `without_option_label_wrap()` 与 `without_option_label_wrap_if(c)` | `.wrap_option_labels_if(false)` 改写 `.without_option_label_wrap()`，无参的 `.wrap_option_labels()` 直接删掉，传闭包或变量的改写 `.without_option_label_wrap_if(..)` 并取反条件 |
| `FileUpload::append_files()` 与 `append_files_if(c)` 改名 `keep_existing_files()` 与 `keep_existing_files_if(c)` | 改方法名，行为不变 |
| `Tree::show_icon(c)` 改为 `without_icon()` 加 `without_icon_if(c)`，与 `Alert::without_icon` 同名 | `.show_icon(false)` 改写 `.without_icon()`，传闭包或变量的改写 `.without_icon_if(..)` 并取反条件 |
| `PinInput::one_time_code(c)` 改为 `without_one_time_code()` 加 `without_one_time_code_if(c)` | `.one_time_code(false)` 改写 `.without_one_time_code()`，传闭包或变量的改写 `.without_one_time_code_if(..)` 并取反条件 |
| `KeyValue::editable_keys(c)` 改为 `without_key_editing()` 加 `without_key_editing_if(c)` | `.editable_keys(false)` 改写 `.without_key_editing()`，传闭包或变量的改写 `.without_key_editing_if(..)` 并取反条件 |
| `Tag::closable(action)` 改名 `close_action(action)`，与 `Alert::close_action` 同名 | 改方法名 |
| `QueryFilter::visible(count)` 改名，现行名字与 Table 同名，见 [sdui-switch-shapes](#sdui-switch-shapes) | 改方法名 |

```bash
rg -n '\.(hidden|dropdown|reorderable|closable|close_on_escape|close_on_backdrop|wrap_option_labels(_if)?|append_files(_if)?|show_icon|one_time_code|editable_keys)\(' -g '*.rs'
```

改前：

```rust
let more = ActionGroup::make(actions).dropdown(false);
let archive = Action::make("archive").hidden(|ctx: &ClosureCtx<'_>| locked(ctx));
let city = Select::make("city").wrap_option_labels_if(false);
let drawer = Drawer::make("filters").close_on_escape(false).close_on_backdrop(false);
let tag = Tag::make("beta").closable("removeTag");
let items = Repeater::make("items").reorderable(|ctx: &ClosureCtx<'_>| can_sort(ctx));
```

改后：

```rust
let more = ActionGroup::make(actions).inline();
let archive = Action::make("archive").hidden_if(|ctx: &ClosureCtx<'_>| locked(ctx));
let city = Select::make("city").without_option_label_wrap();
let drawer = Drawer::make("filters").without_close_on_escape().without_close_on_backdrop();
let tag = Tag::make("beta").close_action("removeTag");
let items = Repeater::make("items").without_reordering_if(|ctx: &ClosureCtx<'_>| !can_sort(ctx));
```

## sdui-switch-shapes

引入提交：`49a56476`（2026-10-19）

[sdui-condition-setters](#sdui-condition-setters) 之后，SDUI 还有几处开关不在两种形状里：默认开启的开关收裸 `bool`（`legend(false)`）或写成正向的 `_if`（`FileUpload::previewable_if`），同一组件上正负混用（`MarkdownEditor` 的 `preview_if` 与 `without_preview`），显示开关有 `with_`、`show_`、`hide_` 三种前缀，`filters_visible(n)` 读起来像布尔开关，校验规则 `Rule::required_if(other, value)` 与字段的 `.required_if(c)` 同名不同参。现在关掉一项默认行为一律写 `without_x()`，收闭包的另有 `without_x_if(c)`；显示一个默认隐藏的部件写 `with_x()`；有收闭包 `visible` 的组件都有 `hidden()` 加 `hidden_if(c)`。`code-shape` 拒绝 SDUI 与 Fly 里收裸 `bool` 的开关（值类型的 `with_<字段>(bool)` 与例外表登记的纯数据节点除外）、`show_` 或 `hide_` 开头的无参开关，以及有 `visible` 却没有 `hidden_if` 的 impl。规则见 [NAMING 的组件开关](NAMING.md#组件开关)。

| 改动 | 迁移 |
|---|---|
| `ChartWidget::legend(bool)` 改为 `without_legend()` | `.legend(false)` 改写 `.without_legend()`，`.legend(true)` 直接删掉，传变量的按条件调用 `without_legend()` |
| `Skeleton::title(bool)` 改为 `without_title()` | `.title(false)` 改写 `.without_title()`，`.title(true)` 直接删掉 |
| `JsonView::copy_paths(bool)` 改为 `without_copy_paths()` | `.copy_paths(false)` 改写 `.without_copy_paths()`，`.copy_paths(true)` 直接删掉 |
| `TreeState::selectable(bool)` 改为 `without_selection()`；`Table::selectable()` 与 `List::selectable()` 不变 | `.selectable(false)` 改写 `.without_selection()`，`.selectable(true)` 直接删掉 |
| `FileUpload::previewable_if(c)` 与 `deletable_if(c)` 改为 `without_preview()` 加 `without_preview_if(c)`、`without_delete_button()` 加 `without_delete_button_if(c)` | `.previewable_if(false)` 改写 `.without_preview()`，`.deletable_if(false)` 改写 `.without_delete_button()`，传闭包或变量的改写对应的 `_if` 并取反条件 |
| `MarkdownEditor::preview_if(c)` 删除，`without_preview()` 旁新增 `without_preview_if(c)` | `.preview_if(false)` 改写 `.without_preview()`，`.preview_if(true)` 直接删掉，传闭包或变量的改写 `.without_preview_if(..)` 并取反条件 |
| `DatePicker`、`DateTimePicker` 与 `TimePicker` 的 `native_if(c)` 改为 `calendar()` 加 `calendar_if(c)` | `.native_if(false)` 改写 `.calendar()`，`.native_if(true)` 直接删掉，传闭包或变量的改写 `.calendar_if(..)` 并取反条件 |
| `Pagination::show_total()` 改名，现行名字 `with_total_count()` 见 [sdui-part-switches](#sdui-part-switches)；`hide_on_single_page()` 改名 `hidden_on_single_page()` | 改方法名 |
| `Indicator::show_zero()`、`ProgressColumn::show_value()` 与 `ColorColumn::show_value()` 改名 `with_zero()` 与 `with_value()` | 改方法名 |
| `Tree::show_line()` 与 `Tree::show_line_if(c)`、`TreeSelect::show_line()` 与 `TreeSelect::show_line_if(c)` 改名 `with_lines()` 与 `with_lines_if(c)` | 改方法名，条件不取反 |
| `Progress::hide_info()` 改名 `without_info()` | 改方法名 |
| `Table` 与 `QueryFilter` 的 `filters_visible(n)` 改名 `visible_filter_count(n)` | 改方法名 |
| `Rule::required_if(other, value)` 与 `Rule::required_unless(other, value)` 改名 `required_if_equals` 与 `required_unless_equals`；字段上收闭包的 `required_if(c)` 不变 | 改函数名，参数不变 |
| 表格列、`NavigationItem`、`NavigationGroup`、`Group`、`FusedGroup`、`CollapsePanel`、`TimelineItem`、仪表盘部件与 `LoadingOverlay` 新增 `hidden()` 与 `hidden_if(c)`，与 `visible(c)` 写同一字段；字段的这两个 setter 从 `field_layout_builders!` 移到 `field_visibility_builders!`，`Hidden`、`Placeholder` 字段与只用后者的自定义字段同样获得它们 | 不需要改；`.visible(\|ctx\| !x)` 可以改写 `.hidden_if(\|ctx\| x)`；自定义字段只展开 `field_layout_builders!` 时改为同时展开 `field_visibility_builders!` |

```bash
rg -n '\.(legend|title|copy_paths|selectable)\((true|false)\)|previewable_if|deletable_if|preview_if|native_if|show_total|show_zero|show_value|show_line|hide_info|hide_on_single_page|filters_visible|Rule::required_(if|unless)\(' -g '*.rs'
```

改前：

```rust
let chart = ChartWidget::make(ChartKind::Bar).legend(false);
let upload = FileUpload::make("docs").deletable_if(|ctx: &ClosureCtx<'_>| !editable(ctx));
let born = DatePicker::make("born").native_if(false);
let pager = Pagination::make(&state).show_total().hide_on_single_page();
let filters = QueryFilter::make(&filters).filters_visible(2);
let province = Rule::required_if("country", "CN");
```

改后：

```rust
let chart = ChartWidget::make(ChartKind::Bar).without_legend();
let upload = FileUpload::make("docs").without_delete_button_if(|ctx: &ClosureCtx<'_>| editable(ctx));
let born = DatePicker::make("born").calendar();
let pager = Pagination::make(&state).with_total_count().hidden_on_single_page();
let filters = QueryFilter::make(&filters).visible_filter_count(2);
let province = Rule::required_if_equals("country", "CN");
```

## push-invalid-guard

引入提交：`15896e2f`（2026-10-19）

`Uid::of` 收字符串之后，guard 名写错（`"Admin"`、`"system"`）得到的 uid 推不到任何人，`ctx.push` 原来按离线返回 `Ok(false)`，看起来像用户不在线。现在带 `:` 而 `:` 之前不合 guard 规则的 uid（`Uid::has_invalid_guard`）推送时返回 `PushError::InvalidGuard`，经 `?` 是 500 `push_invalid_guard`，不发出任何帧。合规则但没有声明的 guard 名与 `tcp:alice` 这类应用自己 `bind` 的裸 uid 形状相同，仍按离线返回。合同见 [SPEC 第 8 节](SPEC.md#8-presencepush-和-broadcast)。

| 改动 | 迁移 |
|---|---|
| `Uid::of` 的 guard 名不合规则时 `push` 返回 `Err(PushError::InvalidGuard)` | 改正 guard 名，写声明过的小写名或 `identity.uid()` |
| 应用 `bind` 的裸 uid 带 `:` 且 `:` 之前不合 guard 规则（如 `Room:7`）时，推给它同样返回 `InvalidGuard` | 裸 uid 改成不带 `:`，或 `:` 之前写小写名（`room:7`），`bind` 与 `push` 两边一起改 |
| 按 `PushError` 穷举的 `match` | 它是 `#[non_exhaustive]`，已有的通配分支覆盖新变体；要单独处理时加 `PushError::InvalidGuard` 分支 |

```bash
rg -n 'Uid::of\(|\.bind\(' --type rust
```

改前：

```rust
let online = ctx.push(Uid::of("Admin", &id), event).await?; // 总是 Ok(false)
```

改后：

```rust
let online = ctx.push(Uid::of("admin", &id), event).await?;
```

## file-upload-verify-default

引入提交：`15896e2f`（2026-10-19）

`FileUpload` 的字段值由浏览器写回，原来没有挂 `verify_token` 的字段接受任何形状合法的 token，漏挂时浏览器能把别处看到的对象 key 写进字段并入库。现在字段缺省 fail-closed：既没有 `verify_token` 也没有 `unverified_tokens()` 时每个条目都被拒绝，渲染成被拒说明，`Validator` 报 `file_upload` 规则错误。合同见 [LIVECELL 的字段值与上传](LIVECELL.md)。

| 改动 | 迁移 |
|---|---|
| 没有 `verify_token` 的 `FileUpload` 拒绝每个条目 | 用 `ObjectStoreUploads` 时挂 `verify_token(uploads.verifier())`；自己的 handler 签发可验证的 token 并挂 `verify_token(..)` |
| 新增 `FileUpload::unverified_tokens()` | token 本身不授予任何访问的单用户演示写它，显式接受只过结构检查的 token；两者都写时按 `verify_token` 判定 |

```bash
rg -n 'FileUpload::make' -g '*.rs'
```

改前：

```rust
FileUpload::make("attachment").multiple()
```

改后：

```rust
FileUpload::make("attachment").multiple().verify_token(uploads.verifier())
```

## fly-resource-error-path

引入提交：`8092e772`（2026-10-19）

写 Fly Resource 的代码从 `kxed::plugins::livecell::fly` 导入 `ResourceError`，转换 kxed 调用失败的 `into_resource_error` 却挂在上一级 `kxed::plugins::livecell`，要查 SPEC 的再导出表才找得到。现在 facade 的 `fly` 模块整体再导出 `kxed-livecell-fly`，另外放进 `into_resource_error`，旧路径删除。`FlyAccounts`、`FlyAdmin` 等 host 侧类型仍在 `kxed::plugins::livecell`。

| 改动 | 迁移 |
|---|---|
| `into_resource_error` 的 facade 路径改为 `kxed::plugins::livecell::fly::into_resource_error` | 把 `use` 移到 `kxed::plugins::livecell::fly::{..}` 里；直接依赖 `kxed-plugin-livecell` 的写法不变 |

```bash
rg -n 'livecell::(\{[^}]*)?into_resource_error' -g '*.rs'
```

改前：

```rust
use kxed::plugins::livecell::fly::{ResourceContract, ResourceError};
use kxed::plugins::livecell::into_resource_error;
```

改后：

```rust
use kxed::plugins::livecell::fly::{into_resource_error, ResourceContract, ResourceError};
```

## fly-account-members

引入提交：`8092e772`（2026-10-19）

Fly 的管理面原来列不出一个租户的成员，`list_users` 也只能按 id 翻全站账户，做「本租户成员」页或按用户名找人都要自己读 Fly 的表。现在 `AccountAdmin` 新增必选方法 `list_members(tenant, after, limit)`，返回 `MemberRecord { account, role }`；`list_users` 在最前多收一个用户名前缀。`FlyAdmin`、`AccountAdminRef` 与 `SeaOrmAccountService` 上的同名方法随之改变，新增运维命令 `fly member list <tenant>`，`fly user list` 新增 `--prefix`。

| 改动 | 迁移 |
|---|---|
| `AccountAdmin::list_users(after, limit)` 改为 `list_users(username_prefix, after, limit)`，`FlyAdmin`、`AccountAdminRef` 与 `SeaOrmAccountService` 同改 | 调用处在最前补 `None`；自己实现 `AccountAdmin` 的 service 补 `username_prefix: Option<&str>` 参数，给出时只返回规整后的用户名以它开头的账户 |
| `AccountAdmin` 新增必选方法 `list_members(tenant, after, limit) -> Result<Vec<MemberRecord>, AccountError>` | 自己实现 `AccountAdmin` 的 service 按账户 id 升序返回这个租户 id 大于 `after` 的至多 `limit` 个成员，每条查询都带租户条件 |
| `FlyAdmin::require_tenant` 的 404 带 code `fly_tenant_not_found` | 不需要改；按文案判断租户不存在的脚本改按 code |

```bash
rg -n 'list_users\(|impl AccountAdmin for' -g '*.rs'
```

改前：

```rust
let page = ctx.fly_accounts()?.admin()?.list_users(after, 64).await?;
```

改后：

```rust
let admin = ctx.fly_accounts()?.admin()?;
let page = admin.list_users(after, 64).await?;
let members = admin.list_members("acme", None, 64).await?;
```

`list_users` 的前缀参数后来拆成单独的 `list_users_by_prefix`，上面的改后写法按现行签名给出，见 [fly-account-roles](#fly-account-roles)。

## sdui-choice-shells

引入提交：`9aa2b4a1`（2026-10-19）

单个 `Chip` 原来把药丸画在字段外壳上，说明与错误落在药丸里面，文字固定 14px，与 `ChipGroup` 的档位字号不同；`TreeSelect` 的触发器没有外框、聚焦指示与校验失败外观；Checkbox、Radio 与 Toggle 旁的文字和选项文字不随档位变化。现在单个 Chip 的药丸画在字段 label 上，与 ChipGroup 的每一项同档同字号，说明与错误在药丸外另起一行，校验失败时未选中的药丸换危险色边框；TreeSelect 与 Cascader、Autocomplete 共用 `kxed-picker-root` 外壳；选项文字与布尔字段 label 取 `--kxed-input-font-size`，字段标题 label 三档固定 14。尺寸见 [SDUI 尺寸体系](SDUI.md#尺寸体系)。

| 改动 | 迁移 |
|---|---|
| 单个 `Chip` 的字段外壳 class 由 `kxed-chip-field` 改为 `kxed-chip-single`，药丸是外壳下的 `label.kxed-label`；`kxed-chip-field` 只留给 ChipGroup 每一项的 `<label>` | 覆盖单个 Chip 外观的样式改选 `.kxed-chip-single > .kxed-label`，选中态写 `.kxed-chip-single:has(> input:checked)` |
| `TreeSelect` 根节点多了 `kxed-picker-root`，外框、聚焦与失败态取 pickers.css；面板改为 `top: calc(100% + var(--kxed-space-1))` 定位 | 为 TreeSelect 自补外框的样式删掉 |
| CheckboxList、RadioGroup 的选项文字与 Checkbox、Toggle 旁的 label 随字段档位取 12、14、16 | 依赖固定 14px 的自定义样式或截图基线按档位更新 |
| Cascader 校验文案改为业务说法，路径显示节点名称而不是取值：`sdui-rule-option-path` 为「请从:attribute的下拉中逐级选择」，`sdui-rule-invalid-path` 为「:attribute里的「{ $path }」不能选择，请重新逐级选择」 | 覆盖过这两条译文或按原文断言的用例改用新文案 |

```bash
rg -n 'kxed-chip-field|kxed-tree-select|sdui-rule-option-path|sdui-rule-invalid-path' -g '*.css' -g '*.rs' -g '*.ftl' -g '*.mjs'
```

改前：

```css
.kxed-chip-field:has(input:checked) {
  border-color: var(--brand);
}
```

改后：

```css
.kxed-chip-single:has(> input:checked) > .kxed-label {
  border-color: var(--brand);
}
```

## disconnect-user-invalid-guard

引入提交：`95bf747b`（2026-10-19）

`ctx.disconnect_user` 与 `push` 对写错 guard 名的 uid 给出同一结论：返回类型从 `Result<usize, Reject>` 改为 `Result<usize, PushError>`，带 `:` 而 `:` 之前不合 guard 规则的 uid（`Uid::has_invalid_guard`）返回 `PushError::InvalidGuard`（500 `push_invalid_guard`），不关闭任何连接；原来的 `Busy` 与 `Closed` 包在 `PushError::Rejected` 里，code 与状态码不变。`is_online` 与 `is_online_local` 仍返回 `bool`，对这种 uid 按离线返回并写一条 warn。合同见 [SPEC 第 8 节](SPEC.md#8-presencepush-和-broadcast)。

| 改动 | 迁移 |
|---|---|
| `disconnect_user` 返回 `Result<usize, PushError>` | 写 `?` 的调用不用改；按 `Reject` 匹配的分支改成 `PushError::Rejected(Reject::Busy)` 这类写法 |
| guard 名写错时 `disconnect_user` 返回 `Err(PushError::InvalidGuard)`，原来返回 `Ok(0)` | 改正 guard 名，写声明过的小写名或 `identity.uid()` |

```bash
rg -n 'disconnect_user\(' --type rust
```

改前：

```rust
match ctx.disconnect_user(uid, CloseReason::PolicyViolation) {
    Err(Reject::Busy) => retry_later(),
    other => other.map(drop)?,
}
```

改后：

```rust
match ctx.disconnect_user(uid, CloseReason::PolicyViolation) {
    Err(PushError::Rejected(Reject::Busy)) => retry_later(),
    other => other.map(drop)?,
}
```

## validation-rejection-new-localized

引入提交：`95bf747b`（2026-10-19）

带语言的构造器按 NAMING 统一写 `new_localized`：`ValidationRejection::localized(&ctx, &headers, violations)` 改名 `ValidationRejection::new_localized`，它与 `new` 都改收 `impl IntoIterator<Item = FieldViolation>`，单条错误直接传 `[violation]`。`FieldViolation::new` 去掉参数表，常见的无参规则写成三个参数，规则参数用 `.with_param(name, value)` 逐个追加；响应体与 Fluent 插值不变。写法见 [HTTP 教程的返回错误](guide/02-http.md#返回错误)。

| 改动 | 迁移 |
|---|---|
| `ValidationRejection::localized` 改名 `new_localized` | 按新名字改调用，`vec![v]` 可以写成 `[v]` |
| `FieldViolation::new(field, rule, params, message)` 改为 `FieldViolation::new(field, rule, message)` | 删掉 `Vec::new()` 参数；带参数的改成 `.with_param("min", "3")` 链式追加 |

```bash
rg -n 'ValidationRejection::localized|FieldViolation::new\(' --type rust
```

改前：

```rust
let taken = FieldViolation::new("email", "unique", Vec::new(), "email is already taken");
let short = FieldViolation::new("title", "length_min", vec![("min", "3".to_owned())], "too short");
return Err(ValidationRejection::localized(&ctx, &headers, vec![taken, short]).into());
```

改后：

```rust
let taken = FieldViolation::new("email", "unique", "email is already taken");
let short = FieldViolation::new("title", "length_min", "too short").with_param("min", "3");
return Err(ValidationRejection::new_localized(&ctx, &headers, [taken, short]).into());
```

## resident-service-resident

引入提交：`95bf747b`（2026-10-19）

同一操作在 ctx 与 service 上同名：`ResidentService::of::<R>(id)` 改名 `ResidentService::resident::<R>(id)`，与 `ctx.resident::<R>(id)` 一致，参数仍是已校验的 `ResidentId`，行为不变。只影响直接持有 `ResidentService` 的 Plugin 与测试，经 `ctx.resident` 调用的应用不用改。

| 改动 | 迁移 |
|---|---|
| `ResidentService::of` 改名 `resident` | 按新名字改调用 |

```bash
rg -n '\.of::<' --type rust
```

改前：

```rust
let room = service.of::<Room>(ResidentId::new("room-1")?);
```

改后：

```rust
let room = service.resident::<Room>(ResidentId::new("room-1")?);
```

## sdui-part-switches

引入提交：`7ec7c982`（2026-10-19）

[sdui-switch-shapes](#sdui-switch-shapes) 之后，「给组件加一块默认不出现的部件」仍有裸名写法（`Skeleton::avatar()`、`Slider::pips()`），读者照 `with_edges()` 去写 `with_avatar()` 编译不过；`Pagination::with_total()` 与 `PaginationState::with_total(95)` 同名不同义；同一个「当前租户」字段在 engine 的 `ViewerTenant` 上写 `current(bool)`，在 SDUI 的 `TenantChoice` 上写 `current_if(bool)`。现在名词部件一律写 `with_<名词>()`，-able 能力词与模式名保留裸名；Pagination 的显示开关叫 `with_total_count()`；两个租户类型都写值类型的 `with_current(bool)`，engine 的 `Script` 同样把 `defer(bool)` 与 `module(bool)` 改为 `with_defer` 与 `with_module`。`code-shape` 的开关检查覆盖 engine（类型化 HTML builder 除外），并拒绝无参的 `with_<x>able()`。规则见 [NAMING 的组件开关](NAMING.md#组件开关)。

| 改动 | 迁移 |
|---|---|
| `Pagination::with_total()` 改名 `with_total_count()`；`PaginationState::with_total(n)` 与 `RecordPage::with_total(n)` 不变 | 组件上的 `.with_total()` 改写 `.with_total_count()` |
| `Skeleton::avatar()` 与 `square_avatar()` 改名 `with_avatar()` 与 `with_square_avatar()`；构造器 `Skeleton::avatar_only()` 不变 | 改方法名 |
| `Slider::pips()` 改名 `with_pips()`；`pips_at(..)` 与 `pips_labelled(..)` 不变 | 改方法名 |
| `CodeEditor::line_numbers()` 与 `line_numbers_if(c)` 改名 `with_line_numbers()` 与 `with_line_numbers_if(c)` | 改方法名，条件不取反 |
| `Table::density_select()` 改名 `with_density_select()` | 改方法名 |
| `ViewerTenant::current(bool)` 改名 `with_current(bool)` | 改方法名，参数不变 |
| `TenantChoice::current()` 与 `current_if(bool)` 合并为 `with_current(bool)` | `.current()` 改写 `.with_current(true)`，`.current_if(x)` 改写 `.with_current(x)` |
| `Script::defer(bool)` 与 `Script::module(bool)` 改名 `with_defer(bool)` 与 `with_module(bool)` | 改方法名，参数不变 |

```bash
rg -n '\.(with_total|avatar|square_avatar|pips|line_numbers|line_numbers_if|density_select|current|current_if|defer|module)\(' -g '*.rs'
```

改前：

```rust
let pager = Pagination::make(&state).with_total();
let skeleton = Skeleton::make().avatar();
let volume = Slider::make("volume").pips();
let config = CodeEditor::make("config").line_numbers();
let tenant = ViewerTenant::new("acme", "Acme").current(true);
let choice = TenantChoice::new("acme", "Acme").current();
```

改后：

```rust
let pager = Pagination::make(&state).with_total_count();
let skeleton = Skeleton::make().with_avatar();
let volume = Slider::make("volume").with_pips();
let config = CodeEditor::make("config").with_line_numbers();
let tenant = ViewerTenant::new("acme", "Acme").with_current(true);
let choice = TenantChoice::new("acme", "Acme").with_current(true);
```

## sdui-picker-chips

引入提交：`7ec7c982`（2026-10-19）

TreeSelect 多选的已选项原来另写一套药丸几何（400 字重、gray-1 底、固定 12px），移除键是不能 Tab 聚焦的 `span role="button"`，且嵌在 `role="combobox"` 的触发器里；Cascader、TagsInput 与 Tag 的移除键和 Modal、Drawer、Alert、通知的关闭键用文字「×」，不同字体下大小与基线不一；折角描边写死 1.5px。现在 TagsInput、Cascader 与 TreeSelect 的已选项都是 `.kxed-tag` 药丸加 `button.kxed-tag-close` 移除键，字段里的药丸随字段外壳的档位取高度、内边距与字号；Cascader 与 TreeSelect 的已选项排在触发器之外的 `.kxed-picker-chips` 里，聚焦触发器按 Backspace 移除最后一项；这个容器随后改名为 `.kxed-tag-list`，见 [sdui-tag-list](#sdui-tag-list)。关闭与移除键里的叉号是 CSS 画的 `span.kxed-close-icon`，边长读 `--kxed-close-icon-size`（缺省 `--kxed-icon-size-sm`），折角、叉号与加载环的线条读新 token `--kxed-icon-stroke`，排序与展开三角读 `--kxed-caret-*`。尺寸见 [SDUI 尺寸体系](SDUI.md#尺寸体系)。

| 改动 | 迁移 |
|---|---|
| `ElementKind::TREE_SELECT_TAG` 与 `ElementKind::TREE_SELECT_REMOVE` 删除，class `kxed-tree-select-tag` 与 `kxed-tree-select-remove` 不再输出；已选项取 `ElementKind::TAG` 与新增的 `ElementKind::TAG_CLOSE` | 主题槽位与自定义样式改选 `.kxed-tag-list > .kxed-tag` 与 `.kxed-tag-close` |
| Cascader 已选项容器的 class 由 `kxed-cascader-chips` 改为 `kxed-picker-chips`，带 `id="<字段名>-chips"` | 覆盖这个容器的样式改选 `.kxed-tag-list` |
| TagsInput 药丸里的删除按钮带 `kxed-tag-close`，`.kxed-tags-input .kxed-tag` 不再单独定义高度、内边距与底色 | 选 `.kxed-tags-input .kxed-tag button` 的样式改选 `.kxed-tag-close` |
| 关闭与移除键的子节点由文字「×」改为 `<span class="kxed-close-icon" aria-hidden="true">`，按钮上为字形写的 `font-size` 不再起作用 | 调叉号大小改写 `--kxed-close-icon-size`，按文本 `×` 断言的用例改断言 `.kxed-close-icon` |
| 字段里的 `.kxed-tag` 不再固定 md 档，随所在字段外壳的 `data-kxed-size` 取 18、22、26px 高与 12、12、14px 字号 | 依赖字段里药丸固定 md 的截图基线按档位更新 |

```bash
rg -n 'kxed-tree-select-(tag|remove)|TREE_SELECT_(TAG|REMOVE)|kxed-cascader-chips|kxed-tags-input \.kxed-tag|×' -g '*.css' -g '*.rs' -g '*.mjs'
```

改前：

```css
.kxed-tree-select-tag {
  background: var(--brand-soft);
}
```

改后：

```css
.kxed-tag-list > .kxed-tag {
  background: var(--brand-soft);
}
```

## fly-panel-resource-instance

引入提交：`8f6bf275`（2026-10-19）

`Panel::resource` 原来收一个造 Resource 的闭包，每个注册点都要先 `let x = ..;` 再写 `move || x.clone()`；只读 Resource 还要写三个只返回 `Denied` 的写操作。现在 `Panel::resource` 收实现 `Clone` 的 Resource 实例，每次进入页面与每次导航裁决各克隆一份；`ResourceContract` 的 `create`、`update`、`delete` 默认返回 `Denied`，`access` 缺省已经不放行写入。

| 改动 | 迁移 |
|---|---|
| `Panel::resource(factory)` 改为 `Panel::resource(resource)`，`resource: R` 要求 `R: ResourceContract + Clone` | `.resource(move \|\| x.clone())` 改写 `.resource(x)`，之后还要用 `x` 时写 `.resource(x.clone())`；工厂里每次新建状态的 Resource 改成持有共享句柄后派生 `Clone` |
| `ResourceContract::create`、`update`、`delete` 有了默认实现，返回 `ResourceError::operation(ResourceErrorKind::Denied)` | 不需要改；只返回 `Denied` 的桩可以删掉 |

```bash
rg -n '\.resource\((move )?\|\|' -g '*.rs' -g '*.md'
```

改前：

```rust
let orders = Orders::new(ready.connection(), ready.accounts())?;
Panel::new("admin", "/t/{tenant}", ready.accounts())
    .resource(move || orders.clone())
    .register(&runtime)?;
```

改后：

```rust
let orders = Orders::new(ready.connection(), ready.accounts())?;
Panel::new("admin", "/t/{tenant}", ready.accounts())
    .resource(orders)
    .register(&runtime)?;
```

## fly-resource-pages-follow-access

引入提交：`8f6bf275`（2026-10-19）

只放行 `View` 的 Resource 在 Panel 里点不进详情：整行链接只认 `Update`，不能编辑的行没有链接；详情页的删除要显式打开，`Panel::resource` 又没有入口去打开它；`on_field` 只对 `Invalid` 生效，标了字段的 `Conflict`、`NotFound` 仍显示在提交区上方。现在页面骨架跟随 `access`，Panel 不需要额外开关，见 [FLY 的 Resource 与页面](FLY.md#resource-与页面)。

| 改动 | 迁移 |
|---|---|
| 列表整行链接默认去编辑页，这一行不放行 `Update` 而放行 `View` 时去详情页 | 不需要改；断言只读行没有链接的用例改为断言链接指向详情页，不想要链接时写 `ListPage::record_target(RecordTarget::None)` |
| 详情页的删除在记录放行 `Delete` 时出现，`ViewPage::deletable()` 删除 | 去掉 `.deletable()`；放行了 `Delete` 但详情页不要删除时写 `ViewPage::without_delete()` |
| 新建、编辑页与动作弹窗把 `on_field` 标了字段的错误落在该字段下方，不论种类 | 想让 `Conflict` 等错误显示在提交区上方时去掉 `on_field` |

```bash
rg -n 'ViewPage::.*deletable\(\)|\.on_field\(' -g '*.rs'
```

改前：

```rust
runtime.page("/notes/{id}", move || ViewPage::make(notes.clone()).deletable())?;
```

改后：

```rust
runtime.page("/notes/{id}", move || ViewPage::make(notes.clone()))?;
```

## fly-account-roles

引入提交：`e3bae023`（2026-10-19）

这一组 Fly 账户 API 在 Unreleased 里连续改过几次，本节到 fly-accounts-entry 之间各节的改后写法多数已被后面的小节取代；从本节之前的版本升级时，直接对照 [fly-accounts-actor](#fly-accounts-actor)、[fly-accounts-operator-scope](#fly-accounts-operator-scope) 与 [fly-accounts-entry](#fly-accounts-entry) 的现行写法，不必逐节改一遍。

内置成员页的角色原来是自由文本，写错大小写就静默生成一个没有权限的角色，管理员还能授予任意角色；全站账户页的「谁能打开」是两个同型的位置字符串，写反时页面对所有人隐藏。现在租户角色写成实现 `TenantRoles` 的类型，按权限从高到低排列，成员页从这份清单里选角色并限制授予上限；用户管理页的开放范围是具名字段的 `Operators { tenant, roles }`。用户管理页的停用、重置密码、重置两步验证与删除要调用者输入自己的密码，删除改为行内动作并立即撤销被删账户的认证记录。管理面的 `list_users` 拆出按前缀搜索的方法，`add_member` 报告是否新加，新增保住最后一个管理员的 `change_member`。

| 改动 | 迁移 |
|---|---|
| `FlyAccounts::members_resource(managers)` 改为 `members_resource::<R>()`，`R: TenantRoles`；`MembersResource` 带类型参数，构造器改为 `MembersResource::<R>::new(service, guard)` | 声明一个实现 `TenantRoles` 的类型，原来 `managers` 里的角色写成 `TenantRole::manager`，其余在用的角色写成 `TenantRole::new`，按权限从高到低排列；清单外的旧角色仍能列出与移出，改角色时要从清单里选 |
| `FlyAccounts::accounts_resource(tenant, role)` 改为 `accounts_resource::<R>(Operators { tenant, roles })`；`AccountsResource::<R>::new(service, guard, operators)` | 写成具名字段，运维角色可以给多个；运维租户与运维角色不要复用业务租户和它的管理角色 |
| 用户管理页的导航与标题由「账户」改为「用户管理」（en 为 Users），地址仍是 `{panel}/accounts`；删除不再经列表与详情页的内置删除，改为带密码确认的记录动作 `delete`，列表行内与详情页头都能执行 | 按标题断言的浏览器用例改用新标题；按删除按钮定位的用例改点「删除」动作并填密码 |
| `AccountService` 新增方法 `confirm_password(viewer, password)`，缺省返回 `Denied` | 自己实现 `AccountService` 的 service 覆写它，核对调用者的密码；不覆写时用户管理页的停用、重置密码、重置两步验证与删除一律被拒 |
| `AccountAdmin::list_users(username_prefix, after, limit)` 拆成 `list_users(after, limit)` 与 `list_users_by_prefix(prefix, after, limit)`，`FlyAdmin`、`AccountAdminRef` 与 `SeaOrmAccountService` 同改 | 第一个参数是 `None` 的调用去掉它；传了前缀的改调 `list_users_by_prefix`；自己实现 `AccountAdmin` 的 service 补上 `list_users_by_prefix` |
| `AccountAdmin::add_member` 与 `FlyAdmin::add_member` 返回 `Result<bool, _>`：新加了成员关系为 `true`，已是成员为 `false` | `.await?;` 的调用不用改；自己实现 `AccountAdmin` 的 service 在主键冲突时返回 `Ok(false)` |
| `AccountAdmin` 新增必选方法 `change_member(user, tenant, change, managers)` 与类型 `MemberChange` | 自己实现 `AccountAdmin` 的 service 在一个事务里锁住这个租户里角色属于 `managers` 的成员行与目标行，改动会让租户里不再有这种角色的成员时返回 `Ok(false)` |
| 新迁移 `m20261019_000001_fly_account_indexes`：成员表的 `(tenant_id, user_id)` 索引，PostgreSQL 上另有用户名的 `varchar_pattern_ops` 索引 | 执行 `migrate up` 或启动一次服务；按迁移条数断言的用例加一条 |

```bash
rg -n 'members_resource|accounts_resource|list_users\(|add_member\(|impl AccountAdmin for|impl AccountService for' -g '*.rs'
```

改前：

```rust
let members = accounts.members_resource(["admin"])?;
let directory = accounts.accounts_resource("ops", "operator")?;
let found = admin.list_users(Some("al"), None, 64).await?;
```

改后：

```rust
use kxed::plugins::livecell::fly::account::{Operators, TenantRole, TenantRoles};
use kxed::plugins::livecell::FlyAccountPlugin;

struct Roles;

impl TenantRoles for Roles {
    const ROLES: &'static [TenantRole] = &[TenantRole::manager("admin"), TenantRole::new("member")];
}

let operators = Operators::new("ops", ["operator"]);
let plugin = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/orders")?
    .with_roles::<Roles>()
    .with_operators(operators);
let members = accounts.members_resource::<Roles>()?;
let users = accounts.users_resource::<Roles>()?;
let found = admin.list_users_by_prefix("al", None, 64).await?;
```

用户管理页的类型、入口、地址与文案 key 后来改用 user，见 [fly-users-page](#fly-users-page)；改角色与移出后来拆成保住管理员的 `update_member` 与 `remove_member`，角色与运维范围改为登记在账户 plugin 上，见 [fly-member-guard](#fly-member-guard)。上面的改后写法按现行签名给出。

## cache-try-lock

引入提交：`a9a5bc11`（2026-10-20）

`Cache::acquire(key, owner, ttl)` 只能占住、没有释放：命令几秒跑完后，同一个 `ttl` 内的下一次运行仍得到 503 already running；返回的 `bool` 被丢掉时编译不报错，互斥静默失效。现在 `Cache::try_lock(key, ttl)` 返回 `Option<CacheLock>`，持有者令牌由框架随机生成，`CacheLock::release()` 只删仍是自己的锁，做完立即可以再取，`ttl` 只在进程崩溃时兜底，见 [cache 的 Cache 句柄](../plugins/cache/README.md#cache-句柄)。

| 改动 | 迁移 |
|---|---|
| `Cache::acquire(key, owner, ttl) -> Result<bool, CacheError>` 删除，改为 `Cache::try_lock(key, ttl) -> Result<Option<CacheLock>, CacheError>` | 去掉自己生成的 `owner`；`false` 分支改成 `None` 分支；工作做完（含出错路径）调用 `lock.release().await?`，不再用 `invalidate` 释放 |

```bash
rg -n '\.acquire\(|insert_if_absent\(' -g '*.rs'
```

改前：

```rust
let owner = uuid::Uuid::new_v4().to_string();
if !ctx.cache()?.acquire("orders:reconcile", &owner, ttl).await? {
    return Err(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "already running"));
}
reconcile(ctx).await?;
```

改后：

```rust
let Some(lock) = ctx.cache()?.try_lock("orders:reconcile", ttl).await? else {
    return Err(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "already running"));
};
let reconciled = reconcile(ctx).await;
lock.release().await?;
reconciled?;
```

## fly-users-page

引入提交：`c257bae2`（2026-10-20）

Fly 账户 API 的现行写法见 [fly-accounts-actor](#fly-accounts-actor)、[fly-accounts-operator-scope](#fly-accounts-operator-scope) 与 [fly-accounts-entry](#fly-accounts-entry)，读法见 [fly-account-roles](#fly-account-roles)。

内置用户管理页同时叫 account、user 与「用户管理」，类型是 `AccountsResource`、地址是 `/accounts`、导航写 Users；现在代码、类型、文案 key 与地址都用 user，「账户页」只指个人账户页。手工构造的页面原来缺省不撤销被删账户的会话，运维角色写成与租户角色同名或空清单也能启动；现在撤销是构造参数，`Operators` 在构造时核对。管理面原来有不保住最后一个管理员的 `set_role` 与 `remove_member`，自写页面与命令能把租户清空管理员；现在改角色与移出只有 `change_member` 一种写法。开通租户原来分两步写入，第二步失败留下没有管理员的租户、重试被「已存在」挡住；现在一个事务。用户名前缀搜索原来按 id 排序，宽前缀每页都要排序全部匹配行；现在按用户名排序翻页。空态与无匹配句子不再代入导航用的复数标签，`ResourceContract` 没实现的写操作不再显示成无权。

| 改动 | 迁移 |
|---|---|
| `AccountsResource` 改名 `UsersResource`，模块 `account::resources::users`；`FlyAccounts::accounts_resource` 改名 `users_resource`，返回 `Result<UsersResource<R>, UsersResourceError>`；`label()` 与 `plural_label()` 改为 `User` 与 `Users`，缺省地址由 `{panel}/accounts` 改为 `{panel}/users`；文案 key 前缀 `fly-accounts-` 改为 `fly-users-` | 改调新名字；书签、浏览器用例与指向旧地址的链接改到 `/users`；应用目录里覆写了 `fly-accounts-*` 的条目改用 `fly-users-*` |
| `UsersResource::new(service, guard, operators, revoke_sessions)` 多收删除后撤销认证记录的闭包，返回 `Result<_, OperatorsError>`；`with_session_revoker` 删除 | 自己构造页面的应用把原来交给 `with_session_revoker` 的闭包作第四个参数；经 `users_resource` 取得的不用改 |
| `Operators` 的 `roles` 为空、名字不合账户名规则或与 `R::ROLES` 里的角色同名时构造失败（`OperatorsError::NoRoles`、`InvalidName`、`TenantRole`），在 `with_panels` 回调里经 `?` 让启动失败 | 运维角色改成不在 `R` 里的名字，例如 `operator` |
| `AccountAdmin`、`AccountAdminRef`、`FlyAdmin` 与 `SeaOrmAccountService` 删除 `set_role` 与 `remove_member`；`FlyAdmin` 新增 `change_member`；`AccountAdmin` 新增必选方法 `create_tenant_with_member(id, name, user, role)` | 改角色与移出按 [fly-member-guard](#fly-member-guard) 写；不是成员由 `Ok(false)` 改为 `NotMember`。自己实现 `AccountAdmin` 的 service 删掉这两个方法，补上开通租户的方法（现名 `provision_tenant`，见 [fly-accounts-naming](#fly-accounts-naming)）：建租户与第一个成员在一个事务里，租户已存在时返回 `Ok(false)` |
| `fly member update` 与 `fly member remove` 要给 `--manager-role <ROLE>`（可重复）或 `--allow-no-manager`，改动会让租户里不再有这些角色的成员时以 1 退出（code `fly_last_manager_conflict`） | 管理员角色后来改为缺省取登记的 `TenantRoles`，现行写法见 [fly-member-guard](#fly-member-guard)；有意清空一个租户的管理员时写 `--allow-no-manager` |
| `AccountAdmin::list_users_by_prefix(prefix, after, limit)` 的 `after` 由 `Option<i64>` 改为上一页最后一个用户名 `Option<&str>`，按用户名字节序升序；`fly user list --prefix` 的 `next` 与 `--after` 同改，不带 `--prefix` 时 `--after` 仍是账户 id | 带前缀翻页的调用把游标换成用户名；自己实现 `AccountAdmin` 的 service 按用户名排序并用区间条件分页 |
| 新迁移 `m20261019_000002_fly_lookup_indexes`：成员表的 `(tenant_id, role)` 索引；PostgreSQL 上建 `username COLLATE "C"` 的 `idx_fly_users_username_bytes` 并删掉 `idx_fly_users_username_pattern` | 执行 `migrate up` 或启动一次服务；按迁移条数断言的用例加一条 |
| Fly 列表的空态与无匹配句子不再代入复数标签：`fly-list-empty-title`、`fly-list-empty-description`、`fly-list-empty-readonly-description` 与 `fly-list-no-match` 不收 `$resource`，英文是 `Nothing here yet` 与 `No matching records` | 按旧句子断言的用例改用新句子；应用目录覆写这几条时去掉 `{ $resource }` |
| `ResourceContract::create`、`update` 与 `delete` 的缺省实现由 `Denied` 改为 `Failed`，文案 key `fly-operation-not-implemented`，并写一条 warn | 依赖缺省实现得到 `Denied` 的用例改按 `Failed`；`access` 放行了写入的 Resource 实现对应方法 |

```bash
rg -n 'accounts_resource|AccountsResource|with_session_revoker|set_role|remove_member|list_users_by_prefix|fly-accounts-|fly member (update|remove)|/accounts' -g '*.rs' -g '*.ftl' -g '*.sh' -g '*.mjs'
```

改前：

```rust
let directory = accounts.accounts_resource::<Roles>(operators)?;
admin.set_role(user, "acme", "member").await?;
admin.remove_member(user, "acme").await?;
```

改后：

```rust
let users = accounts.users_resource::<Roles>()?;
admin.update_member(user, "acme", "member", accounts.manager_guard()?).await?;
admin.remove_member(user, "acme", accounts.manager_guard()?).await?;
```

上面的改后写法按现行签名给出：`users_resource` 读账户 plugin 上 `with_operators` 的登记，改角色与移出拆成两个方法，见 [fly-member-guard](#fly-member-guard)；守卫取登记的管理员角色，见 [fly-role-registration](#fly-role-registration)；错误类型的现名 `FlyAccountResourceError` 与开通租户方法的现名见 [fly-accounts-naming](#fly-accounts-naming)。

## sdui-tag-list

引入提交：`d39bdfd6`（2026-10-20）

Cascader 与 TreeSelect 已选项的容器叫 `kxed-picker-chips`，触发器上的 runtime 属性叫 `data-livecell-chip-remove`，与另一个字段组件 Chip、ChipGroup（`.kxed-chip-*`）同名，`picker` 也不是组件名。容器里装的是 `.kxed-tag` 与 `.kxed-tag-close`，现在容器与属性都归到 Tag 一族，属性登记在 [LIVECELL 委托属性](LIVECELL.md#alpine-csp-子集)。

| 改动 | 迁移 |
|---|---|
| 已选项容器的 class 由 `kxed-picker-chips` 改为 `kxed-tag-list`，id 由 `<字段名>-chips` 改为 `<字段名>-tags` | 样式与用例里的 `.kxed-picker-chips`、`#<字段名>-chips` 改选 `.kxed-tag-list`、`#<字段名>-tags` |
| 触发器上的 `data-livecell-chip-remove` 改为 `data-livecell-tag-remove`，browser runtime 的插件名由 `kxed:chips` 改为 `kxed:tag-remove` | 自定义多选字段复用 Backspace 移除时改写新属性名 |
| 已选项的 morph key 由 `cascader-chip:` 与 `tree-select-chip:` 改为 `cascader-tag:` 与 `tree-select-tag:` | 按 `data-livecell-key` 断言的用例同步改名 |

```bash
rg -n 'kxed-picker-chips|livecell-chip-remove|-chips\b|(cascader|tree-select)-chip:' -g '*.css' -g '*.rs' -g '*.mjs' -g '*.ts'
```

改前：

```css
.kxed-picker-chips > .kxed-tag {
  background: var(--brand-soft);
}
```

改后：

```css
.kxed-tag-list > .kxed-tag {
  background: var(--brand-soft);
}
```

## sdui-locked-collections

引入提交：`d39bdfd6`（2026-10-20）

`Repeater`、`KeyValue`、`Builder`、`FileUpload` 写了 `disabled_if` 或 `readonly()` 之后仍渲染新增、删除与排序按钮，条目里的子字段也能输入，而提交面排除了整个容器，保存时改动被静默丢弃；`TagsInput` 禁用后仍有移除键。现在这五个字段禁用或只读时不出集合按钮，Repeater 与 Builder 条目里的子字段按 disabled 渲染，规则见 [SDUI 校验与提交面](SDUI.md#校验与提交面)；runtime 另按渲染登记丢弃落在这些字段下的写入，见 [LIVECELL 7.1](LIVECELL.md#71-field-store-与集合引用)。`Locked` 变体与 `lock(path)` 后来改形，锁定也扩到普通字段，现行写法见 [sdui-readonly-locked](#sdui-readonly-locked)。

| 改动 | 迁移 |
|---|---|
| `kxed_livecell::store::rendered::RenderedCollection` 新增 `Locked` 变体，`store::rendered::lock(path)` 登记在 `{path}:locked` | 穷举匹配 `RenderedCollection` 的代码补一个 `Locked(_)` 分支；自定义集合组件禁用时调用 `locked(path)` |
| 禁用或只读的 Repeater、Builder 条目里的子字段带 `disabled`，不再带 `data-livecell-bind` | 想让子字段单独可编辑的表单改为不禁用外层，按条目或子字段写 `disabled_if` |
| 只读的 `FileUpload` 的文件选择框带 `disabled`，删除与重排键不渲染 | 按删除或重排键断言只读上传字段的用例改为断言没有这些键 |

```bash
rg -n 'RenderedCollection::|\.(disabled|readonly)(_if)?\(' -g '*.rs'
```

改前：

```rust
match collection {
    RenderedCollection::View => "view",
    RenderedCollection::Declared(_) => "declared",
    RenderedCollection::Cursor { .. } => "cursor",
    RenderedCollection::Copies(_) => "copies",
    RenderedCollection::Options(_) => "options",
}
```

改后：

```rust
match collection {
    RenderedCollection::View => "view",
    RenderedCollection::Declared(_) => "declared",
    RenderedCollection::Cursor { .. } => "cursor",
    RenderedCollection::Copies(_) => "copies",
    RenderedCollection::Options(_) => "options",
    RenderedCollection::Locked(_) => "locked",
}
```

## cache-lock-store

引入提交：`e8e21920`（2026-10-20）

`try_lock` 的锁原来与缓存值存在一处：进程内后端写满后 Moka 的容量准入会丢掉刚取得的锁，同一进程里出现两个持有者；两种后端的锁期限都被 `cache.time_to_idle` 截短，`invalidate` 与 `invalidate_all` 也会释放全部锁。命令单实例的写法要手写取锁、接住结果、释放三步，`lock.release().await?` 释放失败时把已经做完的工作报成 503。现在锁与缓存值分开存放，只按自己的 `ttl` 到期；新增 `Cache::run_exclusive(key, ttl, work)` 一步完成取锁、运行与释放，释放失败只写 warn，见 [cache 的 Cache 句柄](../plugins/cache/README.md#cache-句柄)。

| 改动 | 迁移 |
|---|---|
| Redis 后端的锁 key 从 `kxed:cache:<prefix>:<generation>:<key>` 移到 `kxed:cache:<prefix>:lock:<key>`，`PX` 只取锁的 `ttl` | 滚动升级期间新旧版本的进程各认各的 key，同一把锁可能各有一个持有者；命令单实例要在全部进程升级之后再依赖互斥。`maxmemory-policy` 设为 `noeviction`，其他淘汰策略在内存满时可能在 `ttl` 之前删掉锁 |
| `invalidate(key)` 与 `invalidate_all()` 不再释放锁，进程内后端的锁不计入 `local_usage()` 与容量 | 用 `invalidate` 释放锁的代码改为 `CacheLock::release`；按 `local_usage().entries` 断言锁存在的用例改为再取一次锁断言得到 `None`（方法现名见 [cache-memory-usage](#cache-memory-usage)） |
| 新增 `Cache::run_exclusive(key, ttl, work) -> Result<Option<T>, E>` | 手写的 `try_lock`、接住结果、`release().await?` 三步改为一次 `run_exclusive`，`None` 分支返回「已在运行」 |

```bash
rg -n 'try_lock\(|\.release\(\)\.await' -g '*.rs'
```

改前：

```rust
let Some(lock) = ctx.cache()?.try_lock("orders:reconcile", ttl).await? else {
    return Err(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "already running"));
};
let reconciled = reconcile(ctx).await;
lock.release().await?;
reconciled?;
```

改后：

```rust
let Some(orders) = ctx.cache()?.run_exclusive("orders:reconcile", ttl, || reconcile(ctx)).await? else {
    return Err(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "already running").with_code("orders_reconcile_busy"));
};
```

## sdui-readonly-locked

引入提交：`585e3ec0`（2026-10-20）

readonly 原来有两种运行期语义：普通字段的控件带 `data-livecell-bind`，浏览器直接发 `field:` 写入就能改值，组合字段的写入却被丢弃。现在 disabled 与 readonly 的每个字段都在外壳渲染时向 runtime 登记为锁定，浏览器写入一律不落地；整值写到锁定路径的祖先（锁定 `lines.0.parts` 时写 `field:lines.0`）同样丢弃。handler 经 `EventCtx::write_field` 的写入是服务端写入，不受锁定约束。规则见 [SDUI 校验与提交面](SDUI.md#校验与提交面) 与 [LIVECELL 7.1](LIVECELL.md#71-field-store-与集合引用)。

| 改动 | 迁移 |
|---|---|
| `store::rendered::lock(path)` 改名 `locked(path)`，与 `copyable`、`options` 同样用形容词描述渲染状态 | 自定义组件调用 `lock(path)` 的改为 `locked(path)`；走 `PreparedField::wrap` 的自定义字段不必再手动登记 |
| `RenderedCollection::Locked` 改为 `Locked(BTreeSet<String>)`，全部锁定路径登记在 `:locked` 一个键下，不再每条登记在 `{path}:locked` | 穷举匹配的分支改为 `Locked(_)`；按 `{path}:locked` 键查登记的代码改为读 `:locked` 下的路径集合 |
| 普通 readonly 字段收到的浏览器 `field:` 与 `$field.*` 写入返回 `FieldApply::Dropped` | 依赖浏览器改写只读字段的页面改为在 handler 里用 `ctx.write_field(path, value)` 写入 |

```bash
rg -n 'rendered::lock\(|RenderedCollection::Locked|:locked' -g '*.rs'
```

改前：

```rust
use kxed_livecell::store::rendered::{self, RenderedCollection};

rendered::lock("lines");
let locked = matches!(collections.get("lines:locked"), Some(RenderedCollection::Locked));
```

改后：

```rust
use kxed_livecell::store::rendered::{self, RenderedCollection};

rendered::locked("lines");
let locked = matches!(collections.get(":locked"), Some(RenderedCollection::Locked(paths)) if paths.contains("lines"));
```

## fly-member-guard

引入提交：`739dfad9`（2026-10-20）

Fly 账户 API 的现行写法见 [fly-accounts-actor](#fly-accounts-actor)、[fly-accounts-operator-scope](#fly-accounts-operator-scope) 与 [fly-accounts-entry](#fly-accounts-entry)，读法见 [fly-account-roles](#fly-account-roles)。

改角色与移出原来合成一个 `change_member(user, tenant, change, managers)`：管理员角色是字符串切片，空切片表示有意清空，被拒时返回 `Ok(false)`，handler 里照文档写 `?;` 会把拒绝当成成功；命令却报 409，`fly member update` 与 `remove` 每次都要手写 `--manager-role`。用户管理页的 `Operators` 只在 `with_panels` 回调里核对，`config check` 放过错误的运维范围。现在改角色与移出是 `update_member` 与 `remove_member` 两个方法，拒绝是 `AccountError::LastManager`（`FlyAdmin` 与命令都是 409 `fly_last_manager_conflict`），保住管理员的方式是 `ManagerGuard`；租户角色与运维范围登记在账户 plugin 上，命令缺省按登记的角色判定，`config check` 与 start 用同一个判定核对 `Operators`。成员角色可以带显示名，`ResourceContract::run_action` 没实现时与三个写操作一样是 `Failed`，用户管理页、成员页与 `fly` 命令授予或改变访问的写入各留一条 target 为 `kxed::livecell::admin` 的日志。

| 改动 | 迁移 |
|---|---|
| `AccountAdmin`、`AccountAdminRef`、`FlyAdmin` 与 `SeaOrmAccountService` 的 `change_member(user, tenant, change, managers)` 拆成 `update_member(user, tenant, role, guard)` 与 `remove_member(user, tenant, guard)`，返回 `Result<(), _>`；`MemberChange` 删除，新增 `ManagerGuard::Keep(&[..])` 与 `ManagerGuard::AllowNone`（现行名见 [fly-role-registration](#fly-role-registration)）；`TenantRoles` 新增带缺省实现的 `managers()` | `MemberChange::Role(role)` 改调 `update_member(.., role, guard)`，`MemberChange::Remove` 改调 `remove_member(.., guard)`；`managers` 改为 `accounts.manager_guard()?`（`with_roles` 登记的管理员角色），自己给清单时写 `ManagerGuard::keep(&managers)` 并处理它返回的 `None`（空清单），原来传 `&[]` 的改写 `ManagerGuard::ALLOW_NONE`；按 `false` 分支处理拒绝的代码改为匹配 `AccountError::LastManager`，`FlyAdmin` 上是 409 `fly_last_manager_conflict`。自己实现 `AccountAdmin` 的 service 实现这两个方法，拒绝时返回 `LastManager` |
| `AccountError` 新增变体 `LastManager`，文案 key `fly-account-last-manager`；成员页的 `fly-members-last-manager` 删除 | 穷举匹配 `AccountError` 的代码补上它；应用目录覆写了 `fly-members-last-manager` 的改写 `fly-account-last-manager` |
| `FlyDatabaseAccountPlugin` 与 `FlyAccounts` 新增 `with_roles::<R>()` 与 `with_operators(Operators)`；`FlyAccounts::users_resource::<R>(operators)` 改为 `users_resource::<R>()`，读 `with_operators` 的登记，没有登记返回 `UsersResourceError::NoOperators`（现名 `FlyAccountResourceError::OperatorsNotRegistered`，见 [fly-accounts-naming](#fly-accounts-naming) 与 [fly-accounts-actor](#fly-accounts-actor)），`R` 与 `with_roles` 登记的不同返回 `RolesMismatch` | 在账户 plugin 上写 `.with_roles::<Roles>().with_operators(Operators::new(tenant, roles))`，回调里的 `users_resource::<Roles>(operators)` 去掉参数；`Operators` 不能用时 `config check` 与 start 给出同一条配置错误，不再等回调 |
| `fly member update` 与 `fly member remove` 的管理员角色缺省取 `with_roles` 登记的 `TenantRoles`，`--manager-role` 只在覆盖时写；没有登记又没写 `--manager-role` 或 `--allow-no-manager` 时以 64 退出 | 登记了 `with_roles` 的应用从脚本里删掉 `--manager-role`；没有登记的照旧写 |
| `AccountAdmin::create_tenant_with_member` 在事务里核对账户仍存在，查到之后被删除的账户返回 `NotFound`，租户回滚 | 自己实现 `AccountAdmin` 的 service 同样在事务里核对，账户已不存在时回滚并返回 `NotFound` |
| `ResourceContract::run_action` 的缺省实现由 `Denied`（`fly-action-denied`）改为 `Failed`（`fly-operation-not-implemented`），并写一条 warn 写出 Resource 与动作 key | 依赖缺省实现得到 `Denied` 的用例改按 `Failed`；`authorize_action` 放行了动作的 Resource 实现 `run_action` |
| `TenantRole` 新增给角色加显示名的方法，成员页的下拉、列表与详情显示它，没写时显示角色名（现行写法见 [fly-accounts-naming](#fly-accounts-naming)） | 可选：应用目录里写 `role-admin = 管理员` 这类条目，再在 `TenantRoles` 里写 `TenantRole::manager("admin").label(Text::msg("role-admin"))` |
| 用户管理页、成员页与 `fly` 命令的重置密码、重置两步验证、停用、启用、删除、开通租户、改角色与移出成功后写一条 target 为 `kxed::livecell::admin` 的 info 日志，字段见 [SECURITY.md 的 Fly 账户](../SECURITY.md#fly-账户) | 日志平台按这个 target 收集并告警；只收 `kxed::livecell` 的过滤规则补上它 |
| 浏览器用例 `fly-accounts.test.mjs` 改名 `plugins/livecell/engine/e2e/fly-users.test.mjs` | 单独运行这个文件的脚本改用新名字 |

```bash
rg -n 'change_member|MemberChange|users_resource::<[A-Za-z]+>\(\w|fly-members-last-manager|--manager-role|fly-accounts\.test' -g '*.rs' -g '*.ftl' -g '*.sh' -g '*.md'
```

改前：

```rust
let users = accounts.users_resource::<Roles>(operators)?;
let managers = ["admin"];
let changed = admin.change_member(user, "acme", MemberChange::Role("member"), &managers).await?;
admin.change_member(user, "acme", MemberChange::Remove, &[]).await?;
```

改后：

```rust
use kxed::plugins::livecell::fly::account::ManagerGuard;

let plugin = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/orders")?
    .with_roles::<Roles>()
    .with_operators(operators);
let users = accounts.users_resource::<Roles>()?;
let admin = accounts.admin()?;
admin.update_member(user, "acme", "member").await?;
admin.with_manager_guard(ManagerGuard::ALLOW_NONE).remove_member(user, "acme").await?;
```

上面的改后写法按现行签名给出：`ManagerGuard` 改为不透明类型、handler 从登记取守卫，见 [fly-role-registration](#fly-role-registration)；错误类型的现名 `FlyAccountResourceError`、开通租户的 `provision_tenant`、角色显示名的 `label(Text::msg(..))` 与 `Operators::new`，见 [fly-accounts-naming](#fly-accounts-naming)；`FlyAdmin` 的改角色与移出不再收守卫，缺省保住登记的管理员，`with_manager_guard` 换一份，见 [fly-accounts-actor](#fly-accounts-actor) 与 [fly-accounts-entry](#fly-accounts-entry)。

## fly-role-registration

引入提交：`75350dd4`（2026-10-20）

Fly 账户 API 的现行写法见 [fly-accounts-actor](#fly-accounts-actor)、[fly-accounts-operator-scope](#fly-accounts-operator-scope) 与 [fly-accounts-entry](#fly-accounts-entry)，读法见 [fly-account-roles](#fly-account-roles)。

同一个 `TenantRoles` 原来要在 `with_roles`、`members_resource` 与 `users_resource` 各写一次，成员页不核对它与登记的是否相同，页面与 `fly member` 命令可能按两份清单判定管理员；handler 还要自己写 `ManagerGuard::Keep(&Roles::managers())`，`Keep(&[])` 静默等同于不保护，没有管理员角色的 `TenantRoles` 也能登记。`fly member add` 与 `update` 的 `--role` 收任意字符串，写错大小写就给出一个没有权限的角色。成员页的授予上限与可管判定在写入的事务之外，`fly member add`、`fly user create`、`fly tenant create`、成员页加入与用户管理页开户不写 `kxed::livecell::admin` 日志。`TenantRole::label` 收的是目录 key，而 Fly 其他收 `&str` 的 `label` 是字面文案；`with_operators` 只收 `'static` 的值。

现在两个页面与命令读同一份登记，不一致时页面建不出来；`ManagerGuard` 只能经 `keep`（空清单返回 `None`）与 `ALLOW_NONE` 构造，handler 用 `FlyAccounts::manager_guard()`；登记的 `TenantRoles` 没有管理员角色时 `config check` 与 start 报错；`--role` 只收登记的角色；成员页的判定在事务里再做一次；授予访问的写入都留日志，清单见 [SECURITY.md 的 Fly 账户](../SECURITY.md#fly-账户)。

| 改动 | 迁移 |
|---|---|
| `ManagerGuard` 由枚举改为不透明类型：`ManagerGuard::Keep(&[..])` 改为 `ManagerGuard::keep(&[..])`，返回 `Option<ManagerGuard>`，空清单为 `None`；`ManagerGuard::AllowNone` 改为常量 `ManagerGuard::ALLOW_NONE`；新增 `acting_as(caller, R::ROLES)`、`managers()`、`actor()`、`check(user, role, LockedMembers)` 与类型 `LockedMembers` | handler 里写 `accounts.manager_guard()?`（`with_roles` 登记的管理员角色）；自己给出清单的写 `ManagerGuard::keep(&managers)` 并处理 `None`；有意清空写 `ManagerGuard::ALLOW_NONE`。自己实现 `AccountAdmin` 的 service 不再匹配变体，在事务里锁住 `guard.managers()` 的成员行、目标行与 `guard.actor()` 的行后调 `guard.check(..)`，按它的 `LastManager` 或 `Denied` 回滚（`actor()` 的现行返回类型见 [fly-manager-actor](#fly-manager-actor)） |
| `FlyAccounts::members_resource::<R>()` 与 `users_resource::<R>()` 都返回 `AccountResourceError`（原 `UsersResourceError`），新增变体 `NoRoles`；成员页同样核对 `R` 与 `with_roles` 登记的相同，否则是 `RolesMismatch` | 改用新类型名；只接成员页的应用在账户 plugin 上补 `.with_roles::<Roles>()` |
| `with_roles::<R>()` 的 `R` 里没有 `TenantRole::manager` 时 `config check` 与 start 给出同一条配置错误 | 把管成员的角色写成 `TenantRole::manager` |
| 登记了 `with_roles` 时 `fly member add` 与 `update` 的 `--role` 只收 `R` 里的角色，`with_operators` 登记的运维租户另收运维角色，不在其中时以 64 退出并列出可选值；`fly member add` 的 `added` 按这次是否真的写入给出 | 脚本里的角色改成登记的写法；要给清单外的旧角色时先把它写进 `TenantRoles` |
| `TenantRole::label(key)` 改名 `TenantRole::label_key(key)` | 按现行写法写 `TenantRole::manager("admin").label(Text::msg("role-admin"))`，`label` 后来并回收 `Text`，见 [fly-accounts-naming](#fly-accounts-naming) |
| `with_operators` 改收 `Operators<'_>`，登记时复制一份 | 写 `Operators::new(tenant, roles)`，运维租户与角色可以直接取自配置节 |
| 成员页的改角色与移出在写入的事务里按锁住的调用者行与目标行再判授予上限与可管范围，不合时什么都不改、显示无权 | 不用改 |
| `kxed::livecell::admin` 日志新增 `user.create`（用户管理页开户与 `fly user create`）、`tenant.create`（`fly tenant create`，没有 `user` 字段）与 `member.add`（成员页加入与 `fly member add`），`tenant.provision` 带上授予的 `role`；已是成员与租户已存在时不记 | 按 action 告警的规则补上三个新动作 |

```bash
rg -n 'ManagerGuard::(Keep|AllowNone)|UsersResourceError|\.label\("role-|TenantRole::label\(|members_resource::<|fly member (add|update)' -g '*.rs' -g '*.sh' -g '*.md'
```

改前：

```rust
let managers = Roles::managers();
admin.update_member(user, "acme", "member", ManagerGuard::Keep(&managers)).await?;
admin.remove_member(user, "acme", ManagerGuard::AllowNone).await?;
const ROLES: &'static [TenantRole] = &[TenantRole::manager("admin").label("role-admin")];
```

改后：

```rust
let admin = ctx.fly_accounts()?.admin()?;
admin.update_member(user, "acme", "member").await?;
admin.with_manager_guard(ManagerGuard::ALLOW_NONE).remove_member(user, "acme").await?;
const ROLES: &'static [TenantRole] = &[TenantRole::manager("admin").label(Text::msg("role-admin"))];
```

上面的改后写法按现行签名给出：`acting_as` 改名 `by_caller`、`LockedMembers` 改名 `MemberFacts`、`AccountResourceError` 改名 `FlyAccountResourceError`（`NoRoles` 改名 `RolesNotRegistered`）、`label_key` 并回 `label(Text)`、`Operators` 改为 owned，见 [fly-accounts-naming](#fly-accounts-naming)；`by_caller` 后来改名 `by_actor`，`FlyAdmin` 的改角色与移出不再收守卫，见 [fly-accounts-actor](#fly-accounts-actor)；`by_actor` 又改名 `with_actor`，见 [fly-accounts-operator-scope](#fly-accounts-operator-scope)；`MemberFacts` 又改名 `ManagerFacts`，`with_actor` 改收 `FlyActor`，见 [fly-accounts-entry](#fly-accounts-entry)。

## sdui-readonly-choice

引入提交：`1454d86a`（2026-10-20）、`118c1dcf`（2026-10-20）、`19697f69`（2026-10-20）

浏览器不认 checkbox、radio、select、range 与 color 的 `readonly`：这些控件原来只带 `readonly` 属性，只读字段在页面上照样能点改，服务端按锁定把写入丢弃，界面与数据不一致。现在 Checkbox、CheckboxList、Toggle、Radio、ToggleButtons、原生 Select、Slider、SegmentedControl、Chip、ChipGroup 与 ColorPicker 只读时渲染为 `disabled` 加样式钩子 `data-kxed-readonly="true"`，checkbox、switch、select 与 slider 另带 `aria-readonly="true"`，不再输出 `readonly`，也不带 `data-livecell-bind` 与 `data-livecell-restore`；可搜索 Select 锁定时选项按钮一律禁用。自定义字段的选择类控件经公开的 `PreparedField::choice_control_attributes(kind)` 得到同样的属性，`kind` 是控件种类 `ChoiceControlKind`，带不带 `aria-readonly` 由框架按种类决定；每个子控件绑不同 store key 时用 `choice_control_attributes_for(target, kind)`。外观规则见 [SDUI 交互状态](SDUI.md#交互状态)。

| 改动 | 迁移 |
|---|---|
| 自定义字段的 checkbox、radio、select、range 与 color 控件套 `control_attributes()` 时只输出 `readonly`，只读字段照样能点改 | 改套 `choice_control_attributes(ChoiceControlKind::Checkbox)` 这类写法，种类取 `Checkbox`、`Switch`、`Select`、`Slider`、`Radio` 或 `Color`；套 `control_attributes_for(target)` 的选择类子控件改套 `choice_control_attributes_for(target, kind)`，对照表见 [LIVECELL-COMPONENT 3.4](LIVECELL-COMPONENT.md#34-控件属性与-wrap) |
| 本节早先的写法 `choice_control_attributes(announce)` 收一个 bool | `choice_control_attributes(true)` 按控件改写 `ChoiceControlKind::Checkbox`、`Switch`、`Select` 或 `Slider`，`choice_control_attributes(false)` 改写 `ChoiceControlKind::Radio` 或 `Color` |
| 上述控件只读时不再有 `readonly` 属性，原生控件是 `disabled`，不进 Tab 顺序 | 按 `[readonly]` 写的自定义样式改读 `[data-kxed-readonly="true"]`；断言 `readOnly` 的浏览器用例改为断言 `disabled` 与 `data-kxed-readonly` |
| 只读控件的外观不再走 `:disabled` 的禁用色，保留勾选与选中态，未勾选处、关闭的 Switch 轨道、Slider 底轨（`--kxed-slider-rail`）与 SegmentedControl 底槽取 `--kxed-readonly` | 自己覆盖过这些控件 `:disabled` 外观的主题，排除 `[data-kxed-readonly="true"]` |
| 整个禁用的 SegmentedControl 底槽取 `--kxed-disabled`，选中项改为 disabled 底加 `--kxed-disabled-border` 内描边，不再有白色指示块与阴影 | 自己覆盖过 `--kxed-segmented-indicator` 的主题核对禁用态外观 |

```bash
rg -n 'kxed-(checkbox|radio|toggle|select|slider|segmented|chip|color-input)[^{]*\[readonly\]|readOnly' -g '*.css' -g '*.mjs' -g '*.ts'
rg -n 'choice_control_attributes(_for)?\(([^)]*, *)?(true|false|announce)\)' -g '*.rs'
```

## fly-accounts-naming

引入提交：`fa5981d9`（2026-10-20）

Fly 账户 API 的现行写法见 [fly-accounts-actor](#fly-accounts-actor)、[fly-accounts-operator-scope](#fly-accounts-operator-scope) 与 [fly-accounts-entry](#fly-accounts-entry)，读法见 [fly-account-roles](#fly-account-roles)。

Fly 账户的几处名字与它的错误码、审计动作和测试工具对不上：`AccountResourceError` 没有 Fly 前缀，变体 `NoRoles` 与 `OperatorsError::NoRoles` 同名不同义；开通租户的方法叫 `create_tenant_with_member`，审计动作却是 `tenant.provision`；`ManagerGuard::acting_as` 与 `TestApp::acting_as` 同名不同义；`LockedMembers` 用实现细节命名。角色显示名单独写成 `label_key`，与 Fly 页面其他收 `Text` 的标签是两种写法，页面的 `heading` 与 `subheading` 只收字面文案；`with_operators` 收借用的 `Operators<'_>`，取自配置节时要先转成 `Vec<&str>`。handler 里的 `FlyAdmin::add_member` 与 `update_member` 不按 `with_roles` 登记的角色核对，也不写审计日志。

现在类型与方法和错误码、审计动作同词；Fly 页面与 `TenantRole` 的目录 key 文案一律写 `Text::msg(key)`（`const fn`，`TenantRoles::ROLES` 里也能写）；`Operators::new` 直接收 `String` 与 `Vec<String>`；`FlyAdmin` 与命令按同一份登记核对角色，写入成功后写 `kxed::livecell::admin` 日志，`FlyAccounts::manager_guard_for(caller)` 给出带授予上限的守卫（它已在 [fly-accounts-actor](#fly-accounts-actor) 删除，现行写法是 `FlyAccounts::admin_for(actor)`）。

| 改动 | 迁移 |
|---|---|
| `AccountResourceError` 改名 `FlyAccountResourceError`，变体 `NoRoles` 改名 `RolesNotRegistered`；`OperatorsError::NoRoles` 不变 | 改用新名字；`matches!(e, AccountResourceError::NoRoles)` 改写 `matches!(e, FlyAccountResourceError::RolesNotRegistered)` |
| `AccountAdmin`、`AccountAdminRef`、`FlyAdmin` 与 `SeaOrmAccountService` 的 `create_tenant_with_member` 改名 `provision_tenant`，参数与返回值不变 | 改调新名字；自己实现 `AccountAdmin` 的 service 改方法名 |
| `ManagerGuard::acting_as(caller, roles)` 改名 `by_caller`（现为 `with_actor(actor, roles)`），`LockedMembers` 改名 `MemberFacts`（现为 `ManagerFacts`），字段不变 | 改用现行名字 |
| `TenantRole::label_key(key)` 删除，`TenantRole::label(Text)` 收与 `submit_label` 同一种值；`Text::msg` 改为 `const fn msg(key: &'static str)`，运行期拼出的 key 写 `Text::Message(key.into())`；`TenantRole` 不再是 `Copy` | `.label_key("role-admin")` 改写 `.label(Text::msg("role-admin"))`，`Text` 从 `kxed::plugins::livecell` 引入；向 `Text::msg` 传 `String` 的改写 `Text::Message(key.into())` |
| `ListPage`、`CreatePage`、`EditPage` 与 `ViewPage` 的 `heading` 与 `subheading` 改收 `impl Into<Text>`，在每次 mount 时按页面语言解析 | 字面文案不用改；要按语言显示时传 `Text::msg(key)`，不必再在 mount 里存 `Language` |
| `Operators` 改为 owned 的 `Operators { tenant: String, roles: Vec<String> }`，新增 `Operators::new(tenant, roles)`；`with_operators` 与 `UsersResource::new` 收 `Operators` | `Operators { tenant: "ops", roles: &["operator"] }` 改写 `Operators::new("ops", ["operator"])`；取自配置节时写 `Operators::new(&cfg.tenant, &cfg.roles)`，删掉转成 `Vec<&str>` 的那一行 |
| 登记了 `with_roles` 时 `FlyAdmin` 的 `add_member`、`update_member` 与 `provision_tenant` 只收登记的角色（运维租户另收运维角色），否则什么都不写、返回 422 `fly_role_unknown`；新增 `FlyAccounts::manager_guard_for(caller)` 与 `FlyAdmin::operator(caller)`（现行写法见 [fly-accounts-actor](#fly-accounts-actor)） | handler 里写错大小写的角色改成登记的写法；要按调用者的授予上限写入时用 `FlyAccounts::admin_for(actor)`，越权是 403 |
| `FlyAdmin` 的写入成功后写 `kxed::livecell::admin` 日志，`source` 是 `handler`（命令仍是 `command`），`delete_user_within` 不写；字段见 [SECURITY.md 的 Fly 账户](../SECURITY.md#fly-账户) | 按 `source` 告警的规则补上 `handler`；自己在 handler 里补写这类日志的应用删掉自己那条，否则一次写入记两条 |
| 内置文案：成员页的「改角色」改为「修改角色」，`fly-members-unknown-user`、`fly-members-already-member`、`fly-members-remove-description` 与 `fly-users-delete-description` 的中文改写 | 按旧文案断言的用例改用新文案 |

```bash
rg -n 'AccountResourceError|create_tenant_with_member|acting_as\([a-z_]+, |LockedMembers|\.label_key\("|Operators \{[^}]*roles: &|Text::msg\((format!|&|[a-z_]+\.)' -g '*.rs' -g '*.md'
```

改前：

```rust
const ROLES: &'static [TenantRole] = &[TenantRole::manager("admin").label_key("role-admin")];
let roles: Vec<&str> = config.ops_roles.iter().map(String::as_str).collect();
let operators = Operators { tenant: &config.ops_tenant, roles: &roles };
admin.create_tenant_with_member("acme", "Acme", user, "admin").await?;
let guard = ManagerGuard::keep(&managers).unwrap().acting_as(caller, Roles::ROLES);
```

改后：

```rust
use kxed::plugins::livecell::Text;

const ROLES: &'static [TenantRole] = &[TenantRole::manager("admin").label(Text::msg("role-admin"))];
let operators = Operators::new(&config.ops_tenant, &config.ops_roles);
admin.provision_tenant("acme", "Acme", user, "admin").await?;
let guard = ManagerGuard::keep(&managers).unwrap().with_actor(actor, Roles::ROLES);
```

上面的改后写法按现行签名给出：`by_caller` 后来改名 `by_actor`，见 [fly-accounts-actor](#fly-accounts-actor)；`by_actor` 又改名 `with_actor`，见 [fly-accounts-operator-scope](#fly-accounts-operator-scope)；`MemberFacts` 又改名 `ManagerFacts`，`with_actor` 的 `actor` 是 `actor_of` 取得的 `FlyActor`，见 [fly-accounts-entry](#fly-accounts-entry)。

## trait-bool-guard-code

引入提交：`1aaf0cf1`（2026-10-20）

[bool-predicate-check](#bool-predicate-check) 的机械检查只看 `pub fn`，`pub trait` 块里的方法没有 `pub`，漏检了 `TaskRouteAdapter::local_execution_allowed`。检查现在覆盖 `pub trait` 块内返回 `bool` 的方法，这个方法按同一规则改名；`Authenticated<G>` 提取器对不合规 `Guard::NAME` 的 500 code 补上域前缀，`invalid_` 在 NAMING 里只表示无效输入，这个接线错误与 `tenant_invalid_route` 一样写成 `<域>_invalid_<物>`。HTTP 状态、失败分类与报错文案不变。

| 改动 | 迁移 |
|---|---|
| `TaskRouteAdapter::local_execution_allowed` 改名 `allows_local_execution`，缺省实现仍返回 `true` | 自己实现 `TaskRouteAdapter` 的 facade 或测试替身改方法名，调用处同改 |
| `Authenticated<G>` 提取器遇到不合 guard 名规则的 `Guard::NAME` 时的 500 code `invalid_guard_declaration` 改为 `authentication_invalid_guard` | 按 code 断言的测试与告警规则改认 `authentication_invalid_guard` |

```bash
rg -n 'local_execution_allowed|invalid_guard_declaration' -g '*.rs' -g '*.md' -g '*.yaml'
```

改前：

```rust
impl TaskRouteAdapter for ReceiverOnly {
    fn local_execution_allowed(&self) -> bool {
        false
    }
    // ..
}
```

改后：

```rust
impl TaskRouteAdapter for ReceiverOnly {
    fn allows_local_execution(&self) -> bool {
        false
    }
    // ..
}
```

## wiring-settled-codes

引入提交：`5b66b24f`（2026-10-20）

缺登记与缺配置这类接线错误原来有一部分用 `AppErr::internal` 构造，分类是 `Indeterminate`，带 `.idempotent()` 的 `CallRetry`、`retry = "at_least_once"` 的 Task 与 durable 订阅会把它们重试到用尽次数再进死信，Fly 页面提示「操作可能已经生效」。下面三个码改用 `AppErr::wiring`，与 `state_not_registered` 一样是未执行的 `Settled`：第一次失败就结束，不再重试。HTTP 状态、code 与响应体不变。新增 `AppErr::invariant(detail)`，给服务端自己持有的数据违反不变量的情形用，`TenantId::trusted` 的值来自数据库时的推荐写法改成它。

| 改动 | 迁移 |
|---|---|
| `ctx.authorize`、`ctx.can`、`ctx.inspect` 的 500 `policy_not_registered`、`ctx.db_of(name)` 与 `ctx.transaction_of(name, ..)` 的 500 `database_connection_missing`、`ctx.crypto()`、`ctx.signer()`、cookie 与 webhook 的 500 `app_key_missing` 改为 `Settled`，`may_have_executed()` 为假 | 断言这几个码 `class()` 为 `Indeterminate` 的测试改认 `Settled`；缺 `app.key` 时进了死信的 Task 在补上配置后用 `./app task dead retry` 重新入队 |
| 值来自数据库或 Cron 读出的数据时，`TenantId::trusted(value).map_err(AppErr::internal)?` 是 `Indeterminate` | 改写 `.map_err(AppErr::invariant)?`：仍是响应体固定为 `internal error` 的 500，分类为 `Settled`，`may_have_executed()` 为真 |

```bash
rg -n 'policy_not_registered|database_connection_missing|app_key_missing|trusted\(.*map_err\(AppErr::internal\)' -g '*.rs'
```

改前：

```rust
let tenant = TenantId::trusted(row.tenant).map_err(AppErr::internal)?;
```

改后：

```rust
let tenant = TenantId::trusted(row.tenant).map_err(AppErr::invariant)?;
```

## wiring-usage-errors

引入提交：`fa9a4b0a`（2026-10-20）、`70ebb231`（2026-10-20）

[wiring-settled-codes](#wiring-settled-codes) 之后，框架里仍有一批开发期用法错误与服务端数据违反不变量的 500 用 `AppErr::internal` 或 `AppErr::new(500, ..)` 构造，按状态码落在 `Indeterminate`，`at_least_once` 的 Task 与 durable 订阅会把每次都必然失败的调用重试到用尽。它们改用 `AppErr::wiring` 与 `AppErr::invariant`，第一次失败就结束。HTTP 状态与 code 不变；`tenant_route` 与 `Authenticated<G>` 的 500 响应体随 `AppErr::wiring` 固定为 `internal error`，原文改写进 error 日志。

| 改动 | 迁移 |
|---|---|
| 未执行的 `Settled`（`AppErr::wiring`）：`update_checked` 的模型缺版本值、`update_many_in` 给租户列赋值、`Found<E>` 与 `Path<T>` 的 500 `invalid_path`、`Templates::render` 与 `ctx.render_template` 的模板缺失或渲染失败、`Cookies` 缺 `CookieLayer` 的 `cookies_unavailable`、`tenant_route` 的 `tenant_invalid_route`、`Authenticated<G>` 的 `authentication_invalid_guard`、身份缺认证记录、凭据 id 或期限而无法做密码确认的 `auth_password_confirmation_unsupported`、未登录跳转拼出的 `Location` 不是合法响应头、命令参数类型与登记不符、`Output::value` 序列化失败、业务 TCP codec encode 失败或输出越出帧长上限 | 断言这些错误 `class()` 为 `Indeterminate` 的测试改认 `Settled`，`may_have_executed()` 为假；因此进了死信的 Task 在修正代码后用 `./app task dead retry` 重新入队 |
| `may_have_executed()` 为真的 `Settled`（`AppErr::invariant`）：乐观锁版本号溢出、写入后的行被触发器移出当前租户、`transaction` 的事务句柄被闭包留住（闭包已经执行完）、`auth user create` 读回的账户 id 不是整数或刚建的账户读不到、生成的 TOTP 恢复码格式不对、Livecell 发往浏览器或经代理转发的 WebSocket 帧不是 UTF-8、本地 WebSocket 文本帧进了二进制连接的写端 | 同上，`may_have_executed()` 仍为真 |
| `tenant_route` 的 500 响应体 `invalid tenant route declaration` 与 `Authenticated<G>` 的 `invalid guard declaration` 改为 `internal error` | 按响应文案断言的测试改认 code `tenant_invalid_route` 与 `authentication_invalid_guard` |

```bash
rg -n 'invalid tenant route declaration|invalid guard declaration|tenant_invalid_route|authentication_invalid_guard|cookies_unavailable|invalid_path|auth_password_confirmation_unsupported' -g '*.rs'
```

## fly-accounts-actor

引入提交：`cf470e52`（2026-10-20）、`c7537c51`（2026-10-20）

本节之后 `ManagerGuard` 的 setter、`admin_for` 的运维判定与 `AccountAdmin` 的查询名又改过一次，现行写法见 [fly-accounts-operator-scope](#fly-accounts-operator-scope)；`actor` 的取法见 [fly-accounts-entry](#fly-accounts-entry)。

handler 代登录者写入时，`FlyAdmin` 只有 `update_member` 与 `remove_member` 能带上调用者的授予上限（`manager_guard_for(caller)`），`add_member` 与 `provision_tenant` 没有入口，照教程写的邀请接口能让管理员授予高于自己的角色；调用者还要分别传给 `FlyAdmin::operator(caller)` 与守卫，同一段示例里混用两种守卫。同一个调用者在 API 里叫 operator、caller 与 actor 三个词，`operator` 在同一 crate 里又指运维。错误码 `fly_role_unknown` 的 `_unknown` 在 NAMING 里表示提交结局未知，`fly_role_mismatch` 与 `fly_tenant_name_mismatch` 其实是 409 业务冲突。`AccountAdmin::create_tenant` 不报告是否新建，`FlyAdmin` 先查后建，同时开同一个租户时记两条 `tenant.create`。`TenantRole::label` 在运行期对同一个角色调用两次时不析构前一个 `Text`，`const ROLES` 里又写不出字面角色名（`Text::plain` 不是 `const fn`）。Fly 把 `AccountError::WrongDatabase` 转成 `Indeterminate` 的 500，与 auth 同码的 `Settled` 不一致。

现在 handler 写 `ctx.fly_accounts()?.admin_for(actor)?`：审计日志记下 `actor`，加入、改角色、移出与开通租户与内置成员页、用户管理页按同一组上限判定，越权是 403，运维角色只有运维能授予或撤销；命令与 Seeder 照旧用 `admin()?`。调用者在审计与守卫里一律叫 `actor`，`operator` 只指运维。规则写在 [FLY 的参考实现](FLY.md#参考实现-seaormaccountservice)，日志字段见 [SECURITY.md 的 Fly 账户](../SECURITY.md#fly-账户)。

| 改动 | 迁移 |
|---|---|
| 新增 `FlyAccounts::admin_for(actor)`；`FlyAdmin::operator(user)` 与 `FlyAccounts::manager_guard_for(caller)` 删除 | handler 里的 `accounts.admin()?.operator(caller)` 改写 `accounts.admin_for(caller)?`，守卫参数一并删掉；没有 `with_roles` 登记时 `admin_for` 是 500 `fly_roles_not_registered` |
| `FlyAdmin::update_member` 与 `remove_member` 去掉 `guard` 参数，缺省保住 `with_roles` 登记的管理员角色；新增 `FlyAdmin::with_guard(guard)` 换一份 | 删掉传给这两个方法的 `accounts.manager_guard()?`；传 `ManagerGuard::ALLOW_NONE` 或自己清单的改写 `admin.with_manager_guard(guard).update_member(..)`；`FlyAdmin::from(AccountAdminRef)` 的调用方改角色与移出之前先 `with_manager_guard`，否则是 500 `fly_roles_not_registered` |
| `ManagerGuard::by_caller(caller, roles)` 改名 `by_actor(actor, roles)`；新增按读数判定加入的 `check_grant(role, actor_role)` | 改用新名字；自己实现加入成员的页面可以用 `check_grant` 套同一个上限 |
| 新增 `ManagerGuard::with_operator_roles(roles)` 与 `MembersResource::with_operators(operators)`：运维角色只有运维能授予或撤销，运维租户里的租户管理员经成员页或 `admin_for` 授予、降级或移出运维是 403，运维在这个租户里不受授予上限；`FlyAccounts::members_resource` 与 `admin_for` 自动接上 `with_operators` 的登记 | 带调用者的 `ManagerGuard` 改按 [fly-accounts-operator-scope](#fly-accounts-operator-scope) 的现行写法构造：不在 `R` 里的角色一律不放行，运维租户里另接上运维范围 |
| `kxed::livecell::admin` 日志的调用者字段 `operator` 改名 `actor` | 按字段名检索或告警的规则改认 `actor` |
| 错误码 `fly_role_unknown` 改为 `fly_invalid_role`（422），`fly_role_mismatch` 改为 `fly_role_conflict`（409），`fly_tenant_name_mismatch` 改为 `fly_tenant_name_conflict`（409）；状态码与退出码不变 | 脚本、`--json` 解析与测试里的字面量改新码 |
| `AccountAdmin`、`AccountAdminRef`、`SeaOrmAccountService` 与 `FlyAdmin` 的 `create_tenant` 返回 `bool`（是否新建）；`FlyAdmin` 只为新建的那一次写 `tenant.create`，`fly tenant create` 的 `created` 取这个返回值 | 自己实现 `AccountAdmin` 的 service 返回是否新建，按主键冲突判定，同时提交的两次只有一次为 `true`；`create_tenant(..).await?;` 这类丢弃返回值的调用不用改 |
| `FlyAdmin::user_id` 改名 `find_user_id`，`FlyAdmin::role` 改名 `find_role`；`AccountAdmin` 上的同名方法后来也改了，见 [fly-accounts-operator-scope](#fly-accounts-operator-scope) | 改调新名字 |
| `FlyAccountResourceError::NoOperators` 改名 `OperatorsNotRegistered`，与 `RolesNotRegistered` 同形 | 匹配这个变体的代码改用新名字 |
| `TenantRole::label` 只能设一次，第二次在 `const` 里是编译错误、运行期 panic；`Text` 新增 `const fn literal(text: &'static str)` | `const ROLES` 里的字面角色名写 `Text::literal("Owner")`，不再写 `Text::Plain(Cow::Borrowed(..))`；对同一个角色设两次 `label` 的代码只留一次 |
| Fly 的 `AccountError::WrongDatabase` 改由 `AppErr::wiring` 构造：仍是 500 `account_transaction_database_mismatch`，分类由 `Indeterminate` 改为 `Settled`，与 auth 同码一致 | 不用改；按 `may_have_executed()` 重发 `delete_user_within` 的代码不再重发这种错误 |

```bash
rg -n 'manager_guard_for|\.operator\(caller|FlyAdmin::operator|by_caller|fly_role_unknown|fly_role_mismatch|fly_tenant_name_mismatch|NoOperators|fly_accounts\(\)\?\.admin\(\)\?\.(user_id|role)\(|Text::Plain\(Cow::Borrowed' -g '*.rs' -g '*.md' -g '*.sh'
```

把 `FlyAdmin` 存进变量再调 `user_id`、`role` 与带守卫的 `update_member`、`remove_member` 的写法搜索式分不出 `AccountAdmin` 上的同名方法，编译器会在这些调用处报错。

改前：

```rust
let accounts = ctx.fly_accounts()?;
let admin = accounts.admin()?.operator(caller);
admin.add_member(user, "acme", "member").await?;
admin.update_member(user, "acme", "admin", accounts.manager_guard_for(caller)?).await?;
admin.remove_member(user, "acme", ManagerGuard::ALLOW_NONE).await?;
let bob = admin.user_id("bob").await?;
const ROLES: &'static [TenantRole] = &[TenantRole::new("owner").label(Text::Plain(Cow::Borrowed("Owner")))];
```

改后：

```rust
let admin = ctx.fly_accounts()?.admin_for(actor)?;
admin.add_member(user, "acme", "member").await?;
admin.update_member(user, "acme", "admin").await?;
admin.with_manager_guard(ManagerGuard::ALLOW_NONE).remove_member(user, "acme").await?;
let bob = admin.find_user_id("bob").await?;
const ROLES: &'static [TenantRole] = &[TenantRole::new("owner").label(Text::literal("Owner"))];
```

## livecell-snapshot-timeout-fields

引入提交：`5d4072f5`（2026-10-20）

[snapshot-counter-fields](#snapshot-counter-fields) 之后，`LivecellMetricsSnapshot` 里的超时、溢出与不可用计数仍写复数名词或不带结尾，与同一快照里的 `_reject_total` 并存。这六个字段按 NAMING 第 7 节的结局计数写法加 `_total`，取值不变；它们不对应 Prometheus 指标，`/stat` 也不输出。

| 改动 | 迁移 |
|---|---|
| `LivecellMetricsSnapshot` 的 `retiring_overflow`、`drop_timeouts`、`command_timeouts`、`command_lock_timeouts`、`mount_timeouts`、`navigation_unavailable` 改名 `retiring_overflow_total`、`drop_timeout_total`、`command_timeout_total`、`command_lock_timeout_total`、`mount_timeout_total`、`navigation_unavailable_total` | 改字段访问 |

```bash
rg -n '\b(retiring_overflow|drop_timeouts|command_timeouts|command_lock_timeouts|mount_timeouts|navigation_unavailable)\b' -g '*.rs' -g '*.sh' -g '*.json'
```

改前：

```rust
let timeouts = runtime.metrics_snapshot().command_timeouts;
```

改后：

```rust
let timeouts = runtime.metrics_snapshot().command_timeout_total;
```

## livecell-snapshot-upload-fields

引入提交：`451cd0f9`（2026-10-20）

[livecell-snapshot-timeout-fields](#livecell-snapshot-timeout-fields) 之后，`LivecellMetricsSnapshot` 里还有两个字段没有跟随指标名。`upload_cleanup_fallback` 对应不拆标签的计数器 `kxed_livecell_upload_cleanup_fallback_total`，补 `_total`；`upload_handler_micros` 是整数微秒的累计值，对应 `kxed_livecell_upload_handler_seconds_total`，与 `EventMetricsSnapshot::handler_nanos_total` 同形，也以 `_total` 结尾。取值不变。这个字段后来改按纳秒累计，现行写法见 [livecell-snapshot-nanos](#livecell-snapshot-nanos)。

| 改动 | 迁移 |
|---|---|
| `LivecellMetricsSnapshot` 的 `upload_cleanup_fallback`、`upload_handler_micros` 改名 `upload_cleanup_fallback_total`、`upload_handler_micros_total` | 改字段访问 |

```bash
rg -n '\b(upload_cleanup_fallback|upload_handler_micros)\b' -g '*.rs' -g '*.sh' -g '*.json'
```

改前：

```rust
let fallback = runtime.metrics_snapshot().upload_cleanup_fallback;
```

改后：

```rust
let fallback = runtime.metrics_snapshot().upload_cleanup_fallback_total;
```

## fly-accounts-operator-scope

引入提交：`79c7087b`（2026-10-20）、`377176cc`（2026-10-20）

本节之后守卫上挂运维范围的 setter 改名 `with_operators_in`，运维范围从 `FlyAccounts::operators()` 读，`with_actor` 改收 `actor_of` 取得的 `FlyActor`，见 [fly-accounts-entry](#fly-accounts-entry)；下面的改后写法已按现行签名给出。

`FlyAccounts::admin_for(actor)` 原来只在加入、改角色、移出与开通租户上判定，同一个句柄上的开户、建租户、停用、改密码、删号与两步验证不判定，handler 只写了 `access` 时租户管理员能删掉任意账户。自己构造的 `ManagerGuard` 不挂运维角色时，把运维角色当成谁都能改的旧角色。守卫上同时有 `by_actor` 与 `with_operator_roles` 两种 setter 前缀，后者收 `&[String]`，与账户 plugin 上的 `with_operators(Operators)` 不同名。`AccountAdmin` 的 `user_id` 与 `role` 与同一 trait 里的 find 族、`FlyAdmin` 的 `find_user_id` 与 `find_role` 不同名。`admin_for` 越权的 403 与并发改动的 409 不带 code。

现在 `admin_for(actor)` 的每个写入方法都判定：成员写入按内置成员页的上限，其余写入与用户管理页同一个开放范围；带调用者的守卫对不在 `TenantRoles` 里的角色一律不放行（fail-closed），不再依赖调用方记得挂上运维角色。逐个方法的判定见 [FLY 的参考实现](FLY.md#参考实现-seaormaccountservice)。

| 改动 | 迁移 |
|---|---|
| `ManagerGuard::by_actor(actor, roles)` 改名 `with_actor(actor, roles)`；`with_operator_roles(&operators.roles)` 改为 `with_operators(&operators, tenant)`，收账户 plugin 上登记的同一份 `Operators` 与守卫判定的租户，`tenant` 不是 `operators.tenant` 时不挂，业务租户里同名的角色不算运维 | 改调新名字，原来只在运维租户上挂的条件判断可以删掉，守卫自己比对租户 |
| 带调用者的守卫对不在 `R` 里的角色返回 `Denied`：目标的现有角色、新角色与 `check_grant` 授予的角色都要在 `R` 里，调用者的角色在挂上的 `Operators::roles` 里时不受限；成员页不再给清单外旧角色的成员显示改角色与移出 | 清单外的旧角色经 `fly member update` 或 `fly member remove` 改走，或由运维经 `admin_for` 在运维租户里改；要让租户管理员继续管它，把它写进 `TenantRoles` |
| `MembersResource::with_operators` 删除：成员页只给 `R` 里的管理员打开，运维角色不在 `R` 里，不归这一页管 | 删掉这一调用；`FlyAccounts::members_resource::<R>()` 不变 |
| 经 `admin_for(actor)` 取得的 `FlyAdmin` 上，`create_tenant`、`create_user`、`set_disabled`、`set_password`、`delete_user`、`delete_user_within`、`import_totp`、`reset_totp` 与 `rekey_totp` 和 `provision_tenant` 一样要调用者是 `with_operators` 登记的运维，否则 403 | 代租户管理员开户、停用或删号的 handler 改为只给运维；命令与 Seeder 用 `admin()?`，不受影响 |
| `FlyAdmin` 与 `fly` 命令把 `AccountError::Denied`（含 `admin_for` 越权）报成 403 `fly_account_denied`，`CsrfRejected` 报成 403 `csrf_token_mismatch`，`Conflict` 报成 409 `fly_account_conflict`；原来没有 code（`--json` 里是 `app_error`），状态码与退出码不变 | 按 `app_error` 判断这几种失败的脚本改认新 code |
| `AccountAdmin`、`AccountAdminRef` 与 `SeaOrmAccountService` 的 `user_id(username)` 改名 `find_user_id`，`role(user, tenant)` 改名 `find_role`，与 `FlyAdmin` 同名 | 改调新名字；自己实现 `AccountAdmin` 的 service 改方法名 |

```bash
rg -n 'by_actor|with_operator_roles|MembersResource::<\w+>::new\(|fn (user_id|role)\(|(accounts|admin|service)\.(user_id|role)\(' -g '*.rs'
```

搜索式列出的 `MembersResource::new` 调用要逐个看后面有没有接 `.with_operators(..)`；`fly member` 的 `--role` 与命令行为不变。

改前：

```rust
let mut guard = accounts.manager_guard()?.by_actor(actor, Roles::ROLES);
if tenant == operators.tenant {
    guard = guard.with_operator_roles(&operators.roles);
}
let members = MembersResource::<Roles>::new(service.clone(), "web").with_operators(operators);
let Some(bob) = service.user_id("bob").await? else { return Ok(None) };
let role = service.role(bob, "acme").await?;
```

改后：

```rust
let guard = accounts.manager_guard()?.with_actor(actor, Roles::ROLES);
let guard = guard.with_operators_in(accounts.operators(), tenant);
let members = MembersResource::<Roles>::new(service.clone(), "web");
let Some(bob) = service.find_user_id("bob").await? else { return Ok(None) };
let role = service.find_role(bob, "acme").await?;
```

## access-diagnostic-error

引入提交：`1ffd89c6`（2026-10-20）

`GuardAccessRegistry` 带耗时诊断的查询入口与它的错误类型改名，按 NAMING 的错误类型以 `Error` 结尾，`_detailed` 后缀只留给错误构造器。新类型实现 `Display` 与 `std::error::Error`，字段 `error`、`timed_out`、`elapsed` 与判定不变。

| 改动 | 迁移 |
|---|---|
| `kxed::access::AccessFailure` 改名 `AccessDiagnosticError` | 改类型名；构造与字段访问照旧 |
| `GuardAccessRegistry::grants_detailed(identity)` 改名 `diagnose_grants(identity)` | 改调新名字 |

```bash
rg -n '\b(AccessFailure|grants_detailed)\b' -g '*.rs'
```

改前：

```rust
let failure: AccessFailure = registry.grants_detailed(&identity).await.unwrap_err();
```

改后：

```rust
let failure: AccessDiagnosticError = registry.diagnose_grants(&identity).await.unwrap_err();
```

## livecell-switch-mode

引入提交：`1ffd89c6`（2026-10-20）

`livecell.recovery.enabled` 与 `livecell.forward.enabled` 的取值类型经 `kxed::plugins::livecell` 平铺导出，原名不带域词，与应用或其他 plugin 的同名类型在 use 列表里分不清来源；它上面返回 `Result<bool, ConfigError>` 的判定首词也不是谓词。配置写法、取值与判定都不变。

| 改动 | 迁移 |
|---|---|
| `kxed::plugins::livecell::SwitchMode` 改名 `LivecellSwitchMode`，变体 `Auto`、`On`、`Off` 不变 | 改类型名 |
| `SwitchMode::forward_builds(accepts_public_connections)` 改名 `LivecellSwitchMode::should_build_forward(accepts_public_connections)` | 改调新名字 |

```bash
rg -n '\b(SwitchMode|forward_builds)\b' -g '*.rs'
```

改前：

```rust
use kxed::plugins::livecell::SwitchMode;
assert_eq!(section.forward().enabled, SwitchMode::Auto);
let builds = section.forward().enabled.forward_builds(true)?;
```

改后：

```rust
use kxed::plugins::livecell::LivecellSwitchMode;
assert_eq!(section.forward().enabled, LivecellSwitchMode::Auto);
let builds = section.forward().enabled.should_build_forward(true)?;
```

## livecell-snapshot-nanos

引入提交：`1ffd89c6`（2026-10-20）

快照里对应 `_seconds_total` 计数器的整数累计值全仓只用纳秒：`EventMetricsSnapshot::handler_nanos_total` 与 `ResidentMetricsSnapshot` 的五个 `_nanos_total` 本来就是纳秒，Livecell 上传 handler 的累计耗时原来按微秒记。`kxed_livecell_upload_handler_seconds_total` 的导出值不变。

| 改动 | 迁移 |
|---|---|
| `LivecellMetricsSnapshot::upload_handler_micros_total`（微秒）改为 `upload_handler_nanos_total`（纳秒） | 改字段访问；自己换算秒数的代码把除数由 `1e6` 改为 `1e9` |

```bash
rg -n '\bupload_handler_micros_total\b' -g '*.rs' -g '*.sh' -g '*.json'
```

改前：

```rust
let seconds = runtime.metrics_snapshot().upload_handler_micros_total as f64 / 1e6;
```

改后：

```rust
let seconds = runtime.metrics_snapshot().upload_handler_nanos_total as f64 / 1e9;
```

## caddy-site-address

引入提交：`1ffd89c6`（2026-10-20）

EC2 的 Caddy 站点地址由 Caddy 自己从 systemd 环境文件读取，不是 kxed 的变量；原名带 `KXED_` 前缀，看起来像只差一个下划线、会被配置加载器静默忽略的配置键。`code-shape` 现在核对 `.env` 环境文件与 Caddyfile 里的单下划线 `KXED_` 变量，只放行引导变量、构建参数、测试与基准变量、仓库工具变量与宿主专属项。

| 改动 | 迁移 |
|---|---|
| `deploy/ec2/caddy/caddy.env` 与 `deploy/ec2/caddy/Caddyfile` 的 `KXED_SITE_ADDRESS` 改名 `CADDY_SITE_ADDRESS`，缺省值仍是 `http://localhost` | 已安装的 `/etc/caddy/kxed.env` 与 Caddyfile 一起换成新名字，再 `systemctl reload caddy`；只换其中一个时 Caddy 回落到 `http://localhost` |

```bash
rg -n '\bKXED_SITE_ADDRESS\b' -g '*.env' -g 'Caddyfile' -g '*.md'
```

改前：

```bash
KXED_SITE_ADDRESS=api.example.com
```

改后：

```bash
CADDY_SITE_ADDRESS=api.example.com
```

## config-error-settled

引入提交：`1ffd89c6`（2026-10-20）

[wiring-usage-errors](#wiring-usage-errors) 把接线与用法错误改成未执行的 `Settled` 之后，handler 里经 `?` 转来的 `ConfigError` 仍按 500 落在 `Indeterminate`，`CallRetry::idempotent()`（[failure-classes](#failure-classes)）、`at_least_once` 的 Task 与 durable 订阅会把必然再失败的调用一直重发。配置在启动期一次装入、运行期不重载，重试读到同一份配置，所以它与 `AppErr::wiring` 同一分类。

| 改动 | 迁移 |
|---|---|
| `From<ConfigError> for AppErr` 与 `WebhookConfigError::Config` 转出的 500 由 `Indeterminate`（`may_have_executed()` 为真）改为 `Settled`（`may_have_executed()` 为假）；状态码与响应体 `internal error` 不变，`From<ConfigError>` 在命令进程的退出码 78 不变 | 不需要改代码；按 `Indeterminate` 重发配置错误的调用方现在第一次就结算，Task 与 durable 订阅直接记失败或进死信 |
| webhook 的配置错误（`ctx.webhook::<S>()` 读 `WebhooksConfig` 失败与 `WebhookConfigError::Config`）原来经 `AppErr::internal` 转出，不带命令退出码，命令进程里退出码是 1；现在走 `From<ConfigError>`，退出码改为 78（`CommandExit::Config`），与其他配置错误一致 | 按退出码 1 判断 webhook 配置错误的运维脚本改为判断 78 |

```bash
rg -n 'ctx\.config::<|ConfigError' -g '*.rs'
```

搜索式列出读配置的 handler；要在配置错误时继续重试的调用改为在 handler 里自己处理这个错误。

改前：

```rust
let error = AppErr::from(ConfigError::Unavailable);
assert_eq!(error.class(), FailureClass::Indeterminate);
```

改后：

```rust
let error = AppErr::from(ConfigError::Unavailable);
assert_eq!(error.class(), FailureClass::Settled);
assert!(!error.may_have_executed());
```

## seaorm-tenant-write-builders

引入提交：`dbe40b11`（2026-10-20）、`420f5216`（2026-10-21）、`d994871e`（2026-10-21）、`3f5e61c1`（2026-10-21）

`#[tenant]` 实体的 `Entity::insert(&ctx, model)?`、`insert_many(&ctx, models)?` 与 `update_many(&ctx, ..)?` 原来返回 SeaORM 的 `Insert`、`InsertMany` 与 `UpdateMany`，返回之后还能追加 `on_conflict`、`col_expr` 与 `set`：主键全局唯一时，一个租户提交别的租户的主键做 upsert，DO UPDATE 会改写别的租户的行；返回后再给租户列赋值，会把当前租户的整批行移到别的租户。现在三者返回只有执行方法的包装类型，upsert 走带租户条件的 `on_conflict_update`。

| 改动 | 迁移 |
|---|---|
| `Entity::insert` 返回 `tenant::TenantInsert<ActiveModel>`，`insert_many` 返回 `TenantInsertMany<ActiveModel>`，`update_many` 与 `tenant::update_many_in` 返回 `TenantUpdateMany<Entity>`；只有 `exec`、`exec_without_returning`、`exec_with_returning`（批量更新是 `exec` 与 `exec_with_returning`），没有 `QueryTrait` | 赋值与条件写进 `update_many` 的闭包；需要 `build(..)` 看 SQL 或 `exec_with_returning_keys` 时改用 trait 路径并自己加 `tenant_condition` |
| 这些执行方法的错误类型由 `DbErr` 改为 `AppErr`，连接参数由 `ConnectionTrait` 泛型改为 `&impl AsConnection` | handler 里的 `?` 不变；匹配 `DbErr` 变体的代码改为看 `AppErr` 的状态与 code；`ctx.db()?` 返回的 `Arc` 直接写 `&db`，原来写的 `&*db` 仍可用；把连接写成 `C: ConnectionTrait` 泛型再传进来的代码改为 `C: AsConnection` |
| 批量的 `exec_with_returning`（`TenantInsertMany` 与 `TenantUpdateMany`）在没有 RETURNING 的 MySQL 与 TiDB 上回 500（`Settled`），不发出语句 | 那里改调 `exec`，再按条件用 `Entity::find(&ctx)?` 读回写入的行 |
| `.on_conflict(OnConflict::column(Column::Id).update_columns([Column::Title]).to_owned())` 改为 `.on_conflict_update([Column::Id], [Column::Title])?`：冲突行属于别的租户时不写入，PostgreSQL 与 SQLite 上 DO UPDATE 带租户条件，`exec_without_returning` 返回 0；更新列含租户列或两组列有一组为空时 500 | 改调新方法；MySQL 与 TiDB 的 ON DUPLICATE KEY UPDATE 带不了 WHERE，那里每个更新列按冲突行的租户取新值或原值，跳过的行也报 1 行，要知道是否写入时在事务里先 `Entity::find_by_id(&ctx, id)?.one(&txn).await?` 读出已有的行，再 `model.update(&ctx, &txn)` 或 `model.insert(&ctx, &txn)` |
| `.on_conflict_do_nothing()` 改为返回同一个包装类型，主键冲突时不写入，语句与 SeaORM 的相同；设置了冲突处理后，PostgreSQL 与 SQLite 上冲突跳过写入时 `exec` 与 `exec_with_returning` 是 409 `database_unique_violation`（`Settled`），`insert_many` 的两者在全部行被跳过时如此，跨租户的 `on_conflict_update` 冲突同样；MySQL 与 TiDB 上带冲突处理的 `exec_with_returning` 回 500（`Settled`），不发出语句，按主键回读分不清新写入的行与已有的行。各执行方法在各后端的结局见 [seaorm 的冲突结局](../plugins/seaorm/README.md#冲突结局) | 原来经 `TryInsert` 读 `TryInsertResult::Conflicted` 的代码，在 PostgreSQL 与 SQLite 上改为匹配 `exec` 的 409 `database_unique_violation`，或按 `exec_without_returning` 的行数判断；MySQL 与 TiDB 的连接开着 `CLIENT_FOUND_ROWS`，`exec` 与 `exec_without_returning` 在跳过时同样报 1 行（两种冲突处理都如此），那里先用 `Entity::find_by_id(&ctx, id)?.one(&*db).await?` 判断主键是否已存在，或不加冲突处理直接插入、匹配 409 |

```bash
rg -n '::(insert|insert_many|update_many)\(&|update_many_in\(' -g '*.rs'
```

搜索式列出的调用只需要看 `#[tenant]` 实体上的那些，后面接了 `on_conflict`、`col_expr`、`set`、`build` 或 `query()` 的要改。

改前：

```rust
order::Entity::insert(&ctx, draft)?
    .on_conflict(OnConflict::column(order::Column::Id).update_columns([order::Column::Title]).to_owned())
    .exec(&db)
    .await?;
```

改后：

```rust
order::Entity::insert(&ctx, draft)?
    .on_conflict_update([order::Column::Id], [order::Column::Title])?
    .exec_without_returning(&db)
    .await?;
```

## database-backend-unsupported

引入提交：`3f5e61c1`（2026-10-21）、`f4ef36e7`（2026-10-21）

SeaORM 的 `DbErr::BackendNotSupported` 经 `?` 转成的 `AppErr` 原来与未归类的库错误共用 500 `database_failed`，前者是 `Settled`、后者是 `Indeterminate`，只看 code 分不出能不能重发。现在前者的 code 改为 `database_backend_unsupported`，状态 500 与 `Settled` 分类不变，`database_failed` 只剩 `Indeterminate` 一种。分类口径见 [SPEC 3.2](SPEC.md#32-官方插件和请求-pipeline)。

| 改动 | 迁移 |
|---|---|
| SeaORM 与 seaorm plugin 返回的 `DbErr::BackendNotSupported`（例如 `dialect`、`audit::add_columns`、串行迁移与 `migrate fresh` 遇到 PostgreSQL、MySQL、SQLite 以外的 backend）转成的 `AppErr`，code 由 `database_failed` 改为 `database_backend_unsupported` | 按 code 判断这类错误的告警、重试规则与测试断言改匹配新码；匹配 `database_failed` 的规则不再需要另外排除它 |
| `#[tenant]` 实体在 MySQL 与 TiDB 上拒绝的 `exec_with_returning`（带冲突处理的 `TenantInsert`，以及 `TenantInsertMany`、`TenantUpdateMany`）原来是不带 code 的 500（`app_error`），现在是 `database_backend_unsupported`；打开 `mariadb-use-returning` 的 MySql 连接上只拒绝带冲突处理的 `TenantInsert` 与 `TenantInsertMany` 的 `exec_with_returning`，不发出语句 | 匹配 `app_error` 的断言与告警改匹配新码；MariaDB 上用过带冲突处理的 `TenantInsert::exec_with_returning` 的调用改为不加冲突处理直接执行并匹配 409，或在事务里先 `find_by_id(..).one(&txn)` 再 `update` 或 `insert`，用过带冲突处理的 `TenantInsertMany::exec_with_returning` 的改为 `exec` 后用 `Entity::find(&ctx)?` 按条件读回，见 [seaorm 的冲突结局](../plugins/seaorm/README.md#冲突结局) |

```bash
rg -n 'database_failed' -g '*.rs' -g '*.yaml' -g '*.toml'
```

## signed-url-repeated-parameters

引入提交：`b0d537f1`（2026-10-21）

签名 URL 原来把解码后的 query 按（参数名, 值）整体排序再算 MAC，同名参数调换顺序后签名仍有效：签发 `/download?file=a&file=b` 的链接，持有者改成 `?file=b&file=a` 照样验过，读第一个值的 handler 拿到的是另一个文件。现在只按参数名做稳定排序，同名参数保留原地址里的相对顺序；不同名参数换序与代理重排照常验过。规则见 [crypto README 的格式](../crates/core/src/crypto/README.md#格式)。

| 改动 | 迁移 |
|---|---|
| 带同名参数、且这些值在原地址里不是按字节升序排列的签名链接，升级后返回 403 `signature_invalid` | 不带同名参数的链接不受影响；仍要用的旧链接（邮件里的退订、邀请）升级后用 `sign_url` 重新签发 |
| 调换同名参数顺序后签名失效 | 断言换序仍验过的测试只调换不同名参数 |

```bash
rg -n 'sign_url\(|verify_url\(' -g '*.rs'
```

## fly-accounts-entry

引入提交：`665b3d73`（2026-10-21）、`5e80ac40`（2026-10-21）、`5e324177`（2026-10-21）、`e7bd1155`（2026-10-21）、`14621205`（2026-10-21）

`admin_for(actor)` 的 `actor` 只说取自 `Viewer`，`admin_for` 与 `ManagerGuard::with_actor` 收裸 `i64`，误传请求体里的 id 也能编译；`actor_of` 不看 token 的 abilities，收窄成 `orders:read` 的 token 也能代登录者加成员。HTTP handler 要自己把 `subject` 解析成账户 id，也没人核对它属于账户所属的 guard。自己组合守卫要传 `&Operators`，`FlyAccounts` 却不公开登记的那一份，应用只能再存一份副本。守卫上的 `with_operators(&operators, tenant)` 与账户 plugin 上登记用的 `with_operators(operators)` 同名不同形，租户不符时原样返回，先前对运维租户挂上的运维范围留在守卫上。`admin_for` 越权的 403 沿用登录页的「sign in again」文案。自己构造账户 service 时 guard 要在 `FlyAccounts` 与 `SeaOrmAccountService` 上各写一次，漏写 service 一侧时跨 guard 的核对不生效；`with_guard` 在 `FlyAccounts` 上是用户体系，在 `FlyAdmin` 上却是保住管理员的守卫。`member_role` 与 `is_session_valid` 返回 `AccountError`，HTTP handler 里不能与 `FlyAdmin` 一样直接 `?`；`account_id` 把 `007` 与 `+7` 也解析成账户 7。

现在 handler 写 `accounts.admin_for(accounts.actor_of(&viewer).await?)?`，`viewer` 是 Livecell 动作的 viewer 或 HTTP handler 参数 `RequestViewer`，`actor_of` 返回 `FlyActor`，`admin_for` 与 `ManagerGuard::with_actor` 都收它，abilities 不含 `*` 的 token 是 403；守卫上的 setter 叫 `with_operators_in`，运维范围用 `FlyAccounts::operators()` 读。guard 只在 `FlyAccounts::with_guard` 写一次，start 时交给 service；`FlyAdmin` 换守卫叫 `with_manager_guard`；由 viewer 取值的两个方法都带 `_of`（`actor_of`、`member_role_of`）；`FlyAccounts` 在 handler 里调用的方法（`admin`、`admin_for`、`actor_of`、`manager_guard`、`member_role_of`、`is_session_valid`）都返回 `AppErr`，构造器 `new` 与 `with_guard` 不在其内。规则见 [FLY 的参考实现](FLY.md#参考实现-seaormaccountservice)。

| 改动 | 迁移 |
|---|---|
| 新增 `FlyAccounts::actor_of`，签名是 `async fn actor_of(&viewer) -> Result<FlyActor, AppErr>`：匿名 401 `unauthorized`，viewer 不属于账户所属 guard 或 subject 不是账户 id 时 403 `fly_account_denied`；`admin_for` 改收 `FlyActor`（`actor.id()` 读出账户 id）。本节早先的 `actor_of` 不是 async、返回 `i64` | handler 里手写的 `subject().parse::<i64>()` 改为 `accounts.actor_of(&viewer).await?`，HTTP handler 加参数 `RequestViewer`；按早先签名写的 `actor_of(&viewer)?` 改写 `actor_of(&viewer).await?`；测试里直接传账户 id 给 `admin_for` 的改为先经 `actor_of` 取得，或写 `FlyActor::trusted_unchecked(id)` |
| `ManagerGuard::with_actor` 改为 `with_actor(actor: FlyActor, roles)`；`FlyActor` 定义在 `kxed_livecell_fly::account`，`kxed::plugins::livecell::FlyActor` 仍可用，新增给 id 来自服务端数据的运维命令、Seeder 与测试的构造器，现名 `FlyActor::trusted_unchecked(id)`，见 [fly-actor-trusted-unchecked](#fly-actor-trusted-unchecked) | `with_actor(actor.id(), roles)` 改写 `with_actor(actor, roles)`；手里只有账户 id 且已核对过 guard 时写 `with_actor(FlyActor::trusted_unchecked(id), roles)` |
| 新增 `FlyAccounts::operators() -> Option<&Operators>`，读回 `with_operators` 登记的那一份 | 删掉应用为组合守卫另存的 `Operators` 副本 |
| `ManagerGuard::with_operators(&operators, tenant)` 改名 `with_operators_in(accounts.operators(), tenant)`，第一个参数是 `Option<&Operators>`；为 `None` 或 `tenant` 不是 `operators.tenant` 时去掉先前挂上的运维范围，不再原样返回 | 改调新名字，传 `FlyAccounts::operators()` 的返回值，按 `Some` 与 `None` 分开写的 `match` 删掉；账户 plugin 与 `FlyAccounts` 上登记用的 `with_operators(operators)` 不变 |
| 经 `admin_for(actor)` 取得的 `FlyAdmin` 改角色与移出时，运维范围只取 `with_operators` 登记的那一份：`with_manager_guard` 换上的守卫自己挂的运维范围不再算数，没有登记时谁都不是运维 | 要让运维在成员写入里不受上限，在账户 plugin 或 `FlyAccounts` 上 `with_operators` 登记 |
| 新增 `kxed_livecell_fly::account::account_id(subject)`：认证 subject 对应的账户 id，参考实现与 `actor_of` 用同一条解析，只认规范十进制写法，`007`、`+7` 与 `-0` 返回 `None`；只解析，不核对 guard | 自己实现 `AccountService` 时用它解析 subject，并先核对 viewer 的 guard；签发 subject 时写规范十进制 |
| `FlyAccounts::member_role(&viewer)` 改名 `member_role_of(&viewer)`，与 `actor_of` 一样只认账户所属 guard 的 viewer，别的 guard 下 subject 是同一个数字时返回 `None` | 改调新名字；测试或业务代码里手工构造的 `Viewer` 补 `.with_guard(..)`；账户 plugin 不启动的单元测试里 guard 解析不出来，`member_role_of` 返回 503，给 `FlyAccounts` 也写 `with_guard`；按 subject 自己解析账户 id 的业务代码改为先取 `member_role_of` 或 `actor_of` |
| `AccountService` 新增 `set_guard(&self, guard: &str) -> bool`（缺省返回 `true`）：`FlyAccounts` 在 start 时把账户所属的 guard 交给 service，service 已绑定别的 guard 时 start 报配置错误；`SeaOrmAccountService` 据此对别的 guard 的 viewer 返回 `AccountError::Denied`，它的 `with_guard` 删除 | 自己构造 `SeaOrmAccountService` 的代码删掉 service 上的 `.with_guard(..)`，guard 只写在 `FlyAccounts::with_guard`；不经 start 的单元测试要 service 核对 guard 时直接调 `set_guard`；一个 service 交给两个 guard 不同的 `FlyAccounts` 时各构造一个 |
| `FlyAdmin::with_guard(ManagerGuard)` 改名 `with_manager_guard`，与选用户体系的 `FlyAccounts::with_guard` 分开；`AccountAdmin` 与 `AccountAdminRef` 的 `update_member`、`remove_member` 收 `ManagerGuard` 的参数改叫 `manager_guard` | `admin.with_guard(ManagerGuard::..)` 改写 `admin.with_manager_guard(ManagerGuard::..)`；参数改名不影响调用 |
| `FlyAccounts::member_role_of` 与 `is_session_valid` 的错误类型由 `AccountError` 改为 `AppErr`，与 `FlyAdmin` 同一张转换表 | HTTP handler 里删掉自己写的映射，直接 `?`；Store 里原来直接 `?` 转成 `ResourceError` 的改写 `.map_err(into_resource_error)?` |
| `FlyAdmin` 与 `fly` 命令的 403 `fly_account_denied` 文案改为说明调用者无权做这项改动、什么都没改；code 与状态码不变，`FlyTwoFactor::login` 的 403 保留登录页文案 | 按文案匹配的脚本改认 code |
| `kxed_livecell_fly::account::MemberFacts` 改名 `ManagerFacts`，字段不变：它是 `ManagerGuard::check` 的输入，与 Fabric 放置用的同名类型分开 | 改用新名字 |
| `FlyAccountPlugin` 的 start 把 `set_guard` 移到最后一步，start 中途失败不再留下绑定；`AccountService` 新增缺省方法 `clear_guard(&self, guard: &str)`，start 成功后的停机与回滚经它撤回绑定；新增 `kxed_livecell_fly::account::GuardBinding`（`set`、`clear`、`guard`、`accepts`），`SeaOrmAccountService` 用它保存 guard | 自己实现 `AccountService` 时用 `OnceLock` 写的只绑一次换成 `GuardBinding` 字段，`set_guard` 写 `self.guard.set(guard)`，`clear_guard` 写 `self.guard.clear(guard)` |
| `actor_of` 与 `member_role_of` 按 viewer 的认证记录核对 token 范围：abilities 不含 `*` 的 token 在 `actor_of` 是 403 `fly_account_denied`，`member_role_of` 返回 `None`；认证记录已失效时两者是 401 | 要让 API token 代登录者写入或按成员角色判定，签发时保留缺省 abilities `["*"]`；只读集成用的收窄 token 改走自己按 abilities 判定的接口 |

```bash
rg -n 'with_operators\(&|subject\(\)\.and_then|parse::<i64>\(\)|member_role\(|with_guard\(ManagerGuard|admin\.with_guard\(|SeaOrmAccountService::new|actor_of\(|admin_for\(|with_actor\(' -g '*.rs'
```

改前：

```rust
let actor = viewer.subject().and_then(|subject| subject.parse::<i64>().ok()).ok_or_else(AppErr::unauthorized)?;
let admin = ctx.fly_accounts()?.admin_for(actor)?;
let guard = accounts.manager_guard()?.with_actor(actor, Roles::ROLES).with_operators(&operators, tenant);
admin.with_guard(ManagerGuard::ALLOW_NONE).remove_member(user, "acme").await?;
let role = accounts.member_role(&viewer).await.map_err(|_| AppErr::forbidden())?;
let service = SeaOrmAccountService::new(db, key, "kxed").await?.with_guard("admin");
let accounts = FlyAccounts::new("/account", "/admin", service)?.with_guard("admin")?;
```

改后：

```rust
let accounts = ctx.fly_accounts()?;
let actor = accounts.actor_of(&viewer).await?;
let admin = accounts.admin_for(actor)?;
let guard = accounts.manager_guard()?.with_actor(actor, Roles::ROLES);
let guard = guard.with_operators_in(accounts.operators(), tenant);
admin.with_manager_guard(ManagerGuard::ALLOW_NONE).remove_member(user, "acme").await?;
let role = accounts.member_role_of(&viewer).await?;
let service = SeaOrmAccountService::new(db, key, "kxed").await?;
let accounts = FlyAccounts::new("/account", "/admin", service)?.with_guard("admin")?;
```

## miss-metric-names

引入提交：`1bae2720`（2026-10-21）、`e0f43e89`（2026-10-21）

三个计数器的结局词不合 [NAMING 第 7 节](NAMING.md#7-指标告警日志与-span) 的写法：两个 i18n 缺 key 计数以分词 `missing` 收尾，Presence 漏投计数用过去分词 `missed` 修饰主语。现在结局词统一写名词 `miss`，标签与取值不变，`docs-check` 拒绝 `_total` 前以 `ing` 收尾的结局词。给两个 i18n 计数器供值的 `Catalog` 方法随之改名，同一个计数只有一种写法。

| 改动 | 迁移 |
|---|---|
| 原名 kxed_i18n_missing_total 改名 `kxed_i18n_miss_total{locale}` | 告警规则、看板与查询改用新名字 |
| 原名 kxed_livecell_i18n_missing_total 改名 `kxed_livecell_i18n_miss_total{locale}` | 同上 |
| 原名 kxed_presence_missed_delivery_total 改名 `kxed_presence_delivery_miss_total` | 同上 |
| 原名 Catalog::missing_total 改名 `Catalog::miss_total` | 调用处改用新名字，返回值不变 |

```bash
rg -n 'i18n_missing_total|presence_missed_delivery_total|missing_total\(' -g '*.yaml' -g '*.yml' -g '*.json' -g '*.rs' -g '*.md'
```

## sdui-navigation-closures

引入提交：`7924375d`（2026-10-21）

导航条目上的两个闭包变体不合 [NAMING 第 3 节](NAMING.md#3-方法与函数) 的后缀规则：有裸名 `active` 的自定义激活判定写成了全仓唯一的 `_when` 后缀，收异步授权回调的方法借用了表示「指向某个目标」与限时变体的 `_for`。现在激活判定按「有裸名 `x` 时闭包变体写 `x_with`」改名 `active_with`；授权回调没有同名裸操作，按「没有裸名时多收一个回调」改名 `authorize_with`，与条目上的 `public()` 和 `needs_authorization()` 同一个词。参数、求值时机与结果都不变。

| 改动 | 迁移 |
|---|---|
| `NavigationItem::active_when(predicate)` 改名 `NavigationItem::active_with(predicate)` | 改调用处的方法名 |
| `NavigationItem::visible_for(check)` 改名 `NavigationItem::authorize_with(check)` | 改调用处的方法名，闭包不变 |

```bash
rg -n '\.(active_when|visible_for)\(' -g '*.rs'
```

改前：

```rust
let item = NavigationItem::make("Reports", "/reports").active_when(|path| path.starts_with("/insights"));
let item = item.visible_for(|viewer| async move { allowed(&viewer).await });
```

改后：

```rust
let item = NavigationItem::make("Reports", "/reports").active_with(|path| path.starts_with("/insights"));
let item = item.authorize_with(|viewer| async move { allowed(&viewer).await });
```

## sdui-select-placeholder

引入提交：`a11dc5bf`（2026-10-21）

选择控件的空值占位统一读文案键 `sdui-select-placeholder`（「未选择」/ "Not selected"），`sdui-select` 只作 List 勾选框可访问名的前缀「选择」。原生单选 `Select` 没写 `placeholder` 时也取这条占位，渲染成值为空串的首个 `<option>`；以前不渲染这一项，浏览器会默认选中第一个选项。多选与可搜索 `Select` 不变。

| 改动 | 迁移 |
|---|---|
| 应用文案目录里覆盖 `sdui-select` 来改 TreeSelect、Cascader 占位的条目不再作用于占位，文字改出现在 List 勾选框的可访问名里 | 把这条改写成 `sdui-select-placeholder = ...` |
| 原生单选 `Select` 没写 `placeholder` 时多出一项空占位，未选值时提交空串 | 要默认选中某一项时写 `.value(..)`；占位要换文字时写 `.placeholder(..)` 或覆盖 `sdui-select-placeholder` |

```bash
rg -n 'sdui-select\s*=' -g '*.ftl'
rg -n 'Select::make\(' -g '*.rs'
```

## sdui-size-token-md

引入提交：`a11dc5bf`（2026-10-21）

分档 token 一律带 `-sm`、`-md`、`-lg` 后缀，Card 头部最小高与 Timeline 圆点边长的 md 档补上 `-md`，与 `--kxed-control-height-md`、`--kxed-ring-size-md` 同形。取值不变：卡片头部 48px，时间线圆点 20px。

| 改动 | 迁移 |
|---|---|
| 原名 `--kxed-card-header-height` 改名 `--kxed-card-header-height-md` | 主题与自定义 CSS 里的覆盖与 `var(..)` 引用改用新名字 |
| 原名 `--kxed-timeline-bullet-size` 改名 `--kxed-timeline-bullet-size-md` | 同上 |

```bash
rg -n -e '--kxed-(card-header-height|timeline-bullet-size)([^-]|$)' -g '*.css' -g '*.rs' -g '*.html'
```

## online-local-shared-names

引入提交：`a097d817`（2026-10-21）、`a7640a9f`（2026-10-21）、`4fba95b7`（2026-10-22）、`c9c3e03d`（2026-10-22）

几处名字不合 NAMING 的写法：[NAMING 第 4 节](NAMING.md#4-ctx-访问器与扩展-trait) 规定「只看本进程」的限定词写在末尾，与 `is_online_local`、`topic_connection_count_local` 同形，Presence 的本进程在线数与 `TopicMemberSource` 的方法把它放在了开头，`/stat` 节点快照的两个在线键也因此与 `total` 的键不同名；Resident 的归属查询写成副词 `_locally`，`code-shape` 现在拒绝以 `_locally` 结尾的函数名；`/stat` 的进程运行时长键以 `_s` 结尾，[NAMING 第 7 节](NAMING.md#7-指标告警日志与-span) 规定整数时长写 `_secs` 或 `_ms`；`kxed-fabric` 给 `ProcessCapabilities` 另起了一个没有作用域含义的别名，[NAMING 第 2 节](NAMING.md#2-公开类型与-trait) 规定一个类型只有一个公开名字；装 `Arc<dyn Trait>` 的 type-erased 包装按同一节写 `Shared<Trait>`，连接控制、频道规则与表格数据源的包装没有这样写。取值、语义与注入方式都不变。

| 改动 | 迁移 |
|---|---|
| 原名 PresenceRuntime::local_online_count 与 PresenceService::local_online_count 改名 `online_count_local()` | 改调用处的方法名 |
| 原名 ResidentRef::is_owned_locally 改名 `ResidentRef::is_owned_local()`，返回值不变 | 改调用处的方法名 |
| `/stat` 与 `stat --remote --json` 节点快照的 presence 段：原键 presence.local_online 改为 `presence.online_local`，原键 presence.cluster_online 改为 `presence.online_cluster`，与 `total.online_local`、`total.online_cluster` 同名 | 读这两个键的脚本与 jq 表达式改用新键；滚动升级期间新版命令读到旧版进程的快照会把该节点显示为错误行，全部进程升级后恢复 |
| `/stat` 与 `stat --remote --json` 节点快照的原键 process.uptime_s 改为 `process.uptime_secs`，`stat --remote` 的表格列同名改为 `uptime_secs`，取值仍是整数秒 | 读这个键或按列名取值的脚本改用新名；滚动升级期间的表现同上一行 |
| `kxed-fabric` 的别名 NodeCapabilities 删除 | 改用 `kxed_fabric::ProcessCapabilities`（`kxed-core` 同一类型的再导出）或 `kxed_core::ProcessCapabilities` |
| 原名 ConnectionControlHandle 改名 `SharedConnectionControl` | `AppState` 里取连接控制入口时写 `state.get::<SharedConnectionControl>()`，构造写 `SharedConnectionControl::new(control)` |
| 原名 ChannelGate 改名 `SharedChannelAuthorizer` | 自己往 `AppState` 注入或读取频道规则入口时写 `SharedChannelAuthorizer::new(authorizer)` 与 `state.get::<SharedChannelAuthorizer>()` |
| 宿主 SPI 方法原名 TopicMemberSource::local_topic_members 改名 `topic_members_local` | 自写宿主实现这个 trait 时改方法名 |
| SDUI 表格数据源包装原名 Records 改名 `SharedRecordSource`，`record_loader` 与 `ResourceContract::records` 返回它 | 改 `use`、类型标注与 `SharedRecordSource::new(source)`；直接把数据源传给 `TableState::new` 的写法不变 |

```bash
rg -n '\b(local_online_count|local_online|cluster_online|is_owned_locally|uptime_s|NodeCapabilities|ConnectionControlHandle|ChannelGate|local_topic_members)\b|\bRecords::new\b|-> Records\b|sdui::Records\b|sdui::\{[^}]*\bRecords\b' -g '*.rs' -g '*.sh' -g '*.json' -g '*.yaml' -g '*.yml'
```

改前：

```bash
./app stat --remote --json | jq '.nodes[].stat.presence | [.local_online, .cluster_online]'
```

改后：

```bash
./app stat --remote --json | jq '.nodes[].stat.presence | [.online_local, .online_cluster]'
```

## counter-getter-names

引入提交：`e66fd513`（2026-10-21）、`220c7227`（2026-10-21）、`4fba95b7`（2026-10-22）、`8b9d4d5f`（2026-10-22）
读计数器的公开 getter 有三种写法：session 与 security 用复数名词（evictions、forwarded_header_ignores），auth 的满额计数用单数状态名词（login_limit_saturation），Fabric 保留 `_total`，按指标名推不出方法名。现在按 [NAMING 第 7 节](NAMING.md#7-指标告警日志与-span) 与快照字段同形：取指标名去掉 `kxed_<域>_` 后的词，保留 `_total`，按标签读单项时参数名与标签名相同；`code-shape` 拒绝 `impl <X>Metrics` 块里返回 `u64` 却不以 `_total` 结尾的 `pub fn`，任一固有 impl 里返回 `u64` 或 `usize`、只读同文件中仅经 `fetch_add` 累加的原子，或整个方法体只是调用另一个 `_total` getter 的 `pub fn` 同样要以 `_total` 结尾。日志丢行计数的指标已是 `kxed_log_line_drop_total`，读同一个值的 getter、`/stat` 键与告警仍用旧指标的词序，一并改名。除 `line_drop_total()` 由 `usize` 改为返回 `u64` 外，返回值、计数口径与指标名都不变。

按标签读单项的 getter 原先有枚举、`&str` 与 `impl AsRef<str>` 三种参数，标签值写错时编译通过、静默读到 0。现在取值由 kxed 定死的标签收公开枚举，应用命名的 guard 收 `&str`；`code-shape` 拒绝 `_total` getter 收 `impl AsRef<str>`、`impl Into<String>`，以及 `operation`、`source`、`reason`、`outcome` 参数收 `&str` 或 `String`。

| 改动 | 迁移 |
|---|---|
| `SessionMetrics` 的 evictions、anonymous_evictions、record_write_rejects、record_load_rejects、sweep_failures 改名 `evict_total()`、`anonymous_evict_total()`、`record_write_reject_total()`、`record_load_reject_total()`、`SessionMetrics::sweep_failure_total()`；backend_errors(op) 改名 `backend_error_total(operation)` | 改调用处的方法名 |
| `MemorySessionStore` 的 evictions、anonymous_evictions 改名 `evict_total()`、`anonymous_evict_total()` | 同上 |
| `AuthMetrics` 的 count(guard, outcome) 改名 `decisions_total(guard, outcome)`，store_timeouts(guard, path) 改名 `store_timeout_total(guard, source)`；关联函数 login_limit_saturation、two_factor_limit_saturation、renew_failures、store_pool_exhaustion 改名 `login_limit_saturation_total()`、`two_factor_limit_saturation_total()`、`renew_failure_total()`、`store_pool_exhaustion_total()` | 同上 |
| `AuthorizationMetrics` 的 count(guard, outcome) 改名 `decisions_total(guard, outcome)` | 同上 |
| `SecurityMetrics` 的 rejects(reason) 改名 `reject_total(reason)`，forwarded_header_ignores 改名 `forwarded_header_ignore_total()` | 同上 |
| `ConnMap` 的 wire_drops 改名 `wire_drop_total()` | 同上 |
| `UnavailableCause` 的 count(self) 改名 `unavailable_total()` | 同上 |
| Fabric `PresenceTable` 的 admission_rejects 改名 `admission_reject_total()` | 同上 |
| `kxed::logging` 的 LogGuard::dropped_lines 与 LogDropCounter::dropped_lines 改名 `LogGuard::line_drop_total()` 与 `LogDropCounter::line_drop_total()`，返回 `u64` | 改调用处的方法名，原先按 `usize` 接收的改成 `u64` |
| `/stat` 与 `stat --remote --json` 节点快照的 log 段：原键 log.dropped_lines 改为 `log.line_drop_total`，取值不变，应用自装 subscriber 时仍为 `null` | 读这个键的脚本与 jq 表达式改用新键；滚动升级期间新版命令读到旧版进程的快照会把该节点显示为错误行，全部进程升级后恢复 |
| `deploy/observability/prometheus-service.yaml` 的告警原名 KxedLogLinesDropped 改名 `KxedLogLineDropped`，表达式不变 | 按告警名路由、静默或抑制的 Alertmanager 配置改用新名 |
| `SessionMetrics::backend_error_total` 的参数由 `&str` 改为新增的公开枚举 `SessionBackendOperation`（`Create`、`Save`、`Load`、`Delete`，`as_str()` 给出标签值） | `backend_error_total("load")` 改写 `backend_error_total(SessionBackendOperation::Load)` |
| `AuthMetrics::store_timeout_total` 改为 `(guard: &str, source: AuthStoreOrigin)`，新增的公开枚举 `AuthStoreOrigin` 有 `Request`、`Background` 两个取值；`AuthMetrics::decisions_total` 的 guard 由 `impl AsRef<str>` 改为 `&str` | `store_timeout_total("user", "request")` 改写 `store_timeout_total("user", AuthStoreOrigin::Request)`；传 `&GuardName` 或 `String` 的写 `guard.as_str()` |

```bash
rg -n '\b(evictions|anonymous_evictions|record_write_rejects|record_load_rejects|sweep_failures|backend_errors|store_timeouts|login_limit_saturation|two_factor_limit_saturation|renew_failures|store_pool_exhaustion|forwarded_header_ignores|wire_drops|admission_rejects|dropped_lines)\(|\.(count|rejects)\(|UnavailableCause::\w+\.count\(' -g '*.rs'
rg -n 'dropped_lines|KxedLogLinesDropped' -g '*.sh' -g '*.json' -g '*.yaml' -g '*.yml'
rg -n 'backend_error_total\("|store_timeout_total\(|decisions_total\(' -g '*.rs'
```

`\.(count|rejects)\(` 按方法名搜，不看接收者变量名，会命中无关的同名方法（迭代器、`HashMap` 等），以改名后的编译错误为准。

## fly-manager-actor

引入提交：`e66fd513`（2026-10-21）、`cca3c79a`（2026-10-22）、`3706f8ed`（2026-10-22）
成员守卫上同一个词 `actor` 有三种含义：`with_actor` 收 `FlyActor`，`ManagerGuard::actor()` 返回账户 id，`ManagerFacts` 的 actor 字段装的却是调用者在租户里的角色，同一个值在 `check_grant` 上又叫 `actor_role`。现在 getter 与 setter 同一个类型，角色一律叫 `actor_role`。`GuardBinding` 全部撤回后原样放行任何 guard 的 viewer，停机或回滚之后仍被别处持有的 service 会把另一套用户体系里同号的账户当成自己的；现在撤回后 fail-closed，并新增 `account_id_of(&viewer)` 把 guard 核对与 subject 解析合成一步。撤回后的拒绝起初也是 `Denied`（403），把 service 已停用说成调用者无权，现在改为 `Unavailable`（503）。

| 改动 | 迁移 |
|---|---|
| `ManagerGuard::actor()` 由 `Option<i64>` 改为返回 `Option<FlyActor>`，与 `with_actor` 收到的同一个值 | 自己实现 `AccountAdmin` 时锁行处写 `manager_guard.actor().map(FlyActor::id)` |
| `ManagerFacts` 的字段 actor 改名 `actor_role`，类型不变 | 构造 `ManagerFacts` 处改字段名 |
| `GuardBinding` 绑定后全部撤回时 `accepts` 返回 `false`；从未绑定时仍不区分 guard。新增 `GuardBinding::account_id_of(&viewer) -> Result<i64, AccountError>`：先核对 guard 再解析 subject，不通过是 `Denied` | 自写 service 里先 `accepts` 再 `account_id(subject)` 的私有函数改为 `self.guard.account_id_of(viewer)`；停机或回滚之后还要直接用 service 按 viewer 读写的代码改为重新 start，或换一个未绑定的 service |
| 全部撤回后 `GuardBinding::account_id_of` 返回 `AccountError::Unavailable`，经 `FlyAdmin` 与 `FlyAccounts` 是 503 `fly_account_unavailable`；绑定着别的 guard 时仍是 `Denied` | 按 `Denied` 判断「service 已停止」的代码改判 `Unavailable` |
| 原名 GuardBinding::accepts 删除：只核对 guard 的入口让调用方各自解析 subject，`account_id_of` 是按 viewer 取账户 id 的唯一入口；`account_id(subject)` 的文档首句指向 `account_id_of` 与 `FlyAccounts::actor_of` | 自写 service 改为 `self.guard.account_id_of(viewer)?`；handler 与业务 service 里 `viewer.subject().and_then(account_id)` 改为 `accounts.actor_of(&viewer).await?.id()` |
| 不经 `actor_of` 校验的构造器写明这一点，现名 `FlyActor::trusted_unchecked(id)`，见 [fly-actor-trusted-unchecked](#fly-actor-trusted-unchecked) | 按 `trusted_unchecked` 搜出每一处，确认 id 来自服务端数据，请求里的 id 改走 `actor_of(&viewer)` |

```bash
rg -n 'ManagerFacts|manager_guard\.actor\(\)|GuardBinding|guard\.accepts\(|FlyActor::trusted' -g '*.rs'
```

`manager_guard\.actor\(\)` 与 `guard\.accepts\(` 按接收者变量名搜，也会命中改后的写法，Task 上下文等无关的同名 `actor()` 不在其内；以改名后的编译错误为准。

改前：

```rust
let ids = [Some(user), manager_guard.actor()].into_iter().flatten();
let facts = ManagerFacts { target, other_manager, actor: manager_guard.actor().and_then(role_of) };
```

改后：

```rust
let actor = manager_guard.actor().map(FlyActor::id);
let ids = [Some(user), actor].into_iter().flatten();
let facts = ManagerFacts { target, other_manager, actor_role: actor.and_then(role_of) };
```

## cache-memory-usage

引入提交：`e66fd513`（2026-10-21）

`Cache` 读进程内用量的方法把后端写成了前置的 `local`：配置值是 `cache.backend = "memory"`，[NAMING 第 2 节](NAMING.md#2-公开类型与-trait) 规定后端用配置值的叫法，[NAMING 第 4 节](NAMING.md#4-ctx-访问器与扩展-trait) 的 `_local` 后置只表示「只看本进程」，这个方法回答的却是「memory 后端此刻装了多少」，Redis 后端返回 `None`。现在改名 `memory_usage()`，返回值与维护时机不变。

| 改动 | 迁移 |
|---|---|
| 原名 Cache::local_usage 改名 `Cache::memory_usage()` | 改调用处的方法名 |

```bash
rg -n '\blocal_usage\(' -g '*.rs'
```

## topic-connection-count

引入提交：`0ee8ff39`（2026-10-22）

`AppCtxPresence` 的本进程 topic 计数数的是连接，同一 uid 开两个标签页计 2，名字里却写 `member`，与返回去重 uid 列表的 `topic_members` 用同一个词，读起来像在线人数。[NAMING 第 4 节](NAMING.md#4-ctx-访问器与扩展-trait) 规定计数方法名里的名词写被计的对象，现在改名 `topic_connection_count_local`，返回值与计数口径不变。

| 改动 | 迁移 |
|---|---|
| `AppCtxPresence::topic_member_count_local(topic)` 改名 `topic_connection_count_local(topic)` | `topic_member_count_local` 改为 `topic_connection_count_local`；拿它当人数显示的地方改用 `topic_members(topic, limit).await` 的 `uids.len()` |

```bash
rg -n '\btopic_member_count_local\b' -g '*.rs'
```

改前：

```rust
let connections = ctx.topic_member_count_local(&topic);
```

改后：

```rust
let connections = ctx.topic_connection_count_local(&topic);
```

## stat-total-keys

引入提交：`890ad139`（2026-10-22）

`stat --remote` 的汇总列与 `--json` 的 `total` 键用了缩写（`conn_in_flight`、`residents`、`mailbox`、`task_queue`、`fabric_live`），与节点快照里同一个值的字段不同词，`total.nodes` 又与顶层的 `nodes` 数组同名。现在按 [NAMING 第 7 节](NAMING.md#7-指标告警日志与-span) 取「快照段名加字段名」，节点数写 `node_count`；取值、求和与集群视图的去重规则不变。

| 改动 | 迁移 |
|---|---|
| 表格列与 `total` 键 conn_in_flight 改为 `connections_in_flight`（`connections.in_flight`），residents 改为 `resident_instances`，mailbox 改为 `resident_mailbox_depth`，task_queue 改为 `task_queue_depth`，fabric_live 改为 `fabric_live_nodes` | 按列名或 `total` 键取值的脚本与 jq 表达式改用新名 |
| `total.nodes` 改为 `total.node_count`，顶层 `nodes` 数组不变 | 同上 |

```bash
rg -n 'total\.(nodes|residents|mailbox|task_queue|conn_in_flight|fabric_live)\b|"(conn_in_flight|residents|mailbox|task_queue|fabric_live)"' -g '*.sh' -g '*.json' -g '*.yaml' -g '*.yml' -g '*.rs'
```

改前：

```bash
./app stat --remote --json | jq '.total.residents, .total.nodes'
```

改后：

```bash
./app stat --remote --json | jq '.total.resident_instances, .total.node_count'
```

## fluent-number-grouping

引入提交：`2ebd9245`（2026-10-22）

Fluent 目录原来按 Rust 的默认写法输出数字：`{ $count }` 收到 `MessageArg::Number(12345.0)` 写成 `12345`，`NUMBER` 只认 `minimumFractionDigits` 与 `type: "ordinal"`，`DATETIME` 没有注册。现在数字由 ICU4X 按文案所属的语言输出，与 Fluent 规范和浏览器 `Intl.NumberFormat` 一致；`NUMBER` 的分组、`maximumFractionDigits` 与 `style: "currency"` 生效，`DATETIME` 可用，规则见 [kxed-i18n 的数字、金额与日期](../plugins/i18n/catalog/README.md#数字金额与日期)。

| 改动 | 迁移 |
|---|---|
| 数字参数按语言分组：整数部分达到四位就分组，en 与 zh-CN 把 `1234.5` 写成 `1,234.5`、`12345` 写成 `12,345`，de 写 `12.345`；三位以内的整数与小数位不变。框架内置的校验文案（`validation-*`、`sdui-rule-*`）里的边界与数量写 `useGrouping: "false"`，端口上限仍显示 `65535` | 年份、编号这类不该分组的值按 `MessageArg::Text` 传，或在 FTL 里写 `NUMBER($year, useGrouping: "false")`；断言了四位以上数字文案的测试改成分组后的写法 |
| FTL 里写的 `DATETIME(..)` 原来只得到占位并计入格式化出错，现在按语言输出日期 | 参数传 RFC 3339 或 ISO 8601 文本；原来为绕开占位而在应用里预先格式化日期的，可以改为传原始时刻 |

```bash
rg -n 'MessageArg::(Number|from)\(' -g '*.rs'
rg -n 'DATETIME\(|NUMBER\(' -g '*.ftl'
```

## fly-two-factor-shared-count

引入提交：`69582ae7`（2026-10-22）

Fly 账户的第二步原来有两份失败计数：网页挑战页计在 Fly 账户行上，`FlyTwoFactor::verify` 经 auth 的 `PendingLogin::verify` 按 `TWO_FACTOR_QUOTA` 计在 `RateLimiter` 里，两个入口交替提交时同一账户每 300 秒能猜 10 次。现在 `FlyTwoFactor::verify` 与网页挑战页调同一个 `AccountService::challenge`，两个入口合计每账户 300 秒 5 次，任一入口验过即清零。只给这条旁路用的公开项一并删除。

| 改动 | 迁移 |
|---|---|
| `FlyTwoFactor` 不再实现 `TwoFactorAccounts`，不能再交给 `PendingLogin::verify` | 第二步只写 `ctx.fly_two_factor()?.verify(challenge, code).await?` |
| `SeaOrmAccountService` 的 `security_stamp`、`enrolled_totp`、`advance_totp_step`、`consume_recovery_code` 与类型 `EnrolledTotp` 删除 | 改用 `FlyTwoFactor::verify(challenge, code)`；自己核对 TOTP 的代码改调 `AccountService::challenge(&principal, code)` |
| `FlyTwoFactor::verify` 对签发之后关闭了 TOTP 的账户返回 401 `invalid_login_challenge`，原来是 `invalid_two_factor`；满额的 429 计入 `kxed_fly_login_limit_saturation_total{limit="two_factor"}`，不再计入 `kxed_auth_login_limit_saturation_total` | 客户端收到 `invalid_login_challenge` 时回到密码那一步；告警按 Fly 的计数 |
| 新增 `PendingLogin::security_stamp()`，读 challenge 里签过的安全戳 | 账户 service 自己核对戳与失败计数时用它重建 principal |

```bash
rg -n 'TwoFactorAccounts|enrolled_totp|advance_totp_step|EnrolledTotp|consume_recovery_code|security_stamp\(' -g '*.rs'
```

## fly-actor-trusted-unchecked

引入提交：`4eed1b86`（2026-10-22）

`FlyActor` 的另一个构造器不做任何校验，名字却与先做格式校验的 `TenantId::trusted` 同形，handler 把请求里的 id 交给它就能以任意管理员的身份写入，审查时读不出风险。现在改名 `FlyActor::trusted_unchecked(id)`，签名不变；`code-shape` 拒绝名字含 `trusted`、没有 receiver、直接返回 `Self` 却不以 `_unchecked` 结尾的公开函数，规则见 [NAMING 第 3 节](NAMING.md#3-方法与函数)。

| 改动 | 迁移 |
|---|---|
| 原名 FlyActor::trusted 改名 `FlyActor::trusted_unchecked(id)`，只给运维命令、Seeder 与测试 | 改调用处的方法名；handler 里的调用改为 `accounts.actor_of(&viewer).await?` |

```bash
rg -n 'FlyActor::trusted\(' -g '*.rs'
```

改前：

```rust
let admin = accounts.admin_for(FlyActor::trusted(operator))?;
```

改后：

```rust
let admin = accounts.admin_for(FlyActor::trusted_unchecked(operator))?;
```

## fly-constructor-plugin-error

引入提交：`5f877258`（2026-10-22）

`FlyAccounts::new` 与 `FlyAccountPlugin::seaorm` 以 `String` 作错误位，返回 `PluginResult` 的装配代码不能直接 `?`，要先 `map_err`。现在两者在 base 或 home 不合规则时返回 `PluginError::Config`，文案不变；`FlyAccountPlugin::database` 收已构造的句柄，跟随 `FlyAccounts::new`。

| 改动 | 迁移 |
|---|---|
| `FlyAccounts::new(base, home, service)` 与 `FlyAccountPlugin::seaorm(base, home)` 的错误位由 `String` 改为 `PluginError`（`Config` 变体） | 删掉 `.map_err(PluginError::config)` 这类转换直接 `?`；按 `String` 读文案的代码改为 `error.to_string()` |

```bash
rg -n 'FlyAccounts::new|FlyAccountPlugin::seaorm' -g '*.rs'
```

改前：

```rust
let accounts = FlyAccounts::new("/account", "/admin", service).map_err(PluginError::config)?;
```

改后：

```rust
let accounts = FlyAccounts::new("/account", "/admin", service)?;
```

## duration-suffixes

引入提交：`21e6c193`（2026-10-22）

整数时长与 Unix 时刻的字段和函数名有 `_ms`、`_millis`、`_secs`、`_seconds` 四种后缀，同一个量在 Task 存储、auth 与日志里写法不同。现在按 [NAMING 第 7 节](NAMING.md#7-指标告警日志与-span) 只用 `_ms` 与 `_secs`，Unix 毫秒时刻写 `<名>_unix_ms`；Prometheus 指标名、随指标的快照字段与 `*_nanos_total` 不变。取值与单位都不变，Task 存储与 auth 的 SQL 列和存储格式随字段改名。

| 改动 | 迁移 |
|---|---|
| `kxed::task::storage` 的换算函数 lease_millis、retention_millis、expiry_millis 改名 `lease_ms`、`retention_ms`、`expiry_ms`，`TaskRate::window_millis` 改名 `window_ms` | 自定义 `TaskStore` 改调用处的函数名 |
| Task 存储类型的 Unix 毫秒字段 `*_unix_millis` 改为 `*_unix_ms`：`TaskAdmission` 与 `TaskCheckpoint` 的 `due_unix_ms`，`CronAdmission` 的 `first_due_unix_ms`，`StoredCronSchedule` 的 `next_due_unix_ms`，`CronDue` 的 `now_unix_ms`，`CronAdvance` 的 `scheduled_unix_ms` 与 `next_due_unix_ms`，`ControlRow` 的 `until_unix_ms`，`DeadLetterPosition` 与 `StoredDeadLetter` 的 `dead_unix_ms`，`Inspection::Expired` 的 `expired_at_unix_ms`，`CronStore::clock_unix_ms()`，`CronOccurrenceId::scheduled_unix_ms()`，`RemoteExecuteRequest` 的 `context_deadline_unix_ms` 与 `attempt_deadline_unix_ms` | 自定义 `TaskStore` 与 `TaskRouteAdapter` 的实现改字段名与方法名 |
| SQL 列 `kxed_task_records.due_unix_millis`、`dead_unix_millis` 与 `kxed_task_control.until_unix_millis` 改名 `due_unix_ms`、`dead_unix_ms`、`until_unix_ms`；启动迁移不改已有列名；新版本在没改名的表上启动时返回 `SchemaMismatch`，error 日志点名表与旧列，不执行 DDL | 顺序是先停掉全部旧进程，再执行下面第一段 `ALTER TABLE`，最后启动新版本，索引随列改名，不必重建；表上已同时有新旧两列时（早先的版本在没改名的表上另补过一列 `dead_unix_ms`），停掉全部进程，执行第二段补救 SQL |
| Redis/Valkey 控制行（队列暂停、并发覆盖、维护状态、互斥占用与限速）的字段 `until_unix_millis` 改为 `until_unix_ms` | 升级前停掉全部进程，换一个新的 `tasks.storage.namespace` 启动；只想保留 Task 记录时，删除旧 namespace 的控制键后重新设置暂停与维护状态 |
| auth 的 `LoginOptions` 字段 lifetime_seconds、idle_seconds 改名 `lifetime_secs`、`idle_secs`，`AuthSessionInfo::idle_secs` 与 `AuthAudit::retention_secs` 同样改名；`AuthSessionInfo` 的 JSON 键随之改为 `idle_secs` | 改字段名；读会话列表 JSON 的客户端改用新键 |
| `kxed_auth_records` 的列 `idle_seconds` 改为 `idle_secs`，记录正文 JSON 里的键同样改名，旧记录读出时按存储损坏处理 | 升级前停掉全部进程，删除 `kxed_auth_records` 表，启动时按新列重建；全部登录会话失效，用户重新登录。auth 的启动迁移只建不存在的表，不在旧表上加列：新版本在旧表上启动时迁移失败，启动信息点名 `kxed_auth_records`、缺的 `idle_secs` 和旧列 `idle_seconds`，处理同样是停掉全部进程、删表再启动 |
| `CronOccurrenceId` 在 CBOR 等带字段名的格式里的字段 `scheduled_unix_millis` 改为 `scheduled_unix_ms`；JSON 文本形式与 postcard 字节不变 | 业务载荷里带 `CronOccurrenceId` 的待执行 Task 在升级前执行完 |

停掉全部旧进程之后、启动新版本之前执行，PostgreSQL、MySQL、TiDB 与 SQLite 写法相同：

```sql
ALTER TABLE kxed_task_records RENAME COLUMN due_unix_millis TO due_unix_ms;
ALTER TABLE kxed_task_records RENAME COLUMN dead_unix_millis TO dead_unix_ms;
ALTER TABLE kxed_task_control RENAME COLUMN until_unix_millis TO until_unix_ms;
DROP TABLE kxed_auth_records;
```

表里同时有 `dead_unix_millis` 与 `dead_unix_ms` 时（早先的版本已在没改名的表上启动过，新版本对这张表同样报 `SchemaMismatch`），停掉全部进程后执行下面一段：先删建在旧列上的死信索引（SQLite 拒绝删被索引引用的列，MySQL 删列后索引只剩其余列却保留原名，启动迁移按索引名判断已存在、不再重建），把死信时刻拷进新列，删掉旧列，再改其余两列，启动时新版本按 `dead_unix_ms` 补建 `kxed_task_dead`。MySQL 与 TiDB 的第一句写 `DROP INDEX kxed_task_dead ON kxed_task_records;`，PostgreSQL 的表不在 `public` 时按 schema 限定索引名。

```sql
DROP INDEX kxed_task_dead;
UPDATE kxed_task_records SET dead_unix_ms = dead_unix_millis;
ALTER TABLE kxed_task_records DROP COLUMN dead_unix_millis;
ALTER TABLE kxed_task_records RENAME COLUMN due_unix_millis TO due_unix_ms;
ALTER TABLE kxed_task_control RENAME COLUMN until_unix_millis TO until_unix_ms;
DROP TABLE kxed_auth_records;
```

```bash
rg -n '\b(lease_millis|retention_millis|expiry_millis|window_millis|lifetime_seconds|idle_seconds|retention_seconds)\b|_unix_millis\b' -g '*.rs' -g '*.sql' -g '*.json'
```

## livecell-empty-topic

引入提交：`c722020e`（2026-10-22）

`MountCtx::load_async` 的结果以空 topic 交给本页的 `info`，Fly 的 Panel 据此认出它们、不再逐条重跑导航裁决。空 topic 因此只留给这些结果：`LivecellRuntime::publish`、`ctx.livecell()?.publish` 与 `publish_relayed` 发往空 topic 时返回 `RuntimeError::InvalidMessage`，不投递。

| 改动 | 迁移 |
|---|---|
| `publish("", name, payload)` 返回 `RuntimeError::InvalidMessage`，订阅空 topic 的页面不再收到 `publish` 的消息 | 给这类消息起一个非空的 topic，订阅方的 `subscribe` 同步改 |

```bash
rg -n 'publish\(\s*""|subscribe\(\s*""' -g '*.rs'
```

## route-info-non-exhaustive

引入提交：`49774ec7`（2026-10-22）

`routes` 命令的一行 `RouteInfo`（`kxed::plugin::RouteInfo`，`kxed_core::command::RouteInfo`）多了路由名字段 `name`，并加上 `#[non_exhaustive]`：plugin 在 `Plugin::routes` 里用结构体字面量 `RouteInfo { methods, path, kind }` 构造的写法编译失败，穷尽解构同样失败；读字段与改字段不受影响。

| 改动 | 迁移 |
|---|---|
| `RouteInfo` 新增 `name: Option<String>` 并加 `#[non_exhaustive]` | 改用构造器 `RouteInfo::http(methods, path)`、`ws(path)`、`mount(prefix)`，gRPC service 用新增的 `RouteInfo::grpc(service)`；解构写 `RouteInfo { path, .. }` |

```bash
rg -n 'RouteInfo \{' -g '*.rs'
```

改前：

```rust
RouteInfo { methods: vec![Method::GET], path: "/mail/health".into(), kind: RouteKind::Http }
```

改后：

```rust
RouteInfo::http([Method::GET], "/mail/health")
```

## livecell-reserved-effect-kinds

引入提交：`fbb691c1`（2026-10-22）

Livecell 新增事件中途追加片段与列表差量的 effect，它们的 wire kind 归框架所有：`Effect::custom(kind, payload)` 用 `append`、`stream_insert` 或 `stream_delete` 作 kind 时返回 `ProtocolError::ReservedEffectKind`，直接构造的同名 `Effect::Custom` 在出站校验时以 `RuntimeError::InvalidResponse` 拒绝。浏览器按框架 effect 解码这三个 kind，不再交给 `$kxed.effect(kind, handler)`。

| 改动 | 迁移 |
|---|---|
| `append`、`stream_insert`、`stream_delete` 成为保留 kind | 自定义 effect 改用带前缀的 kind，例如 `app:append`，浏览器侧的 `$kxed.effect` 注册同步改名 |
| N>1 滚动升级期间，旧版本节点收到这三种 relay 帧时按无法解码整帧拒绝，计入 `kxed_livecell_relay_total{outcome="rejected"}` | 全部节点升级完之前，旧节点上的订阅页收不到经 `broadcast` 推送的这几种 effect，重连或刷新后按 render 输出恢复 |

```bash
rg -n 'custom\(\s*"(append|stream_insert|stream_delete)"|kind:\s*"(append|stream_insert|stream_delete)"' -g '*.rs'
rg -n "effect\(\s*'(append|stream_insert|stream_delete)'" -g '*.js' -g '*.ts'
```

## long-response-client-ip

引入提交：`5012da30`（2026-10-22）

SSE 与流式 gRPC 的按来源连接配额改按与 `ClientIp` 相同的地址计：注册了 SecurityPlugin 且 `security.trusted_proxy.policy = "forwarded_headers"` 时，host 准入层按同一组 `trusted_proxy.cidrs` 从转发头还原客户端，代理后的每个客户端各占一份 `server.connections.max_per_source`，与 WebSocket 一致；其余情况仍是连接对端。`server.connections.exempt_sources` 按还原后的地址判定，写着代理网段的部署里，代理后的客户端不再因代理地址被豁免。

| 改动 | 迁移 |
|---|---|
| `forwarded_headers` 部署里代理后单个客户端的 SSE 与流式 gRPC 至多 `max_per_source` 条（默认 min(256, `connections.max`)），超出返回 429 `source_busy` 或 RESOURCE_EXHAUSTED | 单个客户端确实需要更多长流时调大 `server.connections.max_per_source`，或把这些客户端的网段写进 `exempt_sources`；只为长响应豁免的代理网段，业务 TCP 仍需要时保留 |

```bash
rg -n 'exempt_sources|EXEMPT_SOURCES|max_per_source|forwarded_headers' -g '*.toml' -g '*.yaml' -g '*.env'
```

## task-cancel-destructive

引入提交：`1641dbc8`（2026-10-22）

`task cancel` 新增 `--all [--name <task>] [--queue <queue>]`，按名字或队列批量取消还没开始执行的 Task。整条命令因此标为破坏性：按 id 取消与 `--foreign-format` 也在终端上确认一次，提示带环境名与完整命令行；没有终端时（cron、CI、`ssh host ./app ...`）要带 `--force`，否则以 64 退出、什么都不取消。输出与退出码不变。

| 改动 | 迁移 |
|---|---|
| `task cancel <task>` 与 `task cancel --foreign-format` 在非终端下要求 `--force` | 脚本里的调用加 `--force`；交互使用时按提示确认 |
| 存储 SPI 新增 `TaskStore::cancel_pending`，缺省实现返回 `UnsupportedBackend` | 包装 `TaskStore` 的实现把它转发给内层存储，否则经它包装的存储上 `cancel_pending` 与 `task cancel --all` 返回该错误 |

```bash
rg -n 'task cancel' -g '*.sh' -g '*.yaml' -g '*.yml' -g '*.rs' -g 'Makefile'
rg -n 'impl TaskStore for' -g '*.rs'
```

## task-retry-steps

引入提交：`dea8b2cf`（2026-10-22）、`4dc99cb6`（2026-10-22）

新增 `RetryPolicy::steps(max_attempts, &[..])`：第 n 次重试前等待表的第 n 项，表用完后一直取最后一项。退避表随记录写进执行信封，执行信封格式由 5 升到 6；SQL 与 Redis 存储的表结构和布局不变。没有退避表的重试策略编码与之前逐字节相同，所以格式 5 的记录按格式 6 的结构照常读出并执行，下一次检查点或结算写回格式 6，幂等指纹、Cron 计划 id 与 Fabric 上的 Cron 接纳帧都不变；格式 4 的记录不再直接读出，按读不懂的格式处理。

| 改动 | 迁移 |
|---|---|
| 执行信封格式 5 -> 6：上一版 binary 读到格式 6 的记录不执行、不结算，租约到期交给其他进程 | 先让待执行与重试中的 Task 跑完，停掉全部旧进程，再启动新版本，整批替换，不做逐台滚动；回退前同样先让在途 Task 跑完 |
| 格式 4 的残留记录（两个版本之前的 binary 写入）不再执行 | 升级前确认没有格式 4 的未结束记录；升级后用 `./app task list --foreign-format` 列出、`./app task cancel --foreign-format --force` 结束，需要时重新提交 |
| 带退避表的 Cron 计划模板只有本版本读得懂。模板没有格式号区分这种写法，上一版按旧字段布局读：退避表的项数字节落在幂等键的 `Option` 标记位置，两项及以上时解码失败；只有一项时即使读出，重试策略也带着上一版不认识的标志位，被模板解码末尾的选项校验拒绝。两种情况都按 `CorruptRecord` 处理，不会按别的节奏触发 | 全部进程换成本版本之后再登记带 `steps` 策略的计划 |
| 执行信封的容量余量多了 241 字节（16 项退避表的上限）。持久存储下 Map 与 MapReduce 的协调内存预算按两份信封余量计，一个声明的预算因此多 482 字节 | `tasks.map.total_bytes` 只比某个 Map 或 MapReduce 声明的预算略多的应用，升级后这个声明的提交返回 `TaskSubmitError::TooLarge`、登记 Cron 返回 `CronScheduleError::TooLarge`，已入库的 root 不再被领取；把 `tasks.map.total_bytes` 调大至少 482 字节 |
| `RetryPolicy` 的 serde 形式由结构体改为元组：JSON 这类自描述格式里是数组，不再是带字段名的对象；postcard 字节不变 | 应用自己把 `RetryPolicy` 存成 JSON 的，改存自己的结构或重新写入 |

```bash
rg -n 'ENVELOPE_FORMAT|RetryPolicy::' -g '*.rs'
```

## http-access-log-default-on

引入提交：`3c36556e`（2026-10-22）

业务端口上每个经过准入的请求在响应头产生时写一条 INFO 事件，target 是 `kxed::access`，字段 `method`、`route`、`status`、`elapsed_ms`、`request_id`、`client_ip`；缺省 `server.http.access_log.enabled = true`。探针、`/metrics` 与管理端口的请求不写。

| 改动 | 迁移 |
|---|---|
| 日志量随业务请求数增长，日志管道与存储按每个请求一行估算 | 不要访问日志时设 `server.http.access_log.enabled = false`，或在过滤器里加 `kxed::access=off` |
| 按旧建议在路由上自己加了 `TraceLayer` 的应用，每个请求写两条 | 删掉自己加的 `TraceLayer`，或关掉内置访问日志 |

```bash
rg -n 'TraceLayer|DefaultOnResponse' -g '*.rs'
```

## otlp-metrics-full-registry

引入提交：`6b429184`（2026-10-22）

`otel` 构建打开 `telemetry.metrics.enabled`（缺省）时，除 `http.server.request.duration` 与 `http.server.active_requests` 外，每个 `telemetry.metrics.interval` 另把 management 端口 `/metrics` 上的全部指标经 OTLP 推到 `/v1/metrics`：`kxed_*` 与应用 `metrics::` 埋点，名字与标签不变。`/metrics` 照旧应答。

| 改动 | 迁移 |
|---|---|
| 原来在 Collector 里用 prometheus receiver 抓 `/metrics`、与 OTLP 汇入同一后端的部署，每条序列有两份 | 删掉 Collector 里抓 kxed 进程的 prometheus receiver，只留 OTLP receiver；仍由 Prometheus 直接抓 `/metrics` 而 OTLP 进另一个后端的部署不用改 |
| 指标后端的数据量随 `/metrics` 上的序列数增长 | 不需要时在 Collector 的 metrics pipeline 里按名字过滤，或设 `telemetry.metrics.enabled = false` |

```bash
rg -n 'prometheus:|receivers: \[otlp, prometheus\]' -g '*.yaml' -g '*.yml'
```

## security-config-non-exhaustive

引入提交：`88546173`（2026-10-22）

`kxed_plugin_security::SecurityConfig`（facade 写 `kxed::plugins::security::SecurityConfig`）新增公开字段 `trusted_hosts` 与 `https_redirect`，它与新增的 `HttpsRedirectConfig` 都加上 `#[non_exhaustive]`：其他 crate 里的结构体字面量（含 `..` 补齐写法）不再编译，以后新增配置键也不会再破坏应用代码。读字段的代码不受影响。

```bash
rg -n 'SecurityConfig \{|HttpsRedirectConfig \{' -g '*.rs'
```

迁移：从配置加载，`ConfigLoader::testing().with_override("security.csrf.enabled", false)?.load()?.config::<SecurityConfig>()?` 得到同样的值；测试里改某一项用对应的 `security.*` 覆盖键。

## session-block-leases

引入提交：`f4515c13`（2026-10-22）

新增会话锁 `session_block`，租约存进 session backend：SQL store 多一张 `kxed_session_leases` 表，Redis 多一组 `kxed:session_lease:<SessionKey>` 键，`SessionBackend` 多三个带缺省实现的租约方法，`SessionBackendOperation` 多 `Lease` 与 `Release` 两个变体，`kxed_session_backend_error_total` 多 `operation="lease"` 与 `operation="release"` 两条序列。不挂 `session_block` 的应用行为不变。

| 改动 | 迁移 |
|---|---|
| `SqlSessionStore::migrate` 另建 `kxed_session_leases` 表与 `kxed_session_lease_expiry` 索引；create 前的过期清理多删一张表，每次 create 多一次 DELETE 往返 | `session.backend = "database"` 与 `FlyAccountPlugin::seaorm` 在 start 时自动补表，不用手工操作；`SessionPlugin::sql(store)` 的应用自己调用 `migrate`，升级后要再执行一次（幂等），或执行下面的建表语句。缺这张表时 create 前的清理每次失败并计入 `kxed_session_sweep_failure_total`，`session_block` 的路由返回 503 |
| Redis 新键 `kxed:session_lease:*`，按租约时长 `PX` 到期 | 无需迁移；这些键不计入 `session stat` |
| `SessionBackendOperation` 是穷尽枚举，新增 `Lease`、`Release` | 对它写穷尽 `match` 的代码补两个分支 |
| 自定义 `SessionBackend` | 不挂 `session_block` 时不用改；要挂时实现 `supports_lease`、`try_lease` 与 `release_lease`，否则 plugin start 失败 |

升级顺序：表结构只增不改，旧进程不读新表。用 `SessionPlugin::sql` 并要在升级后立即挂 `session_block` 时，先停旧进程，再对 session 所在的库执行下面对应方言的语句（或用新版本调用一次 `SqlSessionStore::migrate`），再启动新版本；滚动升级期间新旧进程混跑时旧进程不取租约，`session_block` 只在新进程之间串行，全部替换后才对所有请求生效。

```sql
-- PostgreSQL 与 SQLite
CREATE TABLE IF NOT EXISTS kxed_session_leases (id VARCHAR(64) NOT NULL PRIMARY KEY, owner VARCHAR(32) NOT NULL, expires_unix_ms BIGINT NOT NULL);
CREATE INDEX IF NOT EXISTS kxed_session_lease_expiry ON kxed_session_leases (expires_unix_ms);
-- MySQL 与 TiDB
CREATE TABLE IF NOT EXISTS kxed_session_leases (id VARCHAR(64) NOT NULL PRIMARY KEY, owner VARCHAR(32) NOT NULL, expires_unix_ms BIGINT NOT NULL, INDEX kxed_session_lease_expiry (expires_unix_ms)) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin;
```

```bash
rg -n 'SessionBackendOperation::|impl SessionBackend for|SqlSessionStore::migrate' -g '*.rs'
```

## task-checkpoint-progress

引入提交：`78904765`（2026-10-22）

新增 `TaskCtx::checkpoint(&state)` 与 `TaskCtx::last_checkpoint::<S>()`：业务进度随执行信封写进 Task 记录，重试与接管后的 attempt 读回。执行信封的最高格式由 6 升到 7，末尾多一项进度，只有写过检查点的记录写格式 7，其余记录仍写格式 6；SQL 的表结构、Redis 的键与字段布局不变，不需要迁移语句，启动时也不补列。格式 6 与 [task-retry-steps](#task-retry-steps) 之前写下的格式 5 照常读出，没有进度时写回格式 6。`TaskControlError` 新增检查点与推迟用的 `TooLarge`、`LeaseLost`、`Unsupported`、`Codec` 与 `SnoozeTooLong` 变体，新 code `task_lease_lost`（503）与 `task_invalid_snooze`（400）。

| 改动 | 迁移 |
|---|---|
| 写过检查点的记录是格式 7：只读得懂格式 6 的 binary 读到它不执行、不结算，租约到期交给其他进程；没有进度的记录是格式 6 | 从写格式 5 的 binary 升级时按 [task-retry-steps](#task-retry-steps) 整批替换。从已写格式 6 的 binary 升级时，应用代码还不调用 `ctx.checkpoint` 的，记录全是格式 6，新旧进程混跑不影响 Task；同一次发布就开始调用 `ctx.checkpoint` 的，按顺序升级：先让待执行与重试中的 Task 跑完，停掉全部旧进程，再启动新版本；回退前同样先让在途 Task 跑完，否则写过检查点的记录在旧版本上停在领取。`ENVELOPE_FORMAT` 的值变了，`cargo xtask upgrade-mix` 与部署文档照旧按整批替换处理 |
| `TaskControlError` 多了变体；它是 `#[non_exhaustive]`，带通配分支的 `match` 不受影响 | 按 code 分类处理错误的代码把 `task_lease_lost` 当作 503 确定未执行，`task_invalid_snooze` 当作 400 |

```bash
rg -n 'ENVELOPE_FORMAT|TaskControlError::' -g '*.rs'
```

## livecell-topic-authorizer-async

引入提交：`2dcd8d5e`（2026-10-22）

Livecell 的 `TopicAuthorizer::new` 改收 async 闭包 `Fn(Viewer, String) -> impl Future<Output = LiveResult<bool>>`，mount 与每次 WebSocket connect（含重连）都 await 它，回调返回 `Err`、panic 或超时都按拒绝处理；`TopicAuthorizer::allows` 随之改为 async，返回 `Result<bool, LiveError>`。应用没有调用 `LivecellPlugin::with_topic_authorizer` 而登记了 `App::channel` 规则时，页面订阅的 topic 改按规则表判定，没有规则匹配的 topic 被拒。

| 改动 | 迁移 |
|---|---|
| `TopicAuthorizer::new(\|viewer, topic\| ..)` 返回 `bool` | 写成 `TopicAuthorizer::new(\|viewer: Viewer, topic: String\| async move { Ok(..) })`，重连时要查库的判定直接在闭包里 await |
| 自己调用 `authorizer.allows(&viewer, topic)` 的 host | 改为 `authorizer.allows(&viewer, topic).await`，`Err` 按拒绝处理 |
| 同时用 `App::channel` 与 Livecell、没有给 authorizer 的应用，页面 topic 原来按 `private:` 前缀的缺省规则放行 | 给页面订阅的每个 topic 登记 `App::channel` 规则（规则里的身份由 viewer 重建，`scheme` 是 `livecell`），或调用 `with_topic_authorizer` 保留自己的判定 |
| `LivecellPlugin::with_topic_authorizer` 在构造时立即装进 runtime | 改为 start 时装入；登记了 `App::channel` 规则时，start 之前直接对 `plugin.runtime()` 调 `set_topic_authorizer` 装的回调会被规则表的桥接覆盖，改用 `with_topic_authorizer` |

```bash
rg -n 'TopicAuthorizer::new|\.allows\(|set_topic_authorizer' -g '*.rs'
```

## fly-resource-restore

引入提交：`fc90ea3a`（2026-10-22）

Fly 的 `ResourceOperation`（facade 写 `kxed::plugins::livecell::fly::ResourceOperation`）新增变体 `Restore`，表示回收站的进入与恢复，见 [FLY 的回收站](FLY.md#回收站)。对它穷举 `match` 的代码不再编译；`ResourceAccess::all()` 仍只含 `List`、`Create`、`View`、`Update`、`Delete` 五项，已有 Resource 的权限结论不变，不放行 `Restore` 的列表页没有回收站。

```bash
rg -n 'ResourceOperation::Delete\s*=>|match .*operation' -g '*.rs'
```

迁移：穷举的 `match` 补一个 `ResourceOperation::Restore` 分支，按业务决定它是否放行；要回收站的 Resource 在 `access` 里写 `.allow(ResourceOperation::Restore)` 并实现 `list_deleted` 与 `restore`。

## auth-record-fields

引入提交：`71e59d3d`（2026-10-22）

认证记录为「记住我」与模拟登录追加了字段：`AuthPrincipal` 新增 crate 内可见的模拟者字段（JSON 键 `impersonation`，读取用 `AuthPrincipal::impersonator()`），`AuthSessionInfo` 新增 `impersonator: Option<String>` 与 `remember: bool`，`IdentityError` 新增变体 `NestedImpersonation`。记录 body 是 JSON，旧记录缺这几个字段时读回为 `None` 与 false，`kxed_auth_records` 不改列，不需要迁移语句。

| 改动 | 迁移 |
|---|---|
| 其他 crate 里的 `AuthPrincipal { .. }` 结构体字面量（含 `..` 补齐）与不带 `..` 的 `AuthSessionInfo { .. }` 字面量不再编译 | `AuthPrincipal` 改用 `AuthPrincipal::new(subject)` 加 `with_tenant`、`with_security_stamp`；`AuthSessionInfo` 的字面量补 `remember: false, impersonator: None` |
| 自己实现 `AuthStore` 并按字段重建记录的存储，要保存并原样交回新字段 | 整体序列化 `StoredAuthSession` 的实现不用改；逐字段写列的实现加两列或改为保存 JSON body |
| 滚动升级时旧版本进程读到模拟会话的记录，忽略 `impersonation`，把它当成目标账户的普通登录 | 先让全部进程升级到新版本，再开放模拟登录入口；回退前用 `auth session revoke` 撤销 `sessions(subject)` 里带 `impersonator` 的记录 |
| `match` `IdentityError` 时没写通配臂 | 它是 `#[non_exhaustive]`，跨 crate 的 `match` 已经带通配臂，不用改 |

```bash
rg -n 'AuthPrincipal \{|AuthSessionInfo \{' -g '*.rs'
```

## fly-account-links-stop-impersonating

引入提交：`da2dd7d7`（2026-10-22）

Fly 的 `AccountLinks`（facade 写 `kxed::plugins::livecell::fly::AccountLinks`）新增公开字段 `stop_impersonating`：模拟登录期间 Panel 页头横幅的「退出模拟」链到它，GET 是确认页，确认表单 POST 才换回真实操作者。`FlyAccounts` 给出的 `{base}/stop-impersonating` 不用改。

| 改动 | 迁移 |
|---|---|
| 自己实现 `PanelAccess::account_links` 并写 `AccountLinks { .. }` 字面量的代码不再编译 | 补 `stop_impersonating: "<退出模拟确认页>".into()`；应用没有模拟登录时写账户页地址即可，横幅只在 `Viewer::impersonator()` 有值时出现 |

```bash
rg -n 'AccountLinks \{' -g '*.rs'
```

## livecell-upload-signed-download-attachment

引入提交：`bd7227f5`（2026-10-22）

`ObjectStoreUploads::signed_url(token, viewer, ttl)` 签出的下载 URL 带 `response-content-disposition=attachment`，直接打开时下载，上传的 `text/html` 或 SVG 不再在存储域名下渲染，`<img>` 等子资源照常加载。签名改走 `Signer::signed_url_opts` 并带这个附加查询参数，`with_object_store_uploads()` 用的 S3 签名器支持它，返回值不变。

| 改动 | 迁移 |
|---|---|
| 用 `ObjectStoreUploads::with_signer` 接入、只实现 `Signer::signed_url` 的自建签名器，`signed_url` 改为返回 500（`LiveErrorKind::Internal`）；`object_store` 的缺省 `signed_url_opts` 遇到附加参数返回 `NotSupported` | 在自建签名器里实现 `signed_url_opts`，把 `options.extra_query` 一起签进 URL，存储按 `response-content-disposition` 下发 `Content-Disposition`；存储不支持这个参数时，改用应用自己的同源下载 handler 经 `download` 下发附件，见 [LIVECELL 8.4](LIVECELL.md#84-部署硬约束) |
| 依赖签名 URL 在浏览器里直接内联打开上传文件（新标签页预览 PDF 或图片） | 改为同源 handler 用 `inline` 只对白名单类型内联显示；`<img src>` 这类子资源不受影响，不用改 |

```bash
rg -n 'with_signer|impl Signer for|\.signed_url\(' -g '*.rs'
```

## task-encrypted-input

引入提交：`3187eb6c`（2026-10-23）、`0ab7f370`（2026-10-23）

`#[task(encrypted)]` 的 Task 写进持久存储的输入与 `ctx.checkpoint` 的业务进度从明文 CBOR 改为 `app.key` 派生的 `Crypto` 密文（首字节 0xFF 加 base64url，purpose 是声明名），记录、Cron 模板、`.then`/`.catch` 后继与 Map child 都一样；执行信封格式不变，仍是 7（没有业务进度时写 6），变的只是信封里这个 Task 的业务输入与进度。本版本按首字节分辨密文与明文，加上或去掉 `encrypted` 前后写下的记录都能执行；不认识这个前缀的旧版本读到密文时按输入不可读处理。

| 改动 | 迁移 |
|---|---|
| 给已上线的 Task 加 `encrypted` 后，新版本写下的密文旧版本读不懂 | 分两次发布：先把全部进程换成本版本（声明不加 `encrypted`），再加 `encrypted` 发布第二次；第二次混跑期间两边都读得懂两种写法 |
| 有 `encrypted` 声明而没配 `app.key` | `config check` 与启动都失败并列出声明名；配好 `app.key`，集群内每个进程同一值 |
| 轮换 `app.key` | 新 key 写进 `app.key`，旧 key 移进 `app.previous_keys`，直到旧 key 下写入的记录全部结束（含延迟提交、Cron 模板与死信）；Cron 模板在下一次 `App::cron` 声明或 `schedule_cron` 时不会改写，要换成新 key 的密文就取消后重新登记 |
| 检查点进度加密之前，`encrypted` 声明写下的检查点是明文 | 本版本按首字节照常读回明文检查点，这条记录下一次 `ctx.checkpoint` 起写密文；之后不再写检查点的记录，明文进度留到记录被保留期清理 |
| 回退到支持 `ctx.checkpoint` 而不加密检查点的版本 | 那个版本读不懂密文进度，`last_checkpoint` 返回 `TaskControlError::Codec`；回退前先让写过检查点的 `encrypted` Task 跑完 |

升级顺序：先发布本版本、声明不加 `encrypted`，存储内容与旧版本相同，没有迁移语句，可以滚动替换；全部进程换完后配好 `app.key`，再加 `encrypted` 发布。要一次发布到位时，先停掉全部旧版本进程，再启动带 `encrypted` 的新版本。

```bash
rg -n '#\[task\(' -g '*.rs'
```

## auth-session-source

引入提交：`40470fab`（2026-10-23）

认证记录记下登录来源：`LoginOptions` 新增 `ip: Option<IpAddr>` 与 `user_agent: Option<String>`，`AuthSessionInfo` 新增同名的两个字段，`sessions(subject)`、`session(id)` 与 `auth session list` 命令返回它们。记录 body 是 JSON，旧记录缺这两个字段时读回为 `None`，`kxed_auth_records` 不改列，`MemoryAuthStore` 与 `SqlAuthStore` 都不需要迁移语句；Auth 没有 Redis 存储。

| 改动 | 迁移 |
|---|---|
| 其他 crate 里不带 `..LoginOptions::default()` 的 `LoginOptions { .. }` 字面量与不带 `..` 的 `AuthSessionInfo { .. }` 字面量不再编译 | `LoginOptions` 补 `..LoginOptions::default()`，`AuthSessionInfo` 补 `ip: None, user_agent: None` |
| 要记录来源的自写登录入口自己传值（Fly 的网页登录、两步验证与自助注册已自动记；`FlyAccounts::register` 只记 `source` 地址，不记 `User-Agent`） | `LoginOptions { ip: ctx.client_ip(), user_agent: headers.get(USER_AGENT).and_then(\|v\| v.to_str().ok()).map(str::to_owned), ..LoginOptions::default() }`；`ctx.client_ip()` 与 `ClientIp` 提取器是同一结论（已按 `security.trusted_proxy` 还原）；不传就不记 |
| 自己实现 `AuthStore` 并按字段重建记录的存储，要保存并原样交回新字段 | 整体序列化 `StoredAuthSession` 的实现不用改；逐字段写列的实现加列或改为保存 JSON body |
| 滚动升级时旧版本进程读到带这两个字段的记录 | 旧进程忽略它们，认证不受影响；旧进程重写整条记录（换租户）时丢掉这两个字段 |

`user_agent` 去掉控制字符后按 256 字节在字符边界截断。这两个字段是个人信息：`sessions` 是可信服务端的管理 API，业务把会话列表交给终端用户看时，只返回该账户本人的记录，其他账户的会话只给运维。

```bash
rg -n 'LoginOptions \{|AuthSessionInfo \{' -g '*.rs'
```

## notify-channels-not-copy

引入提交：`b525a4c3`（2026-10-23）

notify 新增应用通道：`NotifyPlugin::with_channel(name, channel)` 登记实现 `NotifyChannel` 的通道，通知在 `via` 里用 `Channels::custom(name)` 选它。`Channels` 因此带上通道名集合，不再是 `Copy`；`has_database`、`has_push` 与 `is_empty` 改收 `&self`，`is_empty` 不再是 `const fn`，`new`、`database` 与 `push` 不变。`Notification` 新增带缺省实现的 `to_channel`，已有实现不用改。规则见 [Notify README 的应用通道](../plugins/notify/README.md#应用通道)。

| 改动 | 迁移 |
|---|---|
| `Channels` 不再是 `Copy`：从 `&self` 的字段里返回、或同一个值用两次时编译失败 | 改成 `.clone()` |
| `Channels::is_empty` 不再是 `const fn` | 移出 const 上下文 |
| 自己用 `NotifyStore::new(db)` 构造的句柄不认识应用通道，选了应用通道的通知返回 `InvalidRequest` | 从 state 取 `NotifyPlugin` 发布的 `NotifyStore` |

三张表的结构不变，没有迁移语句。应用通道的 outbox 行在 `channel` 列写通道名，滚动升级时旧版本进程领到这些行按不认识的通道交还、不计尝试次数，留给新版本进程投递；多进程部署的每个服务进程都要登记同样的通道。

```bash
rg -n 'Channels' -g '*.rs'
```

改前：

```rust
fn via(&self, _to: &Recipient) -> Channels {
    self.via
}
```

改后：

```rust
fn via(&self, _to: &Recipient) -> Channels {
    self.via.clone()
}
```

## cluster-consistent-gossip

引入提交：`98f83368`（2026-10-23）

每个进程把[集群一致键](CONFIGURATION.md#集群一致键)的摘要作为 gossip kv `cluster_consistent` 发布，与成员比对，不同时累加 `kxed_fabric_cluster_consistent_mismatch_total` 并触发新告警 `KxedFabricClusterConsistentMismatched`。gossip kv 键名属于 wire，Fabric `HELLO_VERSION` 由 15 升到 16，版本 15 与 16 的进程在 gossip 与握手处互相拒绝。

| 改动 | 迁移 |
|---|---|
| `HELLO_VERSION` 16 | N>1 部署整批替换 binary：先停掉全部旧版本进程，再启动新版本，不能滚动；没有存储迁移 |
| `residents.placement.*`、`residents.call_timeout`、`residents.capacity.instances`、`fabric.placement.quorum`、`fabric.placement.expected_nodes` 成为集群一致键 | 各进程配同一组值；`fabric.placement.*` 要么都写 `quorum`，要么都只写 `expected_nodes`，混写时摘要不同 |
| 新告警进 `deploy/observability/prometheus-service.yaml` | 自维护规则副本的部署同步这条规则与它的 promtool 用例 |

```bash
rg -n 'HELLO_VERSION|KXED__FABRIC__PLACEMENT__QUORUM|KXED__RESIDENTS__' -g '*.rs' -g '*.yaml' -g '*.env'
```

## ws-message-too-big-1009

引入提交：`40eb7732`（2026-10-23）、`e1648748`（2026-10-23）

WebSocket 入站消息超过 65536 字节（分片按重组后的总长计）时，连接以 close code 1009、reason `message_too_big` 关闭；此前服务端发的是不带 code 的 Close，客户端看到的是 1005。超限消息不会交给 handler，连接随即终止，handler 的 `recv` 可能被取消而拿不到 400 的 `Err`；连接结束日志照常以 400 在 DEBUG 记一条 `lifecycle=finished`。同进程其他连接不受影响。合同见 [SPEC 第 5.2 节](SPEC.md#52-websocket)，没有配置与存储迁移。

| 改动 | 迁移 |
|---|---|
| 客户端按 close code 区分断开原因：1009 表示发出的消息过大 | 浏览器或客户端代码把 1009 当作「消息过大，不要原样重发」，与 1005、1006 的网络断开分开处理；需要发大内容时拆成多条或改走 HTTP 上传 |
| handler 依赖 `recv` 在超限时返回 400 的 `Err` 来做清理或记录 | 清理写在 handler 退出时一定执行的位置（如 drop guard），不依赖拿到这个 `Err`；超限次数从 DEBUG 的连接结束日志统计 |

```bash
rg -n 'recv\(\)\.await' -g '*.rs'
```

## route-url-one-segment

引入提交：`f069f02f`（2026-10-23）

`ctx.route_url` 给普通路径参数（`{id}`）填入含 `/` 的值，或恰为 `.`、`..` 的值时，返回 500 `http_route_not_found`，不再生成带 `%2F` 或 `%2E` 的地址。这类地址解码后段数改变，装了 `AuthPlugin` 或 `AuthorizationPlugin` 时请求回 400，生成出来也打不开。`{*rest}` 通配段的规则不变。合同见 [路由进阶的命名路由](guide/21-routing.md#命名路由)，没有配置与存储迁移。

| 改动 | 迁移 |
|---|---|
| 普通参数的值含 `/` 时 `route_url` 返回 500 | 需要在一个参数里带 `/` 的路由把参数改成 `{*rest}` 通配段，例如 `/files/{*path}` |
| 普通参数的值恰为 `.` 或 `..` 时 `route_url` 返回 500 | 业务 ID 避开这两个值；来自用户输入的值在生成链接前校验 |

```bash
rg -n 'route_url\(' -g '*.rs'
```

## fly-account-service-contract

引入提交：`931f3764`（2026-10-24）

Fly 的 JSON 两步登录、自助注册与模拟登录原来都要求账户 service 是 `SeaOrmAccountService`：`ctx.fly_two_factor()` 与 `FlyAccounts::register` 遇到别的 service 是 500 `fly_account_service_mismatch`，`with_registration` 让预检与 start 报配置错误，模拟登录直接读 SeaORM 账户表。三处现在都只经契约：开户是新的 `AccountService::register(account, source)`，目标账户的安全戳是新的 `AccountAdmin::find_security_stamp(user)`。合同见 [FLY 的账户与会话](FLY.md#账户与会话)，没有配置与存储迁移。

| 改动 | 迁移 |
|---|---|
| `AccountAdmin` 新增必填方法 `find_security_stamp(user) -> Result<Option<String>, AccountError>`，账户不存在或已停用时为 `None` | 自己实现 `AccountAdmin` 的 service 补上它，返回 `login` 交出的同一个安全戳；用 `SeaOrmAccountService` 的不用改 |
| `AccountService` 新增 `register(account, source) -> Result<AccountPrincipal, AccountError>`，缺省返回 `Denied` | 自己的 service 要开注册页时覆写它，按来源计额度、成功与失败都不退；不覆写时注册页与 `FlyAccounts::register` 是 403 `fly_account_denied`，`with_registration` 不再让启动失败 |
| `FlyTwoFactor::service()` 返回 `&SharedAccountService`，不再是 `&SeaOrmAccountService`；`ctx.fly_two_factor()` 不再返回 `fly_account_service_mismatch` | 经它调用 `SeaOrmAccountService` 自有方法的代码改从应用自己持有的 service（`Arc` 的另一份）调用 |

```bash
rg -n 'impl AccountAdmin for|fly_two_factor\(\)\?\.service|fly_account_service_mismatch|with_registration' -g '*.rs'
```

## axum-router-fallback

引入提交：`8531b60c`（2026-10-24）

`App::axum_router(router)` 只合入传入 axum Router 的路由，丢弃它自带的 fallback。此前 fallback 一起合入、接管应用全部未匹配的 HTTP 路径：经它挂入的 tonic `Routes::into_axum_router()` 让任意未知路径回 200 加 `grpc-status: 12`，现在回 404。`kxed::grpc::GrpcRoutes` 同样不带兜底。写法见 [HTTP 教程](guide/02-http.md)，没有配置与存储迁移。

| 改动 | 迁移 |
|---|---|
| 经 `App::axum_router` 挂入、带 `.fallback(..)` 的 axum Router，fallback 不再生效，未匹配路径回 404 | 要它成为应用兜底时改在 `routes` 里合入：`App::new().routes(\|r\| { r.merge_axum(router); })`；只要一个兜底 handler 时写 `r.fallback(handler)` |
| tonic `Routes::into_axum_router()` 经 `App::axum_router` 挂入后，非 gRPC 的未知路径不再回 `grpc-status: 12` | 依赖这个回应的客户端改为按 404 处理；gRPC service 改用 `kxed::grpc::GrpcRoutes::new(server)` 挂入，`./app routes` 另能列出每个 service |

改前：

```rust,ignore
App::new().axum_router(axum::Router::new().route("/legacy", get(legacy)).fallback(not_found_page))
```

改后：

```rust,ignore
let legacy = axum::Router::new().route("/legacy", get(legacy)).fallback(not_found_page);
App::new().routes(|r| {
    r.merge_axum(legacy);
})
```

```bash
rg -n 'axum_router\(|into_axum_router|\.fallback\(' -g '*.rs'
```

## fabric-ack-peer-busy

引入提交：`20ebe0f5`（2026-10-24）

`kxed_fabric::AckError` 新增变体 `PeerBusy`，只由对端回的 wire Busy reject 产生；本机拒发（对该 peer 的出站 credit、字节预算或发送队列已满，或 peer 标记不接纳该 kind）仍是 `Busy`。`PeerBusy` 属于 `is_backpressure`，多目标聚合时排在 `Busy` 前。Presence 停机的最终 Empty 快照只把 `PeerBusy` 当作对端活着的证据，本机 `Busy` 与 `Overloaded` 不再算：对端冻结或断电而 session 未断、到期既没应答也没宣告离开时放弃这个目标，drain 与 shutdown 返回 `Ok`，此前返回 `PresenceShutdownError::FinalSnapshot`。wire 格式不变，没有配置与存储迁移。

| 改动 | 迁移 |
|---|---|
| `AckError` 多一个变体 | 直接依赖 `kxed-fabric`、对 `AckError` 做穷尽 `match` 的代码补上 `PeerBusy`，按退避重试处理即可与原 `Busy` 一致 |
| Presence 停机对只回本机 Busy 的失联对端返回 `Ok` | 依赖这种情形下 drain 或 shutdown 报错的调用方改看 warn 日志 `presence final snapshot abandoned` |

```bash
rg -n 'AckError::Busy' -g '*.rs'
```

## fly-panel-notification-text

引入提交：`246b0827`（2026-10-24）

Fly 通知中心的 `PanelNotification` 的 `title` 由 `String` 改为 `Text`，`body` 由 `Option<String>` 改为 `Option<Text>`（`kxed::plugins::livecell::Text`）：站内信写入时不知道读者的语言，`Text::msg(key)` 存目录 key，打开 Drawer 时按页面语言取文案（先应用目录，再 Fly 内置目录），`Text::plain(..)` 原样显示。facade 的站内信数据面同时认正文里的 `title_key` 与 `body_key`，值是目录 key，优先于同名的 `title`、`body`；只写 `title`、`body` 的站内信显示不变。规则见 [Fly 的通知中心](FLY.md#通知中心)。

| 改动 | 迁移 |
|---|---|
| 自己实现 `PanelNotificationSource` 时构造 `PanelNotification` 编译失败 | `title: s` 改为 `title: Text::plain(s)`，`body` 同样包一层；要按读者语言显示时写 `Text::msg(key)` |
| 读 `item.title` 当 `&str` 用的代码编译失败 | 改用 `item.title.resolve(page)`，或按 `Text::Plain` 与 `Text::Message` 匹配 |

存储与 wire 不变，没有迁移语句。

```bash
rg -n 'PanelNotification \{|PanelNotificationSource' -g '*.rs'
```

改前：

```rust,ignore
PanelNotification { id, title: row.title, body: row.body, url: None, read_at: None, created_at }
```

改后：

```rust,ignore
PanelNotification { id, title: Text::plain(row.title), body: row.body.map(Text::plain), url: None, read_at: None, created_at }
```

## http-client-decode-status

引入提交：`83ec4bd2`（2026-10-24）

匹配 `HttpClientError::Decode { target, reason }` 的代码改为 `Decode { target, reason, .. }`，需要状态码时读新增的 `status`。对非 2xx 回包调用 `HttpResponse::json()` 失败时，`class()` 与 `may_have_executed()` 与同状态的 `Status` 一致：4xx 为 `Settled` 且未执行，5xx 为 `Indeterminate` 且已执行，503、429、408 为 `NotExecuted`。2xx 回包的行为不变。

```bash
rg -n 'HttpClientError::Decode'
```

## task-forwarded-checkpoint

引入提交：`2e457bed`（2026-10-24）

转发到另一进程执行的 attempt（带 `.affinity(..)` 的 Task 落在另一进程，或显式内存模式 N>1 按负载转发）原来调 `ctx.checkpoint`、`ctx.last_checkpoint` 与 `ctx.snooze_for` 都返回 `TaskControlError::Unsupported`，现在与本机执行一样可用：进度经新的 Fabric kind `KIND_TASK_PROGRESS`（24，原保留的 `KIND_TASK_CRON_OCCURRENCES`）送回发帧进程写入，推迟随新应答 `RemoteExecuteReply::Snoozed(Duration)` 带回。远端执行请求末尾多了显式内存模式的进度字段，带租约的帧版本由 4 升到 5，Fabric `HELLO_VERSION` 由 16 升到 17。合同见 [SPEC 第 7.4 节](SPEC.md#74-deadlineretry-和幂等)。

滚动升级不能混跑：版本 16 与 17 的进程在 gossip 与握手处互相拒绝，进不了同一个成员视图，旧进程既收不到新帧也发不出旧帧，不会出现解错帧或把检查点写丢的情形；代价是升级期间两组进程各自成为独立集群。持久存储的表结构、Redis 布局与执行信封格式都不变，没有迁移语句。

| 改动 | 迁移 |
|---|---|
| `HELLO_VERSION` 17 | N>1 部署整批替换：先停掉全部旧版本进程，再启动新版本；持久模式已接纳与执行中的 Task 留在共享存储里，由新进程按租约接管，显式内存模式的 Task 随旧进程退出丢失，与以往停机相同 |
| `RemoteExecuteRequest` 新增尾字段 `progress: Option<Bytes>` | 自己实现 `TaskRouteAdapter` 或在测试里构造请求的代码补 `progress: None` |
| `RemoteExecuteReply` 新增变体 `Snoozed(Duration)` | 对它做穷尽 `match` 的代码补分支；自建 host 不解读应答时不用改 |
| `TaskControlOperation` 新增 `Progress` | 自己实现 `TaskControlAdapter` 的 host 给它分配一条传输，`send_to` 投给 tag 指向的进程，接收端交给 `TaskService::accept_task_control(TaskControlOperation::Progress, wire)` |
| 新增 `TaskService::accept_remote_execution_from(coordinator, wire)` | 自建 host 的远端执行接收端改调它，`coordinator` 是发帧进程的 `TaskOwnerTag`；仍调 `accept_remote_execution(wire)` 时转发执行的检查点与推迟返回 `Unsupported` |
| `kxed_fabric::KIND_TASK_CRON_OCCURRENCES` 改名 `KIND_TASK_PROGRESS`，值仍是 24 | 引用旧名的代码改名 |
| `REQUEST_ENVELOPE_OVERHEAD` 增加 1 字节，`MAX_TASK_INPUT_BYTES` 随之减少 1 字节 | 把 `max_input` 写成旧上限数值的声明注册时报 `InvalidInputLimit`，改写 `kxed::limits::MAX_TASK_INPUT_BYTES` 或更小的值 |
| `TaskControlError::Unsupported` 只剩 Map child、mapper 与 reducer 三种上下文，文案随之改写 | 为转发执行写的降级分支（捕获 `Unsupported` 后跳过检查点）可以删掉；按文案匹配的日志告警改用 code |

```bash
rg -n 'RemoteExecuteRequest \{|RemoteExecuteReply::|TaskControlOperation::|accept_remote_execution|KIND_TASK_CRON_OCCURRENCES|TaskControlError::Unsupported' -g '*.rs'
```

改前：

```rust,ignore
router.register_ask(KIND_TASK_EXECUTE, owner, move |envelope| service.accept_remote_execution(envelope.payload));
```

改后：

```rust,ignore
router.register_ask(KIND_TASK_EXECUTE, owner, move |envelope| async move {
    match envelope.source {
        Some(node) => service.accept_remote_execution_from(tag_of(node), envelope.payload).await,
        None => service.accept_remote_execution(envelope.payload).await,
    }
});
```

## security-body-limit-on-read

引入提交：`02bd53a7`（2026-10-24）

`SecurityPlugin` 的 `security.max_body_bytes` 不再按 `Content-Length` 预先拒绝，改为 handler 读请求体时按实际字节截断。原来声明长度超限的请求在进入 handler 之前就得到不带页面的 413，handler 不执行；现在这类请求照常到达 handler，handler 读 body 读到上限时才失败。handler 为超限给出的 413 保留（例如 Fly 导入结果页），给出其他状态时改写成 413 并带 `Connection: close`。分块传输与带 `Content-Length` 的请求体受同一上限约束。规则见 [Security plugin 的 HTTP graph](../plugins/security/README.md#http-graph)。

| 改动 | 迁移 |
|---|---|
| 不读 body 的 handler（只看路径、查询串或请求头就写库、发消息、提交 Task）收到声明超限的请求时会执行，原来被 SecurityPlugin 挡在外面 | 要求请求体在上限内才执行的路由，在副作用之前先用 `Bytes`、`Json`、`Form` 等 extractor 读 body，读失败即返回；只想按声明长度拒绝时在 handler 里核对 `Content-Length` |
| 先做副作用再读 body 的 handler，超限时副作用已发生，响应仍是 413 | 把读 body 移到副作用之前 |
| 声明超限、不读 body 的请求不再计入 `body_limit` 拒绝计数 | 按 `body_limit` 计数写的告警阈值按读 body 时的超限重新评估 |

```bash
rg -n 'SecurityPlugin|max_body_bytes' -g '*.rs' -g '*.toml'
```

改前（依赖预检挡住超限请求）：

```rust,ignore
async fn touch(Path(id): Path<i64>, ctx: AppCtx) -> AppResult<StatusCode> {
    ctx.db().touch(id).await?;
    Ok(StatusCode::NO_CONTENT)
}
```

改后（先读 body，超限时不执行写入）：

```rust,ignore
async fn touch(Path(id): Path<i64>, ctx: AppCtx, body: Bytes) -> AppResult<StatusCode> {
    ctx.db().touch(id, &body).await?;
    Ok(StatusCode::NO_CONTENT)
}
```

## fly-operators-labels

引入提交：`a688df89`（2026-10-25）

Fly 顶栏账户菜单头原来直接写 `ViewerProfile::roles` 里存下的角色名，中文界面上是 `admin`、`operator`。现在菜单头经新增的 `PanelAccess::role_label(role)` 取称呼并按页面语言解析，缺省实现返回 `None`，照旧写存下的名字；`FlyAccounts` 取 `TenantRole::label` 与新增的 `Operators::label(role, text)`。为此 `Operators`（facade 写 `kxed::plugins::livecell::fly::account::Operators`）新增公开字段 `labels: Vec<(String, Text)>`。

| 改动 | 迁移 |
|---|---|
| 写 `Operators { tenant, roles }` 字面量的代码不再编译 | 改写 `Operators::new(tenant, roles)`；要显示运维角色的称呼时接着写 `.label("operator", Text::msg("role-operator"))`，并在应用目录里给出这个 key |
| 自己实现 `PanelAccess` 的应用，菜单头仍写存下的角色名 | 要显示称呼时实现 `role_label`，返回 `Text::msg(key)` 或 `Text::literal(..)` |

```bash
rg -n 'Operators \{|impl PanelAccess for' -g '*.rs'
```

## http-stage-error-pages

引入提交：`61426639`（2026-10-24）

`TemplatesPlugin::with_error_pages` 的 HTML 错误页原来在 `ApplicationHooks` stage 替换，SecurityPlugin、认证与授权中间件在更外层拒绝的响应不经过它，浏览器拿到的是 JSON。现在替换改在新增的最外层 `HttpStage::ErrorPages` 进行，pipeline 顺序为 `ErrorPages -> Security -> Session -> Authentication -> Authorization -> ApplicationHooks`；`Accept` 首选 `text/html` 的请求被拒绝的 401、403、429 等也渲染 `errors/<status>.html`，状态码与 `WWW-Authenticate` 等响应头保留。`ErrorPages` 与其余 stage 一样每进程只有一个提供者。规则见 [templates README 的错误页](../plugins/templates/README.md#错误页)。

| 改动 | 迁移 |
|---|---|
| `HttpStage` 没有 `#[non_exhaustive]`，对它穷举 `match` 的代码不再编译 | 加 `HttpStage::ErrorPages` 分支；只占用 `ErrorPages` 以外 stage 的自定义 plugin 不受影响 |
| 自定义 plugin 自己注册 `HttpStage::ErrorPages` 时与 `TemplatesPlugin::with_error_pages` 冲突，启动返回 `PluginError::DuplicateHttpStage` | 二者只留一个 |
| 浏览器请求被 Security、认证或授权拒绝时，响应体从 JSON 变成错误页 | 依赖这类响应体是 JSON 的浏览器端脚本改为发 `Accept: application/json` |

```bash
rg -n 'HttpStage::' -g '*.rs'
```

## config-structs-non-exhaustive

引入提交：`d5f72f24`（2026-10-25）

字段全部公开的 `pub struct *Config` 都加上 `#[non_exhaustive]`，与已经带属性的 `SecurityConfig`、`DatabaseConfig` 一致：其他 crate 里的结构体字面量与 `..X::default()` 补齐写法不再编译，以后新增配置键也不再破坏应用代码。读写字段的代码不受影响。docs-check 拒绝新增不带属性的这类类型。

| 改动 | 迁移 |
|---|---|
| 交给公开构造器的 `SqlTaskStoreConfig`、`RedisTaskStoreConfig`（`TaskPlugin::with_sql_storage`、`with_redis_storage`、`SqlTaskStore::connect`、`RedisTaskStore::connect`）、`StatefulAuthConfig`（`AuthSessions::new`）、`HttpClientConfig`（`HttpClient::new`）与 `S3Config`（`ObjectStoreClient::s3`） | 改写 `X::default()` 加逐字段的 `with_<字段>(value)`，字段名与原字面量相同；`S3Config` 新增 `Default`，取值与 `object_store.s3` 的缺省值相同 |
| 其余配置段类型，例如 `SessionConfig`、`AuthConfig`、`CacheConfig`、`RedisConfig`、`SearchConfig`、`NotifyConfig`、`LivecellConfig` 的子表 | 不提供 `with_*`，从配置加载：`ConfigLoader::testing().with_override(key, value)?.load()?.config::<X>()?`，handler 里写 `ctx.config::<X>()?` |

```bash
rg -n '[A-Z][A-Za-z0-9]*Config \{' -g '*.rs'
```

命中里的 `pub struct` 与 `impl` 行不用改。构造表达式按下面改写；`let X { a, b } = ..` 与 `match` 臂里不带 `..` 的解构同样不再编译（E0638），补上 `..`。

改前：

```rust
let config = SqlTaskStoreConfig {
    url: "postgres://kxed@db/tasks".to_owned().into(),
    max_connections: 8,
    ..Default::default()
};
let http = HttpClient::new(&HttpClientConfig {
    timeout: Duration::from_secs(2),
    ..HttpClientConfig::default()
})?;
```

改后：

```rust
let config = SqlTaskStoreConfig::default()
    .with_url("postgres://kxed@db/tasks")
    .with_max_connections(8);
let http = HttpClient::new(&HttpClientConfig::default().with_timeout(Duration::from_secs(2)))?;
```

## locale-tag-characters

引入提交：`8b43b35e`（2026-10-25）

`Locale::parse` 原来直接交给 `unic-langid` 0.9：它对首位是数字的 4 字符 variant 不检查其余字符，`zha-1;q=` 这样含 `;`、`=`、空格或引号的值被当作合法标签，也接受 `_` 分隔。现在标签只能由 ASCII 字母数字与 `-` 组成，variant 按 BCP 47 是 5 到 8 个字母数字，或数字开头的 4 个字符。`kxed_locale` cookie、账户偏好与 `Accept-Language` 里的这类值一律不参与协商，落到下一个来源，最后是默认语言。

| 改动 | 迁移 |
|---|---|
| `i18n.supported`、`i18n.default_locale` 与 `i18n.dir` 的子目录名写成 `zh_CN` 这类 `_` 分隔，预检与 start 都失败 | 改写成 `zh-CN`，目录同步改名 |
| `Locale::parse`、`Language::parse` 对 `_` 分隔、非法字符与 `en-US-abcd` 这类字母开头的 4 字符 variant 返回 `I18nError::InvalidLocale` | 账户偏好等已存的语言标签按 `-` 分隔存储；存了 `_` 写法的行在协商时回落到下一个来源，需要保留偏好时把 `_` 替换为 `-` |

```bash
rg -n '[a-z]{2,3}_[A-Z]{2}' -g '*.toml' -g '*.rs' -g '*.ftl'
```
