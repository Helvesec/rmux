use super::tests::write;
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const NOTICE: &str = include_str!("../../../crates/rmux-server/NOTICE");

fn fixture() -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("target/audit")
        .join(format!(
            "notice-attribution-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    fs::create_dir_all(&root).unwrap();
    root
}

#[test]
fn generated_notice_preserves_tmux_attribution_and_inherited_licenses() {
    let source =
        include_str!("../../../crates/rmux-server/src/control_colours/report/x11/names.rs");
    let header = source
        .split_once(" */")
        .unwrap()
        .0
        .lines()
        .skip(1)
        .map(|line| {
            line.strip_prefix(" * ")
                .or_else(|| line.strip_prefix(" *"))
                .unwrap()
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    assert_eq!(NOTICE.split_once("\n\n").unwrap().1, header);
    assert!(NOTICE.contains("Copyright (c) 2008 Nicholas Marriott"));
    assert!(NOTICE.contains("Copyright (c) 2016 Avi Halachmi"));

    let root = fixture();
    write(&root, "LICENSE-MIT", include_str!("../../../LICENSE-MIT"));
    write(
        &root,
        "LICENSE-APACHE",
        include_str!("../../../LICENSE-APACHE"),
    );
    write(&root, "crates/rmux-server/NOTICE", NOTICE);
    write(&root, "deny.toml", "[licenses]\nallow = [\"MIT\"]\n");
    let package = json!({
        "id": "notice-fixture", "name": "rmux-server", "version": "0.0.0",
        "license": "MIT", "source": null, "license_file": null,
        "manifest_path": root.join("crates/rmux-server/Cargo.toml")
    });
    write(
        &root,
        "metadata.json",
        &json!({"workspace_root": root, "packages": [package]}).to_string(),
    );
    // Synthetic completed-build events exercise generation without compiling a fixture.
    let artifact = json!({
        "reason": "compiler-artifact", "package_id": "notice-fixture",
        "profile": {"test": false}, "features": [], "executable": "fixture-bin",
        "target": {"name": "fixture-bin", "kind": ["bin"]}
    });
    write(
        &root,
        "build.jsonl",
        &format!("{artifact}\n{{\"reason\":\"build-finished\",\"success\":true}}\n"),
    );
    let generate = || {
        super::generate(
            &root.join("metadata.json"),
            &[root.join("build.jsonl")],
            &root.join("deny.toml"),
        )
        .unwrap()
    };
    let notice = generate();
    for text in [
        NOTICE,
        include_str!("../../../LICENSE-MIT"),
        include_str!("../../../LICENSE-APACHE"),
    ] {
        assert!(notice.contains(text));
    }
    assert!(notice.contains("--- crates/rmux-server/NOTICE ---"));
    assert_eq!(notice, generate());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn notice_supplement_keeps_workspace_and_registry_selection_boundaries() {
    let root = fixture();
    let workspace = root.join("workspace");
    write(&workspace, "LICENSE", "workspace license\n");
    for (directory, source, local_files, expected) in [
        ("workspace/empty", None, vec![], vec!["workspace license\n"]),
        (
            "workspace/notice",
            None,
            vec![("NOTICE", "local notice\n")],
            vec!["local notice\n", "workspace license\n"],
        ),
        (
            "workspace/licensed",
            None,
            vec![("NOTICE", "local notice\n"), ("LICENSE", "local license\n")],
            vec!["local license\n", "local notice\n"],
        ),
        (
            "external",
            None,
            vec![("NOTICE", "external notice\n")],
            vec!["external notice\n"],
        ),
        (
            "workspace/registry",
            Some("registry+fixture"),
            vec![("NOTICE", "registry notice\n")],
            vec!["registry notice\n"],
        ),
    ] {
        let directory = root.join(directory);
        fs::create_dir_all(&directory).unwrap();
        for (name, text) in local_files {
            write(&directory, name, text);
        }
        let package = json!({
            "name": "fixture", "source": source, "license_file": null,
            "manifest_path": directory.join("Cargo.toml")
        });
        let texts = super::upstream_texts(&package, &workspace).unwrap();
        let actual: std::collections::BTreeSet<_> =
            texts.iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(
            actual,
            expected.into_iter().collect(),
            "{}",
            directory.display()
        );
    }
    fs::remove_dir_all(root).unwrap();
}
