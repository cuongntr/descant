//! The crate dependency direction of the design (FEAT-002 design, "Workspace"; decision D-002).
//!
//! Every workspace crate must appear in [`RULES`], and may depend only on the workspace crates
//! listed for it. `domain` must stay pure, so its external dependencies are limited to
//! [`DOMAIN_EXTERNAL_ALLOWED`]; adding one there is a design change, reviewed as such. Some
//! external crates are reserved to one workspace crate ([`RESERVED`]): only `store` may reach
//! the database, so no other crate can write mail state with SQL.

use serde_json::Value;

/// Package-name prefix shared by the product crates; rules use the short name after it.
const PREFIX: &str = "descant-";

/// `(crate, workspace crates it may depend on)`. Dependencies of every kind are checked,
/// test-only ones included, so the arrows hold for tests as well.
const RULES: &[(&str, &[&str])] = &[
    ("domain", &[]),
    ("score", &["domain"]),
    ("store", &["domain"]),
    ("protocol", &["domain"]),
    ("agents", &["domain"]),
    ("supervisor", &[]),
    ("repo", &[]),
    ("client", &["protocol"]),
    ("mcp", &["client", "protocol"]),
    ("attended", &["client", "protocol", "agents"]),
    ("tui", &["client", "protocol", "domain"]),
    (
        "daemon",
        &[
            "domain",
            "score",
            "store",
            "protocol",
            "agents",
            "supervisor",
            "repo",
        ],
    ),
    (
        "cli",
        &[
            "daemon", "client", "mcp", "tui", "score", "protocol", "domain", "attended",
        ],
    ),
    ("xtask", &[]),
];

/// External crates `domain` may use at run time. Each must do no I/O, start no task and read no
/// clock. Test-only (`[dev-dependencies]`) crates are not limited: they never ship in `domain`.
const DOMAIN_EXTERNAL_ALLOWED: &[&str] = &[];

/// `(external crate, the only workspace crates that may depend on it)`, for every kind of
/// dependency, test-only ones included.
const RESERVED: &[(&str, &[&str])] = &[("rusqlite", &["store"]), ("libsqlite3-sys", &["store"])];

/// Returns one line per broken rule; an empty list means the workspace follows the design.
/// `metadata` is the output of `cargo metadata --format-version 1 --no-deps`.
pub fn check(metadata: &Value) -> Result<Vec<String>, String> {
    let packages = metadata["packages"]
        .as_array()
        .ok_or("cargo metadata has no `packages` list")?;
    let workspace: Vec<&str> = packages.iter().filter_map(|p| p["name"].as_str()).collect();

    let mut violations = Vec::new();
    for package in packages {
        let name = package["name"].as_str().ok_or("a package without a name")?;
        let short = short_name(name);
        let Some((_, allowed)) = RULES.iter().find(|(crate_name, _)| *crate_name == short) else {
            violations.push(format!(
                "{name}: not in the dependency rules; add it with its allowed dependencies"
            ));
            continue;
        };
        for dep in package["dependencies"].as_array().into_iter().flatten() {
            let dep_name = dep["name"].as_str().ok_or("a dependency without a name")?;
            // A crate's own name: a test turning on one of its own features, as the daemon's
            // tests do for crash points. No arrow between crates.
            let itself = dep_name == name && dep["kind"].as_str() == Some("dev");
            if workspace.contains(&dep_name) && !itself {
                if !allowed.contains(&short_name(dep_name)) {
                    violations.push(format!(
                        "{name} -> {dep_name}: against the design's dependency direction"
                    ));
                }
            } else if let Some((_, owners)) = RESERVED.iter().find(|(ext, _)| *ext == dep_name)
                && !owners.contains(&short)
            {
                violations.push(format!(
                    "{name} -> {dep_name}: reserved to {}",
                    owners.join(", ")
                ));
            } else if short == "domain"
                && dep["kind"].as_str() != Some("dev")
                && !DOMAIN_EXTERNAL_ALLOWED.contains(&dep_name)
            {
                violations.push(format!(
                    "{name} -> {dep_name}: `domain` takes no external crate outside its allowlist"
                ));
            }
        }
    }
    Ok(violations)
}

fn short_name(package: &str) -> &str {
    package.strip_prefix(PREFIX).unwrap_or(package)
}

#[cfg(test)]
mod tests {
    use super::check;
    use serde_json::{Value, json};

    fn workspace(packages: &Value) -> Value {
        json!({ "packages": packages })
    }

    fn package(name: &str, deps: &[&str]) -> Value {
        let deps: Vec<Value> = deps.iter().map(|d| json!({ "name": d })).collect();
        json!({ "name": name, "dependencies": deps })
    }

    #[test]
    fn allowed_edges_pass() {
        let meta = workspace(&json!([
            package("descant-domain", &[]),
            package("descant-store", &["descant-domain", "rusqlite"]),
        ]));
        assert_eq!(check(&meta).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn an_edge_against_the_direction_fails() {
        let meta = workspace(&json!([
            package("descant-domain", &["descant-store"]),
            package("descant-store", &["descant-domain"]),
        ]));
        let found = check(&meta).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with("descant-domain -> descant-store"));
    }

    #[test]
    fn domain_cannot_take_an_io_crate() {
        let meta = workspace(&json!([package("descant-domain", &["tokio"])]));
        assert!(check(&meta).unwrap()[0].contains("allowlist"));
    }

    #[test]
    fn domain_may_take_a_test_only_crate() {
        let meta = workspace(&json!([{
            "name": "descant-domain",
            "dependencies": [{ "name": "proptest", "kind": "dev" }]
        }]));
        assert_eq!(check(&meta).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn only_store_reaches_the_database() {
        let meta = workspace(&json!([
            package("descant-daemon", &["descant-store", "rusqlite"]),
            {
                "name": "descant-domain",
                "dependencies": [{ "name": "rusqlite", "kind": "dev" }]
            },
        ]));
        let found = check(&meta).unwrap();
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found.iter().all(|line| line.contains("reserved to store")));
    }

    #[test]
    fn a_crates_tests_may_take_the_crate_itself_and_only_its_tests() {
        let meta = workspace(&json!([
            {
                "name": "descant-daemon",
                "dependencies": [{ "name": "descant-daemon", "kind": "dev" }]
            },
            package("descant-store", &["descant-store"]),
        ]));
        let found = check(&meta).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with("descant-store -> descant-store"));
    }

    #[test]
    fn a_crate_without_rules_fails() {
        let meta = workspace(&json!([package("descant-surprise", &[])]));
        assert!(check(&meta).unwrap()[0].contains("not in the dependency rules"));
    }
}
