#[path = "support/python3.rs"]
mod python3;

#[test]
fn manual_controller_ci_preserves_exhaustive_canonical_boundaries() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = python3::command()
        .arg(root.join("scripts/release/test_premerge_evidence.py"))
        .args([
            "EvidenceTest.test_controller_manual_run_keeps_the_full_fast_job_contract",
            "EvidenceTest.test_controller_recovery_reuses_exact_run_and_committed_contract_verification",
        ])
        .current_dir(root)
        .output()
        .expect("run manual controller CI regressions");
    assert!(
        output.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
