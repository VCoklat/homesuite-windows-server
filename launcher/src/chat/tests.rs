use super::*;

#[test]
fn registrations() {
    let d = std::env::temp_dir().join(format!("hs-chat-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let f = d.join("x.yaml");
    // as the bridges write them, and as the launcher does
    std::fs::write(&f, "id: whatsapp\nurl: http://127.0.0.1:9412\nas_token: aaaaaaaaaaaaaaaaaaaa\nhs_token: \"bb\"\nsender_localpart: xyz\nrate_limited: false\nnamespaces:\n    users:\n        - regex: ^@whatsappbot:home\\.lan$\n          exclusive: true\n        - exclusive: false\n          regex: '@.*:home\\.lan'\n    rooms: []\nreceive_ephemeral: true\n").unwrap();
    let h = Helper::read(&f, "home.lan").unwrap();
    assert!(
        h.owns("@whatsappbot:home.lan") && h.owns("@xyz:home.lan") && !h.owns("@budi:home.lan")
    );
    assert!(h.may_be("@budi:home.lan") && !h.may_be("@budi:lain.id") && h.ephemeral);
    assert_eq!(
        (h.id.as_str(), h.hs_token.as_str(), h.url.as_str()),
        ("whatsapp", "bb", "http://127.0.0.1:9412")
    );
    std::fs::write(&f, "id: x\nas_token:\n").unwrap();
    assert!(Helper::read(&f, "home.lan").is_none());
    let _ = std::fs::remove_dir_all(d);
}
