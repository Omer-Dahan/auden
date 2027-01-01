//! Only this crate may depend on the HTTP client.

use std::fs;
use std::path::Path;

#[test]
fn no_other_manifest_names_the_http_client() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut manifests = vec![root.join("Cargo.toml")];
    for entry in fs::read_dir(root.join("crates")).unwrap() {
        manifests.push(entry.unwrap().path().join("Cargo.toml"));
    }
    for manifest in manifests {
        let text = fs::read_to_string(&manifest).unwrap();
        let own = manifest.parent().unwrap().ends_with("ai");
        assert_eq!(text.contains("ureq"), own, "{}", manifest.display());
    }
}
