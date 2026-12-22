//! The effective rule set for one index pass. Never hash diagnostics,
//! absolute paths or unrelated repository settings into the cache key.

use std::path::Path;

use atlas_adapt::{Catalogue, Declaration, Origin, builtin_catalogue};

pub(crate) const FINGERPRINT: &str = "adapter_fingerprint";

#[derive(Default)]
pub(crate) struct Adapters {
    pub catalogue: Catalogue,
    pub fingerprint: String,
}

impl Adapters {
    pub fn load(root: &Path) -> Self {
        let catalogue = builtin_catalogue().with_project(root);
        let fingerprint = fingerprint(&catalogue);
        Self {
            catalogue,
            fingerprint,
        }
    }
}

fn fingerprint(catalogue: &Catalogue) -> String {
    fn field(hash: &mut blake3::Hasher, text: &str) {
        hash.update(&(text.len() as u64).to_le_bytes());
        hash.update(text.as_bytes());
    }

    let mut hash = blake3::Hasher::new();
    hash.update(b"atlas-adapters-v1");
    // Catalogue order is language/name, then declaration order. Hash the
    // exact source we compiled so a second read cannot race replacement.
    for adapter in &catalogue.adapters {
        hash.update(&[
            adapter.language.value(),
            u8::from(adapter.origin == Origin::Project),
        ]);
        field(&mut hash, &adapter.name);
        field(&mut hash, &adapter.import);
        hash.update(&(adapter.rules.len() as u64).to_le_bytes());
        for rule in &adapter.rules {
            hash.update(&[match rule.declaration {
                Declaration::HttpRoute => 1,
                Declaration::SendsToHttpRoute => 2,
            }]);
            field(&mut hash, &rule.source);
        }
    }
    hash.finalize().to_hex().to_string()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn only_effective_rules_invalidate_entries() {
        let repo = tempfile::tempdir().unwrap();
        let root = repo.path();
        let key = || Adapters::load(root).fingerprint;
        let builtin = key();
        let atlas = root.join(".atlas");
        let rules = atlas.join("adapters");
        fs::create_dir_all(&rules).unwrap();
        fs::write(rules.join("invalid.toml"), "bad input").unwrap();
        fs::write(atlas.join("atlas.toml"), "[teams]\ncore = ['me']").unwrap();
        assert_eq!(key(), builtin);
        fs::write(
            atlas.join("atlas.toml"),
            "[adapters]\ndisabled = ['express']",
        )
        .unwrap();
        assert_ne!(key(), builtin);
        fs::remove_file(atlas.join("atlas.toml")).unwrap();
        assert_eq!(key(), builtin);
    }
}
