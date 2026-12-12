use super::*;

fn rejection(settings: ResidentSettings) -> ResidentSettingsError {
    settings.validate().expect_err("settings must be rejected")
}

fn rejected(settings: ResidentSettings) -> &'static str {
    rejection(settings).field
}

fn defaults() -> ResidentSettings {
    ResidentSettings::default()
}

#[test]
fn default_settings_are_valid() {
    assert_eq!(defaults().validate(), Ok(()));
}

#[test]
fn rejects_capacity_out_of_bounds() {
    let cases = [
        (
            ResidentSettings {
                capacity_instances: 0,
                ..defaults()
            },
            "capacity_instances",
        ),
        (
            ResidentSettings {
                capacity_instances: MAX_RESIDENT_INSTANCES + 1,
                ..defaults()
            },
            "capacity_instances",
        ),
        (
            ResidentSettings {
                capacity_mailbox: MAX_RESIDENT_MAILBOX + 1,
                ..defaults()
            },
            "capacity_mailbox",
        ),
        (
            ResidentSettings {
                capacity_id_bytes: MAX_RESIDENT_ID_BUDGET + 1,
                ..defaults()
            },
            "capacity_id_bytes",
        ),
    ];
    for (settings, field) in cases {
        assert_eq!(rejected(settings), field);
    }
}

#[test]
fn a_range_violation_reports_its_compile_time_bounds_without_the_value() {
    let error = rejection(ResidentSettings {
        capacity_instances: 987_654_321,
        ..defaults()
    });
    assert_eq!(
        error.rule,
        ResidentSettingRule::Range {
            min: ResidentSettingBound::Count(1),
            max: ResidentSettingBound::Count(MAX_RESIDENT_INSTANCES as u64),
        }
    );
    let message = error.to_string();
    assert_eq!(
        message,
        "invalid Resident setting capacity_instances: must be between 1 and 262144"
    );
    assert!(!message.contains("987654321"), "{message}");

    let error = rejection(ResidentSettings {
        call_timeout: Duration::from_secs(61),
        ..defaults()
    });
    assert_eq!(
        error.rule,
        ResidentSettingRule::Range {
            min: ResidentSettingBound::Duration(MIN_TIMEOUT),
            max: ResidentSettingBound::Duration(MAX_RESIDENT_CALL_TIMEOUT),
        }
    );
    assert!(!error.to_string().contains("61s"), "{error}");
}

#[test]
fn mailbox_byte_budget_must_hold_one_maximal_call() {
    for bytes in [
        crate::resident::wire::MAX_PAYLOAD - 1,
        MAX_RESIDENT_MAILBOX_BYTES + 1,
    ] {
        let settings = ResidentSettings {
            capacity_mailbox_bytes: bytes,
            ..defaults()
        };
        assert_eq!(rejected(settings), "capacity_mailbox_bytes");
    }
    let settings = ResidentSettings {
        capacity_mailbox_bytes: crate::resident::wire::MAX_PAYLOAD,
        ..defaults()
    };
    assert_eq!(settings.validate(), Ok(()));
}

#[test]
fn id_budget_must_hold_the_longest_valid_id() {
    let settings = ResidentSettings {
        capacity_id_bytes: crate::resident::MAX_RESIDENT_ID_BYTES - 1,
        ..defaults()
    };
    assert_eq!(rejected(settings), "capacity_id_bytes");
    let settings = ResidentSettings {
        capacity_id_bytes: crate::resident::MAX_RESIDENT_ID_BYTES,
        ..defaults()
    };
    assert_eq!(settings.validate(), Ok(()));
}

#[test]
fn rejects_timeouts_out_of_bounds() {
    let over = Duration::from_secs(1);
    let cases = [
        (
            ResidentSettings {
                call_timeout: Duration::ZERO,
                ..defaults()
            },
            "call_timeout",
        ),
        (
            ResidentSettings {
                call_timeout: MAX_RESIDENT_CALL_TIMEOUT + over,
                ..defaults()
            },
            "call_timeout",
        ),
        (
            ResidentSettings {
                deactivate_timeout: MAX_RESIDENT_DEACTIVATE_TIMEOUT + over,
                ..defaults()
            },
            "deactivate_timeout",
        ),
        (
            ResidentSettings {
                idle_timeout: MAX_RESIDENT_IDLE_TIMEOUT + over,
                ..defaults()
            },
            "idle_timeout",
        ),
    ];
    for (settings, field) in cases {
        assert_eq!(rejected(settings), field);
    }
}

#[test]
fn permanent_idle_timeout_is_allowed() {
    let settings = ResidentSettings {
        idle_timeout: Duration::ZERO,
        ..defaults()
    };
    assert_eq!(settings.validate(), Ok(()));
}

#[test]
fn deactivate_timeout_must_not_exceed_call_timeout() {
    let error = rejection(ResidentSettings {
        call_timeout: Duration::from_millis(500),
        deactivate_timeout: Duration::from_secs(2),
        ..defaults()
    });
    assert_eq!(error.field, "deactivate_timeout");
    assert_eq!(error.rule, ResidentSettingRule::NotAbove("call_timeout"));
}

#[test]
fn lease_duration_must_be_at_least_four_times_lease_renew_interval() {
    let settings = ResidentSettings {
        placement_lease_renew_interval: Duration::from_secs(1),
        placement_lease_duration: Duration::from_secs(3),
        placement_claim_grace: Duration::ZERO,
        ..defaults()
    };
    let error = rejection(settings.clone());
    assert_eq!(error.field, "placement_lease_duration");
    assert_eq!(
        error.rule,
        ResidentSettingRule::AtLeastFourTimes("placement_lease_renew_interval")
    );
    let settings = ResidentSettings {
        placement_lease_duration: Duration::from_secs(4),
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
        ..defaults()
    };
    let error = rejection(settings.clone());
    assert_eq!(error.field, "placement_release_timeout");
    assert_eq!(error.rule, ResidentSettingRule::Below("call_timeout"));
    let settings = ResidentSettings {
        placement_release_timeout: Duration::from_millis(999),
        ..settings
    };
    assert_eq!(settings.validate(), Ok(()));
}

#[test]
fn rejects_placement_fields_out_of_bounds() {
    let cases = [
        (
            ResidentSettings {
                placement_max_redirects: MAX_RESIDENT_REDIRECTS + 1,
                ..defaults()
            },
            "placement_max_redirects",
        ),
        (
            ResidentSettings {
                placement_lease_renew_interval: Duration::from_millis(10),
                ..defaults()
            },
            "placement_lease_renew_interval",
        ),
        (
            ResidentSettings {
                placement_claim_grace: MAX_RESIDENT_CLAIM_GRACE + Duration::from_secs(1),
                ..defaults()
            },
            "placement_claim_grace",
        ),
    ];
    for (settings, field) in cases {
        assert_eq!(rejected(settings), field);
    }
}

#[test]
fn rejects_call_retry_out_of_bounds_without_echoing_the_value() {
    for attempts in [0, MAX_RESIDENT_CALL_ATTEMPTS + 1] {
        let error = rejection(ResidentSettings {
            call_retry: ResidentCallRetry {
                max_attempts: attempts,
                ..ResidentCallRetry::default()
            },
            ..defaults()
        });
        assert_eq!(error.field, "call_retry_max_attempts");
        assert_eq!(
            error.to_string(),
            "invalid Resident setting call_retry_max_attempts: must be between 1 and 16"
        );
    }
    let settings = ResidentSettings {
        call_retry: ResidentCallRetry {
            initial_backoff: Duration::ZERO,
            ..ResidentCallRetry::default()
        },
        ..defaults()
    };
    assert_eq!(rejected(settings), "call_retry_initial_backoff");
}

/// 退避上限小于基数等于配置写反了；夹紧是静默接受错误配置，这里 fail-closed。
#[test]
fn rejects_a_max_backoff_below_the_initial_backoff() {
    let error = rejection(ResidentSettings {
        call_retry: ResidentCallRetry {
            max_attempts: 2,
            initial_backoff: Duration::from_millis(200),
            max_backoff: Duration::from_millis(100),
        },
        ..defaults()
    });
    assert_eq!(error.field, "call_retry_max_backoff");
    assert_eq!(
        error.rule,
        ResidentSettingRule::NotBelow("call_retry_initial_backoff")
    );
    let settings = ResidentSettings {
        call_retry: ResidentCallRetry {
            max_backoff: MAX_RESIDENT_CALL_MAX_BACKOFF + Duration::from_secs(1),
            ..ResidentCallRetry::default()
        },
        ..defaults()
    };
    assert_eq!(rejected(settings), "call_retry_max_backoff");
}

#[test]
fn claim_concurrency_accepts_both_bounds_and_rejects_beyond_them() {
    for concurrency in [1, MAX_RESIDENT_CLAIM_CONCURRENCY] {
        let settings = ResidentSettings {
            placement_claim_concurrency: concurrency,
            ..defaults()
        };
        assert_eq!(settings.validate(), Ok(()), "{concurrency}");
    }
    for concurrency in [0, MAX_RESIDENT_CLAIM_CONCURRENCY + 1] {
        let settings = ResidentSettings {
            placement_claim_concurrency: concurrency,
            ..defaults()
        };
        assert_eq!(rejected(settings), "placement_claim_concurrency");
    }
}
