mod support;
use gs::authoring::{parse, parse_for_profile};
use serde_json::json;
fn doc(kind: &str, extra: &str, body: &str) -> String {
    format!(
        "---\napiVersion: catalog.gitstore.dev/v1beta1\nkind: {kind}\nmetadata:\n  name: thing\n  namespace: shop\nspec:\n  title: Café\n{extra}---\n{body}"
    )
}
#[test]
fn exact_unicode_and_trailing_newlines() {
    for kind in ["Product", "CategoryTaxonomy"] {
        for body in ["", "é", "é\n", "é\n\n", "one\n---\ntwo\n"] {
            let a = parse(&doc(kind, "", body), Some("shop")).unwrap();
            assert_eq!(a.input["body"], body);
        }
    }
}
#[test]
fn rejects_output_fields_and_unknown_inputs() {
    for extra in ["status: {}\n", "spec2: {}\n", "body: illegal\n"] {
        assert!(parse(&doc("Product", extra, ""), Some("shop")).is_err());
    }
    assert!(parse(&doc("Product", "", ""), Some("other")).is_err());
    assert!(parse(&doc("Namespace", "", ""), Some("shop")).is_err());
}
#[test]
fn nested_types_and_duplicate_keys() {
    let text = doc("Product", "", "").replace(
        "title: Café",
        "title: Café\n  lifecycle:\n    state: INVALID",
    );
    assert!(parse(&text, Some("shop")).is_err());
    let text = doc("Product", "", "").replace("title: Café", "title: Café\n  title: again");
    assert!(parse(&text, Some("shop")).is_err());
}
#[test]
fn batch_count_limit_and_context_namespace_default() {
    let temp = tempfile::tempdir().unwrap();
    let p = temp.path().join("p.md");
    std::fs::write(&p, doc("Product", "", "")).unwrap();
    let files = vec![p.to_str().unwrap().to_string(); 100];
    assert!(gs::authoring::load(&files, Some("different-default"), false).is_ok());
    assert!(gs::authoring::load(&files, Some("different-explicit"), true).is_err());
    let files = vec![p.to_str().unwrap().to_string(); 101];
    assert!(gs::authoring::load(&files, Some("shop"), true).is_err());
}

#[test]
fn alpha12_product_options_preserve_keys_titles_and_category_reference() {
    let text = doc(
        "Product",
        "  categoryRef:\n    kind: CategoryTaxonomy\n    name: apparel\n    namespace: shop\n  options:\n    - key: size\n      inline:\n        title: Size\n        dataType: CHOICE\n        values:\n          - key: m\n            title: Medium\n          - key: xl\n            title: Extra large\n",
        "",
    );
    let document = parse_for_profile(&text, Some("shop"), true, Some(gs::config::ALPHA12)).unwrap();
    assert_eq!(
        document.input["spec"]["options"],
        json!([{"key":"size","inline":{"title":"Size","dataType":"CHOICE",
            "values":[{"key":"m","title":"Medium"},{"key":"xl","title":"Extra large"}]}}])
    );
    assert_eq!(
        document.input["spec"]["categoryRef"],
        json!({"kind":"CategoryTaxonomy","name":"apparel","namespace":"shop"})
    );
}

#[test]
fn product_input_uses_current_schema_without_profile_and_rejects_legacy_shape() {
    let legacy = doc(
        "Product",
        "  options:\n    - name: size\n      title: Size\n      values: [M, XL]\n",
        "",
    );
    assert!(parse(&legacy, Some("shop")).is_err());
    for profile in [
        Some(gs::config::ALPHA9),
        Some(gs::config::ALPHA12),
        Some("m0-2026-10-27"),
        None,
    ] {
        assert!(parse_for_profile(&legacy, Some("shop"), true, profile).is_err());
    }

    let keyed = doc(
        "Product",
        "  options:\n    - key: size\n      inline:\n        title: Size\n        dataType: CHOICE\n        values:\n          - key: m\n            title: Medium\n",
        "",
    );
    for profile in [
        Some(gs::config::ALPHA9),
        Some(gs::config::ALPHA12),
        Some("m0-2026-10-27"),
        None,
    ] {
        assert!(parse_for_profile(&keyed, Some("shop"), true, profile).is_ok());
    }
    assert!(
        parse_for_profile(
            &keyed.replace("dataType: CHOICE", "dataType: TEXT"),
            Some("shop"),
            true,
            Some(gs::config::ALPHA12)
        )
        .is_err()
    );
    assert!(
        parse_for_profile(
            &keyed.replace(
                "    - key: size",
                "    - key: size\n      reference: {name: demo}"
            ),
            Some("shop"),
            true,
            Some(gs::config::ALPHA12)
        )
        .is_err()
    );
}

#[test]
fn create_product_uses_current_schema_with_the_default_m0_context() {
    use support::Harness;
    use tiny_http::{Response, Server};

    let h = Harness::new();
    let server = Server::http("127.0.0.1:0").unwrap();
    h.configure(&format!("http://{}/graphql", server.server_addr()));
    let document = h.write(
        "product.md",
        &doc(
            "Product",
            "  options:\n    - key: size\n      inline:\n        title: Size\n        dataType: CHOICE\n        values:\n          - key: m\n            title: Medium\n",
            "",
        ),
    );
    let worker = std::thread::spawn(move || {
        let mut http_request = server.recv().unwrap();
        let mut body = String::new();
        http_request.as_reader().read_to_string(&mut body).unwrap();
        let envelope: serde_json::Value = serde_json::from_str(&body).unwrap();
        let product = &envelope["variables"]["input"]["spec"]["options"][0];
        assert_eq!(product["key"], "size");
        assert_eq!(product["inline"]["dataType"], "CHOICE");
        assert_eq!(product["inline"]["values"][0]["key"], "m");
        let query = envelope["query"].as_str().unwrap();
        assert!(query.contains("CreateProductInput"));
        assert!(!query.contains("options"));
        http_request
            .respond(Response::from_string(
                r#"{"data":{"createProduct":{"product":{"id":"gid://product/1","apiVersion":"catalog.gitstore.dev/v1beta1","kind":"Product","metadata":{"name":"thing","namespace":"shop","uid":"uid-1","resourceVersion":"rv-1","revision":"rev-1"}}}}}"#,
            ))
            .unwrap();
    });
    let output = h
        .credential_cmd("synthetic-only")
        .args(["create", "-f", document.to_str().unwrap(), "-o", "json"])
        .output()
        .unwrap();
    worker.join().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["data"]["items"][0]["submission"], "accepted");
}
