# PC .files manifests

The reference packfile contains 628 decoded ASCII manifests. They begin with
`maxassetcount` and use CRLF line endings in the observed specimens. Paths to
known manifests hash under `pc/hunkfiles/`. The binary loader dispatches by
the directive token. It formats a `hunkfile` argument with `%s.hnk` at
`0x454345` and opens that path at `0x454384`.
[Archive identity](pc-packfile.md) · [Loader evidence](../research/pc-resources.md)

| Directive | Observed arguments |
|---|---|
| `maxassetcount` | Decimal integer on the first line |
| `stringbuffersizebytes` | Decimal integer on the second line |
| `hunkfile` | Quoted stem of a hunk sibling |
| `Shader` | Quoted effect name without its `.fxo` extension |
| `alias` | Quoted original resource name and alternate name |
| `if_language` | Quoted locale and manifest filename |

The Rust `Manifest` parser preserves directive order and spelling, strips the
argument quotes, and validates arity, numbers and the two header directives.
It accepts LF and CRLF and skips blank lines. Its output gives the caller the
dependency and alias declarations.

`ManifestChain::resolve` builds on `Manifest` to resolve a manifest's full
dependency closure from a `Packfile`: normalizing root and `if_language` targets
under `pc/hunkfiles/<name>.files`, resolving `hunkfile` stems to
`pc/hunkfiles/<stem>.hnk` archive entries, collecting `Shader` stems and
`alias` `(original, alias)` pairs with case-insensitive `resolve_alias` lookup,
and guarding against cycles via visited entry indices. Engine tokenization
outside the observed line grammar, locale fallback and alias precedence remain
open.

For a small non-shader correspondence, archive entry 450 requests the English
manifest at entry 780, which names the hunk at entry 9 and aliases its
`StringTable` resource. This ties the executable's archive path construction to
two kinds of decoded resource. [Path hashes and evidence](../research/pc-resources.md#named-archive-entries)
