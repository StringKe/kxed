use super::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn html_text_and_attr_escaping_neutralize_markup_and_attribute_breakouts(
        payload in prop::collection::vec(
            prop_oneof![
                Just("<script>alert(1)</script>".to_owned()),
                Just("\" onmouseover=\"alert(1)".to_owned()),
                Just("' onclick='x".to_owned()),
                Just("&amp;&lt;<>\"'".to_owned()),
                Just("</textarea><img src=x onerror=alert(1)>".to_owned()),
                "[a-zA-Z0-9 _:-]{1,10}",
            ],
            1..5,
        ).prop_map(|parts| parts.join("")),
    ) {
        let mut text_out = String::new();
        escape_text_into(&mut text_out, &payload);
        prop_assert!(!text_out.contains('<'));
        prop_assert!(!text_out.contains('>'));

        let mut attr_out = String::new();
        escape_attr_into(&mut attr_out, &payload);
        prop_assert!(!attr_out.contains('<'));
        prop_assert!(!attr_out.contains('>'));
        prop_assert!(!attr_out.contains('"'));
        prop_assert!(!attr_out.contains('\''));

        let badge_html = Badge::make(payload.clone()).render_to_string();
        prop_assert!(!badge_html.contains("<script>"));
        prop_assert!(!badge_html.contains("onerror=alert(1)>"));

        let input_html = TextInput::make("title")
            .label(payload.clone())
            .value(payload)
            .render_to_string();
        prop_assert!(!input_html.contains("<script>"));
        let input_tag = region(&input_html, "<input", ">");
        prop_assert!(!input_tag.contains("\" onmouseover=\""));
    }

    #[test]
    fn safe_url_rejects_obfuscated_dangerous_schemes_and_protocol_relative_urls(
        unsafe_url in unsafe_url_strategy(),
        safe_url in safe_url_strategy(),
        ws_prefix in prop_oneof![Just(""), Just(" "), Just("\t"), Just(" \n ")],
        frag in "[a-zA-Z0-9_-]{1,12}",
    ) {
        let prefixed = format!("{ws_prefix}{unsafe_url}");
        let anchor = format!("#{frag}");
        let query = format!("?q={frag}");
        prop_assert!(!is_safe_href(&prefixed));
        prop_assert!(is_safe_href(&safe_url));
        prop_assert!(is_safe_href(&anchor));
        prop_assert!(is_safe_href(&query));
    }

    #[test]
    fn safe_attr_name_rejects_injection_characters_and_accepts_valid_html_attrs(
        prefix in prop_oneof![Just("data-"), Just("aria-"), Just("x-"), Just("")],
        valid_body in "[a-z][a-z0-9_-]{0,16}",
        bad_char in prop_oneof![Just(' '), Just('='), Just('>'), Just('/'), Just('"'), Just('\''), Just('\n')],
        tail in "[a-z]{0,6}",
    ) {
        let valid = format!("{prefix}{valid_body}");
        prop_assert!(is_safe_attr_name(&valid), "expected valid attr: {valid}");
        prop_assert!(!is_safe_attr_name(""));
        let injected = format!("{valid}{bad_char}{tail}");
        prop_assert!(!is_safe_attr_name(&injected), "expected rejected attr: {injected}");
    }

    #[test]
    fn textarea_rcdata_never_emits_raw_closing_tag_or_html_comments(
        body in prop::collection::vec(
            prop_oneof![
                Just("</textarea>".to_owned()),
                Just("</TEXTAREA><script>alert(1)</script>".to_owned()),
                Just("<!-- comment -->".to_owned()),
                Just("a & b < c > d".to_owned()),
                "[a-zA-Z0-9 \n_-]{1,12}",
            ],
            1..5,
        ).prop_map(|parts| parts.join("")),
    ) {
        let html = Textarea::make("notes").value(body.clone()).render_to_string();
        let textarea_start = html.find("<textarea").expect("textarea open");
        let after_open = &html[textarea_start..];
        let content_start = after_open.find('>').expect("textarea tag end") + 1;
        let content_end = after_open.find("</textarea>").expect("textarea close");
        let inner = &after_open[content_start..content_end];

        let mut expected = String::new();
        escape_text_into(&mut expected, &body);
        prop_assert_eq!(inner, expected.as_str());
        prop_assert!(!inner.contains("<!--"));
        prop_assert!(!inner.to_ascii_lowercase().contains("</textarea>"));
        prop_assert!(!html.contains("<script>alert(1)</script>"));
    }

    #[test]
    fn secret_input_never_leaks_existing_secret_into_html_value(
        secret in "[A-Za-z0-9_!@#$%^*()-]{8,32}",
        use_sentinel in any::<bool>(),
    ) {
        let stored_value = if use_sentinel {
            SECRET_EXISTING_SENTINEL.to_owned()
        } else {
            secret.clone()
        };
        let state = json!({ "api_key": stored_value });
        let html = build_rt().block_on(async {
            struct SecretPage {
                state: Value,
            }
            impl LiveComponent for SecretPage {
                fn schema_state(&self) -> Value {
                    self.state.clone()
                }
                fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
                    ctx.render(
                        Schema::new().component(SecretInput::make("api_key").revealable()),
                        sink,
                    );
                }
            }
            let runtime = LivecellRuntime::default();
            let st = state.clone();
            runtime
                .page("/secret", move || SecretPage { state: st.clone() })
                .unwrap();
            runtime
                .test("/secret", Viewer::anonymous())
                .await
                .unwrap()
                .html()
                .to_owned()
        });
        prop_assert!(html.contains("type=\"password\"") || html.contains("reveal ? 'text' : 'password'"));
        prop_assert!(!html.contains(&secret), "secret leaked into html");
        prop_assert!(!html.contains(SECRET_EXISTING_SENTINEL), "sentinel leaked into html");
    }

    #[test]
    fn section_and_collapse_state_keys_never_produce_numeric_store_segments_or_break_alpine(
        raw_key in prop_oneof![
            "[0-9]{1,6}",
            Just(String::new()),
            Just("   ".to_owned()),
            Just("a'b\"c/d.e$f".to_owned()),
            "[a-zA-Z0-9_.'\" /:-]{1,16}",
        ],
        panel_key in prop_oneof![
            "[0-9]{1,5}",
            Just(String::new()),
            Just("p'1\"2".to_owned()),
            "[a-zA-Z0-9_-]{1,10}",
        ],
    ) {
        let section_html = Section::make(raw_key.clone())
            .collapsible()
            .render_to_string();
        let section_prefix = format!("{SECTION_FIELD_ROOT}.");
        let after_sec = section_html
            .split(&section_prefix)
            .nth(1)
            .expect("section $set path");
        let sec_seg = after_sec
            .split(['\'', '&', '"', ',', ')'])
            .next()
            .expect("section segment");
        prop_assert!(!sec_seg.is_empty());
        prop_assert!(!sec_seg.bytes().all(|b| b.is_ascii_digit()));
        prop_assert!(sec_seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')));

        let collapse_html = Collapse::make(raw_key)
            .panel(CollapsePanel::make(panel_key, "Panel"))
            .render_to_string();
        let collapse_prefix = format!("{COLLAPSE_FIELD_ROOT}.");
        let after_col = collapse_html
            .split(&collapse_prefix)
            .nth(1)
            .expect("collapse $set path");
        let col_path = after_col
            .split(['\'', '&', '"', ',', ')'])
            .next()
            .expect("collapse path");
        let mut parts = col_path.split('.');
        let group_seg = parts.next().expect("group segment");
        let panel_seg = parts.next().expect("panel segment");
        prop_assert!(parts.next().is_none());
        for seg in [group_seg, panel_seg] {
            prop_assert!(!seg.is_empty());
            prop_assert!(!seg.bytes().all(|b| b.is_ascii_digit()));
            prop_assert!(seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')));
        }
    }

    #[test]
    fn number_formatter_and_progress_components_clamp_non_finite_and_out_of_range_values(
        value in prop_oneof![
            Just(f64::NAN),
            Just(f64::INFINITY),
            Just(f64::NEG_INFINITY),
            Just(-0.0_f64),
            -1_000_000.0_f64..1_000_000.0_f64,
        ],
        precision in 0_u8..=4,
    ) {
        let num_html = NumberFormatter::make(value)
            .precision(precision)
            .render_to_string();
        prop_assert!(!num_html.contains("NaN"), "num_html={num_html}");
        prop_assert!(!num_html.contains("inf"), "num_html={num_html}");

        let prog_html = Progress::make(value).render_to_string();
        prop_assert!(!prog_html.contains("NaN"), "prog_html={prog_html}");
        prop_assert!(!prog_html.contains("inf%"), "prog_html={prog_html}");
        prop_assert!(!prog_html.contains("Infinity"), "prog_html={prog_html}");
        if let Some(val_str) = extract_attr_values(&prog_html, "aria-valuenow=\"").first() {
            let parsed: f64 = val_str.parse().expect("valid aria-valuenow number");
            prop_assert!((0.0..=100.0).contains(&parsed), "out of range: {parsed}");
        }

        let ring_html = RingProgress::make([RingSection::new(value, Color::Primary, "Quota")])
            .render_to_string();
        prop_assert!(!ring_html.contains("NaN"), "ring_html={ring_html}");
        prop_assert!(!ring_html.contains("inf%"), "ring_html={ring_html}");
        prop_assert!(!ring_html.contains("Infinity"), "ring_html={ring_html}");

        let semi_html = SemiCircleProgress::make(value).render_to_string();
        prop_assert!(!semi_html.contains("NaN"), "semi_html={semi_html}");
        prop_assert!(!semi_html.contains("inf%"), "semi_html={semi_html}");
        prop_assert!(!semi_html.contains("Infinity"), "semi_html={semi_html}");
    }

    #[test]
    fn indicator_enforces_max_cap_and_zero_visibility_contract(
        count in 0_u64..=5000,
        max in 1_u64..=500,
        show_zero in any::<bool>(),
    ) {
        let mut indicator = Indicator::make(Badge::make("Inbox"))
            .value(count)
            .max(max);
        if show_zero {
            indicator = indicator.with_zero();
        }
        let html = indicator.render_to_string();
        if count == 0 && !show_zero {
            prop_assert!(!html.contains("kxed-indicator-badge"), "html={html}");
        } else {
            prop_assert!(html.contains("kxed-indicator-badge"), "html={html}");
            let expected = if count > max {
                format!("{max}+")
            } else {
                count.to_string()
            };
            prop_assert!(html.contains(&format!(">{expected}<")), "expected {expected} in {html}");
        }
    }

    #[test]
    fn alert_preserves_semantic_aria_role_body_wrapping_and_closable_state(
        kind in prop_oneof![
            Just(AlertKind::Success),
            Just(AlertKind::Info),
            Just(AlertKind::Warning),
            Just(AlertKind::Error),
        ],
        title in unicode_label_strategy(),
        desc in prop::option::of(unicode_label_strategy()),
        closable in any::<bool>(),
        banner in any::<bool>(),
    ) {
        let mut alert = Alert::make(kind, title.clone());
        if let Some(d) = &desc {
            alert = alert.description(d.clone());
        }
        if closable {
            alert = alert.closable();
        }
        if banner {
            alert = alert.banner();
        }
        let html = alert.render_to_string();
        let expected_role = match kind {
            AlertKind::Warning | AlertKind::Error => "role=\"alert\"",
            AlertKind::Success | AlertKind::Info => "role=\"status\"",
        };
        prop_assert!(html.contains(expected_role), "html={html}");
        prop_assert!(html.contains("kxed-alert-body"), "html={html}");
        prop_assert!(!html.contains("<script>"), "html={html}");
        prop_assert_eq!(html.contains("kxed-alert-close"), closable);
        prop_assert_eq!(html.contains("kxed-alert-banner"), banner);
        prop_assert_eq!(html.contains("kxed-alert-description"), desc.is_some());
    }

    #[test]
    fn readonly_and_disabled_fields_preserve_lock_attributes_across_controls(
        name in "[a-z][a-z0-9_]{1,10}",
        val in "[a-zA-Z0-9_-]{1,12}",
        is_readonly in any::<bool>(),
        is_disabled in any::<bool>(),
    ) {
        let mut ti = TextInput::make(name.clone()).value(val.clone());
        let mut ta = Textarea::make(name.clone()).value(val.clone());
        let mut sl = Slider::make(name.clone()).min("0").max("100").value("42");
        if is_readonly {
            ti = ti.readonly();
            ta = ta.readonly();
            sl = sl.readonly();
        }
        if is_disabled {
            ti = ti.disabled();
            ta = ta.disabled();
            sl = sl.disabled();
        }
        let ti_html = ti.render_to_string();
        let ta_html = ta.render_to_string();
        let sl_html = sl.render_to_string();

        for html in [&ti_html, &ta_html] {
            if is_readonly {
                prop_assert!(html.contains("readonly"), "missing readonly in {html}");
            }
            if is_disabled {
                prop_assert!(html.contains("disabled"), "missing disabled in {html}");
            }
        }
        if is_readonly && !is_disabled {
            prop_assert!(
                sl_html.contains("data-readonly") || sl_html.contains("aria-readonly") || sl_html.contains("readonly"),
                "missing readonly marker on slider: {sl_html}"
            );
        }
        if is_disabled {
            prop_assert!(sl_html.contains("disabled"), "missing disabled on slider: {sl_html}");
        }
    }

    #[test]
    fn table_pagination_and_empty_state_invariants_hold_for_arbitrary_bounds(
        total in 0_usize..=45,
        per_page in 1_u32..=20,
        requested_page in 0_u32..=30,
    ) {
        let records: Vec<Value> = (0..total)
            .map(|i| json!({ "id": format!("row-{i}"), "name": format!("Item {i}") }))
            .collect();
        let query = TableQuery::new()
            .with_per_page(per_page)
            .with_page(requested_page);
        let html = build_rt().block_on(async {
            struct PagedTable {
                state: TableState,
            }
            impl LiveComponent for PagedTable {
                fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
                    ctx.render(
                        Table::make(&self.state)
                            .column(TextColumn::make("id"))
                            .column(TextColumn::make("name")),
                        sink,
                    );
                }
            }
            let runtime = LivecellRuntime::default();
            let recs = records.clone();
            let q = query.clone();
            runtime
                .page("/paged", move || PagedTable {
                    state: TableState::new("paged", MemoryRecords::new(recs.clone()))
                        .with_defaults(q.clone()),
                })
                .unwrap();
            runtime
                .test("/paged", Viewer::anonymous())
                .await
                .unwrap()
                .html()
                .to_owned()
        });
        let rendered_rows = html.matches("data-livecell-key=\"row:").count();
        prop_assert!(rendered_rows <= per_page as usize, "rows={rendered_rows} > per_page={per_page}");
        prop_assert!(rendered_rows <= total, "rows={rendered_rows} > total={total}");
        if total == 0 {
            prop_assert_eq!(rendered_rows, 0);
        }
    }

    #[test]
    fn protocol_client_message_round_trips_and_enforces_version_and_limit_guards(
        connection in "[a-z0-9_-]{4,16}",
        page in "[a-z0-9_-]{4,16}",
        csrf in "[a-zA-Z0-9_-]{8,24}",
        event_id in "[a-z0-9_-]{4,16}",
        revision in 0_u64..1000,
        bad_version in (0_u16..100).prop_filter("not current version", |v| *v != PROTOCOL_VERSION),
        path in "[a-z][a-z0-9_.]{1,16}",
        val in "[a-zA-Z0-9 _-]{0,24}",
    ) {
        let valid = ClientMessage {
            version: PROTOCOL_VERSION,
            connection: connection.clone(),
            page: page.clone(),
            guard: None,
            csrf: csrf.clone(),
            revision,
            event_id: event_id.clone(),
            kind: ClientKind::Event,
            target: "submit".to_owned(),
            payload: Value::Null,
            updates: vec![ComponentUpdate {
                path,
                value: Value::String(val),
            }],
            calls: Vec::new(),
            last_applied_seq: None,
        };
        let bytes = serde_json::to_vec(&valid).expect("serialize valid ClientMessage");
        let decoded = ClientMessage::decode(&bytes).expect("decode valid ClientMessage");
        prop_assert_eq!(decoded, valid.clone());

        let mut wrong_ver = valid.clone();
        wrong_ver.version = bad_version;
        let wrong_bytes = serde_json::to_vec(&wrong_ver).unwrap();
        prop_assert!(matches!(
            ClientMessage::decode(&wrong_bytes),
            Err(ProtocolError::UnsupportedVersion(v)) if v == bad_version
        ));

        let mut empty_conn = valid.clone();
        empty_conn.connection.clear();
        let empty_bytes = serde_json::to_vec(&empty_conn).unwrap();
        prop_assert!(matches!(
            ClientMessage::decode(&empty_bytes),
            Err(ProtocolError::EmptyField("connection"))
        ));

        let too_large = matches!(
            ClientMessage::decode_with_limits(&bytes, 16, 64),
            Err(ProtocolError::MessageTooLarge { limit: 16 })
        );
        prop_assert!(too_large, "expected MessageTooLarge");
    }
}
