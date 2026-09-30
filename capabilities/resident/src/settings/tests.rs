use super::*;

#[test]
fn default_settings_are_valid() {
    assert_eq!(ResidentSettings::default().validate(), Ok(()));
}

#[test]
fn rejects_capacity_out_of_bounds() {
    let settings = ResidentSettings {
        capacity_instances: 0,
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "capacity_instances"
        })
    );
    let settings = ResidentSettings {
        capacity_instances: MAX_RESIDENT_INSTANCES + 1,
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "capacity_instances"
        })
    );
    let settings = ResidentSettings {
        capacity_mailbox: MAX_RESIDENT_MAILBOX + 1,
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "capacity_mailbox"
        })
    );
    let settings = ResidentSettings {
        capacity_id_bytes: MAX_RESIDENT_ID_BUDGET + 1,
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "capacity_id_bytes"
        })
    );
}

#[test]
fn id_budget_must_hold_the_longest_valid_id() {
    let settings = ResidentSettings {
        capacity_id_bytes: crate::MAX_RESIDENT_ID_BYTES - 1,
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "capacity_id_bytes"
        })
    );
    let settings = ResidentSettings {
        capacity_id_bytes: crate::MAX_RESIDENT_ID_BYTES,
        ..ResidentSettings::default()
    };
    assert_eq!(settings.validate(), Ok(()));
}

#[test]
fn rejects_timeouts_out_of_bounds() {
    let settings = ResidentSettings {
        call_timeout: Duration::ZERO,
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "call_timeout"
        })
    );
    let settings = ResidentSettings {
        call_timeout: MAX_RESIDENT_CALL_TIMEOUT + Duration::from_secs(1),
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "call_timeout"
        })
    );
    let settings = ResidentSettings {
        deactivate_timeout: MAX_RESIDENT_DEACTIVATE_TIMEOUT + Duration::from_secs(1),
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "deactivate_timeout"
        })
    );
    let settings = ResidentSettings {
        idle_timeout: MAX_RESIDENT_IDLE_TIMEOUT + Duration::from_secs(1),
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "idle_timeout"
        })
    );
}

#[test]
fn permanent_idle_timeout_is_allowed() {
    let settings = ResidentSettings {
        idle_timeout: Duration::ZERO,
        ..ResidentSettings::default()
    };
    assert_eq!(settings.validate(), Ok(()));
}

#[test]
fn deactivate_timeout_must_not_exceed_call_timeout() {
    let settings = ResidentSettings {
        call_timeout: Duration::from_millis(500),
        deactivate_timeout: Duration::from_secs(2),
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "deactivate_timeout"
        })
    );
}

#[test]
fn lease_ttl_must_be_at_least_four_times_lease_tick() {
    let settings = ResidentSettings {
        placement_lease_tick: Duration::from_secs(1),
        placement_lease_ttl: Duration::from_secs(3),
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "placement_lease_ttl"
        })
    );
    let settings = ResidentSettings {
        placement_lease_ttl: Duration::from_secs(4),
        ..settings
    };
    assert_eq!(settings.validate(), Ok(()));
}

#[test]
fn release_timeout_must_stay_below_call_timeout() {
    let settings = ResidentSettings {
        call_timeout: Duration::from_secs(2),
        deactivate_timeout: Duration::from_secs(2),
        placement_release_timeout: Duration::from_secs(2),
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "placement_release_timeout"
        })
    );
    let settings = ResidentSettings {
        placement_release_timeout: Duration::from_millis(999),
        ..settings
    };
    assert_eq!(settings.validate(), Ok(()));
}

/// 默认 `lease_tick` 下不握手下界是 4.5s；`lease_ttl + claim_grace = 5s` 打开跳过握手，接管跨度取离开保持期 7.5s。
#[test]
fn skipping_the_handshake_requires_the_claim_span_to_outlast_the_predecessor_stop() {
    let skipping = |call_timeout: Duration| ResidentSettings {
        placement_lease_ttl: Duration::from_secs(3),
        placement_claim_grace: Duration::from_secs(2),
        call_timeout,
        deactivate_timeout: Duration::from_secs(2),
        ..ResidentSettings::default()
    };
    for call_timeout in [Duration::from_millis(5_500), Duration::from_secs(6)] {
        assert_eq!(
            skipping(call_timeout).validate(),
            Err(ResidentSettingsError {
                field: "placement_claim_grace"
            }),
            "{call_timeout:?}"
        );
    }
    assert_eq!(skipping(Duration::from_millis(5_499)).validate(), Ok(()));

    // 同样的超时在窗口不到下界、一律握手时不受约束：前任回 `Released` 之前已经跑完 `deactivate`。
    let handshaking = ResidentSettings {
        placement_claim_grace: Duration::from_secs(1),
        ..skipping(Duration::from_secs(6))
    };
    assert_eq!(handshaking.validate(), Ok(()));
}

#[test]
fn rejects_max_redirects_out_of_bounds() {
    let settings = ResidentSettings {
        placement_max_redirects: MAX_RESIDENT_REDIRECTS + 1,
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "placement_max_redirects"
        })
    );
}

#[test]
fn rejects_lease_tick_and_claim_grace_out_of_bounds() {
    let settings = ResidentSettings {
        placement_lease_tick: Duration::from_millis(10),
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "placement_lease_tick"
        })
    );
    let settings = ResidentSettings {
        placement_claim_grace: MAX_RESIDENT_CLAIM_GRACE + Duration::from_secs(1),
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "placement_claim_grace"
        })
    );
}

#[test]
fn rejects_call_retry_out_of_bounds_without_echoing_the_value() {
    for attempts in [0, MAX_RESIDENT_CALL_ATTEMPTS + 1] {
        let settings = ResidentSettings {
            call_retry: ResidentCallRetry {
                attempts,
                ..ResidentCallRetry::default()
            },
            ..ResidentSettings::default()
        };
        let error = settings.validate().expect_err("out of bounds");
        assert_eq!(
            error,
            ResidentSettingsError {
                field: "call_retry_attempts"
            }
        );
        // 消息只含字段名：越界的配置值本身绝不出现在错误里。
        assert_eq!(
            error.to_string(),
            "invalid Resident setting: call_retry_attempts"
        );
    }
    let settings = ResidentSettings {
        call_retry: ResidentCallRetry {
            initial_backoff: Duration::ZERO,
            ..ResidentCallRetry::default()
        },
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "call_retry_initial_backoff"
        })
    );
}

/// 退避上限小于基数等于配置写反了；夹紧是静默接受错误配置，这里 fail-closed。
#[test]
fn rejects_a_max_backoff_below_the_initial_backoff() {
    let settings = ResidentSettings {
        call_retry: ResidentCallRetry {
            attempts: 2,
            initial_backoff: Duration::from_millis(200),
            max_backoff: Duration::from_millis(100),
        },
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "call_retry_max_backoff"
        })
    );
    let settings = ResidentSettings {
        call_retry: ResidentCallRetry {
            max_backoff: MAX_RESIDENT_CALL_MAX_BACKOFF + Duration::from_secs(1),
            ..ResidentCallRetry::default()
        },
        ..ResidentSettings::default()
    };
    assert_eq!(
        settings.validate(),
        Err(ResidentSettingsError {
            field: "call_retry_max_backoff"
        })
    );
}

#[test]
fn accepts_claim_concurrency_at_both_bounds() {
    for concurrency in [1, MAX_RESIDENT_CLAIM_CONCURRENCY] {
        let settings = ResidentSettings {
            placement_claim_concurrency: concurrency,
            ..ResidentSettings::default()
        };
        assert_eq!(settings.validate(), Ok(()), "{concurrency}");
    }
}

#[test]
fn rejects_claim_concurrency_out_of_bounds() {
    for concurrency in [0, MAX_RESIDENT_CLAIM_CONCURRENCY + 1] {
        let settings = ResidentSettings {
            placement_claim_concurrency: concurrency,
            ..ResidentSettings::default()
        };
        assert_eq!(
            settings.validate(),
            Err(ResidentSettingsError {
                field: "placement_claim_concurrency"
            })
        );
    }
}
