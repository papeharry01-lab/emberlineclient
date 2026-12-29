/// Opening librespot's HTTPS client crashed when two TLS backends were compiled in.
#[test]
fn librespot_https_client_does_not_crash() {
    // What main() does at start-up.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let client = librespot::core::http_client::HttpClient::new(None);
        let request = http::Request::get("https://127.0.0.1:1/").body(Default::default()).unwrap();
        let _ = client.request(request).await; // refused is fine, a panic is not
    });
}

/// The app's own downloads (lyrics, covers) must find the same backend.
#[test]
fn downloads_do_not_crash() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let _ = ureq::get("https://127.0.0.1:1/").call();
}
