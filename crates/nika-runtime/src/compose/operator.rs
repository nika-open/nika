// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

/// Capture declared attribution once at the production composition boundary.
/// Environment labels are informational, never authenticated identities.
/// Missing host labels remain unknown; no platform-specific syscall is needed.
#[allow(clippy::disallowed_methods)]
#[must_use]
pub fn identity() -> String {
    identity_from(&|name: &str| std::env::var(name).ok().filter(|v| !v.is_empty()))
}

/// [`identity`] over an environment lookup: `NIKA_OPERATOR` whole, else
/// `user@host` with the user from `USER`, `USERNAME` or `LOGNAME` and the
/// host from `HOSTNAME`, `COMPUTERNAME` or `HOST`, each in that order (#2289:
/// a shell that exports `LOGNAME` or `HOST` and not the first names is named).
fn identity_from(env: &dyn Fn(&str) -> Option<String>) -> String {
    crate::approval::compose_operator(
        env("NIKA_OPERATOR"),
        env("USER")
            .or_else(|| env("USERNAME"))
            .or_else(|| env("LOGNAME")),
        env("HOSTNAME")
            .or_else(|| env("COMPUTERNAME"))
            .or_else(|| env("HOST")),
    )
}

#[cfg(test)]
mod tests {
    use super::identity_from;

    fn of(pairs: &[(&str, &str)]) -> String {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        identity_from(&|name: &str| {
            pairs
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
        })
    }

    #[test]
    fn the_operator_reads_every_common_name_of_the_user_and_the_host() {
        assert_eq!(of(&[]), "unknown@unknown");
        assert_eq!(of(&[("LOGNAME", "bob")]), "bob@unknown");
        assert_eq!(of(&[("HOST", "host2")]), "unknown@host2");
        assert_eq!(
            of(&[("USER", "alice"), ("LOGNAME", "bob")]),
            "alice@unknown"
        );
        assert_eq!(
            of(&[("HOSTNAME", "host1"), ("HOST", "host2")]),
            "unknown@host1"
        );
        assert_eq!(
            of(&[("NIKA_OPERATOR", "frank"), ("USER", "alice")]),
            "frank"
        );
    }
}
