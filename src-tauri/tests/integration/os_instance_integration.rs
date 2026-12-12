use latentmail_lib::os::{deeplink, instance::has_arguments};

#[test]
fn identifies_a_second_launch_with_arguments() {
    assert!(!has_arguments(&["LatentMail".to_owned()]));
    assert!(has_arguments(&[
        "LatentMail".to_owned(),
        "mailto:a@example.com".to_owned()
    ]));
}

#[test]
fn parses_a_mailto_link() {
    let link =
        "mailto:to@example.com?cc=cc%40example.com&bcc=bcc%40example.com&subject=Hello&body=Line%201";
    assert_eq!(
        deeplink::parse(link).unwrap(),
        deeplink::Mailto {
            to: vec!["to@example.com".to_owned()],
            cc: vec!["cc@example.com".to_owned()],
            bcc: vec!["bcc@example.com".to_owned()],
            subject: "Hello".to_owned(),
            body: "Line 1".to_owned(),
        }
    );
}

#[test]
fn rejects_non_mailto_urls() {
    assert!(deeplink::parse("https://example.com").is_none());
    assert!(deeplink::parse("--flag").is_none());
}
