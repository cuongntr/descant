//! The committed schema equals the one generated from the types (D-007). To accept a change,
//! run `DESCANT_BLESS=1 cargo test -p descant-protocol --test schema` and commit the file.

use std::path::Path;

#[test]
fn the_committed_schema_is_generated_from_the_types() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/control.schema.json");
    let generated =
        serde_json::to_string_pretty(&descant_protocol::schema::document()).unwrap() + "\n";
    if std::env::var_os("DESCANT_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &generated).unwrap();
        return;
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        committed == generated,
        "schema/control.schema.json differs from the types; regenerate it with \
         DESCANT_BLESS=1 cargo test -p descant-protocol --test schema"
    );
}

#[test]
fn every_method_has_a_result_in_the_schema() {
    let document = descant_protocol::schema::document();
    let results = document["results"].as_object().unwrap();
    for method in ["hello", "daemon.status", "daemon.stop", "send"] {
        assert!(results.contains_key(method), "{method}");
    }
}
