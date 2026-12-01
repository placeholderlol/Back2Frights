use back2frights_packfile::assets::{
    AudioError, HunkFile, SampleChunkVersion, SqueakSample, SqueakStream, StreamChunkVersion,
    StreamSource,
};

fn push_chunk(out: &mut Vec<u8>, tag: u32, payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&tag.to_le_bytes());
    out.extend_from_slice(payload);
}

fn build_hunk(class: &[u8], name: &[u8], children: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    push_chunk(&mut out, 0x04_0070, &[0u8; 0x250]);
    let mut open = Vec::new();
    open.extend_from_slice(&0u32.to_le_bytes());
    open.extend_from_slice(&(children.len() as u16).to_le_bytes());
    open.extend_from_slice(&((class.len() + 1) as u16).to_le_bytes());
    open.extend_from_slice(&((name.len() + 1) as u16).to_le_bytes());
    open.extend_from_slice(class);
    open.push(0);
    open.extend_from_slice(name);
    open.push(0);
    push_chunk(&mut out, 0x04_0071, &open);
    for (tag, payload) in children {
        push_chunk(&mut out, *tag, payload);
    }
    push_chunk(&mut out, 0x04_0072, &[]);
    out
}

fn build_synthetic_sample(tag: u32) -> Vec<u8> {
    let pcm: [i16; 4] = [0, 16384, -16384, 32767];
    let mut c0 = vec![0u8; 0x7c];
    c0[0..4].copy_from_slice(&0x20u32.to_le_bytes());
    c0[4..8].copy_from_slice(&1u32.to_le_bytes());
    c0[8..12].copy_from_slice(&5.0f32.to_le_bytes());
    c0[12..16].copy_from_slice(&30.0f32.to_le_bytes());
    c0[0x20..0x24].copy_from_slice(&(pcm.len() as u32).to_le_bytes());
    c0[0x24..0x28].copy_from_slice(&0x7cu32.to_le_bytes());
    // WAVEFORMATEXTENSIBLE
    c0[0x30..0x32].copy_from_slice(&0xFFFEu16.to_le_bytes());
    c0[0x32..0x34].copy_from_slice(&1u16.to_le_bytes());
    c0[0x34..0x38].copy_from_slice(&32_000u32.to_le_bytes());
    c0[0x38..0x3c].copy_from_slice(&64_000u32.to_le_bytes());
    c0[0x3c..0x3e].copy_from_slice(&2u16.to_le_bytes());
    c0[0x3e..0x40].copy_from_slice(&16u16.to_le_bytes());
    // XAUDIO2_BUFFER::AudioBytes + pAudioData
    c0[0x5c..0x60].copy_from_slice(&((pcm.len() * 2) as u32).to_le_bytes());
    c0[0x60..0x64].copy_from_slice(&0x7cu32.to_le_bytes());
    for s in pcm {
        c0.extend_from_slice(&s.to_le_bytes());
    }

    let mut c1 = Vec::new();
    c1.extend_from_slice(&0x0100_0003u32.to_le_bytes());
    c1.extend_from_slice(&0x00u32.to_le_bytes());
    c1.extend_from_slice(&0x24u32.to_le_bytes());
    c1.extend_from_slice(&0x60u32.to_le_bytes());

    build_hunk(b"SqueakSample", b"sfx_test", &[(tag, c0), (0x04_0002, c1)])
}

fn build_synthetic_stream(tag: u32, external: bool) -> Vec<u8> {
    let mut c0 = vec![0u8; 0x64];
    c0[0..4].copy_from_slice(if external { b"OGGS" } else { b"SPEX" });
    c0[4] = if external { 1 } else { 2 };
    c0[5] = 7;
    c0[6] = 2;
    c0[0x08..0x0c].copy_from_slice(&44_100u32.to_le_bytes());
    c0[0x0c..0x10].copy_from_slice(&44_100u32.to_le_bytes());
    c0[0x18..0x1c].copy_from_slice(&0x60u32.to_le_bytes());
    c0[0x24..0x28].copy_from_slice(&5.0f32.to_le_bytes());
    c0[0x28..0x2c].copy_from_slice(&150.0f32.to_le_bytes());
    c0[0x2c..0x30].copy_from_slice(&1.0f32.to_le_bytes());
    c0[0x38..0x3a].copy_from_slice(&0xFFFEu16.to_le_bytes());
    c0[0x3a..0x3c].copy_from_slice(&2u16.to_le_bytes());
    c0[0x3c..0x40].copy_from_slice(&44_100u32.to_le_bytes());
    c0[0x40..0x44].copy_from_slice(&176_400u32.to_le_bytes());
    c0[0x44..0x46].copy_from_slice(&4u16.to_le_bytes());
    c0[0x46..0x48].copy_from_slice(&16u16.to_le_bytes());
    c0[0x60..0x64].copy_from_slice(&0x38u32.to_le_bytes());

    let (c1, c2) = if external {
        c0[0x1c..0x20].copy_from_slice(&(1u32 << 30).to_le_bytes());
        c0[0x20..0x24].copy_from_slice(&98_326u32.to_le_bytes());
        (b"intro01.raw\0".to_vec(), Vec::new())
    } else {
        let inline = vec![0x5a, 0x00, 0x3e, 0x9d, 0x01, 0x02, 0x03, 0x04];
        c0[0x1c..0x20].copy_from_slice(&(2u32 << 30).to_le_bytes());
        c0[0x20..0x24].copy_from_slice(&(inline.len() as u32).to_le_bytes());
        (Vec::new(), inline)
    };

    let mut c3 = Vec::new();
    c3.extend_from_slice(&0x0200_0003u32.to_le_bytes());
    c3.extend_from_slice(&0x18u32.to_le_bytes());
    c3.extend_from_slice(&0x60u32.to_le_bytes());
    c3.extend_from_slice(&0x1cu32.to_le_bytes());

    build_hunk(
        b"SqueakStream",
        b"stream_test",
        &[(tag, c0), (0x04_2093, c1), (0x04_2094, c2), (0x04_0002, c3)],
    )
}

#[test]
fn parses_squeak_sample_variants_and_decodes_pcm() {
    for (tag, version) in [
        (0x20_1090, SampleChunkVersion::V201090),
        (0x20_2090, SampleChunkVersion::V202090),
        (0x20_3090, SampleChunkVersion::V203090),
    ] {
        let bytes = build_synthetic_sample(tag);
        let hunk = HunkFile::parse(&bytes).unwrap();
        let res = hunk.resources().next().unwrap().unwrap();
        let sample = SqueakSample::parse(&res).unwrap();
        assert_eq!(sample.version, version);
        assert_eq!(sample.name, "sfx_test");
        assert_eq!(sample.format.sample_rate, 32_000);
        assert_eq!(sample.format.channels, 1);
        assert_eq!(sample.decode_i16_pcm(), vec![0, 16384, -16384, 32767]);
    }
}

#[test]
fn parses_squeak_stream_external_and_inline() {
    let ext_bytes = build_synthetic_stream(0x20_2092, true);
    let hunk = HunkFile::parse(&ext_bytes).unwrap();
    let res = hunk.resources().next().unwrap().unwrap();
    let stream = SqueakStream::parse(&res).unwrap();
    assert_eq!(stream.version, StreamChunkVersion::V202092);
    assert_eq!(stream.codec_str(), Some("OGGS"));
    assert_eq!(
        stream.source,
        StreamSource::ExternalFile {
            filename: "intro01.raw",
            file_bytes: 98_326,
        }
    );

    let inl_bytes = build_synthetic_stream(0x20_3092, false);
    let hunk = HunkFile::parse(&inl_bytes).unwrap();
    let res = hunk.resources().next().unwrap().unwrap();
    let stream = SqueakStream::parse(&res).unwrap();
    assert_eq!(stream.version, StreamChunkVersion::V203092);
    assert_eq!(stream.codec_str(), Some("SPEX"));
    assert_eq!(
        stream.source,
        StreamSource::InlineBytes(&[0x5a, 0x00, 0x3e, 0x9d, 0x01, 0x02, 0x03, 0x04])
    );

    // Reject wrong class
    assert_eq!(SqueakSample::parse(&res), Err(AudioError::WrongClass));
}
