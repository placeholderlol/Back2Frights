use super::TextureFormat;

/// Decode a single mip level's packed texels or compression blocks into tightly packed RGBA8.
pub(super) fn decode_rgba8(format: TextureFormat, width: u16, height: u16, data: &[u8]) -> Vec<u8> {
    let pixel_bytes = usize::from(width)
        .checked_mul(usize::from(height))
        .and_then(|pixels| pixels.checked_mul(4))
        .expect("RGBA8 mip buffer size overflow");
    let mut out = vec![0u8; pixel_bytes];

    match format {
        TextureFormat::Bgra8 => decode_bgra8(data, &mut out),
        TextureFormat::Rgb565 => decode_rgb565(data, &mut out),
        TextureFormat::Dxt1 => {
            decode_bc_blocks(width, height, data, 8, &mut out, decode_dxt1_block)
        }
        TextureFormat::Dxt5 => {
            decode_bc_blocks(width, height, data, 16, &mut out, decode_dxt5_block)
        }
    }

    out
}

fn decode_bgra8(data: &[u8], out: &mut [u8]) {
    let (dst_pixels, _) = out.as_chunks_mut::<4>();
    let (src_pixels, _) = data.as_chunks::<4>();
    for (dst, &[b, g, r, a]) in dst_pixels.iter_mut().zip(src_pixels) {
        *dst = [r, g, b, a];
    }
}

fn decode_rgb565(data: &[u8], out: &mut [u8]) {
    let (dst_pixels, _) = out.as_chunks_mut::<4>();
    let (src_pixels, _) = data.as_chunks::<2>();
    for (dst, &src) in dst_pixels.iter_mut().zip(src_pixels) {
        let [r, g, b] = rgb565_to_rgb8(u16::from_le_bytes(src));
        *dst = [r, g, b, 255];
    }
}

fn rgb565_to_rgb8(value: u16) -> [u8; 3] {
    let r5 = ((value >> 11) & 0x1f) as u8;
    let g6 = ((value >> 5) & 0x3f) as u8;
    let b5 = (value & 0x1f) as u8;
    [
        (r5 << 3) | (r5 >> 2),
        (g6 << 2) | (g6 >> 4),
        (b5 << 3) | (b5 >> 2),
    ]
}

fn bc1_palette(block: &[u8], force_four_color: bool) -> [[u8; 4]; 4] {
    let c0 = u16::from_le_bytes([block[0], block[1]]);
    let c1 = u16::from_le_bytes([block[2], block[3]]);
    let rgb0 = rgb565_to_rgb8(c0);
    let rgb1 = rgb565_to_rgb8(c1);

    let opaque = |rgb: [u8; 3]| [rgb[0], rgb[1], rgb[2], 255];
    let lerp = |w0: u16, w1: u16, div: u16| -> [u8; 4] {
        [
            ((w0 * u16::from(rgb0[0]) + w1 * u16::from(rgb1[0])) / div) as u8,
            ((w0 * u16::from(rgb0[1]) + w1 * u16::from(rgb1[1])) / div) as u8,
            ((w0 * u16::from(rgb0[2]) + w1 * u16::from(rgb1[2])) / div) as u8,
            255,
        ]
    };

    if force_four_color || c0 > c1 {
        [opaque(rgb0), opaque(rgb1), lerp(2, 1, 3), lerp(1, 2, 3)]
    } else {
        [opaque(rgb0), opaque(rgb1), lerp(1, 1, 2), [0, 0, 0, 0]]
    }
}

fn dxt5_alpha_palette(a0: u8, a1: u8) -> [u8; 8] {
    let (x, y) = (u16::from(a0), u16::from(a1));
    if a0 > a1 {
        [
            a0,
            a1,
            ((6 * x + y) / 7) as u8,
            ((5 * x + 2 * y) / 7) as u8,
            ((4 * x + 3 * y) / 7) as u8,
            ((3 * x + 4 * y) / 7) as u8,
            ((2 * x + 5 * y) / 7) as u8,
            ((x + 6 * y) / 7) as u8,
        ]
    } else {
        [
            a0,
            a1,
            ((4 * x + y) / 5) as u8,
            ((3 * x + 2 * y) / 5) as u8,
            ((2 * x + 3 * y) / 5) as u8,
            ((x + 4 * y) / 5) as u8,
            0,
            255,
        ]
    }
}

fn decode_dxt1_block(block: &[u8]) -> [[u8; 4]; 16] {
    let palette = bc1_palette(block, false);
    let indices = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
    let mut texels = [[0u8; 4]; 16];
    for (i, texel) in texels.iter_mut().enumerate() {
        let color_index = ((indices >> (2 * i)) & 0x3) as usize;
        *texel = palette[color_index];
    }
    texels
}

fn decode_dxt5_block(block: &[u8]) -> [[u8; 4]; 16] {
    let alphas = dxt5_alpha_palette(block[0], block[1]);
    let mut alpha_buf = [0u8; 8];
    alpha_buf[..6].copy_from_slice(&block[2..8]);
    let alpha_bits = u64::from_le_bytes(alpha_buf);

    // BC3 color blocks always use 4-color opaque interpolation regardless of c0 <= c1.
    let colors = bc1_palette(&block[8..16], true);
    let color_indices = u32::from_le_bytes([block[12], block[13], block[14], block[15]]);

    let mut texels = [[0u8; 4]; 16];
    for (i, texel) in texels.iter_mut().enumerate() {
        let c = colors[((color_indices >> (2 * i)) & 0x3) as usize];
        let a = alphas[((alpha_bits >> (3 * i)) & 0x7) as usize];
        *texel = [c[0], c[1], c[2], a];
    }
    texels
}

fn decode_bc_blocks(
    width: u16,
    height: u16,
    data: &[u8],
    block_bytes: usize,
    out: &mut [u8],
    decode_block: fn(&[u8]) -> [[u8; 4]; 16],
) {
    let w = usize::from(width);
    let h = usize::from(height);
    let blocks_x = w.div_ceil(4);
    let blocks_y = h.div_ceil(4);
    let mut blocks = data.chunks_exact(block_bytes);

    for by in 0..blocks_y {
        for bx in 0..blocks_x {
            let Some(block) = blocks.next() else {
                return;
            };
            let texels = decode_block(block);
            for py in 0..4 {
                let y = by * 4 + py;
                if y >= h {
                    break;
                }
                for px in 0..4 {
                    let x = bx * 4 + px;
                    if x >= w {
                        break;
                    }
                    let dst = (y * w + x) * 4;
                    out[dst..dst + 4].copy_from_slice(&texels[py * 4 + px]);
                }
            }
        }
    }
}
