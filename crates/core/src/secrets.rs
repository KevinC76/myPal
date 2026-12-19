//! Secrets in the macOS Keychain; Windows Credential Manager (F7-AC1, F10-AC5).
//!
//! On macOS they go through `/usr/bin/security`. The item's ACL trusts that stable signed binary,
//! so rebuilding myPal never triggers Keychain prompts. Values go over stdin (`security -i`), never
//! argv. On Windows they go through the `keyring` crate.
//! `MYPAL_<NAME>` env vars override (CI, tests): `meridian-key` -> `MYPAL_MERIDIAN_KEY`.
use anyhow::Result;

const SERVICE: &str = "mypal";

fn env_name(name: &str) -> String {
    let base = name.split(':').next().unwrap_or(name);
    format!("MYPAL_{}", base.to_uppercase().replace('-', "_"))
}

/// Keychain account for the Meridian key of one endpoint (bundled and remote stacks differ).
pub fn meridian_account(url: &str) -> String {
    format!("meridian-key:{}", url.trim_end_matches('/'))
}

pub fn get(name: &str) -> Option<String> {
    if let Ok(v) = std::env::var(env_name(name)) {
        return Some(v);
    }
    os::get(name)
}

pub fn set(name: &str, value: &str) -> Result<()> {
    os::set(name, value)
}

pub fn delete(name: &str) {
    os::delete(name)
}

/// Not Windows: the macOS Keychain helper, as before.
#[cfg(not(windows))]
mod os {
    use super::SERVICE;
    use anyhow::{bail, Result};
    use std::io::Write;
    use std::process::{Command, Stdio};

    pub fn get(name: &str) -> Option<String> {
        let out = Command::new("/usr/bin/security")
            .args(["find-generic-password", "-s", SERVICE, "-a", name, "-w"])
            .stderr(Stdio::null())
            .output()
            .ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    pub fn set(name: &str, value: &str) -> Result<()> {
        if value.contains(['"', '\n', '\\']) || name.contains([' ', '"']) {
            bail!("secret contains characters the Keychain helper does not accept");
        }
        let mut child = Command::new("/usr/bin/security")
            .arg("-i")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        writeln!(
            child.stdin.take().unwrap(),
            "add-generic-password -U -s {SERVICE} -a {name} -T /usr/bin/security -w \"{value}\""
        )?;
        if !child.wait()?.success() {
            bail!("could not store {name} in the Keychain");
        }
        Ok(())
    }

    pub fn delete(name: &str) {
        let _ = Command::new("/usr/bin/security")
            .args(["delete-generic-password", "-s", SERVICE, "-a", name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// Windows Credential Manager through `keyring`.
#[cfg(windows)]
mod os {
    use super::SERVICE;
    use anyhow::{anyhow, Result};
    use keyring::Entry;

    pub fn get(name: &str) -> Option<String> {
        Entry::new(SERVICE, name).ok()?.get_password().ok()
    }

    pub fn set(name: &str, value: &str) -> Result<()> {
        Entry::new(SERVICE, name)
            .and_then(|e| e.set_password(value))
            .map_err(|e| anyhow!("could not store {name} in the Windows Credential Manager: {e}"))
    }

    pub fn delete(name: &str) {
        let _ = Entry::new(SERVICE, name).and_then(|e| e.delete_credential());
    }
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn credential_round_trip() {
        let name = "mypal-test-roundtrip";
        super::set(name, "s3cret value").unwrap();
        assert_eq!(super::get(name).as_deref(), Some("s3cret value"));
        super::delete(name);
        assert_eq!(super::get(name), None);
    }
}
