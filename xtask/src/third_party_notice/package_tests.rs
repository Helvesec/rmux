use super::tests::{cargo, write};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
#[cfg(unix)]
fn build_notices_survive_packaging_and_private_installation() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let root = repo.join("target/audit").join(format!(
        "notice-package-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    write(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"app\", \"crates/rmux-server\"]\nresolver = \"2\"\n",
    );
    write(&root, "app/Cargo.toml", "[package]\nname = \"notice-package-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\nlicense = \"MIT\"\n");
    write(
        &root,
        "app/LICENSE",
        "Copyright package fixture author\nPermission to redistribute fixture bytes\n",
    );
    write(&root, "app/src/main.rs", "fn main() {}\n");
    write(&root, "crates/rmux-server/Cargo.toml", "[package]\nname = \"rmux-server\"\nversion = \"0.1.0\"\nedition = \"2021\"\nlicense = \"MIT OR Apache-2.0\"\n");
    write(
        &root,
        "crates/rmux-server/src/lib.rs",
        "pub fn table() {}\n",
    );
    // Copy the actual package's notices, so a fixture cannot hide an omission
    // in the shipped source tree by supplying its own invented attribution.
    for path in super::license_files(&repo.join("crates/rmux-server")).unwrap() {
        fs::copy(
            &path,
            root.join("crates/rmux-server")
                .join(path.file_name().unwrap()),
        )
        .unwrap();
    }
    for name in ["LICENSE-MIT", "LICENSE-APACHE"] {
        fs::copy(repo.join(name), root.join(name)).unwrap();
    }
    let metadata = root.join("metadata.json");
    fs::write(
        &metadata,
        cargo(&root, &["metadata", "--offline", "--format-version=1"]),
    )
    .unwrap();
    let app_log = root.join("app.jsonl");
    fs::write(
        &app_log,
        cargo(
            &root,
            &[
                "build",
                "--offline",
                "--locked",
                "-p",
                "notice-package-fixture",
                "--message-format=json-render-diagnostics",
            ],
        ),
    )
    .unwrap();
    let app_notice = super::generate(&metadata, &[app_log], &repo.join("deny.toml")).unwrap();
    assert!(!app_notice.contains("Nicholas Marriott"));
    assert!(!app_notice.contains("Avi Halachmi"));
    let log = root.join("build.jsonl");
    fs::write(
        &log,
        cargo(
            &root,
            &[
                "build",
                "--offline",
                "--locked",
                "--message-format=json-render-diagnostics",
            ],
        ),
    )
    .unwrap();
    let notice = super::generate(
        &metadata,
        std::slice::from_ref(&log),
        &repo.join("deny.toml"),
    )
    .unwrap();
    assert!(notice.contains("Copyright package fixture author"));
    let table =
        fs::read_to_string(repo.join("crates/rmux-server/src/control_colours/report/x11/names.rs"))
            .unwrap();
    let header = table
        .strip_prefix("/*\n")
        .unwrap()
        .split_once(" */")
        .unwrap()
        .0;
    let upstream = header
        .lines()
        .map(|line| line.strip_prefix(" * ").unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        notice.contains(&upstream),
        "missing complete tmux table notice"
    );
    let server = notice.split("## rmux-server 0.1.0\n").nth(1).unwrap();
    for name in ["LICENSE-MIT", "LICENSE-APACHE"] {
        assert!(
            server.contains(&fs::read_to_string(repo.join(name)).unwrap()),
            "server lost inherited {name}"
        );
    }
    fs::write(root.join("NOTICE.txt"), notice).unwrap();
    let output = Command::new("python3")
        .arg(repo.join("tests/fixtures/installed_package_notices.py"))
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}\nfixture: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        root.display()
    );
}
