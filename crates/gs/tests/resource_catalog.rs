mod support;
use serde_json::Value;
use support::{Harness, stderr};

#[test]
fn builtin_help_is_local_profiled_and_tracks_implemented_operations() {
    let h = Harness::new();
    h.write("config.toml", "invalid configuration must never be read");
    for profile in [
        "gitstore-alpha9-2026-11-05",
        "gitstore-alpha12-2026-11-26",
        "gitstore-product-keyed-4b3641c2",
        "m0-2026-10-27",
    ] {
        let before = std::fs::read_dir(h.dir.path()).unwrap().count();
        let out = h.run(&["api-resources", "--profile", profile, "-o", "json"]);
        assert!(out.status.success(), "{}", stderr(&out));
        let catalog: Value = serde_json::from_slice(&out.stdout).unwrap();
        let catalog = &catalog["data"];
        assert_eq!(catalog["origin"], "local built-in");
        assert_eq!(catalog["profile"], profile);
        let entries = catalog["resources"].as_array().unwrap();
        assert_eq!(entries.len(), 6);
        let file = entries.iter().find(|item| item["name"] == "file").unwrap();
        assert_eq!(
            file["operations"]["readById"],
            profile != "m0-2026-10-27",
            "{profile}"
        );
        assert_eq!(
            file["operations"]["list"],
            matches!(
                profile,
                "gitstore-alpha12-2026-11-26" | "gitstore-product-keyed-4b3641c2"
            )
        );
        assert!(entries.iter().all(|item| item["operations"]["watch"]
            == (matches!(
                profile,
                "gitstore-alpha9-2026-11-05" | "gitstore-product-keyed-4b3641c2"
            ) && item["name"] != "collection"
                && (profile != "gitstore-alpha9-2026-11-05" || item["name"] != "product"))
            && item["operations"]["update"] == false
            && item["operations"]["watchById"] == false));
        let product = entries
            .iter()
            .find(|item| item["name"] == "product")
            .unwrap();
        if matches!(
            profile,
            "gitstore-alpha12-2026-11-26" | "gitstore-product-keyed-4b3641c2"
        ) {
            assert_eq!(product["operations"]["read"], true);
            assert_eq!(product["operations"]["create"], true);
            assert_eq!(
                product["fields"]["spec"]["fields"]["options"]["fields"]["key"]["type"],
                "String!"
            );
            assert_eq!(
                product["fields"]["spec"]["fields"]["options"]["fields"]["inline"]["fields"]["title"]
                    ["type"],
                "String!"
            );
            assert_eq!(
                product["fields"]["spec"]["fields"]["options"]["fields"]["inline"]["fields"]["dataType"]
                    ["type"],
                "ProductOptionDataType!"
            );
            assert_eq!(
                product["fields"]["spec"]["fields"]["options"]["fields"]["inline"]["fields"]["values"]
                    ["fields"]["key"]["type"],
                "String!"
            );
            assert_eq!(
                product["fields"]["spec"]["fields"]["options"]["fields"]["inline"]["fields"]["values"]
                    ["fields"]["title"]["type"],
                "String!"
            );
            assert_eq!(
                product["fields"]["spec"]["fields"]["options"]["fields"]["inline"]["fields"]["values"]
                    ["fields"]["key"]["type"],
                "String!"
            );
            assert_eq!(
                catalog["productSchemaRevision"],
                "4b3641c237bab2eb1f358e602d8b01eefd121d6c"
            );
        } else {
            assert_eq!(product["operations"]["read"], false);
            assert_eq!(product["operations"]["list"], false);
            assert_eq!(product["operations"]["create"], false);
            assert_eq!(product["fields"], serde_json::json!({}));
        }
        assert_eq!(std::fs::read_dir(h.dir.path()).unwrap().count(), before);
    }
    let out = h.run(&[
        "explain",
        "product.spec.title",
        "--profile",
        "gitstore-product-keyed-4b3641c2",
        "-o",
        "json",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    let value: Value = serde_json::from_slice(&out.stdout).unwrap();
    let value = &value["data"];
    assert_eq!(value["definition"]["type"], "String!");
    assert_eq!(value["definition"]["writable"], true);
    let out = h.run(&[
        "explain",
        "product.status.observedGeneration",
        "--profile",
        "gitstore-product-keyed-4b3641c2",
        "-o",
        "json",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["data"]["definition"]["writable"],
        false
    );
    assert_eq!(
        h.run(&[
            "explain",
            "product.spec.invented",
            "--profile",
            "gitstore-product-keyed-4b3641c2",
        ])
        .status
        .code(),
        Some(2)
    );
    assert_eq!(
        h.run(&["explain", "custom-resource"]).status.code(),
        Some(6)
    );
    let out = h.run(&[
        "explain",
        "product.spec.options.inline.values.key",
        "--profile",
        "gitstore-product-keyed-4b3641c2",
        "-o",
        "json",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    let value: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(value["data"]["definition"]["type"], "String!");
    assert_eq!(value["data"]["definition"]["writable"], true);

    let out = h.run(&["api-resources", "-o", "json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let catalog: Value = serde_json::from_slice(&out.stdout).unwrap();
    let catalog = &catalog["data"];
    assert_eq!(catalog["profile"], "gitstore-alpha12-2026-11-26");
    let product = catalog["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == "product")
        .unwrap();
    assert_eq!(product["operations"]["read"], true);
    assert_eq!(product["operations"]["list"], true);
    assert_eq!(product["operations"]["create"], true);
    assert_eq!(
        product["fields"]["spec"]["fields"]["options"]["fields"]["key"]["type"],
        "String!"
    );
    assert_eq!(
        catalog["productSchemaRevision"],
        "4b3641c237bab2eb1f358e602d8b01eefd121d6c"
    );

    for (path, expected_type) in [
        ("product.spec.options.key", "String!"),
        ("product.spec.options.inline.title", "String!"),
        (
            "product.spec.options.inline.dataType",
            "ProductOptionDataType!",
        ),
        ("product.spec.options.inline.values.key", "String!"),
        ("product.spec.options.inline.values.title", "String!"),
    ] {
        let out = h.run(&["explain", path, "-o", "json"]);
        assert!(out.status.success(), "{}", stderr(&out));
        let explain: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(explain["data"]["profile"], "gitstore-alpha12-2026-11-26");
        assert_eq!(explain["data"]["definition"]["type"], expected_type);
    }
}
