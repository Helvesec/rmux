use super::*;

struct Fixture {
    store: StateStore,
}

impl Fixture {
    fn new() -> io::Result<Self> {
        let integrity = current_integrity_label()?;
        let key = endpoint_key(OsStr::new("default"), "S-1-5-21-test", integrity);
        let root = std::env::temp_dir().join(format!("rmux-discovery-{}", random_nonce()?));
        Ok(Self {
            store: StateStore {
                state_path: root.join(format!("{key}.state")),
                lock_path: root.join(format!("{key}.lock")),
                root,
                key,
                integrity,
            },
        })
    }

    fn resolve(&self) -> io::Result<LocalEndpoint> {
        let endpoint =
            discover_default_in_store("S-1-5-21-test", self.store.integrity, &self.store)?;
        let pipe = endpoint.as_pipe_name().to_string_lossy();
        assert!(pipe.starts_with(r"\\.\pipe\rmux-"));
        Ok(endpoint)
    }

    fn seed(&self, phase: EndpointPhase, live: bool) -> io::Result<EndpointRecord> {
        ensure_private_directory(&self.store.root, self.store.integrity)?;
        let _lock = self.store.lock()?;
        let record = EndpointRecord {
            phase,
            key: self.store.key.clone(),
            nonce: random_nonce()?,
            // A v1 record has no bridge. Passive discovery must not repair it.
            legacy_component: None,
            process: if live {
                current_process_stamp()?
            } else {
                ProcessStamp {
                    pid: u32::MAX,
                    created: 1,
                }
            },
        };
        self.store.write_record(&record)?;
        Ok(record)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.store.root);
    }
}

#[test]
fn default_discovery_does_not_create_an_absent_runtime() -> io::Result<()> {
    let fixture = Fixture::new()?;
    assert!(!fixture.store.root.exists());
    let endpoint = fixture.resolve()?;
    assert!(endpoint.as_path().to_string_lossy().contains("-g-"));
    assert!(!fixture.store.root.exists(), "discovery created a runtime");
    Ok(())
}

#[test]
fn default_discovery_preserves_state_and_lock_bytes_for_every_phase() -> io::Result<()> {
    for phase in [
        EndpointPhase::Resolved,
        EndpointPhase::Starting,
        EndpointPhase::Running,
        EndpointPhase::Stopped,
    ] {
        for live in [false, true] {
            let fixture = Fixture::new()?;
            let record = fixture.seed(phase, live)?;
            let state_before = std::fs::read(&fixture.store.state_path)?;
            let lock_before = std::fs::read(&fixture.store.lock_path)?;
            let endpoint = fixture.resolve()?;
            assert_eq!(
                std::fs::read(&fixture.store.state_path)?,
                state_before,
                "discovery rewrote {phase:?}, live={live}"
            );
            assert_eq!(std::fs::read(&fixture.store.lock_path)?, lock_before);
            assert_eq!(std::fs::read_dir(&fixture.store.root)?.count(), 2);
            let original =
                managed_endpoint_from_parts("S-1-5-21-test", fixture.store.integrity, &record);
            if live && phase != EndpointPhase::Stopped {
                assert_eq!(endpoint, original);
            } else {
                assert_ne!(endpoint, original, "dead/stopped generation was reused");
            }
        }
    }
    Ok(())
}

#[test]
fn default_discovery_does_not_create_a_missing_record_or_lock() -> io::Result<()> {
    let fixture = Fixture::new()?;
    ensure_private_directory(&fixture.store.root, fixture.store.integrity)?;
    fixture.resolve()?;
    assert_eq!(std::fs::read_dir(&fixture.store.root)?.count(), 0);
    Ok(())
}

#[test]
fn default_discovery_preserves_a_malformed_record() -> io::Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed(EndpointPhase::Resolved, true)?;
    let mut file = open_private_file(
        &fixture.store.state_path,
        fixture.store.integrity,
        FileDisposition::OpenOrCreate,
    )?
    .expect("existing fixture record");
    file.set_len(0)?;
    file.write_all(b"invalid record")?;
    drop(file);
    let before = std::fs::read(&fixture.store.state_path)?;
    assert_eq!(
        fixture.resolve().unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(std::fs::read(&fixture.store.state_path)?, before);
    Ok(())
}

#[test]
fn passive_default_candidate_retains_legacy_guard_at_reservation() -> io::Result<()> {
    let fixture = Fixture::new()?;
    let components = ManagedComponents {
        sid: "S-1-5-21-test".to_owned(),
        integrity: fixture.store.integrity,
        key: fixture.store.key.clone(),
        nonce: random_nonce()?,
    };
    assert_eq!(
        default_legacy_component(&components).as_deref(),
        Some("default")
    );
    let named = ManagedComponents {
        key: endpoint_key(
            OsStr::new("private-named"),
            &components.sid,
            components.integrity,
        ),
        ..components
    };
    assert_eq!(default_legacy_component(&named), None);
    Ok(())
}
