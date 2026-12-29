//! The models refdesk can download (`docs/ARCHITECTURE.md` §4.19, TR-20).
//!
//! This list is the only place that names a model's address, size and checksum: the Linux
//! scripts, the Windows installer and the Start menu run `refdesk --install-model`, which shows
//! the dialog that downloads from here. When the model or the engine changes, change the rows.

/// One file of a model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelFile {
    /// The file name in the models folder. No path separators.
    pub name: &'static str,
    /// Where it is downloaded from: `https://`, pinned to one revision.
    pub url: &'static str,
    /// Its size in bytes.
    pub size: u64,
    /// Its SHA-256, 64 lowercase hexadecimal digits.
    pub sha256: &'static str,
}

/// A model of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CatalogModel {
    /// A stable identifier.
    pub id: &'static str,
    /// The name shown as it is.
    pub title: &'static str,
    /// Its files: one today; an engine that reads several files would list them all.
    pub files: &'static [ModelFile],
    /// The model's page (`https://`).
    pub source: &'static str,
    /// The name of its license.
    pub license: &'static str,
    /// The license text (`https://`).
    pub license_url: &'static str,
}

impl CatalogModel {
    /// The bytes of all its files.
    pub fn total_size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
}

/// Every model refdesk can download; the first is the default.
pub const CATALOG: &[CatalogModel] = &[CatalogModel {
    id: "translategemma-4b-it-q4_k_m",
    title: "TranslateGemma 4B (Q4_K_M)",
    files: &[ModelFile {
        name: "translategemma-4b-it.Q4_K_M.gguf",
        url: "https://huggingface.co/mradermacher/translategemma-4b-it-GGUF/resolve/d37868f759d2f817a43d28dd80cf9f982ffa62fd/translategemma-4b-it.Q4_K_M.gguf?download=true",
        // Measured with an HTTP HEAD of the address above (2026-12-21).
        size: 2_489_909_760,
        sha256: "81200d03e843d2ec1ece6eeafe7d13cb6e5211e1fcd336ade55790b683a08330",
    }],
    source: "https://huggingface.co/mradermacher/translategemma-4b-it-GGUF",
    license: "Gemma Terms of Use",
    license_url: "https://ai.google.dev/gemma/terms",
}];

/// The default model: the first of [`CATALOG`].
pub fn default_model() -> &'static CatalogModel {
    &CATALOG[0]
}

/// The file name of the default model's first file; the default of `[translate] fallback_model`
/// (`store::config::DEFAULT_FALLBACK_MODEL`).
pub const fn default_model_file_name() -> &'static str {
    CATALOG[0].files[0].name
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_https(url: &str) -> bool {
        url.strip_prefix("https://")
            .is_some_and(|rest| !rest.is_empty() && !rest.contains(char::is_whitespace))
    }

    #[test]
    fn every_row_is_well_formed() {
        assert!(!CATALOG.is_empty());
        let mut ids = Vec::new();
        let mut names = Vec::new();
        for model in CATALOG {
            assert!(!model.id.is_empty() && !model.title.is_empty() && !model.license.is_empty());
            assert!(is_https(model.source), "{}", model.source);
            assert!(is_https(model.license_url), "{}", model.license_url);
            assert!(!model.files.is_empty(), "{}", model.id);
            ids.push(model.id);
            for file in model.files {
                assert!(is_https(file.url), "{}", file.url);
                assert!(file.size > 0, "{}", file.name);
                assert_eq!(file.sha256.len(), 64, "{}", file.name);
                assert!(
                    file.sha256
                        .chars()
                        .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)),
                    "{}",
                    file.sha256
                );
                assert!(
                    !file.name.contains(['/', '\\', ':']) && !file.name.starts_with('.'),
                    "{}",
                    file.name
                );
                assert!(file.name.ends_with(".gguf"), "{}", file.name);
                names.push(file.name);
            }
        }
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), CATALOG.len(), "ids are unique");
        let all = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all, "file names are unique");
    }

    #[test]
    fn the_default_model_is_the_fallback_model_of_the_settings() {
        assert_eq!(default_model(), &CATALOG[0]);
        assert_eq!(default_model_file_name(), default_model().files[0].name);
        assert_eq!(
            crate::store::config::DEFAULT_FALLBACK_MODEL,
            default_model_file_name()
        );
        assert_eq!(
            crate::store::TranslateConfig::default().fallback_model,
            default_model().files[0].name
        );
        assert_eq!(default_model().total_size(), 2_489_909_760);
    }
}
