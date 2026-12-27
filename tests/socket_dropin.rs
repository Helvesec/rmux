#![cfg(unix)]

mod common;

use std::error::Error;
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::Path;
use std::process::{Command, Output};
use std::thread;
use std::time::{Duration, Instant};

use common::{assert_success, stderr, stdout, CliHarness};

#[track_caller]
fn assert_status_success(output: &Output) {
    assert_eq!(
        output.status.code(),
        Some(0),
        "expected successful command, got status {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        stdout(output),
        stderr(output)
    );
    assert!(stderr(output).is_empty(), "stderr should be empty");
}

#[test]
fn custom_socket_parent_0775_is_tmux_compatible_but_socket_stays_private(
) -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("socket-parent-0775")?;
    let parent = harness.tmpdir().join("project");
    fs::create_dir_all(&parent)?;
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o775))?;
    let socket = parent.join("rmux.sock");
    let socket_arg = socket.to_string_lossy().into_owned();

    let created = harness.run(&[
        "-S",
        socket_arg.as_str(),
        "new-session",
        "-d",
        "-s",
        "compat",
    ])?;
    assert_success(&created);
    assert_eq!(stderr(&created), "");

    let listed = harness.run(&[
        "-S",
        socket_arg.as_str(),
        "list-sessions",
        "-F",
        "#{session_name}",
    ])?;
    assert_status_success(&listed);
    assert_eq!(stdout(&listed).trim(), "compat");

    let metadata = fs::symlink_metadata(&socket)?;
    assert_eq!(
        metadata.mode() & 0o777,
        0o600,
        "bound custom sockets should still be owner-only"
    );

    let killed = harness.run(&["-S", socket_arg.as_str(), "kill-server"])?;
    assert_success(&killed);
    Ok(())
}

#[test]
fn socket_label_under_group_writable_tmpdir_still_uses_managed_private_dir(
) -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::for_socket_resolution("socket-label-0775")?;
    let root = harness.tmpdir().join("labels");
    fs::create_dir_all(&root)?;
    fs::set_permissions(&root, fs::Permissions::from_mode(0o775))?;

    let created = harness.run_with(
        &["-L", "dropin", "new-session", "-d", "-s", "label"],
        |cmd| {
            cmd.env("RMUX_TMPDIR", &root);
        },
    )?;
    assert_success(&created);
    assert_eq!(stderr(&created), "");

    let listed = harness.run_with(
        &["-L", "dropin", "list-sessions", "-F", "#{session_name}"],
        |cmd| {
            cmd.env("RMUX_TMPDIR", &root);
        },
    )?;
    assert_status_success(&listed);
    assert_eq!(stdout(&listed).trim(), "label");

    let user_id = unsafe { libc::geteuid() };
    let managed = root.join(format!("rmux-{user_id}"));
    let metadata = fs::symlink_metadata(&managed)?;
    assert_eq!(metadata.mode() & 0o777, 0o700);

    let killed = harness.run_with(&["-L", "dropin", "kill-server"], |cmd| {
        cmd.env("RMUX_TMPDIR", &root);
    })?;
    assert_success(&killed);
    Ok(())
}

#[test]
fn custom_socket_missing_parent_is_created_owner_only() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("socket-missing-parent")?;
    let parent = harness.tmpdir().join("missing").join("nested");
    let socket = parent.join("rmux.sock");
    let socket_arg = socket.to_string_lossy().into_owned();

    let created = harness.run(&[
        "-S",
        socket_arg.as_str(),
        "new-session",
        "-d",
        "-s",
        "created",
    ])?;
    assert_success(&created);
    assert_eq!(stderr(&created), "");

    let metadata = fs::symlink_metadata(&parent)?;
    assert_eq!(metadata.mode() & 0o777, 0o700);

    let killed = harness.run(&["-S", socket_arg.as_str(), "kill-server"])?;
    assert_success(&killed);
    Ok(())
}

#[test]
fn bare_relative_custom_socket_uses_current_directory() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("socket-bare-relative")?;
    let cwd = harness.tmpdir().join("cwd");
    fs::create_dir_all(&cwd)?;
    let socket = cwd.join("bare.sock");

    let created = harness.run_with(
        &["-S", "bare.sock", "new-session", "-d", "-s", "relative"],
        |cmd| {
            cmd.current_dir(&cwd);
        },
    )?;
    assert_success(&created);
    assert_eq!(stderr(&created), "");

    let listed = harness.run_with(
        &["-S", "bare.sock", "list-sessions", "-F", "#{session_name}"],
        |cmd| {
            cmd.current_dir(&cwd);
        },
    )?;
    assert_status_success(&listed);
    assert_eq!(stdout(&listed).trim(), "relative");

    let metadata = fs::symlink_metadata(&socket)?;
    assert_eq!(
        metadata.mode() & 0o777,
        0o600,
        "bare relative -S sockets should still be owner-only"
    );

    let killed = harness.run_with(&["-S", "bare.sock", "kill-server"], |cmd| {
        cmd.current_dir(&cwd);
    })?;
    assert_success(&killed);
    wait_for_path_absent(&socket)?;
    Ok(())
}

#[test]
fn version_branding_stays_rmux_for_rmux_binary_and_tmux_for_shim() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("version-shim")?;
    let shim = harness.tmpdir().join("tmux");
    symlink(
        rmux_os::build_identity::cargo_binary(env!("CARGO_BIN_EXE_rmux")),
        &shim,
    )?;

    for args in [&["-V"][..], &["-V", "-x"][..]] {
        let rmux = harness.run(args)?;
        assert_status_success(&rmux);
        assert_eq!(
            stdout(&rmux),
            format!("rmux {}\n", env!("CARGO_PKG_VERSION")),
            "args={args:?}"
        );
        assert!(!harness.socket_path().exists(), "args={args:?}");

        let tmux = Command::new(&shim)
            .args(args)
            .env("RMUX_TMPDIR", harness.tmpdir())
            .env_remove("RMUX")
            .env_remove("TMUX")
            .output()?;
        assert_status_success(&tmux);
        assert_eq!(stdout(&tmux), "tmux 3.4\n", "args={args:?}");
        assert!(!harness.socket_path().exists(), "args={args:?}");
    }
    Ok(())
}

#[test]
fn tmux_personality_keeps_long_version_rejection() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("long-version-shim")?;
    let shim = harness.tmpdir().join("tmux");
    symlink(
        rmux_os::build_identity::cargo_binary(env!("CARGO_BIN_EXE_rmux")),
        &shim,
    )?;
    for args in [
        &["--version"][..],
        &["--version", "-V"][..],
        &["-u", "--version"][..],
    ] {
        for internal_override in [false, true] {
            let mut command = Command::new(if internal_override {
                Path::new(rmux_os::build_identity::cargo_binary(env!(
                    "CARGO_BIN_EXE_rmux"
                )))
            } else {
                &shim
            });
            command
                .args(args)
                .env("RMUX_TMPDIR", harness.tmpdir())
                .env_remove("TMUX")
                .env_remove("TMUX_PANE");
            if internal_override {
                command.env("RMUX_INTERNAL_INVOKED_AS_TMUX", "1");
            } else {
                command.env_remove("RMUX_INTERNAL_INVOKED_AS_TMUX");
            }
            let actual = command.output()?;
            let rejected = harness.run(&["--nope"])?;
            assert_eq!(actual.status, rejected.status, "{args:?}");
            assert_eq!(actual.stdout, rejected.stdout, "{args:?}");
            assert_eq!(actual.stderr, rejected.stderr, "{args:?}");
        }
    }
    assert!(!harness.socket_path().exists());
    Ok(())
}

#[test]
fn doctor_tmux_dropin_reports_missing_shim_and_suggests_setup() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("doctor-tmux-dropin")?;

    let output = harness.run(&["doctor", "tmux-dropin"])?;

    assert_status_success(&output);
    let rendered = stdout(&output);
    assert!(rendered.contains("shim:        not detected   (argv[0]=rmux)"));
    assert!(rendered.contains("suggested:   ln -s $(command -v rmux) ~/.local/bin/tmux"));
    assert!(rendered.contains("setup:       rmux setup tmux-shim"));
    Ok(())
}

/// The product links the program it is running. A direct build runs Cargo's
/// file; an identity build runs a retained copy through a launcher, which is a
/// different program, so only the copy's bytes can prove it is Cargo's output.
#[track_caller]
fn assert_shim_reaches_executed_rmux(target: &Path) -> Result<(), Box<dyn Error>> {
    let cargo_output = env!("CARGO_BIN_EXE_rmux");
    let linked = fs::canonicalize(target)?;
    if rmux_os::build_identity::cargo_binary(cargo_output) == cargo_output {
        assert_eq!(linked, fs::canonicalize(cargo_output)?);
    } else {
        assert!(
            fs::read(&linked)? == fs::read(cargo_output)?,
            "shim target {} is not the bytes of Cargo's rmux at {cargo_output}",
            linked.display()
        );
    }
    Ok(())
}

#[test]
fn setup_tmux_shim_creates_local_bin_symlink() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("setup-tmux-shim")?;
    let home = harness.tmpdir().join("home");
    fs::create_dir_all(&home)?;

    let output = harness.run_with(&["setup", "tmux-shim"], |cmd| {
        cmd.env("HOME", &home);
    })?;

    assert_status_success(&output);
    assert!(stdout(&output).contains("created:"));
    let shim = home.join(".local").join("bin").join("tmux");
    assert_shim_reaches_executed_rmux(&fs::read_link(&shim)?)?;

    let tmux = Command::new(&shim)
        .arg("-S")
        .arg(harness.socket_path())
        .arg("-V")
        .output()?;
    assert_status_success(&tmux);
    assert_eq!(stdout(&tmux), "tmux 3.4\n");
    Ok(())
}

fn package_fixture_executable(harness: &CliHarness) -> Result<std::path::PathBuf, Box<dyn Error>> {
    let home = harness.tmpdir().join("direct-home");
    let output = harness.run_with(&["setup", "tmux-shim"], |cmd| {
        cmd.env("HOME", &home);
    })?;
    assert_status_success(&output);
    let binary = fs::read_link(home.join(".local/bin/tmux"))?;
    assert_shim_reaches_executed_rmux(&binary)?;
    Ok(binary)
}

#[test]
fn setup_tmux_shim_targets_stable_rmux_invocation_path() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("setup-tmux-shim-stable-target")?;
    let home = harness.tmpdir().join("home");
    let profile_bin = harness.tmpdir().join("profile").join("bin");
    fs::create_dir_all(&home)?;
    fs::create_dir_all(&profile_bin)?;
    let profile_rmux = profile_bin.join("rmux");
    symlink(package_fixture_executable(&harness)?, &profile_rmux)?;

    let stale_launcher = harness.tmpdir().join("old-launcher");
    fs::write(&stale_launcher, b"another installation")?;
    let output = Command::new("rmux")
        .arg("-S")
        .arg(harness.socket_path())
        .args(["setup", "tmux-shim"])
        .env("HOME", &home)
        .env("PATH", &profile_bin)
        .env("RMUX_INTERNAL_PUBLIC_BINARY_PATH", stale_launcher)
        .output()?;

    assert_status_success(&output);
    let shim = home.join(".local").join("bin").join("tmux");
    assert_eq!(
        fs::read_link(&shim)?,
        profile_rmux,
        "the shim should follow a stable package/profile entrypoint across upgrades"
    );
    Ok(())
}

#[test]
fn setup_tmux_shim_uses_the_launcher_and_original_argv() -> Result<(), Box<dyn Error>> {
    use std::os::unix::process::CommandExt;

    let harness = CliHarness::new("setup-tmux-shim-handoff")?;
    let helper = package_fixture_executable(&harness)?;
    let launcher = harness.tmpdir().join("launcher");
    fs::copy(&helper, &launcher)?;
    let alias = harness.tmpdir().join("rmux");
    symlink(&launcher, &alias)?;
    let home = harness.tmpdir().join("home");
    let output = Command::new(&helper)
        .arg0(&launcher)
        .arg("__rmux-internal-full-helper")
        .arg(&alias)
        .arg("-S")
        .arg(harness.socket_path())
        .args(["setup", "tmux-shim"])
        .env("HOME", &home)
        .env("RMUX_TMPDIR", harness.tmpdir())
        .env("RMUX_INTERNAL_PUBLIC_BINARY_PATH", &helper)
        .output()?;
    assert_status_success(&output);
    assert_eq!(fs::read_link(home.join(".local/bin/tmux"))?, alias);
    Ok(())
}

#[test]
fn setup_tmux_shim_refreshes_previous_homebrew_binary() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("setup-tmux-shim-refresh-homebrew")?;
    let home = harness.tmpdir().join("home");
    let bin = home.join(".local").join("bin");
    let cellar = harness
        .tmpdir()
        .join("homebrew")
        .join("Cellar")
        .join("rmux");
    let old_store = cellar.join("0.8.0").join("bin");
    let current_store = cellar.join("0.9.0").join("bin");
    fs::create_dir_all(&bin)?;
    fs::create_dir_all(&old_store)?;
    fs::create_dir_all(&current_store)?;
    let old_rmux = old_store.join("rmux");
    let current_rmux = current_store.join("rmux");
    let image = package_fixture_executable(&harness)?;
    fs::copy(&image, &old_rmux)?;
    fs::copy(&image, &current_rmux)?;
    let shim = bin.join("tmux");
    symlink(&old_rmux, &shim)?;

    let output = Command::new(&current_rmux)
        .arg("-S")
        .arg(harness.socket_path())
        .args(["setup", "tmux-shim"])
        .env("HOME", &home)
        .output()?;

    assert_status_success(&output);
    assert!(stdout(&output).contains("updated:"));
    assert_ne!(fs::read_link(&shim)?, old_rmux);
    assert_eq!(fs::read_link(&shim)?, current_rmux);

    fs::remove_file(&shim)?;
    symlink(&old_rmux, &shim)?;
    fs::remove_file(&old_rmux)?;
    let dangling_output = Command::new(&current_rmux)
        .arg("-S")
        .arg(harness.socket_path())
        .args(["setup", "tmux-shim"])
        .env("HOME", &home)
        .output()?;

    assert_status_success(&dangling_output);
    assert!(stdout(&dangling_output).contains("updated:"));
    assert_eq!(fs::read_link(&shim)?, current_rmux);
    Ok(())
}

#[test]
fn setup_tmux_shim_refreshes_previous_nix_store_binary() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("setup-tmux-shim-refresh-nix")?;
    let home = harness.tmpdir().join("home");
    let bin = home.join(".local").join("bin");
    let store = harness.tmpdir().join("nix").join("store");
    let old_store = store
        .join("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-rmux-0.8.0")
        .join("bin");
    let current_store = store
        .join("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-rmux-0.9.0")
        .join("bin");
    fs::create_dir_all(&bin)?;
    fs::create_dir_all(&old_store)?;
    fs::create_dir_all(&current_store)?;
    let old_rmux = old_store.join("rmux");
    let current_rmux = current_store.join("rmux");
    let image = package_fixture_executable(&harness)?;
    fs::copy(&image, &old_rmux)?;
    fs::copy(&image, &current_rmux)?;
    let shim = bin.join("tmux");
    symlink(&old_rmux, &shim)?;

    let output = Command::new(&current_rmux)
        .arg("-S")
        .arg(harness.socket_path())
        .args(["setup", "tmux-shim"])
        .env("HOME", &home)
        .output()?;

    assert_status_success(&output);
    assert!(stdout(&output).contains("updated:"));
    assert_eq!(fs::read_link(&shim)?, current_rmux);
    Ok(())
}

#[test]
fn setup_tmux_shim_does_not_replace_unrelated_symlink() -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("setup-tmux-shim-unrelated")?;
    let home = harness.tmpdir().join("home");
    let bin = home.join(".local").join("bin");
    fs::create_dir_all(&bin)?;
    let unrelated = harness.tmpdir().join("attacker").join("rmux");
    fs::create_dir_all(unrelated.parent().expect("attacker path has parent"))?;
    fs::write(&unrelated, b"not rmux")?;
    let shim = bin.join("tmux");
    symlink(&unrelated, &shim)?;

    let output = harness.run_with(&["setup", "tmux-shim"], |cmd| {
        cmd.env("HOME", &home);
    })?;

    assert!(!output.status.success());
    assert!(stderr(&output).contains("refusing to overwrite"));
    assert_eq!(fs::read_link(&shim)?, unrelated);
    Ok(())
}

#[test]
fn explicit_dev_null_config_is_silent_and_not_recorded_as_config_error(
) -> Result<(), Box<dyn Error>> {
    let harness = CliHarness::new("dev-null-config")?;
    let created = harness.run(&["-f", "/dev/null", "new-session", "-d", "-s", "nullcfg"])?;
    assert_success(&created);
    assert_eq!(stderr(&created), "");

    let messages = harness.run(&["show-messages"])?;
    let combined = format!("{}{}", stdout(&messages), stderr(&messages));
    assert!(
        !combined.contains("/dev/null") && !combined.contains("config error"),
        "unexpected config message: {combined:?}"
    );
    Ok(())
}

fn wait_for_path_absent(path: &Path) -> Result<(), Box<dyn Error>> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while path.exists() {
        if Instant::now() >= deadline {
            return Err(format!("timed out waiting for '{}' to disappear", path.display()).into());
        }
        thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}
