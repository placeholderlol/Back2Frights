use thiserror::Error;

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
