//! Write-only native clipboard destinations, resolved from the emitting pane's environment.

use std::ffi::OsString;

/// One local clipboard destination. No read operation is provided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardDestination {
    #[cfg(unix)]
    program: &'static str,
    #[cfg(unix)]
    arguments: &'static [&'static str],
    #[cfg(unix)]
    environment: Vec<(OsString, OsString)>,
}

impl ClipboardDestination {
    /// Resolve ordered destinations without consulting the daemon's environment.
    /// A failed Wayland attempt may fall back to the same pane's X11 display.
    pub fn for_environment(environment: &[(OsString, OsString)]) -> Vec<Self> {
        #[cfg(unix)]
        {
            let environment: Vec<_> = environment
                .iter()
                .filter(|(name, _)| {
                    matches!(
                        name.to_str(),
                        Some(
                            "PATH"
                                | "DISPLAY"
                                | "WAYLAND_DISPLAY"
                                | "XDG_RUNTIME_DIR"
                                | "XAUTHORITY"
                                | "HOME"
                        )
                    )
                })
                .cloned()
                .collect();
            #[cfg(target_os = "macos")]
            {
                vec![Self {
                    program: "/usr/bin/pbcopy",
                    arguments: &[],
                    environment,
                }]
            }
            #[cfg(not(target_os = "macos"))]
            {
                let value = |key: &str| {
                    environment
                        .iter()
                        .find(|(name, _)| name == key)
                        .map(|(_, value)| value.as_os_str())
                        .filter(|value| !value.is_empty())
                };
                let mut destinations = Vec::new();
                if value("WAYLAND_DISPLAY").is_some_and(|display| {
                    std::path::Path::new(display).is_absolute()
                        || value("XDG_RUNTIME_DIR")
                            .is_some_and(|dir| std::path::Path::new(dir).is_absolute())
                }) {
                    destinations.push(Self {
                        program: "wl-copy",
                        arguments: &["--type", "text/plain;charset=utf-8"],
                        environment: environment.clone(),
                    });
                }
                if value("DISPLAY").is_some() {
                    destinations.push(Self {
                        program: "xclip",
                        arguments: &["-selection", "clipboard", "-in"],
                        environment,
                    });
                }
                destinations
            }
        }
        #[cfg(windows)]
        {
            let _ = environment;
            vec![Self {}]
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = environment;
            Vec::new()
        }
    }

    /// Build a write-only helper command with only the pane's display context.
    #[cfg(unix)]
    pub fn command(&self) -> std::process::Command {
        let mut command = std::process::Command::new(self.program);
        command
            .args(self.arguments)
            .env_clear()
            .envs(self.environment.iter().cloned());
        #[cfg(target_os = "macos")]
        command.env("LC_CTYPE", "UTF-8");
        command
    }

    /// Replace the Windows Unicode clipboard. Never reads clipboard contents.
    #[cfg(windows)]
    pub fn write_text(&self, text: &str) -> std::io::Result<()> {
        windows::write_text(text)
    }
}

#[cfg(windows)]
mod windows;

#[cfg(all(test, unix, not(target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn destinations_use_only_the_supplied_display_context() {
        assert!(ClipboardDestination::for_environment(&[]).is_empty());
        let pairs = [
            ("WAYLAND_DISPLAY", "wayland-controlled"),
            ("XDG_RUNTIME_DIR", "/controlled"),
            ("DISPLAY", ":controlled"),
            ("PRIVATE_SECRET", "excluded"),
        ];
        let pairs: Vec<_> = pairs
            .into_iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect();
        let destinations = ClipboardDestination::for_environment(&pairs);
        assert_eq!(destinations.len(), 2);
        assert_eq!(destinations[0].program, "wl-copy");
        assert_eq!(destinations[1].program, "xclip");
        assert!(!destinations[0]
            .environment
            .iter()
            .any(|(k, _)| k == "PRIVATE_SECRET"));
        let unusable = vec![("WAYLAND_DISPLAY".into(), "relative".into())];
        assert!(ClipboardDestination::for_environment(&unusable).is_empty());
    }
}
