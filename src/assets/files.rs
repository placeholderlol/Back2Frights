use std::{
    collections::HashSet,
    io::{Read, Seek},
};

use thiserror::Error;

use super::{
    has_suffix_ignore_ascii_case, strip_prefix_ignore_ascii_case, strip_suffix_ignore_ascii_case,
};
use crate::{Packfile, packfile_name_hash};

const MAX_MANIFEST_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Directive<'a> {
    MaxAssetCount(u32),
    StringBufferSizeBytes(u32),
    Hunkfile(&'a str),
    Shader(&'a str),
    Alias {
        original: &'a str,
        alias: &'a str,
    },
    IfLanguage {
        language: &'a str,
        manifest: &'a str,
    },
}

#[derive(Debug, Eq, Error, PartialEq)]
#[error("invalid .files directive on line {line}")]
pub struct ManifestError {
    pub line: usize,
}

/// A PC .files manifest. Parsing leaves language selection to the caller.
#[derive(Clone, Copy, Debug)]
pub struct Manifest<'a> {
    text: &'a str,
}

impl<'a> Manifest<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, ManifestError> {
        let text = std::str::from_utf8(bytes).map_err(|error| ManifestError {
            line: 1 + bytes[..error.valid_up_to()]
                .iter()
                .filter(|&&byte| byte == b'\n')
                .count(),
        })?;
        let manifest = Self { text };
        let mut directives = manifest.lines();
        for count_first in [true, false] {
            let (line, directive) = directives.next().ok_or(ManifestError { line: 1 })?;
            match (count_first, directive?) {
                (true, Directive::MaxAssetCount(_))
                | (false, Directive::StringBufferSizeBytes(_)) => (),
                _ => return Err(ManifestError { line }),
            }
        }
        for (line, directive) in directives {
            if matches!(
                directive?,
                Directive::MaxAssetCount(_) | Directive::StringBufferSizeBytes(_)
            ) {
                return Err(ManifestError { line });
            }
        }
        Ok(manifest)
    }

    pub fn directives(&self) -> impl Iterator<Item = Directive<'a>> + use<'a> {
        self.lines()
            .map(|(_, directive)| directive.expect("validated manifest directive"))
    }

    fn lines(
        &self,
    ) -> impl Iterator<Item = (usize, Result<Directive<'a>, ManifestError>)> + use<'a> {
        self.text.lines().enumerate().filter_map(|(index, text)| {
            let text = text.trim_ascii();
            let line = index + 1;
            (!text.is_empty()).then(|| (line, parse_line(text).ok_or(ManifestError { line })))
        })
    }
}

fn parse_line(text: &str) -> Option<Directive<'_>> {
    let (keyword, args) = text.split_once(|c: char| c.is_ascii_whitespace())?;
    let args = args.trim_ascii();
    match keyword {
        "maxassetcount" => args.parse().ok().map(Directive::MaxAssetCount),
        "stringbuffersizebytes" => args.parse().ok().map(Directive::StringBufferSizeBytes),
        "hunkfile" => Some(Directive::Hunkfile(single_arg(args)?)),
        "Shader" => Some(Directive::Shader(single_arg(args)?)),
        "alias" => {
            let (original, rest) = quoted(args)?;
            Some(Directive::Alias {
                original,
                alias: single_arg(rest.trim_ascii_start())?,
            })
        }
        "if_language" => {
            let (language, rest) = quoted(args)?;
            Some(Directive::IfLanguage {
                language,
                manifest: single_arg(rest.trim_ascii_start())?,
            })
        }
        _ => None,
    }
}

fn single_arg(text: &str) -> Option<&str> {
    let (value, rest) = quoted(text)?;
    rest.is_empty().then_some(value)
}

fn quoted(text: &str) -> Option<(&str, &str)> {
    let (value, rest) = text.strip_prefix('"')?.split_once('"')?;
    if !rest.is_empty() && !rest.as_bytes()[0].is_ascii_whitespace() {
        return None;
    }
    Some((value, rest))
}

/// An archive entry resolved while traversing a `.files` manifest chain.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedManifest {
    pub entry_index: usize,
    pub path: String,
}

/// Alias for [`ResolvedManifest`].
pub type ResolvedEntry = ResolvedManifest;

/// A `.hnk` hunk container resolved from a `hunkfile` directive.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedHunk {
    pub stem: String,
    pub path: String,
    pub entry_index: usize,
}

/// Errors produced while resolving a `.files` manifest chain from a [`Packfile`].
#[derive(Debug, Error)]
pub enum ManifestResolveError {
    #[error("failed to resolve archive entry {path}: {source}")]
    Archive {
        path: String,
        #[source]
        source: crate::Error,
    },
    #[error("invalid manifest {path}: {source}")]
    Manifest {
        path: String,
        #[source]
        source: ManifestError,
    },
}

/// Resolved dependency closure of a root `.files` manifest and its matching `if_language` children.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ManifestChain {
    manifests: Vec<ResolvedManifest>,
    hunkfiles: Vec<ResolvedHunk>,
    shaders: Vec<String>,
    aliases: Vec<(String, String)>,
}

impl ManifestChain {
    /// Resolve `root_manifest` and any `if_language` child manifests matching `language`.
    ///
    /// Manifest and hunk paths are normalized under `pc/hunkfiles/`. Already-visited
    /// manifest entries are skipped to prevent infinite loops on cycles or diamond graphs.
    pub fn resolve<R: Read + Seek>(
        archive: &mut Packfile<R>,
        root_manifest: &str,
        language: Option<&str>,
    ) -> Result<Self, ManifestResolveError> {
        let mut chain = Self::default();
        let mut visited = HashSet::new();
        chain.resolve_recursive(archive, root_manifest, language, &mut visited)?;
        Ok(chain)
    }

    /// Resolved manifests in traversal order.
    pub fn manifests(&self) -> &[ResolvedManifest] {
        &self.manifests
    }

    /// Resolved `.hnk` containers in traversal order.
    pub fn hunkfiles(&self) -> &[ResolvedHunk] {
        &self.hunkfiles
    }

    /// Shader effect stems declared by `Shader` directives.
    pub fn shaders(&self) -> &[String] {
        &self.shaders
    }

    /// Resource `(original, alias)` pairs declared by `alias` directives.
    pub fn aliases(&self) -> &[(String, String)] {
        &self.aliases
    }

    /// Look up the original resource name for `name` using case-insensitive alias matching.
    pub fn resolve_alias(&self, name: &str) -> Option<&str> {
        self.aliases
            .iter()
            .rev()
            .find(|(_, alias)| alias.eq_ignore_ascii_case(name))
            .map(|(original, _)| original.as_str())
    }

    fn resolve_recursive<R: Read + Seek>(
        &mut self,
        archive: &mut Packfile<R>,
        manifest_name: &str,
        language: Option<&str>,
        visited: &mut HashSet<usize>,
    ) -> Result<(), ManifestResolveError> {
        let path = normalize_manifest_path(manifest_name);
        let hash = packfile_name_hash(path.as_bytes());
        let entry_index = archive
            .entry_by_hash(hash)
            .map_err(|source| ManifestResolveError::Archive {
                path: path.clone(),
                source,
            })?
            .index;
        if !visited.insert(entry_index) {
            return Ok(());
        }

        let bytes = archive
            .read_entry(entry_index, MAX_MANIFEST_BYTES)
            .map_err(|source| ManifestResolveError::Archive {
                path: path.clone(),
                source,
            })?;
        let manifest =
            Manifest::parse(&bytes).map_err(|source| ManifestResolveError::Manifest {
                path: path.clone(),
                source,
            })?;
        self.manifests.push(ResolvedManifest { entry_index, path });

        let mut child_manifests = Vec::new();
        for directive in manifest.directives() {
            match directive {
                Directive::MaxAssetCount(_) | Directive::StringBufferSizeBytes(_) => {}
                Directive::Hunkfile(stem) => {
                    let stem = normalize_hunk_stem(stem);
                    let hunk_path = format!("pc/hunkfiles/{stem}.hnk");
                    let hunk_hash = packfile_name_hash(hunk_path.as_bytes());
                    let hunk_index = archive
                        .entry_by_hash(hunk_hash)
                        .map_err(|source| ManifestResolveError::Archive {
                            path: hunk_path.clone(),
                            source,
                        })?
                        .index;
                    self.hunkfiles.push(ResolvedHunk {
                        stem,
                        path: hunk_path,
                        entry_index: hunk_index,
                    });
                }
                Directive::Shader(name) => {
                    self.shaders.push(name.to_owned());
                }
                Directive::Alias { original, alias } => {
                    self.aliases.push((original.to_owned(), alias.to_owned()));
                }
                Directive::IfLanguage {
                    language: lang,
                    manifest: target,
                } => {
                    if let Some(req) = language
                        && lang.eq_ignore_ascii_case(req)
                    {
                        child_manifests.push(target.to_owned());
                    }
                }
            }
        }
        drop(bytes);

        for target in child_manifests {
            self.resolve_recursive(archive, &target, language, visited)?;
        }
        Ok(())
    }
}

fn normalize_manifest_path(name: &str) -> String {
    let slash = name.replace('\\', "/");
    let trimmed = slash.strip_prefix("./").unwrap_or(&slash);
    let rel = strip_prefix_ignore_ascii_case(trimmed, "pc/hunkfiles/").unwrap_or(trimmed);
    if has_suffix_ignore_ascii_case(rel, ".files") {
        format!("pc/hunkfiles/{rel}")
    } else {
        format!("pc/hunkfiles/{rel}.files")
    }
}

fn normalize_hunk_stem(stem: &str) -> String {
    let slash = stem.replace('\\', "/");
    let trimmed = slash.strip_prefix("./").unwrap_or(&slash);
    let rel = strip_prefix_ignore_ascii_case(trimmed, "pc/hunkfiles/").unwrap_or(trimmed);
    strip_suffix_ignore_ascii_case(rel, ".hnk")
        .unwrap_or(rel)
        .to_owned()
}
