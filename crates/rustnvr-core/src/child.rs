//! Programs RustNVR starts (FFmpeg, ffprobe).
//!
//! A RustNVR that restarted itself with Intel's OpenCL driver (the object
//! recognition on the graphics chip, `rustnvr-ai`) has the driver's
//! libraries first in `LD_LIBRARY_PATH`. They are for RustNVR alone: in
//! FFmpeg, the VAAPI driver of the same chip would load the driver's
//! `libigdgmm` instead of the system's and could fail. [`command`] gives a
//! program the environment RustNVR was first started with.

use std::ffi::{OsStr, OsString};

/// Set by a RustNVR that restarted itself with Intel's driver: the
/// `LD_LIBRARY_PATH` it had before (empty when there was none).
pub const LIBRARY_PATH_BEFORE: &str = "RUSTNVR_LD_LIBRARY_PATH_BEFORE";

/// A command for `program`, with the environment RustNVR was started with.
/// For a `tokio::process::Command`: `Command::from(command(program))`.
pub fn command(program: impl AsRef<OsStr>) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    for (key, value) in restored(std::env::var_os(LIBRARY_PATH_BEFORE)) {
        match value {
            Some(v) => cmd.env(key, v),
            None => cmd.env_remove(key),
        };
    }
    cmd
}

/// The variables to put back (`Some`) or remove (`None`), from the
/// `LD_LIBRARY_PATH` saved before the restart (`None`: no restart).
fn restored(before: Option<OsString>) -> Vec<(&'static str, Option<OsString>)> {
    let Some(before) = before else {
        return Vec::new();
    };
    vec![
        ("LD_LIBRARY_PATH", (!before.is_empty()).then_some(before)),
        ("OCL_ICD_VENDORS", None),
        (LIBRARY_PATH_BEFORE, None),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_get_the_environment_of_before_the_restart() {
        assert!(restored(None).is_empty());
        assert_eq!(
            restored(Some(OsString::new())),
            [
                ("LD_LIBRARY_PATH", None),
                ("OCL_ICD_VENDORS", None),
                (LIBRARY_PATH_BEFORE, None)
            ]
        );
        assert_eq!(
            restored(Some("/opt/lib".into()))[0],
            ("LD_LIBRARY_PATH", Some(OsString::from("/opt/lib")))
        );
        // Without a restart, nothing changes for the program.
        let cmd = command("ffmpeg");
        if std::env::var_os(LIBRARY_PATH_BEFORE).is_none() {
            assert_eq!(cmd.get_envs().count(), 0);
        }
    }
}
