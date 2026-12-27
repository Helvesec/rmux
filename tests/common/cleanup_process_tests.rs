use super::*;
use std::fs;
use std::os::unix::fs::MetadataExt;

#[test]
fn retained_copy_uses_verified_selection_instead_of_cargo_inode() {
    let root = super::super::unique_tmpdir("retained-cleanup");
    fs::create_dir_all(&root).unwrap();
    let cargo = root.join("cargo-output");
    let retained = root.join("retained-output");
    fs::write(&cargo, b"compiler bytes").unwrap();
    fs::copy(&cargo, &retained).unwrap();
    assert_ne!(
        fs::metadata(&cargo).unwrap().ino(),
        fs::metadata(&retained).unwrap().ino()
    );
    let accepted = executable_matches(&retained, &[cargo.to_str().unwrap()], |program| {
        assert!(program == cargo || program == retained);
        Ok(retained.clone())
    });
    fs::remove_dir_all(root).unwrap();
    assert!(
        accepted,
        "verified retained producer must survive a distinct Cargo inode"
    );
}

#[test]
fn rejected_process_or_different_verified_selection_cannot_match() {
    let root = super::super::unique_tmpdir("rejected-cleanup");
    fs::create_dir_all(&root).unwrap();
    let cargo = root.join("cargo-output");
    let foreign = root.join("foreign-output");
    fs::write(&cargo, b"same bytes").unwrap();
    fs::copy(&cargo, &foreign).unwrap();
    assert!(!executable_matches(
        &cargo,
        &[cargo.to_str().unwrap()],
        |_| {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "unverified",
            ))
        }
    ));
    assert!(!executable_matches(
        &foreign,
        &[cargo.to_str().unwrap()],
        |path| { Ok(PathBuf::from(path)) }
    ));
    fs::remove_dir_all(root).unwrap();
}
