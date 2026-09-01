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
