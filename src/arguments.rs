//! Reject unknown switches before any window, storage or worker is created.
pub fn validate<'a>(
    arguments: impl IntoIterator<Item = &'a str>,
    development: bool,
) -> Result<(), &'static str> {
    let arguments: Vec<_> = arguments.into_iter().collect();
    if arguments.contains(&"--qa-isolated")
        && !arguments
            .iter()
            .any(|a| matches!(*a, "--runtime-preview" | "--calculated-preview"))
    {
        return Err("QA isolation requires an explicit development data mode");
    }
    for arg in arguments {
        match arg {
            "--start-hidden"
            | "--offline"
            | "--smoke-test"
            | "--lifecycle-smoke-test"
            | "--app-alert-smoke-test"
            | "--placement-smoke-test"
            | "--capture-overlay"
            | "--audio-smoke-test"
            | "--notification-smoke-test"
            | "--notification-probe"
            | "--app-alert-probe"
            | "--quit-running"
            | "--register-development" => {}
            "--runtime-preview"
            | "--qa-isolated"
            | "--runtime-smoke-test"
            | "--interface-smoke-test"
            | "--alert-placement-smoke-test"
            | "--chaos-smoke-test"
            | "--pixel-smoke-test"
            | "--calculated-preview"
            | "--idle-profile"
            | "--audio-catalog-smoke-test"
            | "--audio-output-smoke-test"
            | "--update-check-smoke-test"
                if development => {}
            _ => return Err("Unsupported launch argument; no window or data profile was opened"),
        }
    }
    Ok(())
}
/// Only deliberate automation gets a process-local namespace. User previews
/// share the same desktop instance across executable versions and launch modes.
pub fn isolated_instance<'a>(arguments: impl IntoIterator<Item = &'a str>) -> bool {
    arguments.into_iter().any(|arg| {
        arg.ends_with("smoke-test")
            || matches!(
                arg,
                "--notification-probe" | "--app-alert-probe" | "--idle-profile" | "--qa-isolated"
            )
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn user_preview_modes_share_one_instance_and_only_explicit_qa_is_isolated() {
        assert!(!isolated_instance(["--calculated-preview", "--offline"]));
        assert!(!isolated_instance(["--runtime-preview"]));
        assert!(!isolated_instance(["--start-hidden"]));
        assert!(isolated_instance(["--calculated-preview", "--qa-isolated"]));
        assert!(isolated_instance(["--interface-smoke-test"]));
        assert!(validate(["--qa-isolated"], true).is_err());
        assert!(validate(["--qa-isolated", "--calculated-preview"], false).is_err());
        assert!(validate(["--qa-isolated", "--calculated-preview"], true).is_ok());
    }
    #[test]
    fn unsupported_probe_suffix_cannot_bypass_runtime_initialization() {
        assert!(validate(["--aladhan-live-probe"], true).is_err());
        assert!(validate(["--unknown-smoke-test"], true).is_err());
        assert!(validate(["--aladhan-cache-probe"], true).is_err());
        assert!(validate(["--calculated-preview", "--offline"], true).is_ok());
        assert!(validate(["--smoke-test", "--start-hidden"], false).is_ok());
        assert!(validate(["--runtime-preview"], false).is_err());
        assert!(validate(["--pixel-smoke-test"], false).is_err());
        assert!(validate(["--pixel-smoke-test"], true).is_ok());
        assert!(validate(["--alert-placement-smoke-test"], false).is_err());
        assert!(validate(["--alert-placement-smoke-test"], true).is_ok());
        assert!(validate(["--start-hidden"], false).is_ok());
        assert!(validate(["--quit-running"], false).is_ok());
        assert!(!isolated_instance(["--quit-running"]));
        assert!(validate(std::iter::empty(), false).is_ok());
    }
}
