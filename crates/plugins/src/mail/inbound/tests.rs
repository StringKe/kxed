use super::*;

#[test]
fn parses_multipart_text_html_attachment_and_inline_asset() {
    let raw = concat!(
        "From: Alice <alice@example.com>\r\n",
        "To: Bob <bob@example.com>\r\n",
        "Subject: =?UTF-8?B?5pyI5bqm6LSm5Y2V?=\r\n",
        "Message-ID: <msg-42@example.com>\r\n",
        "Date: Tue, 15 Nov 2024 08:12:31 +0000\r\n",
        "MIME-Version: 1.0\r\n",
        "Content-Type: multipart/mixed; boundary=\"mix\"\r\n",
        "\r\n",
        "--mix\r\n",
        "Content-Type: multipart/related; boundary=\"rel\"\r\n",
        "\r\n",
        "--rel\r\n",
        "Content-Type: multipart/alternative; boundary=\"alt\"\r\n",
        "\r\n",
        "--alt\r\n",
        "Content-Type: text/plain; charset=utf-8\r\n",
        "\r\n",
        "Plain hello\r\n",
        "--alt\r\n",
        "Content-Type: text/html; charset=utf-8\r\n",
        "\r\n",
        "<p>HTML <img src=\"cid:logo@example.com\"/></p>\r\n",
        "--alt--\r\n",
        "--rel\r\n",
        "Content-Type: image/png; name=\"logo.png\"\r\n",
        "Content-Disposition: inline; filename=\"logo.png\"\r\n",
        "Content-ID: <logo@example.com>\r\n",
        "Content-Transfer-Encoding: base64\r\n",
        "\r\n",
        "iVBORw0KGgo=\r\n",
        "--rel--\r\n",
        "--mix\r\n",
        "Content-Type: application/pdf; name=\"report.pdf\"\r\n",
        "Content-Disposition: attachment; filename=\"report.pdf\"\r\n",
        "Content-Transfer-Encoding: base64\r\n",
        "\r\n",
        "JVBERi0xLjQK\r\n",
        "--mix--\r\n",
    );

    let mail = InboundMail::parse(raw.as_bytes()).expect("must parse");
    assert_eq!(mail.subject.as_deref(), Some("月度账单"));
    assert_eq!(mail.message_id.as_deref(), Some("msg-42@example.com"));
    assert_eq!(mail.from.len(), 1);
    assert_eq!(mail.from[0].address(), "alice@example.com");
    assert_eq!(mail.from[0].name(), Some("Alice"));
    assert_eq!(mail.to.len(), 1);
    assert_eq!(mail.to[0].address(), "bob@example.com");
    assert!(mail.date_rfc3339.is_some());
    assert!(mail.date_timestamp.is_some());
    assert_eq!(mail.text_body.as_deref(), Some("Plain hello"));
    assert_eq!(
        mail.html_body.as_deref(),
        Some("<p>HTML <img src=\"cid:logo@example.com\"/></p>")
    );
    assert_eq!(mail.attachments.len(), 1);
    assert_eq!(mail.attachments[0].filename.as_deref(), Some("report.pdf"));
    assert_eq!(mail.attachments[0].content_type, "application/pdf");
    assert_eq!(mail.attachments[0].data.as_ref(), b"%PDF-1.4\n");
    assert_eq!(mail.inline_assets.len(), 1);
    assert_eq!(mail.inline_assets[0].content_id, "logo@example.com");
    assert_eq!(mail.inline_assets[0].content_type, "image/png");
}

#[test]
fn decodes_gb18030_charset_to_utf8() {
    let mut raw = Vec::new();
    raw.extend_from_slice(
        b"From: a@example.com\r\nSubject: GBK\r\nContent-Type: text/plain; charset=gb18030\r\n\r\n",
    );
    raw.extend_from_slice(&[0xC4, 0xE3, 0xBA, 0xC3]);
    let mail = InboundMail::parse(&raw).expect("gb18030 must parse");
    assert_eq!(mail.text_body.as_deref(), Some("你好"));
}

#[test]
fn enforces_message_and_attachment_size_limits() {
    let raw = concat!(
        "From: a@example.com\r\n",
        "Subject: Big\r\n",
        "MIME-Version: 1.0\r\n",
        "Content-Type: multipart/mixed; boundary=\"b\"\r\n",
        "\r\n",
        "--b\r\n",
        "Content-Type: application/octet-stream; name=\"a.bin\"\r\n",
        "Content-Disposition: attachment; filename=\"a.bin\"\r\n",
        "Content-Transfer-Encoding: base64\r\n",
        "\r\n",
        "MTIzNDU2Nzg5MA==\r\n",
        "--b--\r\n",
    );

    let too_big_msg = InboundMail::parse_with_limits(
        raw.as_bytes(),
        &InboundMailLimits::new().with_max_message_bytes(32),
    )
    .unwrap_err();
    assert!(too_big_msg.to_string().contains("max_message_bytes"));

    let too_big_att = InboundMail::parse_with_limits(
        raw.as_bytes(),
        &InboundMailLimits::new().with_max_attachment_bytes(5),
    )
    .unwrap_err();
    assert!(too_big_att.to_string().contains("max_attachment_bytes"));

    let ok = InboundMail::parse_with_limits(
        raw.as_bytes(),
        &InboundMailLimits::new().with_max_attachment_bytes(10),
    )
    .unwrap();
    assert_eq!(ok.attachments[0].data.as_ref(), b"1234567890");
}
