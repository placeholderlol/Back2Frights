use back2frights_packfile::assets::{HunkFile, MipLevel, Texture2d, TextureFormat};

fn chunk(out: &mut Vec<u8>, tag: u32, payload: &[u8]) {
    out.extend((payload.len() as u32).to_le_bytes());
    out.extend(tag.to_le_bytes());
    out.extend(payload);
}

fn texture_hunk(
    width: u16,
    height: u16,
    mip_count: u16,
    code: [u8; 4],
    desc_name: &[u8],
    pixels: &[u8],
) -> Vec<u8> {
    let mut descriptor = [0u8; 96];
    descriptor[4..8].copy_from_slice(&1u32.to_le_bytes());
    descriptor[48..50].copy_from_slice(&width.to_le_bytes());
    descriptor[50..52].copy_from_slice(&height.to_le_bytes());
    descriptor[54..56].copy_from_slice(&mip_count.to_le_bytes());
    descriptor[56..60].copy_from_slice(&code);
    let copy_len = desc_name.len().min(32);
    descriptor[0x40..0x40 + copy_len].copy_from_slice(&desc_name[..copy_len]);

    let mut bytes = Vec::new();
    chunk(&mut bytes, 0x40070, &[0; 0x250]);

    let class = b"RenderTextureSet";
    let res_name = b"SyntheticTexture";
    let mut res_desc = vec![0u8; 4];
    res_desc.extend(3u16.to_le_bytes());
    res_desc.extend(((class.len() + 1) as u16).to_le_bytes());
    res_desc.extend(((res_name.len() + 1) as u16).to_le_bytes());
    res_desc.extend(class);
    res_desc.push(0);
    res_desc.extend(res_name);
    res_desc.push(0);
    chunk(&mut bytes, 0x40071, &res_desc);
    chunk(&mut bytes, 0x41056, &descriptor);
    chunk(&mut bytes, 0x40002, &[]);
    chunk(&mut bytes, 0x40057, pixels);
    chunk(&mut bytes, 0x40072, &[]);
    bytes
}

fn parse_texture(bytes: &[u8]) -> Texture2d<'_> {
    let resource = HunkFile::parse(bytes)
        .unwrap()
        .resources()
        .next()
        .unwrap()
        .unwrap();
    Texture2d::parse(&resource).unwrap()
}

#[test]
fn bgra8_and_rgb565_decode_exact_rgba8() {
    let bgra = [
        0x10, 0x20, 0x30, 0x40, //
        0xaa, 0xbb, 0xcc, 0xdd, //
        0x00, 0xff, 0x00, 0x80, //
        0xff, 0x00, 0x00, 0xff, //
    ];
    let mip = MipLevel {
        width: 2,
        height: 2,
        data: &bgra,
    };
    assert_eq!(
        mip.decode_rgba8(TextureFormat::Bgra8),
        [
            0x30, 0x20, 0x10, 0x40, //
            0xcc, 0xbb, 0xaa, 0xdd, //
            0x00, 0xff, 0x00, 0x80, //
            0x00, 0x00, 0xff, 0xff, //
        ]
    );

    let mut rgb565 = Vec::new();
    for px in [0xf800u16, 0x07e0, 0x001f, 0x4208] {
        rgb565.extend(px.to_le_bytes());
    }
    let mip = MipLevel {
        width: 2,
        height: 2,
        data: &rgb565,
    };
    assert_eq!(
        mip.decode_rgba8(TextureFormat::Rgb565),
        [
            255, 0, 0, 255, //
            0, 255, 0, 255, //
            0, 0, 255, 255, //
            66, 65, 66, 255, //
        ]
    );
}

#[test]
fn dxt1_decodes_four_color_and_one_bit_alpha_modes() {
    // c0 > c1: 4 opaque colors.
    let mut block_opaque = [0u8; 8];
    block_opaque[0..2].copy_from_slice(&0xf800u16.to_le_bytes());
    block_opaque[2..4].copy_from_slice(&0x001fu16.to_le_bytes());
    block_opaque[4..8].copy_from_slice(&0xaaaa_aae4u32.to_le_bytes());

    let rgba = MipLevel {
        width: 4,
        height: 4,
        data: &block_opaque,
    }
    .decode_rgba8(TextureFormat::Dxt1);
    assert_eq!(
        &rgba[0..16],
        &[
            255, 0, 0, 255, // idx 0
            0, 0, 255, 255, // idx 1
            170, 0, 85, 255, // idx 2
            85, 0, 170, 255, // idx 3
        ]
    );
    assert_eq!(&rgba[16..20], &[170, 0, 85, 255]);

    // c0 <= c1: 3 opaque + transparent black.
    let mut block_alpha = [0u8; 8];
    block_alpha[0..2].copy_from_slice(&0x001fu16.to_le_bytes());
    block_alpha[2..4].copy_from_slice(&0xf800u16.to_le_bytes());
    block_alpha[4..8].copy_from_slice(&0xffff_ffe4u32.to_le_bytes());

    let rgba = MipLevel {
        width: 4,
        height: 4,
        data: &block_alpha,
    }
    .decode_rgba8(TextureFormat::Dxt1);
    assert_eq!(
        &rgba[0..16],
        &[
            0, 0, 255, 255, // idx 0
            255, 0, 0, 255, // idx 1
            127, 0, 127, 255, // idx 2
            0, 0, 0, 0, // idx 3 -> transparent
        ]
    );
    assert_eq!(&rgba[16..20], &[0, 0, 0, 0]);

    // c0 == c1 also selects 1-bit alpha mode.
    let mut block_equal = [0u8; 8];
    block_equal[0..2].copy_from_slice(&0x07e0u16.to_le_bytes());
    block_equal[2..4].copy_from_slice(&0x07e0u16.to_le_bytes());
    block_equal[4..8].copy_from_slice(&0xffff_ffe4u32.to_le_bytes());
    let rgba = MipLevel {
        width: 4,
        height: 4,
        data: &block_equal,
    }
    .decode_rgba8(TextureFormat::Dxt1);
    assert_eq!(
        &rgba[0..16],
        &[
            0, 255, 0, 255, // idx 0
            0, 255, 0, 255, // idx 1
            0, 255, 0, 255, // idx 2
            0, 0, 0, 0, // idx 3 -> transparent
        ]
    );
}

#[test]
fn dxt1_clips_non_multiple_of_four_mip_dimensions() {
    let mut block_left = [0u8; 8];
    block_left[0..2].copy_from_slice(&0xf800u16.to_le_bytes());
    block_left[2..4].copy_from_slice(&0x001fu16.to_le_bytes());
    // Row 0: [0, 1, 2, 3]; Row 1: [1, 1, 1, 1]; Row 2: [2, 2, 2, 2]; Row 3: [3, 3, 3, 3]
    block_left[4..8].copy_from_slice(&0xffaa_55e4u32.to_le_bytes());

    let mut block_right = [0u8; 8];
    block_right[0..2].copy_from_slice(&0x07e0u16.to_le_bytes());
    block_right[2..4].copy_from_slice(&0x0000u16.to_le_bytes());
    // All texels index 0 -> green
    block_right[4..8].copy_from_slice(&0u32.to_le_bytes());

    // 5x3 across 2x1 blocks
    let mut two_blocks = Vec::new();
    two_blocks.extend_from_slice(&block_left);
    two_blocks.extend_from_slice(&block_right);
    let rgba_5x3 = MipLevel {
        width: 5,
        height: 3,
        data: &two_blocks,
    }
    .decode_rgba8(TextureFormat::Dxt1);
    assert_eq!(
        rgba_5x3,
        [
            // row 0
            255, 0, 0, 255, 0, 0, 255, 255, 170, 0, 85, 255, 85, 0, 170, 255, 0, 255, 0, 255,
            // row 1
            0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 255, 0, 255,
            // row 2
            170, 0, 85, 255, 170, 0, 85, 255, 170, 0, 85, 255, 170, 0, 85, 255, 0, 255, 0, 255,
        ]
    );

    // 2x1 and 1x1 mips
    let rgba_2x1 = MipLevel {
        width: 2,
        height: 1,
        data: &block_left,
    }
    .decode_rgba8(TextureFormat::Dxt1);
    assert_eq!(rgba_2x1, [255, 0, 0, 255, 0, 0, 255, 255]);

    let rgba_1x1 = MipLevel {
        width: 1,
        height: 1,
        data: &block_left,
    }
    .decode_rgba8(TextureFormat::Dxt1);
    assert_eq!(rgba_1x1, [255, 0, 0, 255]);
}

#[test]
fn dxt5_decodes_both_alpha_modes_and_always_uses_four_color_bc1() {
    let mut block = [0u8; 16];
    // a0 > a1 -> 8-entry palette: [210, 0, 180, 150, 120, 90, 60, 30]
    block[0] = 210;
    block[1] = 0;
    // First 8 texels use alpha indices 0..8
    let alpha_indices: u64 =
        (1 << 3) | (2 << 6) | (3 << 9) | (4 << 12) | (5 << 15) | (6 << 18) | (7 << 21);
    block[2..8].copy_from_slice(&alpha_indices.to_le_bytes()[..6]);

    // Color block with c0 <= c1: BC3 MUST still use 4-color opaque interpolation!
    block[8..10].copy_from_slice(&0x001fu16.to_le_bytes()); // blue
    block[10..12].copy_from_slice(&0xf800u16.to_le_bytes()); // red
    // Texels 0..4: [0, 1, 2, 3], texels 4..8: [3, 3, 3, 3]
    block[12..16].copy_from_slice(&0x0000_ffe4u32.to_le_bytes());

    let rgba = MipLevel {
        width: 4,
        height: 4,
        data: &block,
    }
    .decode_rgba8(TextureFormat::Dxt5);
    assert_eq!(
        &rgba[0..32],
        &[
            0, 0, 255, 210, // c0, a0
            255, 0, 0, 0, // c1, a1
            85, 0, 170, 180, // (2*c0 + c1)/3, alpha idx 2
            170, 0, 85, 150, // (c0 + 2*c1)/3 (NOT transparent black!), alpha idx 3
            170, 0, 85, 120, // alpha idx 4
            170, 0, 85, 90, // alpha idx 5
            170, 0, 85, 60, // alpha idx 6
            170, 0, 85, 30, // alpha idx 7
        ]
    );

    // a0 <= a1 -> 6-entry interpolated palette + 0 and 255: [50, 200, 80, 110, 140, 170, 0, 255]
    block[0] = 50;
    block[1] = 200;
    let rgba = MipLevel {
        width: 4,
        height: 4,
        data: &block,
    }
    .decode_rgba8(TextureFormat::Dxt5);
    let alphas: Vec<u8> = rgba[..32]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|px| px[3])
        .collect();
    assert_eq!(alphas, [50, 200, 80, 110, 140, 170, 0, 255]);
}

#[test]
fn texture2d_exposes_metadata_name_and_decode_mip_rgba8() {
    // 6x4 with 3 mips: 6x4 (2x1 DXT1 blocks = 16B), 3x2 (1x1 = 8B), 1x1 (1x1 = 8B)
    let mut mip0 = [0u8; 16];
    mip0[0..2].copy_from_slice(&0xf800u16.to_le_bytes());
    mip0[8..10].copy_from_slice(&0x07e0u16.to_le_bytes());

    let mut mip1 = [0u8; 8];
    mip1[0..2].copy_from_slice(&0x001fu16.to_le_bytes());

    let mut mip2 = [0u8; 8];
    mip2[0..2].copy_from_slice(&0xffffu16.to_le_bytes());

    let mut pixels = Vec::new();
    pixels.extend_from_slice(&mip0);
    pixels.extend_from_slice(&mip1);
    pixels.extend_from_slice(&mip2);

    let bytes = texture_hunk(6, 4, 3, *b"DXT1", b"Player_ScoobyDoo\0ignored", &pixels);
    let texture = parse_texture(&bytes);
    assert_eq!(texture.width(), 6);
    assert_eq!(texture.height(), 4);
    assert_eq!(texture.mip_count(), 3);
    assert_eq!(texture.name(), b"Player_ScoobyDoo");

    let decoded0 = texture.decode_mip_rgba8(0).unwrap();
    assert_eq!(decoded0.len(), 6 * 4 * 4);
    assert_eq!(&decoded0[0..4], &[255, 0, 0, 255]);
    assert_eq!(&decoded0[16..20], &[0, 255, 0, 255]);

    let decoded1 = texture.decode_mip_rgba8(1).unwrap();
    assert_eq!(decoded1.len(), 3 * 2 * 4);
    assert_eq!(&decoded1[0..4], &[0, 0, 255, 255]);

    let decoded2 = texture.decode_mip_rgba8(2).unwrap();
    assert_eq!(decoded2, [255, 255, 255, 255]);

    assert!(texture.decode_mip_rgba8(3).is_none());

    // Descriptor name filling all 32 bytes without NUL is handled without panicking.
    let full_name = [b'A'; 32];
    let bytes_no_nul = texture_hunk(6, 4, 3, *b"DXT1", &full_name, &pixels);
    let texture_no_nul = parse_texture(&bytes_no_nul);
    assert_eq!(texture_no_nul.name(), &full_name);
}
