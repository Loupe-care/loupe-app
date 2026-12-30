//! Ignored live integration smoke test against a running `loupe-server` instance.
//!
//! Run with:
//!   LOUPE_TEST_SERVER_URL=http://127.0.0.1:8080 \
//!   LOUPE_TEST_EMAIL=e2e@loupe.care \
//!   LOUPE_TEST_PASSWORD=e2e-strong-password-123 \
//!   cargo test --test live_server -- --ignored

use loupe_client_core::LoupeServerClient;

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

#[tokio::test]
#[ignore]
async fn live_server_smoke() {
    let url = std::env::var("LOUPE_TEST_SERVER_URL")
        .unwrap_or_else(|_| "http://127.0.0.1:8080".to_string());
    let email = std::env::var("LOUPE_TEST_EMAIL").expect("LOUPE_TEST_EMAIL not set");
    let password = std::env::var("LOUPE_TEST_PASSWORD").expect("LOUPE_TEST_PASSWORD not set");

    let mut client = LoupeServerClient::new(&url).expect("valid server URL");

    let caps = client
        .discover_capabilities()
        .await
        .expect("discover_capabilities");
    assert!(!caps.server_version.is_empty());

    let tokens = client.login(&email, &password).await.expect("login");
    assert!(!tokens.access_token.is_empty());

    let me = client.get_me().await.expect("get_me");
    assert_eq!(me.email, email);

    let devices = client.list_devices().await.expect("list_devices");
    assert!(!devices.is_empty(), "expected at least one claimed device");

    let sites = client.list_body_sites().await.expect("list_body_sites");
    assert!(!sites.is_empty(), "expected at least one body site");

    let captures = client.list_captures().await.expect("list_captures");
    assert!(!captures.is_empty(), "expected at least one capture");

    let filtered = client
        .list_captures_filtered(Some(&sites[0].id), None)
        .await
        .expect("list_captures_filtered");
    assert!(
        !filtered.is_empty(),
        "expected captures filtered by body site {}",
        sites[0].id
    );

    let target = &filtered[0];
    let results = client
        .get_capture_results(&target.id)
        .await
        .expect("get_capture_results");
    assert!(!results.results.is_empty(), "expected analysis results");
    let succeeded = results
        .results
        .iter()
        .find(|r| r.status == "succeeded")
        .expect("expected succeeded analysis result");

    if let Some(obj) = succeeded.artifacts_json.as_object() {
        assert!(!obj.is_empty(), "expected reconstructed PNG artifacts");
        for name in obj.keys() {
            let png = client
                .get_result_artifact(&target.id, &succeeded.id, name)
                .await
                .expect("get_result_artifact");
            assert!(
                png.starts_with(PNG_MAGIC),
                "artifact {name} did not start with PNG magic"
            );
        }
    } else {
        panic!("artifacts_json was not an object");
    }
}
