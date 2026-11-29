use std::io::{Cursor, Write};

use back2frights_packfile::{
    Packfile,
    assets::{
        Directive, GraphicsError, HunkError, HunkFile, Manifest, ManifestChain,
        ManifestResolveError, MeshBuffers, Texture2d, TextureFormat,
    },
    packfile_name_hash,
};
use flate2::{Compression, write::ZlibEncoder};

fn chunk(out: &mut Vec<u8>, tag: u32, payload: &[u8]) {
    out.extend((payload.len() as u32).to_le_bytes());
    out.extend(tag.to_le_bytes());
    out.extend(payload);
}

fn hunk(class: &str, name: &str, children: &[(u32, &[u8])]) -> Vec<u8> {
    let mut bytes = Vec::new();
    chunk(&mut bytes, 0x40070, &[0; 0x250]);
    let mut descriptor = vec![0; 4];
    descriptor.extend((children.len() as u16).to_le_bytes());
    for string in [class, name] {
        descriptor.extend(((string.len() + 1) as u16).to_le_bytes());
    }
    for string in [class, name] {
        descriptor.extend(string.as_bytes());
        descriptor.push(0);
    }
    chunk(&mut bytes, 0x40071, &descriptor);
    for (tag, payload) in children {
        chunk(&mut bytes, *tag, payload);
    }
    chunk(&mut bytes, 0x40072, &[]);
    bytes
}

#[test]
fn path_hash_folds_case_and_ends_at_the_first_nul() {
    assert_eq!(packfile_name_hash(b""), 0x811c9dc5);
    assert_eq!(packfile_name_hash(b"FoObAr\0ignored"), 0xbf9cf968);
    assert_eq!(packfile_name_hash(&[0xff]), 0xf9f3a14e);
    assert_ne!(packfile_name_hash(b"ab/c"), packfile_name_hash(b"ab\\c"));
}

#[test]
fn manifest_preserves_directive_order_and_arguments() {
    let text = b"maxassetcount 12\r\nstringbuffersizebytes 38\r\n\r\n\
                 hunkfile \"Workshop\"\r\nShader \"solid\"\r\n\
                 alias \"Red Box\" \"crate\"\r\nif_language \"en\" \"Translated.files\"\r\n";
    let manifest = Manifest::parse(text).unwrap();
    assert_eq!(
        manifest.directives().collect::<Vec<_>>(),
        [
            Directive::MaxAssetCount(12),
            Directive::StringBufferSizeBytes(38),
            Directive::Hunkfile("Workshop"),
            Directive::Shader("solid"),
            Directive::Alias {
                original: "Red Box",
                alias: "crate"
            },
            Directive::IfLanguage {
                language: "en",
                manifest: "Translated.files"
            },
        ]
    );
    let bad = b"maxassetcount 0\nstringbuffersizebytes 9\nalias \"a\"\"b\"\n";
    assert_eq!(Manifest::parse(bad).unwrap_err().line, 3);
}

#[test]
fn hunk_uses_exact_chunk_lengths_and_preserves_unknown_children() {
    let bytes = hunk("Example", "Widget", &[(0x9988, b"abc"), (0x4242, b"d")]);
    let parsed = HunkFile::parse(&bytes).unwrap();
    assert_eq!(parsed.header().payload.len(), 0x250);
    let mut resources = parsed.resources();
    let resource = resources.next().unwrap().unwrap();
    assert_eq!(resource.class, b"Example");
    assert_eq!(resource.name, b"Widget");
    let chunks = resource.chunks().collect::<Vec<_>>();
    assert_eq!(chunks[0].tag, 0x9988);
    assert_eq!(chunks[0].payload, b"abc");
    assert_eq!(chunks[1].offset, chunks[0].offset + 11);
    assert_eq!(chunks[1].payload, b"d");
    assert!(resources.next().is_none());
}

#[test]
fn hunk_rejects_incomplete_and_inconsistent_ranges() {
    let mut bytes = hunk("Example", "Widget", &[(0x9988, b"abc")]);
    for len in [0, 1, 7, 8, 0x257] {
        assert!(HunkFile::parse(&bytes[..len]).is_err());
    }
    let parsed = HunkFile::parse(&bytes[..bytes.len() - 1]).unwrap();
    assert!(matches!(
        parsed.resources().next().unwrap(),
        Err(HunkError::TruncatedChunk { .. })
    ));
    let last = bytes.len() - 4;
    bytes[last] ^= 1;
    let mut resources = HunkFile::parse(&bytes).unwrap().resources();
    assert!(matches!(
        resources.next().unwrap(),
        Err(HunkError::InvalidResourceEnd { .. })
    ));
    assert!(resources.next().is_none());
    bytes[0x258 + 8 + 6] = 0xff;
    assert!(matches!(
        HunkFile::parse(&bytes).unwrap().resources().next().unwrap(),
        Err(HunkError::InvalidResource { .. })
    ));
}

fn texture_hunk(code: [u8; 4], pixels: &[u8]) -> Vec<u8> {
    let mut descriptor = [0; 96];
    descriptor[4] = 1;
    descriptor[48] = 8;
    descriptor[50] = 4;
    descriptor[54] = 3;
    descriptor[56..60].copy_from_slice(&code);
    hunk(
        "RenderTextureSet",
        "Synthetic Swatch",
        &[(0x41056, &descriptor), (0x40002, &[]), (0x40057, pixels)],
    )
}

fn texture(bytes: &[u8]) -> Result<Texture2d<'_>, GraphicsError> {
    let resource = HunkFile::parse(bytes)
        .unwrap()
        .resources()
        .next()
        .unwrap()
        .unwrap();
    Texture2d::parse(&resource)
}

#[test]
fn textures_split_the_exact_mip_chain() {
    for (code, expected, sizes) in [
        (*b"DXT1", TextureFormat::Dxt1, [16, 8, 8]),
        (*b"DXT5", TextureFormat::Dxt5, [32, 16, 16]),
        (0x15_u32.to_le_bytes(), TextureFormat::Bgra8, [128, 32, 8]),
        (0x17_u32.to_le_bytes(), TextureFormat::Rgb565, [64, 16, 4]),
    ] {
        let pixels: Vec<_> = sizes
            .into_iter()
            .enumerate()
            .flat_map(|(i, n)| std::iter::repeat_n(i as u8, n))
            .collect();
        let bytes = texture_hunk(code, &pixels);
        let texture = texture(&bytes).unwrap();
        assert_eq!(texture.format(), expected);
        let levels = texture.mips().collect::<Vec<_>>();
        for (i, (mip, (width, height))) in levels.iter().zip([(8, 4), (4, 2), (2, 1)]).enumerate() {
            assert_eq!((mip.width, mip.height), (width, height));
            assert_eq!(mip.data, vec![i as u8; sizes[i]]);
        }
    }
}

#[test]
fn texture_rejects_unknown_formats_and_wrong_pixel_lengths() {
    for length in [31, 33] {
        assert_eq!(
            texture(&texture_hunk(*b"DXT1", &vec![0; length])).unwrap_err(),
            GraphicsError::TextureData
        );
    }
    let bytes = texture_hunk(*b"TEST", &[0; 32]);
    assert!(matches!(
        texture(&bytes),
        Err(GraphicsError::TextureFormat(_))
    ));
}

fn mesh_hunk(index_tag: u32, table: u32) -> Vec<u8> {
    let mut model = [0; 56];
    model[22] = 1;
    model[24] = 1;
    model[32..36].copy_from_slice(&table.to_le_bytes());
    model[36] = 6;
    model[40] = 24;
    model[44] = 12;
    hunk(
        "RenderModelTemplate",
        "Synthetic Model",
        &[
            (0x101050, &model),
            (
                0x40052,
                &[0, 0, 0, 0, 2, 0, 0, 0, 0xff, 0, 0, 0, 17, 0, 0, 0],
            ),
            (0x40002, &[]),
            (0x40054, &[0x55; 24]),
            (index_tag, &[0, 0, 1, 0, 0, 0]),
        ],
    )
}

fn mesh(bytes: &[u8]) -> Result<MeshBuffers<'_>, GraphicsError> {
    let resource = HunkFile::parse(bytes)
        .unwrap()
        .resources()
        .next()
        .unwrap()
        .unwrap();
    MeshBuffers::parse(&resource)
}

#[test]
fn mesh_pairs_vertex_bytes_and_little_endian_indices() {
    let bytes = mesh_hunk(0x20055, 36);
    let mesh = mesh(&bytes).unwrap();
    let mut declarations = mesh.declarations();
    let mut elements = declarations.next().unwrap();
    let position = elements.next().unwrap();
    assert_eq!(
        (position.stream, position.offset, position.storage_type),
        (0, 0, 2)
    );
    assert!(elements.next().is_none());
    assert!(declarations.next().is_none());
    let buffers = mesh.buffers().collect::<Vec<_>>();
    assert_eq!(buffers.len(), 1);
    assert_eq!(buffers[0].vertex_stride, 12);
    assert_eq!(buffers[0].vertices, &[0x55; 24]);
    assert_eq!(buffers[0].indices().collect::<Vec<_>>(), [0, 1, 0]);
}

#[test]
fn mesh_rejects_missing_index_chunk_and_out_of_range_table() {
    assert_eq!(
        mesh(&mesh_hunk(0x12345, 36)).unwrap_err(),
        GraphicsError::MeshData(0)
    );
    assert_eq!(
        mesh(&mesh_hunk(0x20055, u32::MAX)).unwrap_err(),
        GraphicsError::MeshDescriptor
    );
}

#[test]
fn animation_directory_reads_fixed_records_and_validates_the_range() {
    use back2frights_packfile::assets::AnimationClips;
    let mut model = [0; 76 + 56];
    model[0x10] = 1;
    model[0x48] = 76;
    model[76..80].copy_from_slice(&0xaabbccdd_u32.to_le_bytes());
    model[80] = 17;
    model[116..121].copy_from_slice(b"Idle\0");
    let bytes = hunk(
        "RenderModelTemplate",
        "Synthetic Actor",
        &[(0x101050, &model)],
    );
    let parsed = HunkFile::parse(&bytes)
        .unwrap()
        .resources()
        .next()
        .unwrap()
        .unwrap();
    let directory = AnimationClips::parse(&parsed).unwrap();
    let mut clips = directory.clips();
    let clip = clips.next().unwrap();
    assert_eq!(
        (clip.name_hash, clip.track_count, clip.name_hint),
        (0xaabbccdd, 17, &b"Idle"[..])
    );
    assert!(clips.next().is_none());

    model[0x10] = 2;
    let bytes = hunk(
        "RenderModelTemplate",
        "Synthetic Actor",
        &[(0x101050, &model)],
    );
    let parsed = HunkFile::parse(&bytes)
        .unwrap()
        .resources()
        .next()
        .unwrap()
        .unwrap();
    assert_eq!(
        AnimationClips::parse(&parsed).unwrap_err(),
        GraphicsError::AnimationDirectory
    );
}

fn synthetic_packfile(items: &[(&str, &[u8])]) -> Packfile<Cursor<Vec<u8>>> {
    let header_size = 8usize;
    let record_size = 12usize;
    let mut bytes = Vec::from(&b"PAK\0"[..]);
    bytes.extend_from_slice(&(items.len() as u32).to_le_bytes());
    bytes.resize(header_size + record_size * items.len(), 0);

    for (index, &(path, payload)) in items.iter().enumerate() {
        let offset = bytes.len();
        let mut zlib = ZlibEncoder::new(Vec::new(), Compression::default());
        zlib.write_all(payload).unwrap();
        let compressed = zlib.finish().unwrap();
        bytes.extend_from_slice(b"!ZLS");
        bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&compressed);

        let rec = header_size + record_size * index;
        bytes[rec..rec + 4].copy_from_slice(&packfile_name_hash(path.as_bytes()).to_le_bytes());
        bytes[rec + 4..rec + 8].copy_from_slice(&(offset as u32).to_le_bytes());
        bytes[rec + 8..rec + 12].copy_from_slice(&((8 + compressed.len()) as u32).to_le_bytes());
    }

    Packfile::from_reader(Cursor::new(bytes)).unwrap()
}

#[test]
fn manifest_chain_resolves_language_aliases_and_cycles() {
    let root = b"maxassetcount 10\r\nstringbuffersizebytes 64\r\n\
                 hunkfile \"Base\"\r\nhunkfile \"Extra.HNK\"\r\n\
                 Shader \"solid\"\r\nalias \"OrigBase\" \"SharedAlias\"\r\n\
                 if_language \"en-GB\" \"Level01_en_GB.files\"\r\n\
                 if_language \"fr\" \"Missing_fr.files\"\r\n";
    let en_gb = b"maxassetcount 4\r\nstringbuffersizebytes 32\r\n\
                  hunkfile \"LocEn\"\r\nShader \"overlay\"\r\n\
                  alias \"OrigEn\" \"SharedAlias\"\r\n\
                  if_language \"en-GB\" \"PC\\Hunkfiles\\Level01\"\r\n";
    let dummy_hnk = hunk("Example", "Dummy", &[]);
    let mut archive = synthetic_packfile(&[
        ("pc/hunkfiles/Level01.files", root),
        ("pc/hunkfiles/Level01_en_GB.files", en_gb),
        ("pc/hunkfiles/Base.hnk", &dummy_hnk),
        ("pc/hunkfiles/Extra.hnk", &dummy_hnk),
        ("pc/hunkfiles/LocEn.hnk", &dummy_hnk),
    ]);

    let chain =
        ManifestChain::resolve(&mut archive, "PC\\Hunkfiles\\Level01", Some("EN-gb")).unwrap();
    assert_eq!(chain.manifests().len(), 2);
    assert_eq!(chain.manifests()[0].path, "pc/hunkfiles/Level01.files");
    assert_eq!(chain.manifests()[0].entry_index, 0);
    assert_eq!(
        chain.manifests()[1].path,
        "pc/hunkfiles/Level01_en_GB.files"
    );
    assert_eq!(chain.manifests()[1].entry_index, 1);

    assert_eq!(chain.hunkfiles().len(), 3);
    assert_eq!(
        (
            chain.hunkfiles()[0].stem.as_str(),
            chain.hunkfiles()[0].path.as_str(),
            chain.hunkfiles()[0].entry_index
        ),
        ("Base", "pc/hunkfiles/Base.hnk", 2)
    );
    assert_eq!(
        (
            chain.hunkfiles()[1].stem.as_str(),
            chain.hunkfiles()[1].path.as_str(),
            chain.hunkfiles()[1].entry_index
        ),
        ("Extra", "pc/hunkfiles/Extra.hnk", 3)
    );
    assert_eq!(
        (
            chain.hunkfiles()[2].stem.as_str(),
            chain.hunkfiles()[2].path.as_str(),
            chain.hunkfiles()[2].entry_index
        ),
        ("LocEn", "pc/hunkfiles/LocEn.hnk", 4)
    );
    assert_eq!(chain.shaders(), &["solid", "overlay"]);
    assert_eq!(
        chain.aliases(),
        &[
            ("OrigBase".to_owned(), "SharedAlias".to_owned()),
            ("OrigEn".to_owned(), "SharedAlias".to_owned()),
        ]
    );
    assert_eq!(chain.resolve_alias("sharedalias"), Some("OrigEn"));
    assert_eq!(chain.resolve_alias("missing"), None);

    // Without a matching language, only the root manifest is resolved.
    let base_only = ManifestChain::resolve(&mut archive, "Level01.files", None).unwrap();
    assert_eq!(base_only.manifests().len(), 1);
    assert_eq!(base_only.hunkfiles().len(), 2);
    assert_eq!(base_only.resolve_alias("SharedAlias"), Some("OrigBase"));

    // Selecting a language whose child manifest is absent reports an Archive error.
    let err = ManifestChain::resolve(&mut archive, "Level01", Some("fr")).unwrap_err();
    assert!(matches!(err, ManifestResolveError::Archive { .. }));
}
